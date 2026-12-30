//! Lecture de la tête d'une ressource pour la détection de son format : **seule** règle du
//! moteur (C27), utilisée par le registre de formats (`ma_open::Registry::probe`) et par
//! `ma_ts::probe`, qui ne peut pas appeler `ma-open` (`ma-open` dépend de `ma-ts`).

use std::io;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::{FileSource, IoError, Locality, ReadAt};

/// Source autre qu'un fichier local (ressource HTTP de `ma-net`, source segmentée de `ma-open`),
/// vue par le moteur derrière [`Source::Http`] ou [`Source::Segmented`]. Le trait évite le cycle
/// de dépendances : `ma-net` et `ma-open` l'implémentent sans que `ma-io` dépende d'eux.
pub trait SourceImpl: ReadAt + std::fmt::Debug {
    /// Contrôle que la ressource n'a pas changé depuis l'ouverture (mêmes règles que
    /// [`FileSource::check_unchanged`] : `Truncated`, `Modified`, ou l'erreur du transport).
    fn check_unchanged(&self) -> Result<(), IoError>;

    /// [`SourceImpl::check_unchanged`] qu'on peut arrêter (voir [`ReadAt::read_until`]).
    fn check_unchanged_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        let _ = stop;
        self.check_unchanged()
    }

    /// Localité de la ressource (lecture anticipée, cache).
    fn locality(&self) -> Locality;

    /// Après une lecture en échec (`IoError::Net`) à `failed_offset` : octet où reprendre, ou
    /// `None` (arrêt).
    /// Défaut `None`. La source segmentée (Tâche 7) y marque le segment perdu et déclare une
    /// discontinuité.
    fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        let _ = failed_offset;
        None
    }

    /// Début du premier segment, à partir de celui qui contient `offset`, dont une lecture a
    /// échoué ou qui est marqué absent : les octets de `[offset, début)` se lisent sans lui (une
    /// lecture qui l'atteint échoue tout entière, contrat de [`ReadAt`]). Défaut `None`.
    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        let _ = offset;
        None
    }

    /// La ressource est déjà entière en mémoire (serveur sans lecture partielle, lue d'un bloc
    /// à l'ouverture) : la lire ne fait plus aucune requête. Défaut `false`. La source segmentée
    /// (Tâche 7) met alors le segment en cache dès son dimensionnement.
    fn is_in_memory(&self) -> bool {
        false
    }

    /// Emplacement final de la ressource, après les redirections de l'ouverture (URL d'une
    /// ressource HTTP) : base des URI relatives de son contenu (RFC 3986 §5.1.3). Texte interne
    /// (il porte les identifiants de l'URL saisie). Défaut `None` : celui qui a été demandé.
    fn final_location(&self) -> Option<String> {
        None
    }
}

/// Ressource ouverte par un résolveur (`ma_open::Resolver`) : un fichier lu par lectures
/// positionnelles, une ressource HTTP, ou une source segmentée (playlist). D'autres variantes
/// peuvent venir sans casser les appelants (`#[non_exhaustive]`) ; un lecteur qui ne sait pas
/// lire une variante la refuse.
#[non_exhaustive]
pub enum Source {
    File(FileSource),
    /// Ressource HTTP(S) unique (`ma-net`).
    Http(Arc<dyn SourceImpl>),
    /// Suite de segments vue comme un seul flux d'octets virtuels (`ma-open`).
    Segmented(Arc<dyn SourceImpl>),
}

impl Source {
    /// Voir [`SourceImpl::check_unchanged`].
    ///
    /// # Errors
    /// `Truncated`, `Modified`, ou l'erreur du système ou du transport.
    pub fn check_unchanged(&self) -> Result<(), IoError> {
        match self {
            Source::File(f) => f.check_unchanged(),
            Source::Http(s) | Source::Segmented(s) => s.check_unchanged(),
        }
    }

    /// Voir [`SourceImpl::check_unchanged_until`].
    ///
    /// # Errors
    /// Celles de [`Source::check_unchanged`] ; `Cancelled` si `stop` est levé.
    pub fn check_unchanged_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        match self {
            Source::File(f) => f.check_unchanged(),
            Source::Http(s) | Source::Segmented(s) => s.check_unchanged_until(stop),
        }
    }

    #[must_use]
    pub fn locality(&self) -> Locality {
        match self {
            Source::File(f) => f.locality(),
            Source::Http(s) | Source::Segmented(s) => s.locality(),
        }
    }

    /// Voir [`SourceImpl::is_in_memory`]. Un fichier ne l'est jamais.
    #[must_use]
    pub fn is_in_memory(&self) -> bool {
        match self {
            Source::File(_) => false,
            Source::Http(s) | Source::Segmented(s) => s.is_in_memory(),
        }
    }

    /// Voir [`SourceImpl::resume_after`]. Un fichier ne reprend jamais (`None`).
    #[must_use]
    pub fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        match self {
            Source::File(_) => None,
            Source::Http(s) | Source::Segmented(s) => s.resume_after(failed_offset),
        }
    }

    /// Voir [`SourceImpl::final_location`]. Un fichier : `None`.
    #[must_use]
    pub fn final_location(&self) -> Option<String> {
        match self {
            Source::File(_) => None,
            Source::Http(s) | Source::Segmented(s) => s.final_location(),
        }
    }

    /// Voir [`SourceImpl::failed_segment_start`]. Un fichier n'en a pas (`None`).
    #[must_use]
    pub fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        match self {
            Source::File(_) => None,
            Source::Http(s) | Source::Segmented(s) => s.failed_segment_start(offset),
        }
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::File(s) => f.debug_tuple("File").field(&s.len()).finish(),
            Source::Http(s) => f.debug_tuple("Http").field(s).finish(),
            Source::Segmented(s) => f.debug_tuple("Segmented").field(s).finish(),
        }
    }
}

impl ReadAt for Source {
    fn len(&self) -> u64 {
        match self {
            Source::File(f) => f.len(),
            Source::Http(s) | Source::Segmented(s) => s.len(),
        }
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        match self {
            Source::File(f) => f.read_at(offset, buf),
            Source::Http(s) | Source::Segmented(s) => s.read_at(offset, buf),
        }
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        match self {
            Source::File(f) => f.read_at(offset, buf),
            Source::Http(s) | Source::Segmented(s) => s.read_until(offset, buf, stop),
        }
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        self.resume_after(failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        self.failed_segment_start(offset)
    }
}

/// Octets lus au plus en tête d'une ressource pour en détecter le format.
pub const PROBE_BYTES: usize = 1 << 20;

/// Échec de l'ouverture ou de la lecture de la tête d'une ressource.
#[derive(Debug, thiserror::Error)]
pub enum HeadError {
    /// Ressource de taille nulle.
    #[error("ressource vide")]
    Empty,
    /// Ressource absente (`NotFound` du système).
    #[error("ressource absente")]
    NotFound,
    /// Droit de lecture refusé (`PermissionDenied` du système).
    #[error("accès refusé")]
    AccessDenied,
    /// Autre erreur d'entrée/sortie.
    #[error(transparent)]
    Io(IoError),
}

impl From<IoError> for HeadError {
    /// `PermissionDenied` ⇒ [`HeadError::AccessDenied`], `NotFound` ⇒ [`HeadError::NotFound`] ;
    /// le reste ⇒ [`HeadError::Io`]. Sert aussi à classer l'erreur d'ouverture de la ressource.
    fn from(e: IoError) -> HeadError {
        match e {
            IoError::Os(ref os) if os.kind() == io::ErrorKind::PermissionDenied => {
                HeadError::AccessDenied
            }
            IoError::Os(ref os) if os.kind() == io::ErrorKind::NotFound => HeadError::NotFound,
            other => HeadError::Io(other),
        }
    }
}

/// Lit les `max` premiers octets de `src` (tous s'il est plus court).
///
/// # Errors
/// [`HeadError::Empty`] si `src` est de taille nulle ; l'erreur de lecture sinon
/// ([`HeadError::AccessDenied`] pour un refus du système).
pub fn read_head(src: &dyn ReadAt, max: usize) -> Result<Vec<u8>, HeadError> {
    if src.is_empty() {
        return Err(HeadError::Empty);
    }
    let want = usize::try_from(src.len()).map_or(max, |n| n.min(max));
    let mut head = vec![0u8; want];
    let mut done = 0;
    while done < want {
        match src.read_at(done as u64, &mut head[done..])? {
            0 => break,
            n => done += n,
        }
    }
    head.truncate(done);
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemSource;

    /// Source qui rend au plus `chunk` octets par lecture.
    struct Short(MemSource, usize);

    impl ReadAt for Short {
        fn len(&self) -> u64 {
            self.0.len()
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            let n = buf.len().min(self.1);
            self.0.read_at(offset, &mut buf[..n])
        }
    }

    #[test]
    fn head_is_bounded_and_complete() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let src = MemSource::new(data.clone());
        assert_eq!(read_head(&src, 1000).unwrap(), data[..1000]);
        assert_eq!(read_head(&src, 1 << 20).unwrap(), data);
        // Lectures courtes : la tête est quand même complète.
        assert_eq!(
            read_head(&Short(MemSource::new(data.clone()), 7), 3000).unwrap(),
            data[..3000]
        );
    }

    #[test]
    fn file_source_reads_like_its_file() {
        let dir = std::env::temp_dir().join(format!("ma-io-head-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.bin");
        std::fs::write(&path, b"abcdef").unwrap();
        let src = Source::File(FileSource::open(&path).unwrap());
        assert_eq!(src.len(), 6);
        assert_eq!(format!("{src:?}"), "File(6)");
        assert_eq!(read_head(&src, 4).unwrap(), b"abcd");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_source_and_errors_are_classified() {
        assert!(matches!(
            read_head(&MemSource::new(Vec::new()), 10),
            Err(HeadError::Empty)
        ));
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(matches!(
            HeadError::from(IoError::Os(denied)),
            HeadError::AccessDenied
        ));
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert!(matches!(
            HeadError::from(IoError::Os(missing)),
            HeadError::NotFound
        ));
        let other = io::Error::from(io::ErrorKind::InvalidInput);
        assert!(matches!(
            HeadError::from(IoError::Os(other)),
            HeadError::Io(IoError::Os(_))
        ));
        assert!(matches!(
            HeadError::from(IoError::Modified),
            HeadError::Io(IoError::Modified)
        ));
    }
}
