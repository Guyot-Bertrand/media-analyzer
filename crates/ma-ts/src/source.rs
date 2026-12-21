//! Source d'AU sur un fichier TS (`impl AuSource`) : l'index de [`crate::index`] et la
//! relecture des AU par [`read_es`] à travers un cache de blocs partagé.
//!
//! # Lectures
//!
//! - **Navigation** : `read_au` rejoue les paquets de `[start, end)` de l'AU (positions de l'index,
//!   seules valables) à travers le [`BlockCache`] partagé. Une AU `damaged` est lue telle quelle.
//! - **Indexation** : l'indexeur lit la source du cache **directement**, sans passer par ses
//!   blocs (même descripteur, même identité de fichier). Ses lectures sont séquentielles, par
//!   blocs de 4 Mio, et chaque octet n'est lu qu'une fois : les mettre en cache n'apporterait
//!   rien et évincerait (LRU) les blocs du navigateur toutes les 64 Mio. Les deux trafics sont
//!   comptés à part : [`TsAuSource::io_stats`] (cache) et [`TsAuSource::indexer_io_stats`].
//!
//! # Revalidation du fichier
//!
//! Le cache ne revalide jamais ses blocs. `FileSource::check_unchanged` est donc appelé à
//! l'ouverture, après toute lecture en échec, et toutes les [`REVALIDATE_EVERY`] lectures
//! d'AU (avant la lecture) : un contenu remplacé est détecté au plus tard à ce contrôle.
//!
//! L'état constaté (modifié, troncature) est celui **du fichier** : partagé par toutes les sources
//! d'un même [`TsFile`] (une vidéo le voit dès qu'une autre l'a constaté).
//!
//! - `Modified` (date, inode ou taille changés sans réduction, fichier remplacé ou supprimé) :
//!   définitif, toute lecture suivante échoue.
//! - `Truncated` (fichier raccourci : enregistrement coupé, NFS) : la taille constatée devient
//!   une borne ; une AU qui la dépasse est refusée sans lecture, les AU d'avant restent servies.
//!   Une troncature suivie d'une réécriture du début n'est pas distinguée d'une simple
//!   troncature tant que la taille reste sous la taille d'ouverture.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use ma_core::{AuReadError, AuSource, Codec, FrameEntry};
use ma_io::{BlockCache, FileSource, IoError, IoStats, ReadAt};
use ma_store::{Store, StoreError, StoreOptions, shared_workspace};

use crate::es_read::read_es;
use crate::file::published;
use crate::file::{BaseGuard, Direct, TsFile};
use crate::index::{AuInfo, IndexHandle, TsIndex};
use crate::packet::PacketFormat;
use crate::scan::{OpenError, probe};

/// Lectures d'AU entre deux contrôles de l'identité du fichier (`check_unchanged` : `fstat` et
/// `stat`, quelques microsecondes en local ; servis par le cache d'attributs en NFS). Une
/// demande de navigation envoie de l'ordre d'un GOP d'AU : environ un contrôle par saut.
pub const REVALIDATE_EVERY: u32 = 32;
const OUT_OF_INDEX: &str = "au-out-of-index";
/// Aucune troncature constatée.
const NO_LIMIT: u64 = u64::MAX;

/// État du fichier vu par ses sources (voir « Revalidation » dans la documentation du module),
/// partagé par les sources d'un même [`TsFile`].
pub(crate) struct Health {
    reads: AtomicU32,
    modified: AtomicBool,
    /// Taille après troncature, `NO_LIMIT` sinon.
    limit: AtomicU64,
}

impl Default for Health {
    fn default() -> Self {
        Health {
            reads: AtomicU32::new(0),
            modified: AtomicBool::new(false),
            limit: AtomicU64::new(NO_LIMIT),
        }
    }
}

/// Erreur d'entrée-sortie d'une lecture d'AU, typée : `Truncated` et `Modified` gardés, le reste
/// en [`AuReadError::Other`] (sources de `ma-ts` et des ES bruts de `ma-open`).
#[must_use]
pub fn io_read_error(e: IoError) -> AuReadError {
    match e {
        IoError::Truncated {
            expected_len,
            actual_len,
        } => AuReadError::Truncated {
            expected_len,
            actual_len,
        },
        IoError::Modified => AuReadError::Modified,
        IoError::InvalidData(id) => AuReadError::Other {
            kind: std::io::ErrorKind::InvalidData,
            detail: id.into(),
        },
        IoError::Os(e) => AuReadError::Other {
            kind: e.kind(),
            detail: e.to_string(),
        },
        e @ IoError::Net { .. } => {
            let detail = e.to_string();
            AuReadError::Other {
                kind: std::io::Error::from(e).kind(),
                detail,
            }
        }
    }
}

/// Erreur de la base lue pour une AU, typée : `Discarded` (base supprimée) gardé, le reste en
/// [`AuReadError::Other`], avec le genre d'une erreur d'E/S (`StoreError::Io`).
#[must_use]
pub fn store_read_error(e: &StoreError) -> AuReadError {
    match e {
        StoreError::Discarded => AuReadError::Discarded,
        StoreError::Io(io) => AuReadError::Other {
            kind: io.kind(),
            detail: e.to_string(),
        },
        other => AuReadError::Other {
            kind: std::io::ErrorKind::Other,
            detail: other.to_string(),
        },
    }
}

/// AU hors de l'index (non publiée) : `InvalidInput`.
fn out_of_index() -> AuReadError {
    AuReadError::Other {
        kind: std::io::ErrorKind::InvalidInput,
        detail: OUT_OF_INDEX.into(),
    }
}

/// Source d'AU d'un PID vidéo d'un fichier TS (voir la documentation du module). Elle garde
/// l'index, donc sa base de travail, vivant.
pub struct TsAuSource {
    index: Arc<TsIndex>,
    pid: u16,
    codec: Codec,
    format: PacketFormat,
    io: Arc<BlockCache<FileSource>>,
    indexer: Option<Arc<Direct>>,
    /// État du fichier, partagé avec les autres sources du même fichier.
    health: Arc<Health>,
    /// Jeton de la base (supprimée avec la dernière source si elle a été créée en interne).
    _guard: Option<Arc<BaseGuard>>,
}

/// Base neuve dans l'espace de travail partagé de l'application (`shared_workspace`).
fn shared_store() -> Result<Arc<Store>, OpenError> {
    Ok(shared_workspace()?
        .0
        .create_store(StoreOptions::default())?)
}

impl TsAuSource {
    /// Ouvre `path`, l'indexe entièrement et choisit la 1re vidéo analysée, dans l'ordre des
    /// programmes puis de la PMT (STRUCT.TREE.06), choisie sur l'index complet. La base de
    /// travail est créée dans l'espace partagé (`ma_store::shared_workspace`) et supprimée avec
    /// la dernière source.
    ///
    /// # Errors
    /// Celles de [`probe`] ; `Io` si la lecture échoue ou si le fichier change pendant
    /// l'indexation ; `NoVideo` sans flux vidéo indexé ; `Store` si la base ne peut être créée.
    pub fn open(path: &Path) -> Result<TsAuSource, OpenError> {
        let (file, format, start) = probe(path)?;
        TsFile::start_owned(file, format, start, shared_store()?).finish()
    }

    /// Ouvre `path` et l'indexe en tâche de fond. Rend la main dès que la 1re vidéo de la PMT a
    /// une image publiée, ou à la fin de l'indexation ; `len()` croît ensuite au fil des
    /// publications. L'abandon du handle annule l'indexation (l'index partiel reste valable).
    /// Base de travail dans l'espace partagé, comme [`TsAuSource::open`].
    ///
    /// L'indexeur ne revalide pas le fichier pendant l'indexation (une lecture courte donne
    /// `Truncated`) ; comme `open`, il contrôle son identité à la fin, avant de publier l'index
    /// complet. Un fichier modifié pendant l'indexation donne `Io(Modified)` : ici si
    /// l'indexation est déjà finie, sinon au `join` du handle ; l'index publié reste lisible mais
    /// n'est jamais `complete`.
    ///
    /// La base est créée en interne et supprimée avec la dernière source : lâcher la dernière
    /// [`TsAuSource`] **abandonne la base** pendant que l'indexation continue peut-être ; le fil
    /// s'arrête alors sur la base supprimée et `join` du handle peut rendre
    /// `Err(Store(Discarded))` (abandon, pas une panne). Garder une source tant que l'index sert.
    ///
    /// # Errors
    /// Celles de [`probe`] ; `Io` ou `Store` si l'indexation a déjà échoué, ou échoue avant toute
    /// image ; `NoVideo` si elle se termine sans flux vidéo.
    pub fn open_progressive(path: &Path) -> Result<(TsAuSource, IndexHandle), OpenError> {
        let (file, format, start) = probe(path)?;
        Self::progressive_probed(TsFile::start_owned(file, format, start, shared_store()?))
    }

    /// [`TsAuSource::open`] avec la base `store` (fournie par l'appelant). Cette base reste à
    /// l'appelant : elle n'est jamais supprimée par l'ouverture, ni sur erreur (son rapport reste
    /// lisible), ni avec la source ; à lui de la supprimer (`Store::discard`).
    ///
    /// # Errors
    /// Celles de [`TsAuSource::open`].
    pub fn open_in(path: &Path, store: Arc<Store>) -> Result<TsAuSource, OpenError> {
        let (file, format, start) = probe(path)?;
        TsFile::start(file, format, start, store).finish()
    }

    /// [`TsAuSource::open_progressive`] avec la base `store` (fournie par l'appelant, jamais
    /// supprimée par l'ouverture : voir [`TsAuSource::open_in`]).
    ///
    /// # Errors
    /// Celles de [`TsAuSource::open_progressive`].
    pub fn open_progressive_in(
        path: &Path,
        store: Arc<Store>,
    ) -> Result<(TsAuSource, IndexHandle), OpenError> {
        let (file, format, start) = probe(path)?;
        Self::progressive_probed(TsFile::start(file, format, start, store))
    }

    /// C13 : `TsFile::start`, puis attente de la 1re image (seule boucle d'attente), puis source.
    /// `open*` non progressifs passent par `TsFile::finish` (choix sur l'index complet).
    fn progressive_probed(file: TsFile) -> Result<(TsAuSource, IndexHandle), OpenError> {
        let pid = file.wait_first_frame()?;
        file.into_parts(pid).ok_or(OpenError::NoVideo)
    }

    /// Source du PID vidéo `pid` (`None` si ce n'est pas une vidéo de l'index), lue par `io`,
    /// avec l'état du fichier `health` partagé par les sources du même fichier. Elle prend le
    /// jeton de la base tant qu'un [`TsFile`] ou une autre source le tient.
    pub(crate) fn build(
        index: Arc<TsIndex>,
        io: Arc<BlockCache<FileSource>>,
        health: Arc<Health>,
        pid: u16,
        indexer: Option<Arc<Direct>>,
    ) -> Option<TsAuSource> {
        let codec = index.with_video(pid, crate::VideoIndex::codec)?;
        let guard = index.guard();
        Some(TsAuSource {
            _guard: guard,
            format: index.format(),
            index,
            pid,
            codec,
            io,
            indexer,
            health,
        })
    }

    /// Index du fichier. Un `Arc<TsIndex>` cloné ici **ne garde pas la base** : c'est la source
    /// (ou le [`TsFile`]) qui la garde ; la source lâchée, une base interne peut être supprimée
    /// et le détail validé devient illisible (`StoreError::Discarded`), la table compacte restant
    /// lisible.
    #[must_use]
    pub fn index(&self) -> &Arc<TsIndex> {
        &self.index
    }

    #[must_use]
    pub fn pid(&self) -> u16 {
        self.pid
    }

    /// Positions, horodatages et drapeaux de l'entrée `decode_idx` ; `Ok(None)` si elle n'est
    /// pas publiée. Détail lu dans la traîne en mémoire tant qu'il n'est pas validé, sinon en
    /// base, sans jamais attendre l'écrivain ([`TsIndex::au`]).
    ///
    /// # Errors
    /// Celles de la lecture en base (`Discarded`, `Sqlite`, `BadRowLength`).
    pub fn au_info(&self, decode_idx: u32) -> Result<Option<AuInfo>, StoreError> {
        self.index.au(self.pid, decode_idx)
    }

    /// Lectures de la navigation (cache de blocs partagé).
    #[must_use]
    pub fn io_stats(&self) -> IoStats {
        self.io.stats()
    }

    /// Lectures directes de l'indexeur lancé par `open*` ou `TsFile::source`.
    #[must_use]
    pub fn indexer_io_stats(&self) -> IoStats {
        self.indexer
            .as_ref()
            .map_or_else(IoStats::default, |d| d.stats())
    }

    /// Contrôle l'identité du fichier et retient le résultat (`Modified` définitif, taille
    /// tronquée en borne). Une erreur du système (métadonnées illisibles) est rendue telle quelle.
    fn revalidate(&self) -> Result<(), IoError> {
        match self.io.source().check_unchanged() {
            Err(IoError::Modified) => {
                self.health.modified.store(true, Ordering::Relaxed);
                Err(IoError::Modified)
            }
            Err(IoError::Truncated { actual_len, .. }) => {
                self.health.limit.fetch_min(actual_len, Ordering::Relaxed);
                Ok(())
            }
            other => other,
        }
    }

    /// Refuse sans lecture une AU d'un fichier modifié, ou qui dépasse la troncature connue.
    fn gate(&self, au: &AuInfo) -> Result<(), IoError> {
        if self.health.modified.load(Ordering::Relaxed) {
            return Err(IoError::Modified);
        }
        let limit = self.health.limit.load(Ordering::Relaxed);
        let tail = if au.end.skip == 0 {
            0
        } else {
            self.format.tail() as u64
        };
        if au.end.packet_offset + tail > limit {
            return Err(IoError::Truncated {
                expected_len: self.io.len(),
                actual_len: limit,
            });
        }
        Ok(())
    }

    /// État constaté du fichier pour l'AU `au`, partagé par les sources du fichier : `Modified`
    /// s'il a été vu modifié, `Truncated` si `au` dépasse la troncature connue. Atomiques
    /// seulement (ni lecture, ni cache, ni E/S) : contrôle d'une lecture faite hors de la source
    /// (lecture de fond de `ma-open`).
    ///
    /// # Errors
    /// `Modified`, `Truncated`.
    pub fn check_au(&self, au: &AuInfo) -> Result<(), IoError> {
        self.gate(au)
    }

    /// Revalide l'identité du fichier (un `stat`, sans lecture) et retient le constat dans l'état
    /// partagé (`Modified` définitif, taille tronquée en borne) : après l'échec d'une lecture
    /// faite hors de la source.
    ///
    /// # Errors
    /// `Modified`, ou l'erreur du système (métadonnées illisibles).
    pub fn check_file(&self) -> Result<(), IoError> {
        self.revalidate()
    }

    /// Octets de l'entrée dont `au` est le détail (lu par l'appelant, [`TsAuSource::au_info`]),
    /// lus comme par `read_au` (même contrôle du fichier) : une requête qui a déjà le détail ne
    /// le relit pas en base.
    ///
    /// # Errors
    /// Celles de `read_au`, hors lecture du détail.
    pub fn read_au_at(&self, au: &AuInfo, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read_at(au, buf).map_err(io_read_error)
    }

    fn read(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        let au = self
            .au_info(decode_idx)
            .map_err(|e| store_read_error(&e))?
            .ok_or_else(out_of_index)?;
        self.read_at(&au, buf).map_err(io_read_error)
    }

    fn read_at(&self, au: &AuInfo, buf: &mut Vec<u8>) -> Result<(), IoError> {
        if self.health.reads.fetch_add(1, Ordering::Relaxed) % REVALIDATE_EVERY
            == REVALIDATE_EVERY - 1
        {
            self.revalidate()?;
        }
        self.gate(au)?;
        read_es(&*self.io, self.format, self.pid, au.start, au.end, buf).or_else(|e| {
            buf.clear();
            self.revalidate()?;
            self.gate(au)?;
            Err(e)
        })
    }
}

impl AuSource for TsAuSource {
    fn codec(&self) -> Codec {
        self.codec
    }

    fn len(&self) -> u32 {
        published(&self.index, self.pid)
    }

    fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.index
            .with_video(self.pid, |v| v.entry(decode_idx))
            .flatten()
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.index
            .with_video(self.pid, |v| v.decode_idx_of(pres_idx))
            .flatten()
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read(decode_idx, buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Erreur de base en lecture d'AU : `Discarded` gardé, genre d'une erreur d'E/S gardé
    /// (revue du paquet C de `fix/dette-post-m5` : le détail d'une entrée relu par `ma-open`
    /// passe par ici).
    #[test]
    fn store_read_error_keeps_the_io_kind() {
        assert!(matches!(
            store_read_error(&StoreError::Discarded),
            AuReadError::Discarded
        ));
        let e = StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "refusé",
        ));
        assert!(matches!(
            store_read_error(&e),
            AuReadError::Other {
                kind: std::io::ErrorKind::PermissionDenied,
                ..
            }
        ));
        assert!(matches!(
            store_read_error(&StoreError::WriterStopped),
            AuReadError::Other {
                kind: std::io::ErrorKind::Other,
                ..
            }
        ));
    }

    /// Base interne (`open*`) : une seconde source du même fichier la garde ; supprimée à la
    /// dernière source (repris du test d'intégration, qui passait par l'ancien `for_video`).
    #[test]
    fn internal_base_is_kept_by_a_second_source() {
        let (file, format, start) = probe(&ma_testkit::corpus_file("h264_720p_closed")).unwrap();
        let mut file = TsFile::start_owned(file, format, start, shared_store().unwrap());
        file.join().unwrap();
        let pid = file.wait_first_frame().unwrap();
        let (a, b) = (file.source(pid).unwrap(), file.source(pid).unwrap());
        let db = a.index().store().path().to_owned();
        drop(file);
        drop(a);
        assert!(db.exists(), "supprimée alors qu'une source vit");
        b.read_au(0, &mut Vec::new()).unwrap();
        drop(b);
        assert!(!db.exists(), "base gardée après la dernière source");
    }
}
