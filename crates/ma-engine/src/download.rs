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
//! 3. Corps écrit dans `<nom>.part` ([`ma_net::HttpClient::get_to`] : reprises par `Range`,
//!    délais des réglages réseau), puis renommé en un nom libre ([`ma_net::download::unique_path`]).
//!    Le nom vient de l'URL **demandée** (ou de `Content-Disposition`), jamais de l'URL finale.
//! 4. Tout échec (HTTP, délai, longueur, place, annulation) supprime le `.part` : rien n'est
//!    ouvert, aucun fichier partiel ne reste. L'annulation est vue entre deux blocs, et au plus
//!    50 ms après la levée du jeton pendant une attente du réseau.
//!
//! Événements : `Event::Download` à chaque changement d'état, et en cours au plus 4 fois par
//! seconde.
//!
//! **Copie locale HLS** (`NET.DL.02`, `DownloadRequest::hls`) : plan lu par
//! [`ma_open::ott::copy::plan_hls`] (maître, playlists choisies) ; estimation (Σ `BANDWIDTH` ×
//! durée / 8) au-delà de la place (même calcul que pour une ressource seule) ⇒ refus avant toute
//! requête de segment (`download-no-space`) ; puis [`ma_open::ott::copy::run_copy`] sous
//! `<destination>/<hôte>/<chemin du serveur>`, [`ma_open::ott::NET_CONNECTIONS`] requêtes au
//! plus. Annulée, la copie garde ses fichiers complets (une relance les saute) ; finie,
//! `path` est le manifeste local et `missing` les ressources absentes.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ma_net::download::{Linked, link_new, local_name, unique_path};
use ma_net::{HttpClient, NetError, NetErrorKind};
use ma_open::ott::NET_CONNECTIONS;
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyChoice, CopyError, CopyPlan, CopyProgress, ManifestKind, Missing,
    MissingReason, manifest_kind, plan_hls, run_copy,
};
use ma_open::ott::{MAX_MANIFEST_SEGMENTS, MAX_MANIFEST_TEXT_BYTES, MAX_MEDIA_PLAYLISTS};
use ma_store::Workspace;
use url::Url;

use crate::api::{
    ApiError, DownloadDest, DownloadId, DownloadInfo, DownloadState, Event, HlsCopyChoice,
    HlsCopyPlanView, HlsVariantChoice, IoKind, LifecycleMessage, MissingCause, MissingResource,
    MsgRef, ParamValue, RequestField, Severity,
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
/// Délai d'un plan de copie HLS (`download_plan`) : lecture du maître et des playlists.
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
    /// Octets que ce téléchargement peut encore écrire sans redemander de place ([`Grant`]),
    /// réservés sur la place des autres téléchargements ; 0 une fois fini.
    reserved: AtomicU64,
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
                missing_detail: None,
                missing_more: None,
                error: None,
            }),
            cancel: Arc::new(AtomicBool::new(false)),
            reserved: AtomicU64::new(0),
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

    /// Octets réservés par les téléchargements en cours autres que `me` : tous, et ceux
    /// dont la destination est l'espace de travail.
    fn reserved_by_others(&self, me: DownloadId) -> (u64, u64) {
        let map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = 0u64;
        let mut ws = 0u64;
        for (k, e) in map.iter() {
            if *k == me.0 {
                continue;
            }
            let r = e.reserved.load(Ordering::SeqCst);
            all = all.saturating_add(r);
            if e.dest == DownloadDest::Workspace {
                ws = ws.saturating_add(r);
            }
        }
        (all, ws)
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
    /// Téléchargements du moteur (réservations de place).
    pub(crate) downloads: Arc<Downloads>,
    pub(crate) url: Url,
    pub(crate) client: Arc<HttpClient>,
    pub(crate) target: Target,
    pub(crate) hub: Arc<EventHub>,
    pub(crate) journal: Arc<Journal>,
    /// Délai de lecture des réglages réseau (message `download-stalled`).
    pub(crate) read_timeout_ms: u32,
    /// Copie locale HLS (`NET.DL.02`) ; `None` : ressource seule.
    pub(crate) hls: Option<CopyChoice>,
}

/// Issue d'un téléchargement.
enum Outcome {
    Done(PathBuf, u64),
    /// Copie HLS finie : manifeste local, octets, fichiers traités, ressources absentes.
    Copied {
        path: PathBuf,
        bytes: u64,
        files: u32,
        missing: Vec<MissingResource>,
        /// Absents au-delà de ceux listés.
        missing_more: u64,
    },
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
    let outcome = match &job.hls {
        Some(choice) => transfer_hls(job, choice),
        None => transfer(job),
    };
    job.entry.reserved.store(0, Ordering::SeqCst);
    let info = job.entry.update(|i| match outcome {
        Outcome::Done(path, bytes) => {
            i.state = DownloadState::Done;
            i.received = bytes;
            i.total = Some(bytes);
            i.files_done = 1;
            i.path = Some(path.to_string_lossy().into_owned());
        }
        Outcome::Copied {
            path,
            bytes,
            files,
            missing,
            missing_more,
        } => {
            i.state = DownloadState::Done;
            i.received = bytes;
            i.total = Some(bytes);
            i.files_done = files;
            i.path = Some(path.to_string_lossy().into_owned());
            i.missing = missing.iter().map(|m| m.url.clone()).collect();
            i.missing_detail = Some(missing);
            i.missing_more = Some(missing_more);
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

/// Place déjà prise au-delà de ce qui est permis dans `dir` : marge du disque entamée, ou borne de
/// l'espace de travail dépassée (la plus grande des deux). Mesurée, sans les réservations des
/// autres : un bloc écrit mais encore réservé ne fait jamais croire à un dépassement.
fn overdraft(dir: &Path, ws: Option<&Workspace>) -> u64 {
    let disk = ma_store::free_disk_bytes(dir).map_or(0, |free| DISK_MARGIN.saturating_sub(free));
    let space = ws
        .and_then(|w| {
            Some(
                w.usage()
                    .ok()?
                    .instance_bytes
                    .saturating_sub(w.max_bytes()?),
            )
        })
        .unwrap_or(0);
    disk.max(space)
}

/// Octets permis en tout à un téléchargement qui en a écrit `written` et en demande `ask` de
/// plus : au plus `avail` de plus, `over` ([`overdraft`]) de moins, jamais plus que `ceiling`.
/// Rend **moins** que `written` quand la place est dépassée : c'est ainsi que la copie HLS
/// (`CopyBudget::allow`), qui compte ses octets une fois écrits, sait qu'elle doit s'arrêter.
fn permitted(written: u64, ask: u64, avail: u64, over: u64, ceiling: u64) -> u64 {
    written
        .saturating_add(ask.min(avail))
        .saturating_sub(over)
        .min(ceiling)
}

/// Plafond d'un téléchargement : place libre du disque moins la marge, et borne restante de
/// l'espace de travail, moins les réservations des autres téléchargements en cours (`others` :
/// tous, et ceux vers l'espace de travail).
fn cap_of(free: u64, ws_room: u64, others: (u64, u64)) -> u64 {
    free.saturating_sub(DISK_MARGIN)
        .saturating_sub(others.0)
        .min(ws_room.saturating_sub(others.1))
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
/// URI désigneraient des fichiers locaux, point d'attention 7) ; la copie HLS s'en charge.
fn is_playlist(ext: Option<&str>) -> bool {
    matches!(ext, Some("m3u8" | "mpd"))
}

/// Crée `<dir>/<name>` (ou `nom (n).ext`) en exclusif : jamais un fichier existant.
fn create_unique(dir: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    loop {
        let path = unique_path(dir, name);
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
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

/// Réservation d'un téléchargement qui grandit sous le verrou `room` au fil des écritures
/// (revue finale I-3) : à chaque demande, la place libre (disque moins la marge, borne de
/// l'espace de travail) moins les réservations des autres ; la réservation posée est ce qui
/// reste à écrire de ce qui est permis.
struct Grant<'a> {
    job: &'a Job,
    dir: &'a Path,
    ws: Option<&'a Workspace>,
    /// Plus haut permis : la place calculée au départ (les autres ne font que la réduire).
    ceiling: u64,
    /// Octets annoncés (longueur, estimation d'une copie) : réservés tant qu'ils ne sont pas
    /// écrits, si la place le permet.
    announced: u64,
    /// Dernière permission (octets en tout).
    allowed: AtomicU64,
}

impl Grant<'_> {
    /// Permission initiale (posée sous le verrou par l'appelant) : `reserved` octets.
    fn new<'a>(
        job: &'a Job,
        dir: &'a Path,
        ws: Option<&'a Workspace>,
        ceiling: u64,
        announced: u64,
        reserved: u64,
    ) -> Grant<'a> {
        job.entry.reserved.store(reserved, Ordering::SeqCst);
        Grant {
            job,
            dir,
            ws,
            ceiling,
            announced,
            allowed: AtomicU64::new(reserved),
        }
    }

    /// Octets permis en tout, `written` étant écrits et au moins `want` de plus demandés ; moins
    /// que `written` si la place est dépassée ([`permitted`]).
    fn grow(&self, written: u64, want: u64) -> u64 {
        let _room = self
            .job
            .downloads
            .room
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (free, ws_room) = room(self.dir, self.ws);
        let avail = cap_of(
            free,
            ws_room,
            self.job
                .downloads
                .reserved_by_others(self.job.entry.info().id),
        );
        let ask = want
            .max(GRANT_STEP)
            .max(self.announced.saturating_sub(written));
        // Dépassement possible seulement quand il ne reste rien.
        let over = if avail == 0 {
            overdraft(self.dir, self.ws)
        } else {
            0
        };
        let allowed = permitted(written, ask, avail, over, self.ceiling);
        self.job
            .entry
            .reserved
            .store(allowed.saturating_sub(written), Ordering::SeqCst);
        self.allowed.store(allowed, Ordering::SeqCst);
        allowed
    }

    /// Réservation suivie entre deux demandes : ce qui reste permis après `written` octets.
    fn written(&self, written: u64) {
        self.job.entry.reserved.store(
            self.allowed.load(Ordering::SeqCst).saturating_sub(written),
            Ordering::SeqCst,
        );
    }
}

impl CopyBudget for Grant<'_> {
    fn allow(&self, written: u64, want: u64) -> u64 {
        self.grow(written, want)
    }

    fn ceiling(&self) -> u64 {
        self.ceiling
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
        self.grant.written(received);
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
        let _room = job
            .downloads
            .room
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (free, ws_room) = room(&dir, ws);
        let cap = cap_of(
            free,
            ws_room,
            job.downloads.reserved_by_others(job.entry.info().id),
        );
        if let Some(l) = len
            && l > cap
        {
            return Outcome::Failed(no_space(l, cap));
        }
        let reserved = len.unwrap_or_else(|| GRANT_STEP.min(cap));
        Grant::new(job, &dir, ws, cap, len.unwrap_or(0), reserved)
    };
    let cap = grant.ceiling;
    let name = local_name(&job.url, disposition.as_deref(), None);
    let (part, mut file) = match create_unique(&dir, &format!("{name}.part")) {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(io_error(&e, (len.unwrap_or(1), 0))),
    };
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
    drop(file);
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
    let ext = sniff_ext(&part);
    if is_playlist(ext) {
        let _ = std::fs::remove_file(&part);
        // Genre tiré du contenu (jamais de l'URL) : l'interface propose l'ouverture directe, et
        // la copie locale pour HLS seulement.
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

/// Choix d'une copie HLS, vu par `ma-open`.
pub(crate) fn copy_choice(c: &HlsCopyChoice) -> CopyChoice {
    CopyChoice {
        variants: c.variants.clone(),
        audio: c.audio,
        iframe: c.iframe,
    }
}

/// Plan d'une copie HLS lu sur un fil auxiliaire, au plus [`PLAN_TIMEOUT`] (annulé au-delà).
fn plan_bounded(
    client: &Arc<HttpClient>,
    url: &Url,
    choice: CopyChoice,
    cancel: &Arc<AtomicBool>,
) -> Result<CopyPlan, ApiError> {
    let (tx, rx) = mpsc::channel();
    let (c, u, k) = (Arc::clone(client), url.clone(), Arc::clone(cancel));
    std::thread::Builder::new()
        .name("ma-download-plan".into())
        .spawn(move || {
            let _ = tx.send(plan_hls(&c, &u, &choice, &k));
        })
        .map_err(|_| ApiError::Internal {
            message: MsgRef::plain(messages::API_INTERNAL),
        })?;
    if let Ok(r) = rx.recv_timeout(PLAN_TIMEOUT) {
        return r.map_err(|e| copy_error(&e, 0));
    }
    cancel.store(true, Ordering::SeqCst);
    Err(net_error(&NetError {
        kind: NetErrorKind::Timeout,
        url: url.to_string(),
        detail: format!("plan de copie au-delà de {} s", PLAN_TIMEOUT.as_secs()),
        write: None,
    }))
}

/// `download_plan` : variantes proposées, estimation de `choice`, place disponible.
pub(crate) fn plan_view(
    downloads: &Downloads,
    client: &Arc<HttpClient>,
    url: &Url,
    choice: &HlsCopyChoice,
    target: &Target,
) -> Result<HlsCopyPlanView, ApiError> {
    let (dir, ws) = dest_dir(target)?;
    let cancel = Arc::new(AtomicBool::new(false));
    let plan = plan_bounded(client, url, copy_choice(choice), &cancel)?;
    let free_bytes = {
        let _room = downloads
            .room
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (free, ws_room) = room(&dir, ws);
        // Aucun téléchargement n'a l'identifiant 0 : toutes les réservations comptent.
        cap_of(free, ws_room, downloads.reserved_by_others(DownloadId(0)))
    };
    Ok(HlsCopyPlanView {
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
        free_bytes,
        live: plan.live,
        master_rewritten: Some(plan.manifest_rewritten()),
    })
}

/// Progression d'une copie HLS : réservation suivie à chaque bloc ([`Grant::written`]), émise
/// au plus 4 fois par seconde (appelée depuis les fils de la copie).
struct CopyMeter<'a> {
    job: &'a Job,
    grant: &'a Grant<'a>,
    /// Dernière émission : instant et octets.
    last: Mutex<(Instant, u64)>,
    latest: Mutex<Option<CopyProgress>>,
}

impl CopyMeter<'_> {
    fn update(&self, p: CopyProgress) {
        *self.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(p);
        // Place que le budget compte, jamais la progression affichée (fichiers sautés compris,
        // revue de sécurité S18).
        self.grant.written(p.occupied);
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

fn transfer_hls(job: &Job, choice: &CopyChoice) -> Outcome {
    let cancel = &*job.entry.cancel;
    let (dir, ws) = match dest_dir(&job.target) {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(e),
    };
    let plan = match plan_hls(&job.client, &job.url, choice, cancel) {
        Ok(p) => p,
        Err(CopyError::Net(e))
            if cancel.load(Ordering::SeqCst) || e.kind == NetErrorKind::Cancelled =>
        {
            return Outcome::Cancelled;
        }
        Err(e) => return Outcome::Failed(copy_error(&e, 0)),
    };
    // Place : l'estimation, calculée et réservée sous le verrou des téléchargements, avant
    // toute requête de segment ; la réservation grandit ensuite au fil des écritures (`Grant`,
    // budget de la copie).
    let estimate = plan.estimate_bytes;
    let grant = {
        let _room = job
            .downloads
            .room
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (free, ws_room) = room(&dir, ws);
        let cap = cap_of(
            free,
            ws_room,
            job.downloads.reserved_by_others(job.entry.info().id),
        );
        if estimate > cap {
            return Outcome::Failed(no_space(estimate, cap));
        }
        let reserved = estimate.max(GRANT_STEP).min(cap);
        Grant::new(job, &dir, ws, cap, estimate, reserved)
    };
    let files_total = u32::try_from(plan.items.len()).unwrap_or(u32::MAX);
    let info = job.entry.update(|i| {
        i.files_total = Some(files_total);
        i.total = (estimate > 0).then_some(estimate);
    });
    emit(&job.hub, info);
    let meter = CopyMeter {
        job,
        grant: &grant,
        last: Mutex::new((Instant::now(), 0)),
        latest: Mutex::new(None),
    };
    // Budget d'octets de la copie : la réservation sous le verrou (disque moins la marge,
    // borne de l'espace de travail, réservations des autres), qui grandit pendant la copie.
    let got = run_copy(
        &job.client,
        &plan,
        &dir,
        NET_CONNECTIONS,
        &grant,
        cancel,
        &|p| meter.update(p),
    );
    match got {
        Ok(out) => {
            let p = meter.latest();
            Outcome::Copied {
                path: out.manifest,
                bytes: p.map_or(0, |p| p.bytes),
                files: p.map_or(files_total, |p| p.files_done),
                missing: out.missing.iter().map(missing_resource).collect(),
                missing_more: out.missing_more,
            }
        }
        Err(CopyError::Net(e))
            if cancel.load(Ordering::SeqCst) || e.kind == NetErrorKind::Cancelled =>
        {
            Outcome::Cancelled
        }
        Err(e) => Outcome::Failed(copy_error(&e, estimate)),
    }
}

/// Échec d'un plan ou d'une copie HLS, en erreur de l'API (`estimate` : octets estimés).
fn copy_error(e: &CopyError, estimate: u64) -> ApiError {
    match e {
        CopyError::Net(e) => net_error(e),
        CopyError::Io(e) => io_error(e, (estimate.max(1), 0)),
        CopyError::NoSpace { written, limit } => {
            no_space(estimate.max(*written).max(limit.saturating_add(1)), *limit)
        }
        CopyError::ManifestBudget { cause, .. } => ApiError::Download {
            message: MsgRef::with(
                messages::DOWNLOAD_MANIFEST_BUDGET,
                vec![
                    ("playlists", ParamValue::UInt(MAX_MEDIA_PLAYLISTS as u64)),
                    ("text", ParamValue::UInt(MAX_MANIFEST_TEXT_BYTES)),
                    ("segments", ParamValue::UInt(MAX_MANIFEST_SEGMENTS)),
                    ("cause", ParamValue::Text(budget_cause(*cause).to_owned())),
                    (
                        "fewer",
                        ParamValue::Text(
                            if e.fewer_variants_help() { "yes" } else { "no" }.to_owned(),
                        ),
                    ),
                ],
            ),
        },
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
        BudgetCause::Plan => "plan",
        BudgetCause::Dirs => "dirs",
    }
}

/// Ressource absente, vue de l'API.
fn missing_resource(m: &Missing) -> MissingResource {
    let url = m.url.to_string();
    let cause = match &m.reason {
        MissingReason::Refused => MissingCause::Refused,
        MissingReason::Unreachable(k) => MissingCause::Unreachable {
            net: convert::net_failure(k, &url),
        },
        MissingReason::TooLarge { limit } => MissingCause::TooLarge { limit: *limit },
        MissingReason::NotMedia => MissingCause::NotMedia,
        MissingReason::NameCollision => MissingCause::NameCollision,
        MissingReason::Unwritable => MissingCause::Unwritable,
        MissingReason::Unreadable => MissingCause::Unreadable,
    };
    MissingResource { url, cause }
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

    /// Revue finale M-9 : « choisissez moins de variantes » seulement quand cela peut aider.
    #[test]
    fn manifest_budget_says_when_fewer_variants_help() {
        let fewer = |cause, master| {
            let e = copy_error(&CopyError::ManifestBudget { cause, master }, 0);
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
    fn cap_keeps_margin_and_others_reservations() {
        const MIB: u64 = 1 << 20;
        // Longueur connue ou non : la marge du disque vaut toujours.
        assert_eq!(cap_of(100 * MIB, u64::MAX, (0, 0)), 36 * MIB);
        assert_eq!(cap_of(10 * MIB, u64::MAX, (0, 0)), 0);
        // Réservations des autres : sur le disque, et sur la borne de l'espace.
        assert_eq!(cap_of(1000 * MIB, 8 * MIB, (5 * MIB, 5 * MIB)), 3 * MIB);
        assert_eq!(cap_of(1000 * MIB, 8 * MIB, (5 * MIB, 0)), 8 * MIB);
        assert_eq!(cap_of(100 * MIB, u64::MAX, (30 * MIB, 0)), 6 * MIB);
    }

    /// La permission passe sous les octets écrits dès que la place est dépassée (plafond du
    /// départ, ou place réduite depuis) ; à la limite exacte, elle les vaut.
    #[test]
    fn permission_drops_below_what_is_written_once_over() {
        assert_eq!(permitted(100, 50, 30, 0, 1000), 130);
        assert_eq!(permitted(100, 50, 80, 0, 1000), 150);
        assert_eq!(permitted(100, 50, 0, 0, 100), 100);
        assert_eq!(permitted(101, 50, 0, 0, 100), 100);
        assert_eq!(permitted(100, 50, 0, 1, 1000), 99);
        assert_eq!(permitted(100, 50, 0, 200, 1000), 0);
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
            assert_eq!(sniff_ext(&p), want);
            assert_eq!(is_playlist(sniff_ext(&p)), want.is_some());
        }
    }
}
