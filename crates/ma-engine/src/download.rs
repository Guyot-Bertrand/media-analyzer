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
//!    restante), arrêt propre au-delà.
//! 3. Corps écrit dans `<nom>.part` ([`ma_net::HttpClient::get_to`] : reprises par `Range`,
//!    délais des réglages réseau), puis renommé en un nom libre ([`ma_net::download::unique_path`]).
//!    Le nom vient de l'URL **demandée** (ou de `Content-Disposition`), jamais de l'URL finale.
//! 4. Tout échec (HTTP, délai, longueur, place, annulation) supprime le `.part` : rien n'est
//!    ouvert, aucun fichier partiel ne reste. L'annulation est vue entre deux blocs, et au plus
//!    50 ms après la levée du jeton pendant une attente du réseau.
//!
//! Événements : `Event::Download` à chaque changement d'état, et en cours au plus 4 fois par
//! seconde.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_net::download::{local_name, unique_path};
use ma_net::{HttpClient, NetError, NetErrorKind};
use ma_store::Workspace;
use url::Url;

use crate::api::{
    ApiError, DownloadDest, DownloadId, DownloadInfo, DownloadState, Event, IoKind,
    LifecycleMessage, MsgRef, ParamValue, RequestField, Severity,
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
/// Octets lus en tête du fichier pour en reconnaître le type (nom par défaut).
const SNIFF: usize = 512;

/// Un téléchargement : état courant et jeton d'annulation.
pub(crate) struct Entry {
    pub(crate) dest: DownloadDest,
    info: Mutex<DownloadInfo>,
    cancel: Arc<AtomicBool>,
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
}

impl Downloads {
    /// Nouveau téléchargement `running` de `url`.
    pub(crate) fn create(&self, url: &str, dest: DownloadDest) -> Arc<Entry> {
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
                error: None,
            }),
            cancel: Arc::new(AtomicBool::new(false)),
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

    /// Vrai si un téléchargement vers l'espace de travail est en cours.
    pub(crate) fn running_in_workspace(&self) -> bool {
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
    pub(crate) url: Url,
    pub(crate) client: Arc<HttpClient>,
    pub(crate) target: Target,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) journal: Arc<Journal>,
    /// Délai de lecture des réglages réseau (message `download-stalled`).
    pub(crate) read_timeout_ms: u32,
}

/// Issue d'un téléchargement.
enum Outcome {
    Done(PathBuf, u64),
    Cancelled,
    Failed(ApiError),
}

/// Émet l'état courant de `entry`.
pub(crate) fn emit(hub: &EventHub, info: DownloadInfo) {
    hub.emit(Event::Download { info });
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
    let outcome = transfer(job);
    let info = job.entry.update(|i| match outcome {
        Outcome::Done(path, bytes) => {
            i.state = DownloadState::Done;
            i.received = bytes;
            i.total = Some(bytes);
            i.files_done = 1;
            i.path = Some(path.to_string_lossy().into_owned());
        }
        Outcome::Cancelled => i.state = DownloadState::Cancelled,
        Outcome::Failed(e) => {
            i.state = DownloadState::Failed;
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
    ApiError::Workspace {
        message: MsgRef::with(
            messages::DOWNLOAD_NO_DIR,
            vec![(
                "dir",
                ParamValue::Text(
                    dir.map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            )],
        ),
    }
}

fn net_error(e: &NetError) -> ApiError {
    ApiError::Io {
        kind: IoKind::Other,
        net: Some(convert::net_failure(&e.kind, &e.url)),
    }
}

fn io_error(e: &std::io::Error) -> ApiError {
    if matches!(
        e.kind(),
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
    ) {
        return no_space(1, 0);
    }
    ApiError::Io {
        kind: convert::io_kind(e.kind()),
        net: None,
    }
}

/// Place disponible dans `dir` : disque, et borne restante de l'espace de travail.
fn room(dir: &Path, ws: Option<&Workspace>) -> (u64, u64) {
    let free = ma_store::free_disk_bytes(dir).unwrap_or(u64::MAX);
    let ws_room = ws
        .and_then(|w| {
            let max = w.max_bytes()?;
            let used = w.usage().map_or(0, |u| u.instance_bytes);
            Some(max.saturating_sub(used))
        })
        .unwrap_or(u64::MAX);
    (free, ws_room)
}

/// Extension d'après le contenu (nom par défaut `telechargement.<ext>`).
fn sniff_ext(path: &Path) -> Option<&'static str> {
    let mut head = Vec::with_capacity(SNIFF);
    File::open(path)
        .ok()?
        .take(SNIFF as u64)
        .read_to_end(&mut head)
        .ok()?;
    let b = head.as_slice();
    if b.first() == Some(&0x47) && b.get(188).is_none_or(|&x| x == 0x47) {
        return Some("ts");
    }
    if b.len() >= 8
        && [b"ftyp", b"styp", b"moov", b"moof", b"sidx"].contains(&&b[4..8].try_into().ok()?)
    {
        return Some("mp4");
    }
    if b.strip_prefix(&[0xEF, 0xBB, 0xBF])
        .unwrap_or(b)
        .starts_with(b"#EXTM3U")
    {
        return Some("m3u8");
    }
    if b.starts_with(&[0, 0, 0, 1]) || b.starts_with(&[0, 0, 1]) {
        return Some("es");
    }
    None
}

/// Progression : relevée à chaque bloc, émise au plus 4 fois par seconde.
struct Progress<'a> {
    job: &'a Job,
    last_emit: Instant,
    last_received: u64,
    received: u64,
    total: Option<u64>,
}

impl Progress<'_> {
    fn block(&mut self, received: u64, total: Option<u64>) {
        self.received = received;
        self.total = total;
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

fn transfer(job: &Job) -> Outcome {
    let cancel = &*job.entry.cancel;
    let ws = match &job.target {
        Target::Workspace(ws) => Some(ws.as_ref()),
        Target::Dir(_) => None,
    };
    let dir = match &job.target {
        Target::Workspace(ws) => match ws.downloads_dir() {
            Ok(d) => d,
            Err(e) => return Outcome::Failed(convert::workspace_error(&e)),
        },
        Target::Dir(Some(d)) if d.is_dir() => d.clone(),
        Target::Dir(d) => return Outcome::Failed(no_dir(d.as_deref())),
    };
    let (free, ws_room) = room(&dir, ws);
    let room = free.min(ws_room);
    // En-têtes : longueur et nom proposé. Un serveur qui refuse `HEAD` (statut, réponse
    // invalide) est jugé sur le `GET` ; un hôte injoignable, figé ou au certificat refusé ne
    // l'est pas deux fois.
    let (len, disposition) = match job.client.head(&job.url, cancel) {
        Ok(m) => (m.len, m.content_disposition),
        Err(e) if e.kind == NetErrorKind::Cancelled => return Outcome::Cancelled,
        Err(e) if matches!(e.kind, NetErrorKind::Status(_) | NetErrorKind::Protocol) => {
            (None, None)
        }
        Err(e) if e.kind == NetErrorKind::Timeout => return Outcome::Failed(stalled(job)),
        Err(e) => return Outcome::Failed(net_error(&e)),
    };
    if let Some(l) = len
        && l > room
    {
        return Outcome::Failed(no_space(l, room));
    }
    let cap = if len.is_some() {
        room
    } else {
        free.saturating_sub(DISK_MARGIN).min(ws_room)
    };
    let name = local_name(&job.url, disposition.as_deref(), None);
    let part = unique_path(&dir, &format!("{name}.part"));
    let mut file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&part)
    {
        Ok(f) => f,
        Err(e) => return Outcome::Failed(io_error(&e)),
    };
    let mut progress = Progress {
        job,
        last_emit: Instant::now(),
        last_received: 0,
        received: 0,
        total: len,
    };
    let got = job
        .client
        .get_to(&job.url, &mut file, cap, cancel, &mut |r, t| {
            progress.block(r, t);
        });
    drop(file);
    let meta = match got {
        Ok(m) => m,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            if cancel.load(Ordering::SeqCst) || e.kind == NetErrorKind::Cancelled {
                return Outcome::Cancelled;
            }
            return Outcome::Failed(match e.kind {
                NetErrorKind::TooLarge => no_space(
                    len.unwrap_or_else(|| cap.saturating_add(1)),
                    cap.min(ma_store::free_disk_bytes(&dir).unwrap_or(u64::MAX)),
                ),
                NetErrorKind::Timeout => stalled(job),
                NetErrorKind::Protocol if progress.total.is_some_and(|t| progress.received < t) => {
                    length_mismatch(progress.received, progress.total.unwrap_or(0))
                }
                _ => net_error(&e),
            });
        }
    };
    let bytes = meta.len.unwrap_or(progress.received);
    let disposition = meta.content_disposition.or(disposition);
    let name = local_name(&job.url, disposition.as_deref(), sniff_ext(&part));
    let target = unique_path(&dir, &name);
    if cancel.load(Ordering::SeqCst) {
        let _ = std::fs::remove_file(&part);
        return Outcome::Cancelled;
    }
    if let Err(e) = std::fs::rename(&part, &target) {
        let _ = std::fs::remove_file(&part);
        return Outcome::Failed(io_error(&e));
    }
    Outcome::Done(target, bytes)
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
