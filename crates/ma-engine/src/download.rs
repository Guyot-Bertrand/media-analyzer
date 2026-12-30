//! Téléchargement d'une ressource puis ouverture comme un fichier local (M8c, `NET.DL.01`).
//!
//! Un fil dédié par téléchargement (`ma-download-<id>`), hors du planificateur de session (aucune
//! session n'existe encore). Déroulé :
//!
//! 1. Destination : `<espace>/downloads` ([`ma_store::Workspace::downloads_dir`]) ou dossier
//!    Téléchargements de l'utilisateur (`download-no-dir` s'il n'existe pas).
//! 2. Place : `HEAD` ; un `Content-Length` au-delà de la place libre du disque (ou, dans l'espace
//!    de travail, de la borne restante `max_bytes − instance_bytes`) est refusé avant le 1er
//!    octet (`download-no-space`). Sans longueur, plafond = min(place libre − 64 Mio, borne
//!    restante), arrêt propre au-delà. **Réservation** (revue finale I-3) : chaque
//!    téléchargement réserve la place qu'il va écrire (longueur annoncée, estimation d'une
//!    copie, sinon [`GRANT_STEP`]) et la fait grandir sous le verrou commun au fil des
//!    écritures ; la place des autres est comptée moins leurs réservations : des
//!    téléchargements simultanés gardent ensemble la marge du disque et la borne de l'espace
//!    de travail (`WORK.MAX.01`), sans être mis en file.
//! 3. Corps écrit dans un fichier partiel caché au nom propre à l'application
//!    ([`ma_open::ott::copy::create_part`], comme une copie, verrouillé jusqu'à son nom
//!    final ; [`ma_net::HttpClient::get_to`] :
//!    reprises par `Range`, délais des réglages réseau), puis renommé en un nom libre
//!    ([`ma_net::download::unique_path`]).
//!    Le nom vient de l'URL **demandée** (ou de `Content-Disposition`), jamais de l'URL finale.
//! 4. Tout échec (HTTP, délai, longueur, place, annulation) supprime le `.part` : rien n'est
//!    ouvert, aucun fichier partiel ne reste. L'annulation est vue entre deux blocs, et au plus
//!    50 ms après la levée du jeton pendant une attente du réseau. Ceux d'une instance tuée sont
//!    retirés au lancement suivant ([`sweep_unfinished`]).
//!
//! Événements : `Event::Download` à chaque changement d'état, et en cours au plus 4 fois par
//! seconde.
//!
//! **Copie locale** HLS (`NET.DL.02`, `DownloadRequest::hls`) ou DASH (`NET.DL.03`,
//! `DownloadRequest::dash`) : plan lu par [`ma_open::ott::copy::plan_hls`] (maître, playlists
//! choisies) ou [`ma_open::ott::copy::plan_dash`] (MPD) ; estimation (Σ débit déclaré × durée
//! / 8) au-delà de la place (même calcul que pour une ressource seule) ⇒ refus avant toute
//! requête de segment (`download-no-space`) ; puis [`ma_open::ott::copy::run_copy`],
//! [`ma_open::ott::NET_CONNECTIONS`] requêtes au plus, dans le dossier d'une copie de la même adresse
//! aux mêmes manifestes, complétée ([`ma_open::ott::copy::resume::launch`]), ou dans un dossier neuf de
//! la destination, au nom annoncé par le plan ([`plan`]), sinon à celui de l'hôte et du jour. Le chemin
//! choisi est jugé avant la première requête. Annulée, la copie garde ses fichiers complets ; finie,
//! `path` est le manifeste local et `missing` les ressources absentes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::ops::ControlFlow;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ma_net::download::{Linked, link_new, local_name, unique_path};
use ma_net::{HttpClient, NetError, NetErrorKind};
use ma_open::ott::copy::names::{CopyDate, CopyName, Names};
use ma_open::ott::copy::resume::{self, Launch, launch, sweep_copies};
use ma_open::ott::copy::table::TableChoice;
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyChoice, CopyError, CopyPlan, CopyProgress, DISK_BLOCK,
    DashCopyChoice, FileSizes, LocationCause, ManifestKind, Missing, MissingReason, PathRisk,
    PlanLimits, check_destination, create_part, head_of, manifest_kind, plan_dash_sized, plan_hls,
    run_copy, sweep_dead_parts,
};
use ma_open::ott::{ContentKind, RepRef};
use ma_open::ott::{DashClock, NET_CONNECTIONS, SystemClock};
use ma_open::ott::{MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS};
use ma_store::{Disk, Workspace};
use url::Url;

use crate::api::{
    ApiError, CopyFolder, CopyPathRisk, DashContentName, DashCopyChoiceView, DashCopyPlanView,
    DashRepChoice, DashRepKey, DownloadDest, DownloadId, DownloadInfo, DownloadState, Event,
    HlsCopyChoice, HlsCopyPlanView, HlsVariantChoice, IoKind, LifecycleMessage, MissingCause,
    MissingResource, MsgRef, ParamValue, RequestField, Severity,
};
use crate::convert;
use crate::events::EventHub;
use crate::lifecycle::Journal;
use crate::messages;

/// Intervalle minimal entre deux événements `running` d'un téléchargement (4 par seconde).
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// Marge de place libre gardée sur le disque d'un téléchargement sans `Content-Length`.
const DISK_MARGIN: u64 = 64 << 20;
/// Téléchargements finis gardés pour `download_info`, au plus (les plus anciens oubliés).
const KEPT_FINISHED: usize = 64;
/// Délai d'un plan de copie (`download_plan`, `download_plan_dash`) : lecture des manifestes.
const PLAN_TIMEOUT: Duration = Duration::from_secs(60);
/// Pas d'une réservation qui grandit (téléchargement sans longueur, copie HLS).
const GRANT_STEP: u64 = 16 << 20;
/// Écart à la permission sous lequel un téléchargement en demande davantage : plus grand qu'un
/// bloc lu (64 Kio).
const GRANT_SLACK: u64 = 1 << 20;

/// Un téléchargement : état courant et jeton d'annulation.
pub(crate) struct Entry {
    pub(crate) dest: DownloadDest,
    info: Mutex<DownloadInfo>,
    cancel: Arc<AtomicBool>,
    /// Octets promis en tout à ce téléchargement, écrits ou non ([`Grant`]) : les autres n'y
    /// touchent pas. Écrit sous le verrou `room` seulement ; 0 une fois fini.
    promised: AtomicU64,
    /// Disque de la destination ; `None` : pas encore résolue, ou illisible.
    disk: Mutex<Option<Disk>>,
    /// Connexions non vérifiées (hôte, raison), une fois fini (NET.TLS.02).
    insecure: Mutex<Vec<(String, String)>>,
    /// Copie HLS ou DASH : sa promesse compte [`DISK_BLOCK`] de plus par fichier.
    counts_blocks: bool,
}

impl Entry {
    pub(crate) fn info(&self) -> DownloadInfo {
        self.info
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn running(&self) -> bool {
        self.info().state == DownloadState::Running
    }

    fn update(&self, f: impl FnOnce(&mut DownloadInfo)) -> DownloadInfo {
        let mut info = self.info.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut info);
        info.clone()
    }
}

/// Téléchargements du moteur.
#[derive(Default)]
pub(crate) struct Downloads {
    next: AtomicU32,
    map: Mutex<BTreeMap<u32, Arc<Entry>>>,
    /// Tenu pendant le calcul de la place d'un téléchargement et la pose de sa réservation :
    /// deux téléchargements qui commencent ensemble ne comptent pas deux fois la même place.
    room: Mutex<()>,
    /// Dernière mesure de `downloads`, lue et écrite sous `room` (M-13) ; pris en dernier.
    foreign: Mutex<Option<Foreign>>,
    /// Parcours de `downloads` faits (tests).
    #[cfg(test)]
    walks: AtomicU32,
    /// Fichiers des téléchargements en cours. Pris après `room`, jamais avec `map`.
    files: Mutex<Files>,
    /// Tailles des fichiers du dernier MPD planifié (fenêtre de choix), gardées d'une case à
    /// l'autre ; la copie, elle, les redemande.
    sizes: Mutex<Option<(Url, Arc<FileSizes>)>>,
}

/// Octets des fichiers de `downloads` qui ne sont pas ceux d'un téléchargement en cours : les
/// écritures en cours n'y changent rien, inutile de tout reparcourir à chaque demande de place.
struct Foreign {
    /// Espace mesuré.
    dir: PathBuf,
    bytes: u64,
    at: Instant,
    /// Durée du parcours.
    took: Duration,
}

impl Foreign {
    /// Encore bonne ? Les autres instances et l'utilisateur changent le dossier sans le dire : une
    /// mesure sert au plus 5 s, ou 50 fois sa durée (2 % du temps au plus en parcours).
    fn fresh(&self, dir: &Path) -> bool {
        self.dir == dir && self.at.elapsed() <= Duration::from_secs(5).max(self.took * 50)
    }
}

/// Mesure voulue de l'espace de travail ([`Downloads::limit`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Measure {
    /// Parcours refait.
    New,
    /// Dernière mesure admise, sauf si elle ne laisse pas ce nombre d'octets en tout : une place
    /// n'est jamais refusée sur une mesure ancienne.
    Enough(u64),
}

/// Garde de [`Downloads::idle`] : aucun téléchargement vers l'espace ne prend de place tant
/// qu'elle vit. À sa fin, la mesure de l'espace est oubliée.
pub(crate) struct Idle<'a> {
    downloads: &'a Downloads,
    _room: MutexGuard<'a, ()>,
}

impl Drop for Idle<'_> {
    fn drop(&mut self) {
        self.downloads.forget_measure();
    }
}

/// Fichiers écrits par les téléchargements en cours. Chacun compte pour ce qui lui est promis en
/// tout (`Entry::promised`), et ses fichiers sont écartés de la place mesurée : un bloc écrit
/// mais pas encore déduit, ou un fichier en cours de validation (deux noms), ne compte jamais
/// deux fois.
#[derive(Default)]
struct Files {
    by_id: BTreeMap<u32, Written>,
}

/// Fichiers d'un téléchargement.
#[derive(Default)]
struct Written {
    /// En cours, par chemin de création. Le descripteur gardé empêche la réutilisation de
    /// l'inœud d'un fichier supprimé tant que celui-ci est écarté.
    open: HashMap<PathBuf, (Inode, File)>,
    /// Tous, gardés compris.
    inodes: HashSet<Inode>,
    /// Octets des fichiers gardés.
    kept: u64,
}

/// Périphérique et inœud.
type Inode = (u64, u64);

impl Written {
    fn removed(&mut self, part: &Path) {
        if let Some((inode, _)) = self.open.remove(part) {
            self.inodes.remove(&inode);
        }
    }

    /// Octets sur le disque.
    fn on_disk(&self) -> u64 {
        self.open
            .values()
            .filter_map(|(_, f)| f.metadata().ok())
            .map(|m| m.len())
            .fold(self.kept, u64::saturating_add)
    }
}

impl Files {
    /// `file`, vide, vient d'être créé à `part` par `id`.
    fn opened(&mut self, id: DownloadId, part: &Path, file: &File) {
        // Descripteur ou métadonnées indisponibles : fichier compté sur le disque, comme un
        // fichier étranger (place comptée en trop, jamais en moins).
        let (Ok(md), Ok(file)) = (file.metadata(), file.try_clone()) else {
            return;
        };
        let inode = (md.dev(), md.ino());
        let w = self.by_id.entry(id.0).or_default();
        w.inodes.insert(inode);
        w.open.insert(part.to_path_buf(), (inode, file));
    }

    /// Le fichier créé à `part` a son nom final. Supprimé en fait (nom déjà pris par un autre
    /// fichier) : oublié.
    fn kept(&mut self, id: DownloadId, part: &Path) {
        let Some(w) = self.by_id.get_mut(&id.0) else {
            return;
        };
        let len = w
            .open
            .get(part)
            .and_then(|(_, f)| f.metadata().ok())
            .filter(|m| m.nlink() > 0)
            .map(|m| m.len());
        match len {
            Some(n) => {
                w.kept = w.kept.saturating_add(n);
                w.open.remove(part);
            }
            None => w.removed(part),
        }
    }

    fn removed(&mut self, id: DownloadId, part: &Path) {
        if let Some(w) = self.by_id.get_mut(&id.0) {
            w.removed(part);
        }
    }

    fn owns(&self, inode: Inode) -> bool {
        self.by_id.values().any(|w| w.inodes.contains(&inode))
    }

    /// Octets sur le disque et nombre de fichiers de `id`.
    fn of(&self, id: u32) -> (u64, u64) {
        self.by_id
            .get(&id)
            .map_or((0, 0), |w| (w.on_disk(), w.inodes.len() as u64))
    }
}

impl Downloads {
    /// Nouveau téléchargement `running` de `url` ; `copy` : copie HLS ou DASH.
    pub(crate) fn create(&self, url: &str, dest: DownloadDest, copy: bool) -> Arc<Entry> {
        let id = DownloadId(self.next.fetch_add(1, Ordering::SeqCst) + 1);
        let entry = Arc::new(Entry {
            dest,
            info: Mutex::new(DownloadInfo {
                id,
                url: url.to_owned(),
                state: DownloadState::Running,
                received: 0,
                total: None,
                files_done: 0,
                files_total: Some(1),
                rate_bps: 0,
                path: None,
                missing: Vec::new(),
                missing_detail: None,
                missing_more: None,
                online: None,
                replaced: None,
                unverified: None,
                repaired: None,
                folder: None,
                foreign: None,
                foreign_more: None,
                error: None,
            }),
            cancel: Arc::new(AtomicBool::new(false)),
            promised: AtomicU64::new(0),
            disk: Mutex::new(None),
            insecure: Mutex::new(Vec::new()),
            counts_blocks: copy,
        });
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        let finished: Vec<u32> = map
            .iter()
            .filter(|(_, e)| !e.running())
            .map(|(k, _)| *k)
            .collect();
        for k in finished
            .iter()
            .take(finished.len().saturating_sub(KEPT_FINISHED))
        {
            map.remove(k);
        }
        map.insert(id.0, Arc::clone(&entry));
        entry
    }

    /// Téléchargement `id`.
    ///
    /// # Errors
    /// `InvalidRequest { download }` : inconnu (ou oublié).
    pub(crate) fn get(&self, id: DownloadId) -> Result<Arc<Entry>, ApiError> {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id.0)
            .cloned()
            .ok_or(ApiError::InvalidRequest {
                field: RequestField::Download,
            })
    }

    /// Lève le jeton du téléchargement `id` (sans effet s'il est fini).
    ///
    /// # Errors
    /// Comme [`Downloads::get`].
    pub(crate) fn cancel(&self, id: DownloadId) -> Result<(), ApiError> {
        self.get(id)?.cancel.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Tailles déjà connues du MPD `url` ; celles d'un autre sont oubliées, toutes le sont si
    /// `opening` (ouverture de la fenêtre de choix).
    fn sizes(&self, url: &Url, opening: bool) -> Arc<FileSizes> {
        let mut last = self.sizes.lock().unwrap_or_else(PoisonError::into_inner);
        match &*last {
            Some((u, s)) if u == url && !opening => Arc::clone(s),
            _ => {
                let s = Arc::default();
                *last = Some((url.clone(), Arc::clone(&s)));
                s
            }
        }
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_room(&self) -> MutexGuard<'_, ()> {
        self.room.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// À appeler sous `room`.
    fn forget_measure(&self) {
        *self.foreign.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Octets de `downloads` hors des téléchargements en cours, mesurés à nouveau ; `None` si
    /// `cancel` est levé pendant la mesure (la précédente est gardée).
    fn measure(&self, w: &Workspace, cancel: &AtomicBool) -> Option<u64> {
        #[cfg(test)]
        self.walks.fetch_add(1, Ordering::SeqCst);
        let at = Instant::now();
        let bytes = w.downloads_bytes_with(&mut |p| {
            if cancel.load(Ordering::SeqCst) {
                return ControlFlow::Break(());
            }
            // Lecture et contrôle sous le même verrou : un fichier non vide est encore inscrit, ou
            // déjà supprimé.
            let files = self.files();
            ControlFlow::Continue(
                std::fs::symlink_metadata(p)
                    .ok()
                    .filter(|m| !(m.is_file() && files.owns((m.dev(), m.ino())))),
            )
        })?;
        *self.foreign.lock().unwrap_or_else(PoisonError::into_inner) = Some(Foreign {
            dir: w.dir().to_owned(),
            bytes,
            at,
            took: at.elapsed(),
        });
        Some(bytes)
    }

    /// Octets que `me` peut occuper **en tout** dans `dir` (`written` l'étant déjà), au plus :
    /// place libre du disque moins la marge, borne de l'espace de travail, moins ce qui est
    /// promis aux autres. Moins que `written` si la place est dépassée. `None` si `cancel` est
    /// levé pendant la mesure. À appeler sous `room` : les promesses n'y changent pas.
    fn limit(
        &self,
        me: DownloadId,
        written: u64,
        dir: &Path,
        ws: Option<&Workspace>,
        measure: Measure,
        cancel: &AtomicBool,
    ) -> Option<u64> {
        let known = |w: &Workspace| {
            let last = self.foreign.lock().unwrap_or_else(PoisonError::into_inner);
            last.as_ref().filter(|f| f.fresh(w.dir())).map(|f| f.bytes)
        };
        let Some(w) = ws.filter(|w| w.max_bytes().is_some()) else {
            return Some(self.limit_with(me, written, dir, None));
        };
        if let Measure::Enough(need) = measure
            && let Some(foreign) = known(w)
        {
            let limit = self.limit_with(me, written, dir, Some((w, foreign)));
            if limit >= need {
                return Some(limit);
            }
        }
        let foreign = self.measure(w, cancel)?;
        Some(self.limit_with(me, written, dir, Some((w, foreign))))
    }

    /// [`Self::limit`], les fichiers étrangers de l'espace étant mesurés.
    fn limit_with(
        &self,
        me: DownloadId,
        written: u64,
        dir: &Path,
        ws: Option<(&Workspace, u64)>,
    ) -> u64 {
        // Autres téléchargements : identifiant, destination, promesse, blocs comptés par fichier.
        struct Other {
            id: u32,
            in_workspace: bool,
            promised: u64,
            blocks: bool,
            disk: Option<Disk>,
        }
        let others: Vec<Other> = self
            .map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(k, _)| **k != me.0)
            .map(|(k, e)| Other {
                id: *k,
                in_workspace: e.dest == DownloadDest::Workspace,
                promised: e.promised.load(Ordering::SeqCst),
                blocks: e.counts_blocks,
                disk: *e.disk.lock().unwrap_or_else(PoisonError::into_inner),
            })
            .filter(|o| o.promised > 0)
            .collect();
        // Une copie compte un bloc par fichier, que la mesure de l'espace ne voit pas.
        let bodies = |o: &Other, files: u64| {
            o.promised.saturating_sub(if o.blocks {
                files.saturating_mul(DISK_BLOCK)
            } else {
                0
            })
        };
        let space = match ws.and_then(|(w, foreign)| Some((w.max_bytes()?, w, foreign))) {
            None => u64::MAX,
            Some((max, w, foreign)) => {
                let open = w.open_bytes();
                let files = self.files();
                let promised = others
                    .iter()
                    .filter(|o| o.in_workspace)
                    .map(|o| bodies(o, files.of(o.id).1))
                    .fold(0u64, u64::saturating_add);
                max.saturating_sub(open)
                    .saturating_sub(foreign)
                    .saturating_sub(promised)
            }
        };
        let here = Disk::of(dir);
        // Place libre lue avant les fichiers : un bloc écrit entre les deux ne compte pas deux
        // fois.
        let free = ma_store::free_disk_bytes(dir).unwrap_or(u64::MAX);
        let files = self.files();
        let (mine, count) = files.of(me.0);
        let mine = mine.saturating_add(count.saturating_mul(DISK_BLOCK));
        // Ceux d'un autre disque n'y prennent pas de place ; dans le doute, comptés.
        let left = others
            .iter()
            .filter(|o| here.zip(o.disk).is_none_or(|(a, b)| a.may_share(&b)))
            .map(|o| {
                let (disk, count) = files.of(o.id);
                bodies(o, count).saturating_sub(disk)
            })
            .fold(0u64, u64::saturating_add);
        disk_limit(written.max(mine), free, left).min(space)
    }

    /// Fin de `entry` : sa promesse est rendue et ses fichiers comptent sur le disque, d'un coup
    /// pour les autres.
    fn finished(&self, entry: &Entry) {
        let _room = self.lock_room();
        entry.promised.store(0, Ordering::SeqCst);
        self.files().by_id.remove(&entry.info().id.0);
        self.forget_measure();
    }

    /// Garde qui retient tout téléchargement avant son 1er octet, si aucun n'est en cours vers
    /// l'espace de travail ; `None` sinon. Un téléchargement ne crée rien avant d'avoir pris
    /// `room` ([`Grant`]) : lancé pendant un vidage, il attend et garde ses fichiers.
    pub(crate) fn idle(&self) -> Option<Idle<'_>> {
        let room = self.lock_room();
        (!self.running_in_workspace()).then_some(Idle {
            downloads: self,
            _room: room,
        })
    }

    /// Connexions non vérifiées (hôte, raison) du téléchargement fini dont `path` est le fichier.
    pub(crate) fn insecure_of(&self, path: &Path) -> Vec<(String, String)> {
        let map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        map.values()
            .rev()
            .find(|e| e.info().path.as_deref().map(Path::new) == Some(path))
            .map_or_else(Vec::new, |e| {
                e.insecure
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            })
    }

    /// Vrai si un téléchargement vers l'espace de travail est en cours.
    fn running_in_workspace(&self) -> bool {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|e| e.dest == DownloadDest::Workspace && e.running())
    }

    /// Annule tous les téléchargements et attend leur fin au plus `timeout` (arrêt du moteur).
    pub(crate) fn stop_all(&self, timeout: Duration) {
        let entries: Vec<Arc<Entry>> = self
            .map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for e in &entries {
            e.cancel.store(true, Ordering::SeqCst);
        }
        let end = Instant::now() + timeout;
        while entries.iter().any(|e| e.running()) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Destination résolue sur le fil appelant.
pub(crate) enum Target {
    /// Espace de travail des ouvertures.
    Workspace(Arc<Workspace>),
    /// Dossier Téléchargements de l'utilisateur (`None` : indéterminé).
    Dir(Option<PathBuf>),
}

/// Ce dont le fil d'un téléchargement a besoin.
pub(crate) struct Job {
    pub(crate) entry: Arc<Entry>,
    /// Téléchargements du moteur (réservations de place).
    pub(crate) downloads: Arc<Downloads>,
    pub(crate) url: Url,
    pub(crate) client: Arc<HttpClient>,
    pub(crate) target: Target,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) journal: Arc<Journal>,
    /// Délai de lecture des réglages réseau (message `download-stalled`).
    pub(crate) read_timeout_ms: u32,
    /// Copie locale (`NET.DL.02`, `NET.DL.03`) ; `None` : ressource seule.
    pub(crate) copy: Option<LocalCopy>,
    /// Nom annoncé pour le dossier de la copie ; `None` : fabriqué, à la date UTC.
    pub(crate) folder: Option<CopyName>,
}

/// Nom d'une copie neuve de `url`, à la date `date` de l'interface, sinon à la date UTC.
///
/// # Errors
/// `InvalidRequest { date }` : pas un jour « AAAA-MM-JJ ».
pub(crate) fn copy_name(url: &Url, date: Option<&str>) -> Result<CopyName, ApiError> {
    let date = match date {
        Some(d) => CopyDate::parse(d).ok_or(ApiError::InvalidRequest {
            field: RequestField::Date,
        })?,
        None => CopyDate::utc(SystemClock.now().unix_ns),
    };
    Ok(CopyName::new(url, &date))
}

/// Copie locale demandée : format et choix, vus par `ma-open`.
#[derive(Clone)]
pub(crate) enum LocalCopy {
    Hls(CopyChoice),
    Dash(DashCopyChoice),
}

impl LocalCopy {
    pub(crate) fn hls(c: &HlsCopyChoice) -> LocalCopy {
        LocalCopy::Hls(CopyChoice {
            variants: c.variants.clone(),
            audio: c.audio,
            iframe: c.iframe,
        })
    }

    pub(crate) fn dash(c: &DashCopyChoiceView) -> LocalCopy {
        let rep = |k: &DashRepKey| RepRef {
            period: k.period,
            set: k.aset,
            rep: k.rep,
        };
        LocalCopy::Dash(DashCopyChoice {
            reps: c.reps.as_ref().map(|v| v.iter().map(rep).collect()),
            audio: c.audio,
            text: c.text,
            images: c.images,
        })
    }

    /// `probe` : la tête d'un segment HLS est lue pour choisir son extension ; inutile à la fenêtre de
    /// choix. `names` : noms déjà donnés par la copie à reprendre.
    fn plan(
        &self,
        client: &HttpClient,
        url: &Url,
        names: Names,
        probe: bool,
        sizes: &FileSizes,
        cancel: &AtomicBool,
    ) -> Result<CopyPlan, CopyError> {
        match self {
            LocalCopy::Hls(c) => plan_hls(client, url, c, names, probe, cancel),
            LocalCopy::Dash(c) => {
                let limits = PlanLimits::default();
                plan_dash_sized(client, url, c, names, cancel, &limits, sizes)
            }
        }
    }

    /// Choix, dans la forme que garde la table d'une copie.
    fn choice(&self) -> TableChoice {
        match self {
            LocalCopy::Hls(c) => TableChoice::Hls(c.clone()),
            LocalCopy::Dash(c) => TableChoice::Dash(c.clone()),
        }
    }

    fn of(choice: &TableChoice) -> LocalCopy {
        match choice {
            TableChoice::Hls(c) => LocalCopy::Hls(c.clone()),
            TableChoice::Dash(c) => LocalCopy::Dash(c.clone()),
        }
    }

    fn format(&self) -> ManifestKind {
        match self {
            LocalCopy::Hls(_) => ManifestKind::Hls,
            LocalCopy::Dash(_) => ManifestKind::Dash,
        }
    }

    /// Choix DASH vide : la fenêtre de choix s'ouvre et demande la liste.
    fn is_empty(&self) -> bool {
        matches!(self, LocalCopy::Dash(DashCopyChoice { reps: Some(r), audio: false, text: false, images: false }) if r.is_empty())
    }

    /// Sélecteur `kind` des messages.
    fn kind(&self) -> &'static str {
        match self {
            LocalCopy::Hls(_) => "hls",
            LocalCopy::Dash(_) => "dash",
        }
    }
}

/// Issue d'un téléchargement.
enum Outcome {
    Done(PathBuf, u64),
    /// Copie finie : dossier, manifeste local, octets, fichiers traités, ressources absentes.
    Copied {
        folder: PathBuf,
        path: PathBuf,
        bytes: u64,
        files: u32,
        missing: Vec<MissingResource>,
        /// Absents au-delà de ceux listés.
        missing_more: u64,
        /// Representations encore lues en ligne (DASH).
        online: Option<u32>,
        /// Fichiers d'une copie précédente : remplacés, gardés sans vérification.
        replaced: u32,
        unverified: u32,
        /// Fichiers abîmés de la copie, remplacés.
        repaired: u32,
        /// Fichiers du dossier étrangers à la copie, et le compte de ceux qui ne sont pas listés.
        foreign: Vec<String>,
        foreign_more: u64,
    },
    Cancelled,
    Failed(ApiError),
}

/// Émet l'état courant de `entry`.
pub(crate) fn emit(hub: &EventHub, info: DownloadInfo) {
    hub.emit(Event::Download {
        info: Box::new(info),
    });
}

/// Fin d'un téléchargement qui n'a pas pu commencer (client, espace) : `failed` émis.
pub(crate) fn fail_now(hub: &EventHub, entry: &Entry, error: ApiError) {
    let info = entry.update(|i| {
        i.state = DownloadState::Failed;
        i.error = Some(error);
    });
    emit(hub, info);
}

/// Lance le fil du téléchargement ; fil impossible à créer : `failed` (`Internal`).
pub(crate) fn spawn(job: Job) {
    let id = job.entry.info().id.0;
    let entry = Arc::clone(&job.entry);
    let hub = Arc::clone(&job.hub);
    let spawned = std::thread::Builder::new()
        .name(format!("ma-download-{id}"))
        .spawn(move || run(&job));
    if spawned.is_err() {
        fail_now(
            &hub,
            &entry,
            ApiError::Internal {
                message: MsgRef::plain(messages::API_INTERNAL),
            },
        );
    }
}

fn run(job: &Job) {
    let outcome = match &job.copy {
        Some(copy) => transfer_copy(job, copy),
        None => transfer(job),
    };
    job.downloads.finished(&job.entry);
    report_insecure(job);
    let folder = job.entry.info().folder;
    let left = folder.filter(|f| std::fs::symlink_metadata(f).is_ok());
    let info = job.entry.update(|i| match outcome {
        Outcome::Done(path, bytes) => {
            i.state = DownloadState::Done;
            i.received = bytes;
            i.total = Some(bytes);
            i.files_done = 1;
            i.path = Some(path.to_string_lossy().into_owned());
        }
        Outcome::Copied {
            folder,
            path,
            bytes,
            files,
            missing,
            missing_more,
            online,
            replaced,
            unverified,
            repaired,
            foreign,
            foreign_more,
        } => {
            i.state = DownloadState::Done;
            i.received = bytes;
            i.total = Some(bytes);
            i.files_done = files;
            i.path = Some(path.to_string_lossy().into_owned());
            i.missing = missing.iter().map(|m| m.url.clone()).collect();
            i.missing_detail = Some(missing);
            i.missing_more = Some(missing_more);
            i.online = online;
            i.replaced = Some(replaced);
            i.unverified = Some(unverified);
            i.repaired = Some(repaired);
            i.folder = Some(folder.to_string_lossy().into_owned());
            i.foreign = Some(foreign);
            i.foreign_more = Some(foreign_more);
        }
        // Arrêtée avant sa table, une copie neuve retire son dossier.
        Outcome::Cancelled => {
            i.state = DownloadState::Cancelled;
            i.folder = left;
        }
        Outcome::Failed(e) => {
            i.state = DownloadState::Failed;
            i.folder = left;
            i.error = Some(e);
        }
    });
    if let (DownloadState::Done, Some(path)) = (info.state, &info.path) {
        job.journal.push(LifecycleMessage {
            seq: 0,
            severity: Severity::Info,
            message: MsgRef::with(
                messages::DOWNLOAD_DONE,
                vec![
                    ("path", ParamValue::Text(path.clone())),
                    ("bytes", ParamValue::UInt(info.received)),
                ],
            ),
        });
    }
    emit(&job.hub, info);
}

/// Certificats ignorés, quelle que soit l'issue (NET.TLS.02) : un avertissement au journal par hôte,
/// gardés pour le rapport du fichier ouvert ensuite ([`Downloads::insecure_of`]).
fn report_insecure(job: &Job) {
    let mut events = job.client.insecure_events();
    // Triés par hôte : la 1re raison de chacun, comme `Core::tls_check`.
    events.dedup_by(|b, a| a.0 == b.0);
    job.journal
        .push_all(events.iter().map(|(host, reason)| LifecycleMessage {
            seq: 0,
            severity: Severity::Warning,
            message: MsgRef::with(
                ma_net::messages::NET_TLS_INSECURE,
                vec![
                    ("host", ParamValue::Text(host.clone())),
                    ("detail", ParamValue::Text(reason.clone())),
                ],
            ),
        }));
    *job.entry
        .insecure
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = events;
}

fn no_space(needed: u64, free: u64) -> ApiError {
    ApiError::Workspace {
        message: MsgRef::with(
            messages::DOWNLOAD_NO_SPACE,
            vec![
                ("needed", ParamValue::UInt(needed)),
                ("free", ParamValue::UInt(free)),
            ],
        ),
    }
}

fn no_dir(dir: Option<&Path>) -> ApiError {
    let message = match dir {
        Some(d) => MsgRef::with(
            messages::DOWNLOAD_NO_DIR,
            vec![("dir", ParamValue::Text(d.to_string_lossy().into_owned()))],
        ),
        // Dossier indéterminé (ni `HOME` ni `user-dirs.dirs`) : aucun nom technique montré.
        None => MsgRef::plain(messages::DOWNLOAD_DIR_UNKNOWN),
    };
    ApiError::Workspace { message }
}

fn net_error(e: &NetError) -> ApiError {
    ApiError::Io {
        kind: IoKind::Other,
        net: Some(convert::net_failure(&e.kind, &e.url)),
    }
}

/// Erreur d'écriture locale ; `space` : (octets nécessaires, disponibles) d'un disque plein.
fn io_error(e: &std::io::Error, space: (u64, u64)) -> ApiError {
    if matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) {
        return no_space(space.0, space.1);
    }
    ApiError::Io {
        kind: convert::io_kind(e.kind()),
        net: None,
    }
}

/// Octets qu'un téléchargement qui en occupe `mine` peut occuper en tout sur un disque où il
/// reste `free` : la marge et ce que les autres ont encore à écrire (`others`) n'y sont pas.
fn disk_limit(mine: u64, free: u64, others: u64) -> u64 {
    mine.saturating_add(free)
        .saturating_sub(DISK_MARGIN.saturating_add(others))
}

/// Extension du corps reçu dans `file`, lu par ce descripteur ([`head_of`]).
///
/// # Errors
/// Corps illisible : un manifeste ne serait pas reconnu, le téléchargement échoue.
fn body_ext(file: &File) -> Result<Option<&'static str>, ApiError> {
    head_of(file)
        .map(|h| sniff_ext(&h))
        .map_err(|e| io_error(&e, (0, 0)))
}

/// Extension d'après la tête `b` du contenu (nom par défaut `telechargement.<ext>`).
fn sniff_ext(b: &[u8]) -> Option<&'static str> {
    if b.first() == Some(&0x47) && b.get(188).is_none_or(|&x| x == 0x47) {
        return Some("ts");
    }
    if b.len() >= 8
        && [b"ftyp", b"styp", b"moov", b"moof", b"sidx"].contains(&&b[4..8].try_into().ok()?)
    {
        return Some("mp4");
    }
    // Une seule règle pour les manifestes, celle de la copie HLS (BOM et blancs de tête).
    match manifest_kind(b) {
        Some(ManifestKind::Hls) => return Some("m3u8"),
        Some(ManifestKind::Dash) => return Some("mpd"),
        None => {}
    }
    if b.starts_with(&[0, 0, 0, 1]) || b.starts_with(&[0, 0, 1]) {
        return Some("es");
    }
    None
}

/// Vrai pour un manifeste (HLS, DASH) : jamais rendu à ouvrir comme une ressource seule (ses
/// URI désigneraient des fichiers locaux, point d'attention 7) ; la copie locale s'en charge.
fn is_playlist(ext: Option<&str>) -> bool {
    matches!(ext, Some("m3u8" | "mpd"))
}

/// Retire des téléchargements des espaces de travail `work` et de `user` (dossier Téléchargements),
/// les fichiers partiels d'instances disparues, au premier niveau ([`sweep_dead_parts`]) et à la racine
/// des copies locales qui s'y trouvent ([`sweep_copies`]), sur un fil à part : un dossier lent (réseau) ne retarde rien. Jamais d'erreur : dossier absent,
/// illisible, ou fil impossible à créer, rien n'est retiré.
pub(crate) fn sweep_unfinished(work: [Option<PathBuf>; 2], user: Option<PathBuf>) {
    let _ = std::thread::Builder::new()
        .name("ma-download-sweep".into())
        .spawn(move || {
            let work = work.into_iter().flatten();
            let work = work.filter_map(|d| Workspace::existing_downloads_dir(&d));
            work.chain(user).for_each(|d| {
                sweep_dead_parts(&d);
                sweep_copies(&d);
            });
        });
}

/// Donne à `part` son nom final `<dir>/<name>` (ou `nom (n).ext`) sans jamais remplacer un
/// fichier : lien dur exclusif (`EEXIST` ⇒ nom suivant), puis suppression de `part`. Un système
/// de fichiers sans liens durs reçoit un renommage, après vérification que la cible est libre
/// (fenêtre de course minime). `before` : appelé avant chaque essai (tests).
fn commit(
    part: &Path,
    dir: &Path,
    name: &str,
    before: &mut dyn FnMut(&Path),
) -> std::io::Result<PathBuf> {
    loop {
        let target = unique_path(dir, name);
        before(&target);
        // Même validation que la copie HLS ([`ma_net::download::link_new`]).
        match link_new(part, &target)? {
            Linked::Done => return Ok(target),
            Linked::Taken => {}
        }
    }
}

/// Place d'un téléchargement, demandée sous le verrou `room` au fil des écritures (revue finale
/// I-3). Deux nombres, en octets occupés en tout :
/// - la **promesse** (`Entry::promised`), que les autres ne touchent pas : ce qui est écrit, et
///   ce qui reste de l'annonce ([`GRANT_STEP`] au moins), si la place le permet ;
/// - la **permission** rendue à l'appelant : au plus la promesse. Une copie HLS n'a droit qu'à
///   [`GRANT_STEP`] de plus à la fois, pour voir à temps une place réduite ; moins que ce qui
///   est écrit si la place est dépassée, et la copie s'arrête.
struct Grant<'a> {
    job: &'a Job,
    dir: &'a Path,
    ws: Option<&'a Workspace>,
    /// Plus haut permis : la place calculée au départ (les autres ne font que la réduire).
    ceiling: u64,
    /// Octets annoncés (longueur, estimation d'une copie) : promis tant qu'ils ne sont pas
    /// écrits, si la place le permet.
    announced: u64,
    /// Dernière permission (octets en tout).
    allowed: AtomicU64,
}

impl Grant<'_> {
    /// Promesse et permission initiales (posées sous le verrou par l'appelant).
    fn new<'a>(
        job: &'a Job,
        dir: &'a Path,
        ws: Option<&'a Workspace>,
        ceiling: u64,
        announced: u64,
        promised: u64,
    ) -> Grant<'a> {
        *job.entry
            .disk
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Disk::of(dir);
        job.entry.promised.store(promised, Ordering::SeqCst);
        Grant {
            job,
            dir,
            ws,
            ceiling,
            announced,
            allowed: AtomicU64::new(promised),
        }
    }

    fn id(&self) -> DownloadId {
        self.job.entry.info().id
    }

    /// Octets promis en tout, `written` étant écrits et au moins `want` de plus demandés ; moins
    /// que `written` si la place est dépassée. Annulé : la permission précédente.
    fn grow(&self, written: u64, want: u64) -> u64 {
        let _room = self.job.downloads.lock_room();
        let Some(limit) = self.job.downloads.limit(
            self.id(),
            written,
            self.dir,
            self.ws,
            Measure::Enough(written.saturating_add(want)),
            &self.job.entry.cancel,
        ) else {
            return self.allowed.load(Ordering::SeqCst);
        };
        let ask = want
            .max(GRANT_STEP)
            .max(self.announced.saturating_sub(written));
        let allowed = written.saturating_add(ask).min(limit).min(self.ceiling);
        // Ce qui est déjà écrit reste compté, même au-delà de la permission.
        self.job
            .entry
            .promised
            .store(allowed.max(written), Ordering::SeqCst);
        self.allowed.store(allowed, Ordering::SeqCst);
        allowed
    }
}

impl CopyBudget for Grant<'_> {
    fn allow(&self, written: u64, want: u64) -> u64 {
        self.grow(written, want)
            .min(written.saturating_add(want.max(GRANT_STEP)))
    }

    fn ceiling(&self) -> u64 {
        self.ceiling
    }

    fn folder(&self, path: &Path) {
        let path = path.to_string_lossy().into_owned();
        let info = self.job.entry.update(|i| i.folder = Some(path));
        emit(&self.job.hub, info);
    }

    fn opened(&self, part: &Path, file: &File) {
        self.job.downloads.files().opened(self.id(), part, file);
    }

    fn kept(&self, part: &Path) {
        self.job.downloads.files().kept(self.id(), part);
    }

    fn removed(&self, part: &Path) {
        self.job.downloads.files().removed(self.id(), part);
    }
}

/// Progression : relevée à chaque bloc, émise au plus 4 fois par seconde ; la réservation
/// grandit avant d'être dépassée ([`Grant`]).
struct Progress<'a> {
    job: &'a Job,
    grant: &'a Grant<'a>,
    last_emit: Instant,
    last_received: u64,
    received: u64,
    total: Option<u64>,
    /// Place refusée : (octets nécessaires, permis).
    refused: Option<(u64, u64)>,
}

impl Progress<'_> {
    /// Bloc reçu ; `false` : la place pour la suite est refusée (arrêt).
    fn block(&mut self, received: u64, total: Option<u64>) -> bool {
        self.received = received;
        self.total = total;
        // Suite attendue : le reste annoncé, sinon au moins la marge de demande.
        let want = total.map_or(GRANT_SLACK, |t| t.saturating_sub(received));
        let need = received.saturating_add(want.min(GRANT_SLACK));
        let mut allowed = self.grant.allowed.load(Ordering::SeqCst);
        if need > allowed {
            allowed = self.grant.grow(received, want);
        }
        if need > allowed {
            self.refused = Some((received.saturating_add(want).max(need), allowed));
            return false;
        }
        self.emit(received, total);
        true
    }

    /// Événement `running`, au plus 4 fois par seconde.
    fn emit(&mut self, received: u64, total: Option<u64>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_emit);
        if dt < PROGRESS_INTERVAL {
            return;
        }
        let bytes = received.saturating_sub(self.last_received);
        let rate =
            u64::try_from(u128::from(bytes) * 1000 / dt.as_millis().max(1)).unwrap_or(u64::MAX);
        self.last_emit = now;
        self.last_received = received;
        let info = self.job.entry.update(|i| {
            i.received = received;
            i.total = total;
            i.rate_bps = rate;
        });
        emit(&self.job.hub, info);
    }
}

/// Dossier de destination et espace de travail (s'il en est la destination).
fn dest_dir(target: &Target) -> Result<(PathBuf, Option<&Workspace>), ApiError> {
    match target {
        Target::Workspace(ws) => ws
            .downloads_dir()
            .map(|d| (d, Some(ws.as_ref())))
            .map_err(|e| convert::workspace_error(&e)),
        Target::Dir(Some(d)) if d.is_dir() => Ok((d.clone(), None)),
        Target::Dir(d) => Err(no_dir(d.as_deref())),
    }
}

fn transfer(job: &Job) -> Outcome {
    let cancel = &*job.entry.cancel;
    let (dir, ws) = match dest_dir(&job.target) {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(e),
    };
    // En-têtes : longueur et nom proposé. Un serveur qui refuse `HEAD` (statut, réponse
    // invalide) est jugé sur le `GET` ; un hôte injoignable, figé ou au certificat refusé ne
    // l'est pas deux fois.
    let (len, disposition) = match job.client.head(&job.url, cancel) {
        Ok(m) => (m.len, m.content_disposition),
        Err(e) if e.kind == NetErrorKind::Cancelled => return Outcome::Cancelled,
        Err(e) if matches!(e.kind, NetErrorKind::Status(_) | NetErrorKind::Protocol) => {
            (None, None)
        }
        Err(e) => return Outcome::Failed(net_error(&e)),
    };
    // Place : calculée et réservée sous le verrou des téléchargements ; sans longueur, un pas
    // de réservation, qui grandit au fil des écritures (`Grant`).
    let grant = {
        let _room = job.downloads.lock_room();
        let Some(cap) = job
            .downloads
            .limit(job.entry.info().id, 0, &dir, ws, Measure::New, cancel)
        else {
            return Outcome::Cancelled;
        };
        if let Some(l) = len
            && l > cap
        {
            return Outcome::Failed(no_space(l, cap));
        }
        let reserved = len.unwrap_or_else(|| GRANT_STEP.min(cap));
        Grant::new(job, &dir, ws, cap, len.unwrap_or(0), reserved)
    };
    let cap = grant.ceiling;
    let (part, mut file) = match create_part(&dir) {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(io_error(&e, (len.unwrap_or(1), 0))),
    };
    grant.opened(&part, &file);
    let mut progress = Progress {
        job,
        grant: &grant,
        last_emit: Instant::now(),
        last_received: 0,
        received: 0,
        total: len,
        refused: None,
    };
    let got = job
        .client
        .get_to(&job.url, &mut file, cap, cancel, &mut |r, t| {
            progress.block(r, t)
        });
    // `file` reste ouvert, donc verrouillé, jusqu'au nom final (retour de cette fonction).
    let meta = match got {
        Ok(m) => m,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            if cancel.load(Ordering::SeqCst) || e.kind == NetErrorKind::Cancelled {
                return Outcome::Cancelled;
            }
            return Outcome::Failed(failure(job, &e, len, cap, &progress, &dir));
        }
    };
    let bytes = meta.len.unwrap_or(progress.received);
    // Corps fini par la fermeture de la connexion : seule la longueur de `HEAD` dit s'il est entier.
    if let Some(l) = len
        && meta.until_close
        && bytes < l
    {
        let _ = std::fs::remove_file(&part);
        return Outcome::Failed(length_mismatch(bytes, l));
    }
    let ext = match body_ext(&file) {
        Ok(x) => x,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Outcome::Failed(e);
        }
    };
    if is_playlist(ext) {
        let _ = std::fs::remove_file(&part);
        // Genre tiré du contenu (jamais de l'URL) : l'interface propose l'ouverture directe, et
        // la copie locale de ce format.
        let kind = if ext == Some("mpd") { "dash" } else { "hls" };
        return Outcome::Failed(ApiError::Download {
            message: MsgRef::with(
                messages::DOWNLOAD_IS_PLAYLIST,
                vec![("kind", ParamValue::Text(kind.to_owned()))],
            ),
        });
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(&part);
        return Outcome::Cancelled;
    }
    let disposition = meta.content_disposition.or(disposition);
    let name = local_name(&job.url, disposition.as_deref(), ext);
    match commit(&part, &dir, &name, &mut |_| {}) {
        Ok(target) => Outcome::Done(target, bytes),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Outcome::Failed(io_error(&e, (bytes, 0)))
        }
    }
}

/// Plan d'une copie, tel que la fenêtre de choix le montre.
pub(crate) struct Planned {
    plan: CopyPlan,
    folder: CopyFolder,
    /// Place disponible.
    free: u64,
}

/// Plan d'une copie dans `dir` et son dossier, `name` s'il est neuf, lus sur un fil auxiliaire, au plus
/// [`PLAN_TIMEOUT`] (annulés au-delà).
fn plan_bounded(
    client: &Arc<HttpClient>,
    url: &Url,
    copy: LocalCopy,
    (dir, name): (PathBuf, CopyName),
    sizes: Arc<FileSizes>,
    cancel: &Arc<AtomicBool>,
) -> Result<(CopyPlan, CopyFolder), ApiError> {
    let kind = copy.kind();
    let (tx, rx) = mpsc::channel();
    let (c, u, k) = (Arc::clone(client), url.clone(), Arc::clone(cancel));
    std::thread::Builder::new()
        .name("ma-download-plan".into())
        .spawn(move || {
            let make = |choice: &TableChoice, names: Names| {
                LocalCopy::of(choice).plan(&c, &u, names, false, &sizes, &k)
            };
            let read = || {
                let plan = make(&copy.choice(), Names::new())?;
                let folder = resume::folder(&dir, &plan, &name, &make, &k)?;
                // Le chemin entier : une copie reprise a pu être renommée.
                let risks = check_destination(plan.format, &folder.path)?;
                Ok((plan, copy_folder(&folder, &risks)))
            };
            let _ = tx.send(read());
        })
        .map_err(|_| ApiError::Internal {
            message: MsgRef::plain(messages::API_INTERNAL),
        })?;
    if let Ok(r) = rx.recv_timeout(PLAN_TIMEOUT) {
        return r.map_err(|e| copy_error(&e, 0, kind));
    }
    cancel.store(true, Ordering::SeqCst);
    Err(net_error(&NetError {
        kind: NetErrorKind::Timeout,
        url: url.to_string(),
        detail: format!("plan de copie au-delà de {} s", PLAN_TIMEOUT.as_secs()),
        write: None,
    }))
}

fn copy_folder(f: &resume::Folder, risks: &[PathRisk]) -> CopyFolder {
    let risk = |r: &PathRisk| match r {
        PathRisk::Ampersand => CopyPathRisk::Ampersand,
        PathRisk::Dollars => CopyPathRisk::Dollars,
    };
    CopyFolder {
        path: f.path.to_string_lossy().into_owned(),
        name: f.name.as_str().to_owned(),
        resumed: f.resumed,
        risks: risks.iter().map(risk).collect(),
    }
}

/// Plan de `copy`, une fois la destination jugée, son dossier (`name` s'il est neuf), et place disponible.
pub(crate) fn plan(
    downloads: &Downloads,
    client: &Arc<HttpClient>,
    url: &Url,
    copy: LocalCopy,
    target: &Target,
    name: CopyName,
) -> Result<Planned, ApiError> {
    let (dir, ws) = dest_dir(target)?;
    let kind = copy.kind();
    // Avant la première requête : le serveur n'y change rien.
    check_destination(copy.format(), &dir).map_err(|e| copy_error(&e, 0, kind))?;
    let cancel = Arc::new(AtomicBool::new(false));
    let sizes = downloads.sizes(url, copy.is_empty());
    let (plan, folder) = plan_bounded(client, url, copy, (dir.clone(), name), sizes, &cancel)?;
    let _room = downloads.lock_room();
    // Aucun téléchargement n'a l'identifiant 0 : toutes les promesses comptent. Jeton jamais
    // levé ici : la mesure va au bout.
    let free = downloads
        .limit(
            DownloadId(0),
            0,
            &dir,
            ws,
            Measure::New,
            &AtomicBool::new(false),
        )
        .unwrap_or(0);
    Ok(Planned { plan, folder, free })
}

/// `download_plan` : variantes proposées, estimation du choix, place disponible.
pub(crate) fn plan_view(planned: Planned) -> HlsCopyPlanView {
    let plan = &planned.plan;
    HlsCopyPlanView {
        variants: plan
            .variants
            .iter()
            .map(|v| HlsVariantChoice {
                rank: v.rank,
                bandwidth: v.bandwidth,
                resolution: v.resolution,
                duration_s: v.duration_s,
            })
            .collect(),
        estimate_bytes: plan.estimate_bytes,
        free_bytes: planned.free,
        live: plan.live,
        // Toujours : une copie a ses propres noms.
        master_rewritten: Some(true),
        folder: Some(planned.folder),
    }
}

/// `download_plan_dash` : Representations proposées, estimation du choix, place disponible.
pub(crate) fn plan_view_dash(planned: Planned) -> DashCopyPlanView {
    let plan = &planned.plan;
    DashCopyPlanView {
        reps: plan
            .reps
            .iter()
            .map(|r| DashRepChoice {
                key: DashRepKey {
                    period: r.rep.period,
                    aset: r.rep.set,
                    rep: r.rep.rep,
                },
                id: r.id.clone(),
                kind: DashContentName::from(r.kind),
                bandwidth: r.bandwidth,
                resolution: r.resolution,
                lang: r.lang.clone(),
                chosen: r.chosen,
            })
            .collect(),
        estimate_bytes: plan.estimate_bytes,
        free_bytes: planned.free,
        live: plan.live,
        mpd_rewritten: true,
        xlinks: plan.xlinks,
        online: plan.online,
        folder: Some(planned.folder),
    }
}

impl From<ContentKind> for DashContentName {
    fn from(k: ContentKind) -> DashContentName {
        match k {
            ContentKind::Video => DashContentName::Video,
            ContentKind::Audio => DashContentName::Audio,
            ContentKind::Text => DashContentName::Text,
            ContentKind::Image => DashContentName::Image,
            ContentKind::Other => DashContentName::Other,
        }
    }
}

/// Progression d'une copie, émise au plus 4 fois par seconde (appelée depuis les fils de la
/// copie). Elle ne sert jamais à compter la place (fichiers sautés compris, revue de sécurité
/// S18) : c'est le rôle de [`Grant`].
struct CopyMeter<'a> {
    job: &'a Job,
    /// Dernière émission : instant et octets.
    last: Mutex<(Instant, u64)>,
    latest: Mutex<Option<CopyProgress>>,
}

impl CopyMeter<'_> {
    fn update(&self, p: CopyProgress) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(p);
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let dt = now.duration_since(last.0);
        if dt < PROGRESS_INTERVAL {
            return;
        }
        let rate = u64::try_from(
            u128::from(p.bytes.saturating_sub(last.1)) * 1000 / dt.as_millis().max(1),
        )
        .unwrap_or(u64::MAX);
        *last = (now, p.bytes);
        let info = self.job.entry.update(|i| {
            i.received = p.bytes;
            i.files_done = p.files_done;
            i.rate_bps = rate;
        });
        emit(&self.job.hub, info);
    }

    fn latest(&self) -> Option<CopyProgress> {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn transfer_copy(job: &Job, copy: &LocalCopy) -> Outcome {
    let cancel = &*job.entry.cancel;
    let (dir, ws) = match dest_dir(&job.target) {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(e),
    };
    // Annulée, elle l'est quelle que soit l'erreur rendue : une place mesurée à moitié n'est pas une
    // place insuffisante.
    let failed = |e: &CopyError, estimate: u64| match e {
        _ if cancel.load(Ordering::SeqCst) => Outcome::Cancelled,
        CopyError::Net(e) if e.kind == NetErrorKind::Cancelled => Outcome::Cancelled,
        e => Outcome::Failed(copy_error(e, estimate, copy.kind())),
    };
    if let Err(e) = check_destination(copy.format(), &dir) {
        return failed(&e, 0);
    }
    let name = match &job.folder {
        Some(n) => n.clone(),
        None => match copy_name(&job.url, None) {
            Ok(n) => n,
            Err(e) => return Outcome::Failed(e),
        },
    };
    let sizes = FileSizes::default();
    let make = |choice: &TableChoice, names: Names| {
        LocalCopy::of(choice).plan(&job.client, &job.url, names, true, &sizes, cancel)
    };
    let Launch {
        plan,
        target,
        present_bytes,
    } = match launch(&dir, &job.url, &copy.choice(), &name, &make, cancel) {
        Ok(l) => l,
        Err(e) => return failed(&e, 0),
    };
    // Place : l'estimation, calculée et réservée sous le verrou des téléchargements, avant
    // toute requête de segment ; la réservation grandit ensuite au fil des écritures (`Grant`,
    // budget de la copie).
    // Une copie reprise n'écrit que ce qui lui manque.
    let total = plan.estimate_bytes;
    let estimate = total.saturating_sub(present_bytes);
    let grant = {
        let _room = job.downloads.lock_room();
        let Some(cap) = job
            .downloads
            .limit(job.entry.info().id, 0, &dir, ws, Measure::New, cancel)
        else {
            return Outcome::Cancelled;
        };
        if estimate > cap {
            return Outcome::Failed(no_space(estimate, cap));
        }
        let reserved = estimate.max(GRANT_STEP).min(cap);
        Grant::new(job, &dir, ws, cap, estimate, reserved)
    };
    let files_total = u32::try_from(plan.files()).unwrap_or(u32::MAX);
    let info = job.entry.update(|i| {
        i.files_total = Some(files_total);
        i.total = (total > 0).then_some(total);
    });
    emit(&job.hub, info);
    let meter = CopyMeter {
        job,
        last: Mutex::new((Instant::now(), 0)),
        latest: Mutex::new(None),
    };
    // Budget d'octets de la copie : la réservation sous le verrou (disque moins la marge,
    // borne de l'espace de travail, réservations des autres), qui grandit pendant la copie.
    let got = run_copy(
        &job.client,
        &plan,
        &dir,
        &target,
        NET_CONNECTIONS,
        &grant,
        cancel,
        &|p| meter.update(p),
    );
    match got {
        Ok(out) => {
            let p = meter.latest();
            Outcome::Copied {
                folder: out.folder,
                path: out.manifest,
                bytes: p.map_or(0, |p| p.bytes),
                files: p.map_or(files_total, |p| p.files_done),
                missing: out.missing.iter().map(missing_resource).collect(),
                missing_more: out.missing_more,
                online: matches!(copy, LocalCopy::Dash(_)).then_some(out.online),
                replaced: out.replaced,
                unverified: out.unverified,
                repaired: out.repaired,
                foreign: out.foreign,
                foreign_more: out.foreign_more,
            }
        }
        Err(e) => failed(&e, estimate),
    }
}

/// Échec d'un plan ou d'une copie de format `kind`, en erreur de l'API (`estimate` : octets
/// estimés).
fn copy_error(e: &CopyError, estimate: u64, kind: &str) -> ApiError {
    let text = |s: &str| ParamValue::Text(s.to_owned());
    let at = |message, path: &Path| ApiError::Download {
        message: MsgRef::with(message, vec![("path", text(&path.to_string_lossy()))]),
    };
    match e {
        CopyError::Net(e) => net_error(e),
        CopyError::Io(e) => io_error(e, (estimate.max(1), 0)),
        CopyError::Link { path, outside } => {
            let outside = if *outside { "yes" } else { "no" };
            ApiError::Download {
                message: MsgRef::with(
                    messages::DOWNLOAD_LINK,
                    vec![
                        (
                            "path",
                            ParamValue::Text(path.to_string_lossy().into_owned()),
                        ),
                        ("outside", ParamValue::Text(outside.to_owned())),
                    ],
                ),
            }
        }
        CopyError::Occupied { path, folder } => {
            let folder = if *folder { "yes" } else { "no" };
            ApiError::Download {
                message: MsgRef::with(
                    messages::DOWNLOAD_OCCUPIED,
                    vec![
                        (
                            "path",
                            ParamValue::Text(path.to_string_lossy().into_owned()),
                        ),
                        ("folder", ParamValue::Text(folder.to_owned())),
                    ],
                ),
            }
        }
        CopyError::NoSpace { written, limit } => {
            no_space(estimate.max(*written).max(limit.saturating_add(1)), *limit)
        }
        CopyError::Location { cause } => {
            let (cause, character) = match cause {
                // FFmpeg coupe le chemin à ces deux-là ; il lit les autres autrement que le disque.
                LocationCause::Character(c @ ('#' | '?')) => ("cut", c.to_string()),
                LocationCause::Character(c @ '&') => ("ampersand", c.to_string()),
                LocationCause::Character(c) => ("character", c.to_string()),
                LocationCause::Identifier => ("identifier", String::new()),
                LocationCause::Dots => ("dots", String::new()),
            };
            ApiError::Download {
                message: MsgRef::with(
                    messages::DOWNLOAD_LOCATION_REFUSED,
                    vec![
                        ("cause", text(cause)),
                        ("character", ParamValue::Text(character)),
                    ],
                ),
            }
        }
        CopyError::Busy { path } => at(messages::DOWNLOAD_COPY_BUSY, path),
        CopyError::Mount { path } => at(messages::DOWNLOAD_MOUNT, path),
        CopyError::LostPlaylist { copy, net, page } => lost_playlist(copy, net, *page),
        CopyError::ManifestBudget { cause, .. } => ApiError::Download {
            message: MsgRef::with(
                messages::DOWNLOAD_MANIFEST_BUDGET,
                vec![
                    ("playlists", ParamValue::UInt(MAX_MEDIA_PLAYLISTS as u64)),
                    ("text", ParamValue::UInt(MAX_MANIFEST_TEXT_BYTES)),
                    ("segments", ParamValue::UInt(MAX_MANIFEST_SEGMENTS)),
                    (
                        "reps",
                        ParamValue::UInt(PlanLimits::default().representations as u64),
                    ),
                    ("cause", ParamValue::Text(budget_cause(*cause).to_owned())),
                    (
                        "fewer",
                        ParamValue::Text(
                            if e.fewer_variants_help() { "yes" } else { "no" }.to_owned(),
                        ),
                    ),
                    ("kind", text(kind)),
                ],
            ),
        },
    }
}

/// La copie `copy` a besoin de la playlist de `net`, que le serveur ne rend plus ; `page` : il envoie autre
/// chose à sa place.
fn lost_playlist(copy: &Path, net: &NetError, page: bool) -> ApiError {
    let text = |s: &str| ParamValue::Text(s.to_owned());
    let (cause, status) = match &net.kind {
        _ if page => ("page", 0),
        NetErrorKind::Status(n) => ("status", *n),
        NetErrorKind::Unreachable => ("unreachable", 0),
        NetErrorKind::Timeout => ("timeout", 0),
        NetErrorKind::Certificate => ("certificate", 0),
        NetErrorKind::Refused => ("refused", 0),
        _ => ("other", 0),
    };
    ApiError::Download {
        message: MsgRef::with(
            messages::DOWNLOAD_LOST_PLAYLIST,
            vec![
                ("path", text(&copy.to_string_lossy())),
                ("url", text(&net.url)),
                ("cause", text(cause)),
                ("status", ParamValue::UInt(status.into())),
            ],
        ),
    }
}

/// Nom de la borne atteinte (sélecteur `cause` de `download-manifest-budget`).
fn budget_cause(c: BudgetCause) -> &'static str {
    match c {
        BudgetCause::Playlists => "playlists",
        BudgetCause::Text => "text",
        BudgetCause::Segments => "segments",
        BudgetCause::Rewrite => "rewrite",
        BudgetCause::UrisPerLine => "uris",
        BudgetCause::UrisPerElement => "uris_element",
        BudgetCause::Plan => "plan",
        BudgetCause::Dirs => "dirs",
        BudgetCause::Representations => "representations",
    }
}

/// Ressource absente, vue de l'API.
fn missing_resource(m: &Missing) -> MissingResource {
    let url = m.url.to_string();
    let cause = match &m.reason {
        MissingReason::Refused => MissingCause::Refused,
        MissingReason::Uncopiable => MissingCause::Uncopiable,
        MissingReason::Unreachable(k) => MissingCause::Unreachable {
            net: convert::net_failure(k, &url),
        },
        MissingReason::TooLarge { limit } => MissingCause::TooLarge { limit: *limit },
        MissingReason::NotMedia => MissingCause::NotMedia,
        MissingReason::NameCollision => MissingCause::NameCollision,
        MissingReason::Unwritable => MissingCause::Unwritable,
        MissingReason::Link { path, outside } => MissingCause::Link {
            path: path.to_string_lossy().into_owned(),
            outside: *outside,
        },
        MissingReason::Mount { path } => MissingCause::Mount {
            path: path.display().to_string(),
        },
        MissingReason::Occupied { path } => MissingCause::Occupied {
            path: path.to_string_lossy().into_owned(),
        },
        MissingReason::Unreadable => MissingCause::Unreadable,
    };
    MissingResource {
        url,
        cause,
        kept: Some(m.kept),
    }
}

/// Échec d'un `get_to` (hors annulation), en message.
fn failure(
    job: &Job,
    e: &NetError,
    len: Option<u64>,
    cap: u64,
    progress: &Progress<'_>,
    dir: &Path,
) -> ApiError {
    let received = progress.received;
    // Place refusée par la réservation (revue finale I-3).
    if let Some((needed, allowed)) = progress.refused {
        return no_space(needed, allowed.saturating_sub(received));
    }
    // Écriture locale impossible (droits, lecture seule…) : jamais un corps tronqué (revue
    // finale M-1).
    if let Some(kind) = e.local_write() {
        return ApiError::Io {
            kind: convert::io_kind(kind),
            net: None,
        };
    }
    match e.kind {
        // Au moins la longueur annoncée, si elle dépasse ce qui a été écrit ; sinon (corps plus
        // long qu'annoncé, ou sans longueur) au moins un octet de plus que le plafond.
        NetErrorKind::TooLarge => no_space(
            len.filter(|&l| l > received)
                .unwrap_or_else(|| cap.max(received).saturating_add(1)),
            cap.min(ma_store::free_disk_bytes(dir).unwrap_or(u64::MAX)),
        ),
        // Délai après des octets reçus : flux arrêté ; avant : le serveur ne répond pas.
        NetErrorKind::Timeout if received > 0 => stalled(job),
        NetErrorKind::Protocol if progress.total.is_some_and(|t| received < t) => {
            length_mismatch(received, progress.total.unwrap_or(0))
        }
        _ => net_error(e),
    }
}

fn stalled(job: &Job) -> ApiError {
    ApiError::Download {
        message: MsgRef::with(
            messages::DOWNLOAD_STALLED,
            vec![("ms", ParamValue::UInt(u64::from(job.read_timeout_ms)))],
        ),
    }
}

fn length_mismatch(received: u64, expected: u64) -> ApiError {
    ApiError::Download {
        message: MsgRef::with(
            messages::DOWNLOAD_LENGTH_MISMATCH,
            vec![
                ("received", ParamValue::UInt(received)),
                ("expected", ParamValue::UInt(expected)),
            ],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_never_replaces_a_file_that_appears() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.ts.part");
        std::fs::write(&part, b"nouveau").unwrap();
        // La cible choisie apparaît juste avant la validation (autre écrivain).
        let mut raced = false;
        let target = commit(&part, dir.path(), "a.ts", &mut |t: &Path| {
            if !raced {
                raced = true;
                std::fs::write(t, b"autre").unwrap();
            }
        })
        .unwrap();
        assert_eq!(target, dir.path().join("a (1).ts"));
        assert_eq!(std::fs::read(dir.path().join("a.ts")).unwrap(), b"autre");
        assert_eq!(std::fs::read(&target).unwrap(), b"nouveau");
        assert!(!part.exists());
    }

    /// Revue finale M-9 : un dossier Téléchargements indéterminé n'est jamais montré par le nom
    /// d'un réglage technique ; un dossier déterminé mais absent est nommé.
    #[test]
    fn unknown_downloads_dir_names_no_setting() {
        let e = no_dir(None);
        let m = e.message();
        assert_eq!(m.id, "download-dir-unknown");
        assert!(m.params.is_empty(), "{:?}", m.params);
        let e = no_dir(Some(Path::new("/home/demo/Téléchargements")));
        let m = e.message();
        assert_eq!(m.id, "download-no-dir");
        assert_eq!(
            m.params,
            vec![(
                "dir".to_owned(),
                ParamValue::Text("/home/demo/Téléchargements".to_owned())
            )]
        );
    }

    /// Demande du porteur : ce qui tient la place d'un fichier de la copie est donné comme la raison,
    /// avec son chemin (jamais droits, disque plein ou réseau).
    #[ma_trace::covers("NET.DL.02", "NET.DL.03", "COPY.SAFE.01")]
    #[test]
    fn copy_errors_name_the_place() {
        let path = PathBuf::from("/home/demo/copie/v1");
        let shown = "/home/demo/copie/v1".to_owned();
        let of = |e: &CopyError| {
            let m = copy_error(e, 0, "hls").message();
            let first = &m.params[0];
            assert_eq!(*first, ("path".to_owned(), ParamValue::Text(shown.clone())));
            (m.id, m.params.get(1).cloned())
        };
        let flag = |name: &str, v: &str| Some((name.to_owned(), ParamValue::Text(v.to_owned())));
        for (yes, said) in [(true, "yes"), (false, "no")] {
            let e = CopyError::Link {
                path: path.clone(),
                outside: yes,
            };
            assert_eq!(of(&e), ("download-link".to_owned(), flag("outside", said)));
            let e = CopyError::Occupied {
                path: path.clone(),
                folder: yes,
            };
            let want = ("download-occupied".to_owned(), flag("folder", said));
            assert_eq!(of(&e), want);
        }
        let e = CopyError::Busy { path: path.clone() };
        assert_eq!(of(&e), ("download-copy-busy".to_owned(), None));
        let e = CopyError::Mount { path: path.clone() };
        assert_eq!(of(&e), ("download-mount".to_owned(), None));

        let url = Url::parse("http://exemple.invalid/a.ts").unwrap();
        let cause = |reason| {
            let url = url.clone();
            let of = |kept| {
                let (url, reason): (Url, MissingReason) = (url.clone(), Clone::clone(&reason));
                missing_resource(&Missing { url, reason, kept })
            };
            assert_eq!([of(true).kept, of(false).kept], [Some(true), Some(false)]);
            of(false).cause
        };
        let link = MissingReason::Link {
            path: path.clone(),
            outside: true,
        };
        let want = MissingCause::Link {
            path: shown.clone(),
            outside: true,
        };
        assert_eq!(cause(link), want);
        let mount = MissingReason::Mount { path: path.clone() };
        let want = MissingCause::Mount {
            path: shown.clone(),
        };
        assert_eq!(cause(mount), want);
        let taken = MissingReason::Occupied { path };
        assert_eq!(
            cause(taken),
            MissingCause::Occupied {
                path: shown.clone()
            }
        );
        assert_eq!(cause(MissingReason::Uncopiable), MissingCause::Uncopiable);
    }

    /// Chaque refus d'une copie a son propre texte, dans les deux langues, et y nomme ce qu'il faut.
    #[ma_trace::covers("COPY.PATH.01", "COPY.SAFE.01")]
    #[test]
    fn every_refusal_of_a_copy_has_its_text() {
        use crate::api::Locale;
        use crate::fluent::Renderer;
        let path = || PathBuf::from("/home/demo/copie");
        let at = |c| CopyError::Location { cause: c };
        let lost = |kind, page| CopyError::LostPlaylist {
            copy: path(),
            net: NetError {
                kind,
                url: "http://demo-host/v0/index.m3u8".to_owned(),
                detail: String::new(),
                write: None,
            },
            page,
        };
        let errors = [
            lost(NetErrorKind::Status(503), false),
            lost(NetErrorKind::Unreachable, false),
            lost(NetErrorKind::Timeout, false),
            lost(NetErrorKind::Certificate, false),
            lost(NetErrorKind::Refused, false),
            lost(NetErrorKind::Protocol, true),
            lost(NetErrorKind::Protocol, false),
            at(LocationCause::Character('#')),
            at(LocationCause::Character('&')),
            at(LocationCause::Character('\\')),
            at(LocationCause::Identifier),
            at(LocationCause::Dots),
            CopyError::Busy { path: path() },
            CopyError::Mount { path: path() },
            CopyError::Occupied {
                path: path(),
                folder: false,
            },
            CopyError::Occupied {
                path: path(),
                folder: true,
            },
        ];
        let mut all = HashSet::new();
        for lang in [Locale::Fr, Locale::En] {
            for e in &errors {
                let text = Renderer::new(lang).render(&copy_error(e, 0, "dash").message());
                let cut = text.contains("FFmpeg coupe") || text.contains("FFmpeg cuts");
                let hash = matches!(e, CopyError::Location { cause } if *cause == LocationCause::Character('#'));
                assert_eq!(cut, hash, "{text}");
                let named = text.contains("/home/demo/copie");
                assert_eq!(named, !matches!(e, CopyError::Location { .. }), "{text}");
                let playlist = text.contains("http://demo-host/v0/index.m3u8");
                assert_eq!(
                    playlist,
                    matches!(e, CopyError::LostPlaylist { .. }),
                    "{text}"
                );
                assert!(!text.contains('$') && all.insert(text.clone()), "{text}");
            }
        }
    }

    /// Revue finale M-9 : « choisissez moins de variantes » seulement quand cela peut aider.
    #[test]
    fn manifest_budget_says_when_fewer_variants_help() {
        let fewer = |cause, master| {
            let e = copy_error(&CopyError::ManifestBudget { cause, master }, 0, "hls");
            let m = e.message();
            assert_eq!(m.id, "download-manifest-budget");
            m.params
                .iter()
                .find(|(k, _)| k == "fewer")
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        let yes = ParamValue::Text("yes".to_owned());
        let no = ParamValue::Text("no".to_owned());
        assert_eq!(fewer(BudgetCause::Playlists, true), yes);
        assert_eq!(fewer(BudgetCause::Segments, true), yes);
        assert_eq!(fewer(BudgetCause::Segments, false), no);
        assert_eq!(fewer(BudgetCause::UrisPerLine, true), no);
        assert_eq!(fewer(BudgetCause::Rewrite, true), no);
    }

    #[test]
    fn disk_limit_keeps_the_margin_and_what_others_still_write() {
        const MIB: u64 = 1 << 20;
        assert_eq!(disk_limit(0, 100 * MIB, 0), 36 * MIB);
        assert_eq!(disk_limit(0, 10 * MIB, 0), 0);
        assert_eq!(disk_limit(0, 100 * MIB, 30 * MIB), 6 * MIB);
        // Déjà 50 Mio écrits, 80 libres : les 30 promis à un autre ne sont pas à prendre.
        assert_eq!(disk_limit(50 * MIB, 80 * MIB, 0), 66 * MIB);
        assert_eq!(disk_limit(50 * MIB, 80 * MIB, 30 * MIB), 36 * MIB);
    }

    /// Téléchargements de test dans un espace neuf.
    fn downloads() -> (Downloads, Arc<Workspace>, PathBuf) {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let dir = ws.downloads_dir().unwrap();
        (Downloads::default(), ws, dir)
    }

    /// Place que `me` peut occuper dans l'espace.
    fn limit(d: &Downloads, ws: &Workspace, dir: &Path, me: &Entry) -> u64 {
        limit_measured(d, ws, dir, me, Measure::New)
    }

    fn limit_measured(d: &Downloads, ws: &Workspace, dir: &Path, me: &Entry, m: Measure) -> u64 {
        d.limit(me.info().id, 0, dir, Some(ws), m, &AtomicBool::new(false))
            .unwrap()
    }

    fn promise(e: &Entry, n: u64) {
        e.promised.store(n, Ordering::SeqCst);
    }

    /// Un bloc écrit par un autre téléchargement, pas encore déduit de ce qu'il lui reste, ne
    /// compte pas deux fois ; son fichier fini redevient un fichier ordinaire.
    #[test]
    fn another_downloads_unreported_block_counts_once() {
        let (d, ws, dir) = downloads();
        ws.set_max_bytes(Some(10_000));
        let me = d.create("http://x/a", DownloadDest::Workspace, true);
        let other = d.create("http://x/b", DownloadDest::Workspace, false);
        let id = other.info().id;
        promise(&other, 6_000);
        assert_eq!(limit(&d, &ws, &dir, &me), 4_000);
        let part = dir.join("b.part");
        let f = File::create(&part).unwrap();
        d.files().opened(id, &part, &f);
        std::fs::write(&part, [0; 5_000]).unwrap();
        assert_eq!(limit(&d, &ws, &dir, &me), 4_000);
        d.finished(&other);
        assert_eq!(limit(&d, &ws, &dir, &me), 5_000);
    }

    /// Un fichier de la copie en cours de validation (deux noms) n'est pas compté sur le disque :
    /// la copie le compte elle-même.
    #[test]
    fn a_file_being_validated_is_never_counted_on_disk() {
        let (d, ws, dir) = downloads();
        ws.set_max_bytes(Some(10_000));
        let me = d.create("http://x/a", DownloadDest::Workspace, true);
        let id = me.info().id;
        let part = dir.join("s.part");
        let f = File::create(&part).unwrap();
        d.files().opened(id, &part, &f);
        std::fs::write(&part, [0; 5_000]).unwrap();
        std::fs::hard_link(&part, dir.join("s.ts")).unwrap();
        assert_eq!(limit(&d, &ws, &dir, &me), 10_000);
        std::fs::remove_file(&part).unwrap();
        d.files().kept(id, &part);
        assert_eq!(limit(&d, &ws, &dir, &me), 10_000);
        assert_eq!(d.files().of(id.0), (5_000, 1));
    }

    /// Une annulation arrête la mesure de l'espace, si grand soit-il.
    #[test]
    fn cancellation_stops_the_measure() {
        let (d, ws, dir) = downloads();
        std::fs::write(dir.join("a.ts"), [0; 10]).unwrap();
        let me = d.create("http://x/a", DownloadDest::Workspace, true);
        me.cancel.store(true, Ordering::SeqCst);
        assert_eq!(
            d.limit(me.info().id, 0, &dir, Some(&ws), Measure::New, &me.cancel),
            None
        );
    }

    /// M-13 : une copie qui demande sa place pas à pas ne reparcourt pas `downloads` à chaque
    /// pas ; un refus est toujours jugé sur une mesure neuve.
    #[ma_trace::covers("NET.DL.02", "WORK.MAX.01")]
    #[test]
    fn growing_copy_does_not_walk_the_folder_each_step() {
        let (d, ws, dir) = downloads();
        ws.set_max_bytes(Some(10_000));
        let me = d.create("http://x/a", DownloadDest::Workspace, true);
        let old = dir.join("old.ts");
        std::fs::write(&old, [0; 4_000]).unwrap();
        let ask = |need| limit_measured(&d, &ws, &dir, &me, Measure::Enough(need));
        for need in 1..200 {
            assert_eq!(ask(need), 6_000);
        }
        assert_eq!(d.walks.load(Ordering::SeqCst), 1);
        // Un étranger libère de la place : la mesure ancienne sert tant qu'elle suffit, jamais pour
        // refuser.
        std::fs::write(&old, [0; 1_000]).unwrap();
        assert_eq!(ask(6_000), 6_000);
        assert_eq!(ask(6_001), 9_000);
        assert_eq!(d.walks.load(Ordering::SeqCst), 2);
        // Trop vieille : refaite.
        d.foreign.lock().unwrap().as_mut().unwrap().at -= Duration::from_mins(1);
        ask(1);
        assert_eq!(d.walks.load(Ordering::SeqCst), 3);
        // Les fichiers d'un téléchargement fini comptent sur le disque ; le vidage aussi change tout.
        let other = d.create("http://x/b", DownloadDest::Downloads, false);
        d.finished(&other);
        ask(1);
        assert_eq!(d.walks.load(Ordering::SeqCst), 4);
        me.update(|i| i.state = DownloadState::Done);
        drop(d.idle().unwrap());
        ask(1);
        assert_eq!(d.walks.load(Ordering::SeqCst), 5);
        // Annulé : la mesure n'est pas gardée.
        me.cancel.store(true, Ordering::SeqCst);
        d.forget_measure();
        let id = me.info().id;
        assert_eq!(
            d.limit(id, 0, &dir, Some(&ws), Measure::Enough(1), &me.cancel),
            None
        );
        assert!(d.foreign.lock().unwrap().is_none());
    }

    /// Relecture z1-m4 : ce qui est promis à un téléchargement vers un autre disque n'est pas pris
    /// sur celui-ci ; disque inconnu ou partagé (même taille : sous-volumes) : compté.
    #[ma_trace::covers("NET.DL.01")]
    #[test]
    fn promises_on_another_disk_do_not_count() {
        let (d, _ws, dir) = downloads();
        let me = d.create("http://x/a", DownloadDest::Downloads, false);
        let other = d.create("http://x/b", DownloadDest::Downloads, false);
        let id = me.info().id;
        let free = || {
            let l = d.limit(id, 0, &dir, None, Measure::New, &AtomicBool::new(false));
            l.unwrap()
        };
        let promised = free() / 2;
        promise(&other, promised);
        let here = Disk::of(&dir).unwrap();
        // La place libre du disque bouge pendant le test : marge d'un quart de la promesse.
        let counted = |disk| {
            *other.disk.lock().unwrap() = disk;
            free() < promised + promised / 2
        };
        let far = Disk {
            device: here.device + 1,
            size: here.size + 1,
        };
        assert!(counted(None));
        assert!(counted(Some(here)));
        assert!(counted(Some(Disk {
            size: here.size,
            ..far
        })));
        assert!(!counted(Some(far)));
    }

    /// Relecture z5-m3 : un téléchargement lancé pendant un vidage n'écrit rien avant sa fin ; un
    /// téléchargement en cours vers l'espace refuse le vidage.
    #[ma_trace::covers("WORK.EMPTY.01")]
    #[test]
    fn emptying_holds_new_downloads() {
        let www = tempfile::tempdir().unwrap();
        std::fs::write(www.path().join("a.ts"), [0x47; 10_000]).unwrap();
        let server = ma_testkit::http::TestServer::start(www.path().to_owned());
        let (d, ws, dir) = downloads();
        let d = Arc::new(d);
        let idle = d.idle().expect("aucun téléchargement");
        let entry = d.create("http://x/a.ts", DownloadDest::Workspace, false);
        let hub = Arc::new(EventHub::new().0);
        let job = Job {
            entry: Arc::clone(&entry),
            downloads: Arc::clone(&d),
            url: server.url("/a.ts"),
            client: Arc::new(HttpClient::new(ma_net::HttpConfig::default()).unwrap()),
            target: Target::Workspace(Arc::clone(&ws)),
            hub: Arc::clone(&hub),
            journal: Arc::new(Journal::new(hub)),
            read_timeout_ms: 10_000,
            copy: None,
            folder: None,
        };
        let h = std::thread::spawn(move || run(&job));
        // Le `HEAD` est parti : il ne reste que la place à demander.
        let end = Instant::now() + Duration::from_secs(20);
        while server.requests().is_empty() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        ws.empty().unwrap();
        drop(idle);
        h.join().unwrap();
        assert_eq!(entry.info().state, DownloadState::Done);
        assert!(dir.join("a.ts").is_file());
        let running = d.create("http://x/b", DownloadDest::Workspace, false);
        assert!(d.idle().is_none());
        running.update(|i| i.state = DownloadState::Done);
        assert!(d.idle().is_some());
    }

    /// Un fichier supprimé est oublié : ni ses octets ni son inœud ne restent écartés.
    #[test]
    fn a_removed_file_is_forgotten() {
        let (d, _ws, dir) = downloads();
        let me = d.create("http://x/a", DownloadDest::Workspace, true);
        let id = me.info().id;
        for kept in [false, true] {
            let part = dir.join("s.part");
            let f = File::create(&part).unwrap();
            d.files().opened(id, &part, &f);
            std::fs::write(&part, [0; 5_000]).unwrap();
            std::fs::remove_file(&part).unwrap();
            // `kept` : nom final déjà pris par un autre fichier, le nôtre a été supprimé.
            if kept {
                d.files().kept(id, &part);
            } else {
                d.files().removed(id, &part);
            }
            assert_eq!(d.files().of(id.0), (0, 0));
        }
    }

    #[test]
    fn manifests_are_recognised() {
        let dir = tempfile::tempdir().unwrap();
        let utf16: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(
                "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect();
        for (body, want) in [
            (&b"#EXTM3U\n#EXT-X-VERSION:3\n"[..], Some("m3u8")),
            (&b"\xEF\xBB\xBF#EXTM3U\n"[..], Some("m3u8")),
            (
                &b"<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">"[..],
                Some("mpd"),
            ),
            (&b"<html><body>non</body></html>"[..], None),
            // Une seule règle (copie HLS, téléchargement) : blancs de tête ignorés.
            (&b"\n  #EXTM3U\n"[..], Some("m3u8")),
            // MPD reconnu par `ma_dash::is_mpd` (R5) : racine préfixée, UTF-16 avec BOM ; un
            // `<MPD` cité en commentaire seulement n'en fait pas un.
            (
                &b"<?xml version=\"1.0\"?>\n<dash:MPD xmlns:dash=\"urn:mpeg:dash:schema:mpd:2011\">"[..],
                Some("mpd"),
            ),
            (&utf16[..], Some("mpd")),
            (
                &b"<?xml version=\"1.0\"?>\n<!-- <MPD> --><svg xmlns=\"http://www.w3.org/2000/svg\"/>"[..],
                None,
            ),
        ] {
            let p = dir.path().join("x");
            std::fs::write(&p, body).unwrap();
            let ext = body_ext(&File::open(&p).unwrap()).unwrap();
            assert_eq!(ext, want);
            assert_eq!(is_playlist(ext), want.is_some());
        }
    }

    /// Tâche 17, tour 2 : un corps illisible (descripteur en écriture seule) est un échec, jamais
    /// un « type inconnu » qui laisserait passer un manifeste.
    #[ma_trace::covers("NET.DL.01")]
    #[test]
    fn unreadable_body_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        std::fs::write(&p, "#EXTM3U\n").unwrap();
        let f = File::options().write(true).open(&p).unwrap();
        assert!(matches!(body_ext(&f), Err(ApiError::Io { .. })));
    }
}
