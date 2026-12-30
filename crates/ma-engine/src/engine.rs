//! Façade du moteur (spec §3.1) : `Engine` tient l'espace de travail, les réglages, le canal
//! d'événements, l'ordonnanceur et **une session au plus**, celle du fichier courant.
//!
//! - **Ouverture** (`Engine::open`) : la session précédente est fermée, une nouvelle est créée
//!   (`Opening`, identifiant jamais réutilisé) et rendue aussitôt ; un fil `ma-session` la suit :
//!   - extension connue ([`KNOWN_EXTENSIONS`]), associée dans `formats.extensions`, ou format
//!     donné : `Opener::start_as` sur un fil `ma-open`, attendu par tranches de
//!     [`OPEN_SLICE`] ; puis `Ready` (tâche `Index` créée) ou `Failed` (erreur typée) ;
//!   - sinon : tête lue et détectée sur ce fil, puis `NeedsFormat` avec le format reconnu, sans
//!     rien ouvrir. `open(chemin, Some(format))` sur une extension inconnue mémorise l'association
//!     une fois le fichier ouvert (sauf `remember` faux de la requête `open`). Une association
//!     des réglages prime sur la détection, même pour une extension connue : une association
//!     périmée (`bin = "h264"` écrite à la main) force donc ce format ; le moteur ne mémorise
//!     que les extensions inconnues.
//!
//!   Aucune méthode de `Engine` n'attend ce fil ; une session fermée pendant l'ouverture
//!   l'abandonne (le fil `ma-open` n'est jamais attendu).
//! - **Fermeture** (`Engine::close`, et toute ouverture) : `Closed` émis, tâches de la session
//!   annulées (`Scheduler::close_session`), puis le média est confié au fil `ma-reaper`, qui
//!   arrête le fil `ma-frames` de la session sur un fil court dédié, attendu au plus
//!   [`FRAMES_STOP`] (un décodeur pendu ne retient jamais la fermeture du média, ni celles qui
//!   suivent), puis attend au plus [`RETIRE_WAIT`] l'arrêt des tâches de fond de la session avant
//!   de le fermer
//!   (`MediaFile::close`, qui supprime la base) : aucune tâche ne voit son index annulé ou sa base
//!   supprimée comme un échec (une tâche annulée finit d'ailleurs toujours `Cancelled`,
//!   `sched.rs`). Les requêtes en cours ne sont pas attendues : la suppression de la base les
//!   interrompt. Les échecs de suppression remontent en `lifecycle-remove-failed`. Fermer
//!   explicitement une session `Failed` la passe à `Closed` et efface son erreur de `session()`
//!   (l'événement `Failed` l'a portée) ; sans fermeture, elle reste lisible jusqu'à l'ouverture
//!   suivante.
//! - **Réponses** : toute méthode qui prend une session vérifie qu'elle est la session courante
//!   et ouverte, avant **et après** son travail : une réponse obtenue pendant un changement de
//!   fichier est remplacée par `SessionClosed`, jamais rendue pour un autre fichier.
//!
//! Verrous, dans cet ordre : moteur (session courante), session, ordonnanceur, canal ; le journal
//! du cycle de vie ne prend que le canal. Réglages : la valeur courante
//! (`SettingsStore::current`) se prend sous la session (langue lue par `Core::sync_search`), et
//! prend la file de l'écrivain (`Writer::state`) ; le puits du fil `ma-settings` est appelé sous
//! son verrou (`Writer::sink`), puis prend le journal, puis le canal.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ma_core::AuSource;
use ma_decode::DecoderFactory;
#[cfg(feature = "test-hooks")]
use ma_decode::{NavStats, Readiness};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::ManifestKind;
use ma_open::ott::copy::names::CopyName;
use ma_open::ott::copy::open::{CopyResolver, Found, LocalCopy, find};
use ma_open::ott::{
    DashClock, DashIndexes, NetResolver, OttManifest, SystemClock, VariantInput, VariantRef,
    manifest_media, open_dash_manifest, open_dash_manifest_bytes, open_manifest,
    reconstruct_variant,
};
use ma_open::{
    BackgroundReader, Input, Launch, Location, MediaFile, OpenError, OpenOptions, OpenStatus,
    Opener, ReadIf, Registry, Resolver,
};
use ma_store::{
    CleanupReport, ReadLane, StoreOptions, Workspace, default_work_dir, shared_workspace,
};
use ma_tr101290::AnalysisOptions;

use crate::api::{
    Alignment, Analyses, AnalysisKind, AnalysisStatus, Answer, ApiError, BitrateSeries,
    BitrateStats, DecodeModeName, DiagnosticExport, Event, ExportDiagnostic, ExportFormat,
    ExportReport, ExportView, ExportedView, FormatChoice, FrameData, FrameDescriptor, FramePixels,
    FrameRef, FrameRequest, FrameTicket, FramesWindow, GotoFrame, IndexInfo, JobId, JobKind,
    JobResult, JobStep, Jobs, Lifecycle, Locale, MsgRef, NavMode, NavTargets, NotReadyReason,
    PcrInfo, Priority, Reply, ReportCounts, ReportExport, ReportFilter, ReportFrom, ReportGroups,
    ReportOfFrame, ReportPage, RequestField, SeqStats, Session as ApiSession, SessionId,
    SessionState, Settings, StartedAnalyses, Structure, SyntaxFrame, Thumbnails, TimingJob,
    TrDashboard, TrHistogram, TrIndicatorCode, UnsupportedReason, ViewExport,
};
use crate::api::{AnalysisRef, RunState, VideoSequences, VideoSheet};
use crate::api::{BoxBytes, BoxDetail, BoxPage, BoxScopeRef, Mp4Summary};
use crate::api::{
    BoxGroups, BoxLocation, BoxMap, BoxSearchPage, BoxTarget, FragmentTimeline, Interleave,
};
use crate::api::{
    DashCopyChoiceView, DashCopyPlanView, DownloadDest, DownloadId, DownloadInfo, DownloadRequest,
    HlsCopyChoice, HlsCopyPlanView,
};
use crate::api::{PictureTiming, SeriesQuery, TimingSeries, TimingView};
use crate::convert;
use crate::download::{self, Downloads};
use crate::events::{EventHub, EventReceiver};
use crate::export;
use crate::fluent::Renderer;
use crate::frames::{self, MAX_WINDOW};
use crate::gate::NavGate;
use crate::hooks::{
    DecodeModeHook, ExportHook, OffsetReadHook, RebuildHook, RegistryFactory, StoreOptionsHook,
    TestHooks, TrackHook,
};
use crate::image::{self, Chore, Frames, MAX_THUMBNAILS};
use crate::lifecycle::{self, Journal};
use crate::manifest_state::{ControlEnd, ManifestState};
use crate::messages;
use crate::ott::{self, OttCtx};
use crate::ott_dash::DashState;
use crate::query::QUERY_BUDGET;
use crate::report;
use crate::sched::{JobCtx, JobSpec, SHUTDOWN_TIMEOUT, Scheduler};
use crate::search;
use crate::session::{self, Session};
use crate::settings::{SettingsStore, config_dir_from, normalize_extension};
use crate::sheet;
use crate::structure;
use crate::syntax;
use crate::timing;
use crate::transport::{self, TRACK_SLICE};

/// Horloge de la copie locale d'un direct : l'heure où elle a été faite.
struct CopyClock(ma_open::ott::MpdTime);

impl DashClock for CopyClock {
    fn now(&self) -> ma_open::ott::MpdTime {
        self.0
    }
}

/// Extensions ouvertes sans demander le format (détection par le contenu).
pub const KNOWN_EXTENSIONS: &[&str] = &[
    "ts", "m2ts", "mts", "tts", "trp", "h264", "264", "avc", "h265", "265", "hevc", "m2v", "mpv",
    "es", "bin", "m3u8", "m3u", "mp4", "m4v", "m4a", "mov", "m4s", "cmfv", "cmfa",
];
/// Tranche d'attente de l'ouverture par le fil `ma-session` (la fermeture est vue entre deux).
pub const OPEN_SLICE: Duration = Duration::from_millis(100);
/// Attente au plus, par `ma-reaper`, de l'arrêt des tâches d'une session fermée avant la
/// suppression de sa base (délai d'annulation de PERF.JOB.01).
pub const RETIRE_WAIT: Duration = Duration::from_millis(500);
/// Attente au plus, par `ma-reaper`, de l'arrêt du fil `ma-frames` d'une session fermée (fait
/// sur un fil court dédié) avant la fermeture de son média : un décodeur pendu ne la retient
/// jamais plus longtemps.
pub const FRAMES_STOP: Duration = Duration::from_millis(500);
/// Période de relevé de l'avancement de l'indexation (et de l'annulation de sa tâche).
const INDEX_POLL: Duration = Duration::from_millis(50);
/// Attente au plus de la fin du fil `ma-reaper` à l'arrêt du moteur.
const REAPER_STOP: Duration = Duration::from_millis(500);
/// Attente au plus de l'arrêt des téléchargements (annulés) à l'arrêt du moteur.
const DOWNLOADS_STOP: Duration = Duration::from_millis(500);
/// Attente au plus de la dernière écriture des réglages à la fermeture du moteur.
const SETTINGS_STOP: Duration = Duration::from_secs(2);

/// Options de démarrage du moteur.
pub struct EngineOptions {
    /// `None` : `config_dir_from` de l'environnement (`XDG_CONFIG_HOME`, `HOME`).
    pub config_dir: Option<PathBuf>,
    /// `None` : espace partagé (`shared_workspace`).
    pub workspace: Option<Arc<Workspace>>,
    /// Fabrique de décodeurs (le moteur ne dépend pas de `ma-ffmpeg`).
    pub decoders: Arc<dyn DecoderFactory>,
    pub resolver: Arc<dyn Resolver>,
    /// Crochets de test (pré-vol F4) ; `TestHooks::default()` en production.
    #[doc(hidden)]
    pub test: TestHooks,
    /// Dossier Téléchargements (`NET.DL.01`, destination `downloads`). `None` :
    /// `ma_net::download::user_downloads_dir` de `HOME` et `XDG_CONFIG_HOME`, lus au démarrage
    /// (comme `config_dir`) ; `Some(d)` : `d` tel quel (tests).
    pub downloads_dir: Option<PathBuf>,
    /// Versions écrites dans l'export de diagnostic.
    pub versions: Versions,
}

/// Versions données par le binaire (le moteur ne dépend pas de `ma-ffmpeg`) ; vides : inconnues, et
/// dites telles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Versions {
    pub app: String,
    pub ffmpeg: String,
}

/// Échec du démarrage.
#[derive(Debug, Clone, PartialEq)]
pub enum StartError {
    /// Espace de travail indisponible (`ApiError::Workspace`, avec son message).
    Workspace(ApiError),
    /// Ni `XDG_CONFIG_HOME` ni `HOME` : aucun dossier pour les réglages.
    ConfigDirMissing,
    /// Fil du moteur impossible à créer (`ApiError::Internal`).
    Internal(ApiError),
}

fn internal() -> ApiError {
    ApiError::Internal {
        message: MsgRef::plain(messages::API_INTERNAL),
    }
}

/// Fil `ma-reaper` : ferme et lâche les objets des sessions fermées, dans l'ordre.
struct Reaper {
    tx: Mutex<Option<mpsc::Sender<Chore>>>,
    /// Déconnecté à la sortie du fil.
    exited: Mutex<Option<mpsc::Receiver<()>>>,
    thread: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Reaper {
    fn start() -> std::io::Result<Reaper> {
        let (tx, rx) = mpsc::channel::<Chore>();
        let (alive, exited) = mpsc::channel::<()>();
        let handle = thread::Builder::new()
            .name("ma-reaper".into())
            .spawn(move || {
                let _alive = alive;
                for chore in rx {
                    // Un objet qui panique en se fermant n'arrête pas le fil.
                    let _ = catch_unwind(AssertUnwindSafe(chore));
                }
            })?;
        Ok(Reaper {
            tx: Mutex::new(Some(tx)),
            exited: Mutex::new(Some(exited)),
            thread: Mutex::new(Some(handle)),
        })
    }

    /// Confie `chore` au fil ; fil arrêté (arrêt du moteur) : fait sur place.
    fn give(&self, chore: Chore) {
        let tx = self.tx.lock().unwrap_or_else(PoisonError::into_inner);
        let refused = match tx.as_ref() {
            Some(tx) => tx.send(chore).err().map(|e| e.0),
            None => Some(chore),
        };
        drop(tx);
        if let Some(chore) = refused {
            chore();
        }
    }

    /// Laisse le fil finir ce qu'il a reçu, en l'attendant au plus `timeout` (sinon détaché).
    fn stop(&self, timeout: Duration) {
        drop(
            self.tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let exited = self
            .exited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let done = exited.is_none_or(|rx| {
            matches!(
                rx.recv_timeout(timeout),
                Err(mpsc::RecvTimeoutError::Disconnected)
            )
        });
        let handle = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(h) = handle
            && done
        {
            let _ = h.join();
        }
    }
}

/// Lance `chore` sur un fil court dédié nommé `name` ; rend de quoi attendre sa fin
/// ([`finished_within`]). Fil impossible à créer : `chore` est lâché sur place sans être fait
/// (ses objets, lâchés, s'arrêtent d'eux-mêmes : `Frames` envoie `Stop`, un service d'images
/// joint son fil), et rien n'est à attendre.
fn spawn_chore(name: &str, chore: Chore) -> Option<mpsc::Receiver<()>> {
    let (done, finished) = mpsc::channel::<()>();
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _done = done;
            // Un objet qui panique en se fermant ne fait que finir le fil.
            let _ = catch_unwind(AssertUnwindSafe(chore));
        })
        .ok()
        .map(|_| finished)
}

/// Attend au plus `timeout` la fin d'un travail lancé par [`spawn_chore`] ; au-delà, son fil
/// reste détaché. Rend `true` s'il a fini.
fn finished_within(finished: Option<mpsc::Receiver<()>>, timeout: Duration) -> bool {
    finished.is_none_or(|rx| {
        matches!(
            rx.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        )
    })
}

/// Même dossier : chemins résolus (liens, `..`) quand ils existent tous deux, sinon comparés par
/// composants (`/a/b/` vaut `/a/b`).
fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// Ce que partagent la façade, les fils `ma-session`, `ma-reaper` et `ma-launch` (et le lancement
/// des analyses, `launch.rs`).
pub(crate) struct Core {
    pub(crate) sched: Scheduler,
    pub(crate) hub: Arc<EventHub>,
    journal: Arc<Journal>,
    pub(crate) settings: SettingsStore,
    gate: Arc<NavGate>,
    /// Espace de travail du démarrage (dossier par défaut), gardé toute la vie du moteur.
    workspace: Arc<Workspace>,
    /// Espace ouvert pour `logs.work_dir` (dossier demandé, espace) quand il diffère du dossier
    /// par défaut : ouvert à la première ouverture de fichier qui le demande, réutilisé tant que
    /// le réglage ne change pas, lâché (verrou d'instance rendu quand ses bases sont fermées)
    /// quand il change. Tenu seulement par les fils `ma-session`.
    custom_workspace: Mutex<Option<(PathBuf, Arc<Workspace>)>>,
    /// Dossier par défaut demandé (`default_work_dir`) quand l'espace du démarrage est l'espace
    /// partagé : son dossier effectif peut en différer (repli sur `/var/tmp`).
    default_dir: Option<PathBuf>,
    resolver: Arc<dyn Resolver>,
    decoders: Arc<dyn DecoderFactory>,
    /// Compteur des tickets d'image, jamais réutilisés.
    frame_tickets: Arc<AtomicU64>,
    registry: Option<RegistryFactory>,
    store_options: Option<StoreOptionsHook>,
    /// Crochet de test : mode lu par la décision de lancement (`TestHooks::decode_mode`).
    pub(crate) decode_mode: Option<DecodeModeHook>,
    /// Crochet de test : barrière du suivi des analyses (`TestHooks::tracking_stopped`).
    pub(crate) tracking_stopped: Option<TrackHook>,
    /// `TestHooks::serial_analyses`.
    pub(crate) serial_analyses: bool,
    /// `TestHooks::timing_step`.
    pub(crate) timing_step: Option<TrackHook>,
    /// `TestHooks::buffers_step`.
    pub(crate) buffers_step: Option<TrackHook>,
    /// Crochet de test : avant chaque reconstruction de la recherche (`TestHooks::search_rebuild`).
    pub(crate) search_rebuild: Option<RebuildHook>,
    /// Crochet de test : points du parcours d'un export (`TestHooks::export_point`).
    pub(crate) export_point: Option<ExportHook>,
    /// Crochet de test : lecture des jeux de `syntax_frame` (`TestHooks::offset_read`).
    offset_read: Option<OffsetReadHook>,
    /// Crochet de test : dossier de repli des espaces de `logs.work_dir`
    /// (`TestHooks::fallback_dir`).
    fallback_dir: Option<PathBuf>,
    /// Horloge des directs DASH.
    dash_clock: Arc<dyn DashClock>,
    /// Crochet de test : test « réseau » des dossiers de `logs.work_dir` (`TestHooks::is_remote`).
    is_remote: Option<crate::hooks::RemoteHook>,
    /// Téléchargements (`NET.DL.01`).
    downloads: Arc<Downloads>,
    /// Dossier Téléchargements de l'utilisateur, résolu au démarrage (`None` : indéterminé).
    user_downloads: Option<PathBuf>,
    versions: Versions,
    /// Crochet de banc : capacité du cache du navigateur (`TestHooks::nav_cache_frames`).
    #[cfg(feature = "bench")]
    nav_cache_frames: Option<usize>,
    /// Crochet de banc : contrôles déclaré/mesuré coupés (`TestHooks::no_declared`).
    #[cfg(feature = "bench")]
    no_declared: bool,
    reaper: Reaper,
}

/// Suite d'une ouverture, décidée sur le fil appelant.
enum Plan {
    /// Ouvrir (format imposé, sinon détecté) ; mémoriser l'association si `remember`.
    Open {
        forced: Option<FormatChoice>,
        remember: Option<String>,
    },
    /// Extension inconnue : détecter et demander le format.
    Ask,
}

impl Core {
    fn plan(&self, path: &Path, format: Option<FormatChoice>, remember: bool) -> Plan {
        // Rangée comme les clés de `formats.extensions` (même règle que leur écriture).
        let ext = path
            .extension()
            .map(|e| normalize_extension(&e.to_string_lossy()))
            .unwrap_or_default();
        let known = KNOWN_EXTENSIONS.contains(&ext.as_str());
        let associated = self.settings.get().formats.extensions.get(&ext).copied();
        match (format, associated) {
            (Some(f), _) => Plan::Open {
                forced: Some(f),
                remember: (remember && !ext.is_empty() && !known && associated != Some(f))
                    .then_some(ext),
            },
            (None, Some(f)) => Plan::Open {
                forced: Some(f),
                remember: None,
            },
            (None, None) if known => Plan::Open {
                forced: None,
                remember: None,
            },
            (None, None) => Plan::Ask,
        }
    }

    /// Registre d'une ouverture : analyses toutes à la demande (jamais greffées sur
    /// l'indexation), réglages TR courants, tolérance des débits MP4 (`mp4`) lue à chaque
    /// ouverture, passes de fond derrière la barrière de navigation.
    fn registry(&self) -> Registry {
        let gate = Arc::clone(&self.gate);
        let wrap: BackgroundReader = Arc::new(move |r| gate.wrap(r));
        let settings = self.settings.get();
        #[cfg_attr(not(feature = "bench"), allow(unused_mut))]
        let mut declared = crate::settings::declared_options(&settings);
        #[cfg(feature = "bench")]
        if self.no_declared {
            declared.enabled = false;
        }
        let o = OpenOptions {
            analysis: AnalysisOptions {
                config: settings.tr101290.to_config(),
                tr: Launch::OnDemand,
                bitrate: Launch::OnDemand,
                ..AnalysisOptions::default()
            },
            syntax: Launch::OnDemand,
            background_reader: Some(wrap),
            declared,
        };
        match &self.registry {
            Some(make) => make(o),
            None => Registry::mvp_opts(o),
        }
    }

    /// Options de la base d'une session : sourdine des réglages (0 : aucune), rendu de la
    /// recherche dans la langue `locale`, puis le crochet.
    fn store_options(&self, locale: Locale) -> StoreOptions {
        let mute = self.settings.get().report.mute_after;
        let mut o = StoreOptions {
            mute_after: (mute != 0).then_some(mute),
            renderer: Some(Arc::new(Renderer::new(locale))),
            ..StoreOptions::default()
        };
        if let Some(hook) = &self.store_options {
            hook(&mut o);
        }
        o
    }

    /// Espace de travail d'une ouverture (SET.LOG.01), lu sur le fil `ma-session`, jamais par
    /// `set_settings` : `logs.work_dir` absent, vide, égal (après résolution des liens et des
    /// `..`) au dossier de l'espace du démarrage ou au dossier par défaut demandé (repli sur
    /// `/var/tmp` d'un dossier par défaut distant) ⇒ l'espace du démarrage, et l'espace
    /// personnalisé précédent est lâché ; sinon l'espace de ce dossier, ouvert à la première
    /// demande (nettoyage des instances mortes, messages au journal du cycle de vie) puis
    /// réutilisé. Un dossier dont l'espace s'ouvre en fait sur celui du démarrage (même repli)
    /// rend l'espace du démarrage : jamais deux verrous d'instance sur un même dossier. Un
    /// nouveau dossier remplace le précédent : celui-ci ne reçoit plus aucune base, celles déjà
    /// ouvertes y restent jusqu'à leur fermeture.
    ///
    /// # Errors
    /// `ApiError::Workspace` : dossier relatif ou inutilisable (voir `Workspace::open`).
    fn session_workspace(&self) -> Result<Arc<Workspace>, ApiError> {
        let wanted = self
            .settings
            .get()
            .logs
            .and_then(|l| l.work_dir)
            .filter(|d| !d.is_empty())
            .map(PathBuf::from);
        if wanted.as_ref().is_some_and(|d| !d.is_absolute()) {
            let e = std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "dossier de travail relatif",
            );
            return Err(convert::workspace_error(&ma_store::StoreError::Io(e)));
        }
        let mut custom = self
            .custom_workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let is_default = |d: &Path| {
            same_dir(d, self.workspace.dir())
                || self.default_dir.as_deref().is_some_and(|r| same_dir(d, r))
        };
        let dir = match wanted {
            Some(d) if !is_default(&d) => d,
            _ => {
                // Lâché hors du verrou : son `Drop` touche au système de fichiers.
                let old = custom.take();
                drop(custom);
                drop(old);
                return Ok(Arc::clone(&self.workspace));
            }
        };
        if let Some((d, ws)) = &*custom
            && same_dir(d, &dir)
        {
            return Ok(Arc::clone(ws));
        }
        let remote = |p: &Path| {
            self.is_remote
                .as_ref()
                .map_or_else(|| ma_store::path_is_on_remote_fs(p), |h| h(p))
        };
        let opened = match &self.fallback_dir {
            Some(fb) => Workspace::open_with_fs(&dir, &remote, fb),
            None => Workspace::open(&dir),
        };
        let (ws, report) = opened.map_err(|e| convert::workspace_error(&e))?;
        let on_startup = same_dir(ws.dir(), self.workspace.dir());
        // Retombé sur le dossier de l'espace du démarrage (repli) : son nettoyage a déjà été
        // rapporté au démarrage ; seuls les messages de l'ouverture (repli) sont ajoutés.
        let messages = lifecycle::startup(&ws, (!on_startup).then_some(&report));
        let ws = if on_startup {
            // Ouvert sur le dossier de l'espace du démarrage (repli) : second verrou rendu.
            drop(ws);
            Arc::clone(&self.workspace)
        } else {
            Arc::new(ws)
        };
        let old = custom.replace((dir, Arc::clone(&ws)));
        drop(custom);
        drop(old);
        self.journal.push_all(messages);
        self.apply_workspace_max();
        Ok(ws)
    }

    /// Fil `ma-session` : suit l'ouverture de `session` jusqu'à `NeedsFormat`, `Ready` ou
    /// `Failed`, ou jusqu'à sa fermeture.
    fn follow(self: &Arc<Self>, session: &Arc<Session>, plan: Plan) {
        // Sur ce fil, et avant toute lecture : un partage peut ne pas répondre.
        session.identify();
        let registry = Arc::new(self.registry());
        // Manifeste (HLS, tête `#EXTM3U` ; DASH, racine `MPD`) : session de manifeste, jamais par
        // l'ouvreur de fichiers (H4).
        let forced_none = matches!(plan, Plan::Ask | Plan::Open { forced: None, .. });
        if forced_none {
            let loc = Location::File(session.path.clone());
            match sniff(&self.resolver, &loc) {
                Ok(found @ (Sniffed::Hls | Sniffed::Mpd(_))) => {
                    // Manifeste d'une copie locale : la table le remplace par celui d'origine.
                    let origin = match find(&session.path) {
                        Ok(Found::Ordinary) => Origin::Local,
                        Ok(Found::Copy(copy)) => Origin::Copy(copy),
                        Err(e) => return self.fail(session, convert::open_error(&e)),
                    };
                    let mpd = match found {
                        Sniffed::Mpd(read) => Some(read),
                        _ => None,
                    };
                    return self.follow_manifest(session, &loc, &origin, mpd);
                }
                Err(SniffError::Mpd(e)) => return self.fail(session, convert::open_error(&e)),
                // Illisible : l'ouvreur dit pourquoi.
                Ok(Sniffed::Other) | Err(SniffError::Io(_)) => {}
            }
        }
        match plan {
            Plan::Ask => self.ask(session, &registry),
            Plan::Open { forced, remember } => {
                // Langue notée avant la création de la base : un changement de langue pendant
                // l'ouverture est rattrapé une fois le fichier ouvert (`sync_search`).
                let workspace = match self.session_workspace() {
                    Ok(ws) => ws,
                    Err(e) => return self.fail(session, e),
                };
                let locale = self.settings.get().ui.language.locale();
                session.lock().search.created(locale);
                let opener = Opener::new(
                    registry,
                    workspace,
                    Arc::clone(&self.resolver),
                    self.store_options(locale),
                );
                let task = opener.start_as(
                    Location::File(session.path.clone()),
                    forced.map(convert::forced),
                );
                loop {
                    if session.is_closed() {
                        // La tâche lâchée abandonne l'ouverture sans attendre son fil.
                        return;
                    }
                    if task.wait(OPEN_SLICE) != OpenStatus::Opening {
                        break;
                    }
                }
                match task.take_ready() {
                    Some(Ok(media)) => {
                        let remember = remember.zip(forced);
                        self.ready(session, media, remember);
                    }
                    Some(Err(e)) => self.fail(session, convert::open_error(&e)),
                    None => self.fail(session, internal()),
                }
            }
        }
    }

    fn fail(&self, session: &Session, error: ApiError) {
        let mut d = session.lock();
        session.set_state(&mut d, &self.hub, SessionState::Failed, Some(error));
    }

    /// Extension inconnue : tête lue et détectée, rien n'est ouvert.
    fn ask(&self, session: &Session, registry: &Registry) {
        let input = Input::open(
            Location::File(session.path.clone()),
            Arc::clone(&self.resolver),
        );
        let mut d = session.lock();
        if d.state == SessionState::Closed {
            return;
        }
        match input {
            Ok(input) => {
                d.suggested = registry
                    .detect(&input.head)
                    .and_then(|(_, kind)| convert::suggested(kind));
                session.set_state(&mut d, &self.hub, SessionState::NeedsFormat, None);
            }
            Err(e) => {
                session.set_state(
                    &mut d,
                    &self.hub,
                    SessionState::Failed,
                    Some(convert::open_error(&e)),
                );
            }
        }
    }

    /// Fichier ouvert : association mémorisée, session `Ready`, tâche `Index` créée. Une session
    /// fermée entre-temps ferme le média.
    fn ready(
        self: &Arc<Self>,
        session: &Arc<Session>,
        media: Arc<dyn MediaFile>,
        remember: Option<(String, FormatChoice)>,
    ) {
        // Déjà satisfaite (l'ouverture l'a attendue) : ne bloque pas. Elle échoue pourtant si
        // l'indexation a échoué depuis (fil fini sans index complet) : ce n'est pas un échec de
        // l'ouverture, des images sont publiées ; la tâche `Index` rapporte l'erreur
        // (`Failed`), et la piste montrée est la première qui a des images.
        let video = media.wait_first_frame().ok().or_else(|| {
            media
                .videos()
                .into_iter()
                .find(|t| media.index_source(t.id).is_some_and(|s| !s.is_empty()))
                .map(|t| t.id)
        });
        if session.is_closed() {
            self.close_media(media.as_ref());
            return;
        }
        // Écriture du fichier de réglages hors de tout verrou de session.
        if let Some((ext, format)) = remember {
            self.remember(&ext, format);
        }
        let mut d = session.lock();
        if d.state == SessionState::Closed {
            drop(d);
            self.close_media(media.as_ref());
            return;
        }
        d.media = Some(Arc::clone(&media));
        d.video = video;
        session.set_state(&mut d, &self.hub, SessionState::Ready, None);
        let spec = JobSpec {
            session: session.id,
            kind: JobKind::Index,
            priority: Priority::Background,
            // L'indexation a déjà son fil (lancée par l'ouverture) : la tâche la suit et
            // l'annule, elle n'occupe pas le créneau des passes de fond.
            file_pass: false,
            replaces: None,
            waits_for_index: false,
        };
        // Langue changée pendant l'ouverture : l'index de recherche est reconstruit.
        self.sync_search(session, &mut d, &media);
        let work = index_work(Arc::downgrade(self), Arc::clone(session), media);
        d.index_job = Some(self.sched.submit(spec, work));
    }

    /// Langue des réglages peut-être changée : l'index de recherche de la session ouverte est
    /// reconstruit s'il n'est pas (ou ne va pas être) dans cette langue.
    pub(crate) fn language_changed(self: &Arc<Self>, session: &Arc<Session>) {
        let Some(media) = session.media() else {
            return;
        };
        let mut d = session.lock();
        self.sync_search(session, &mut d, &media);
    }

    /// Demande l'index de recherche de `session` dans la langue des réglages ; soumet la tâche
    /// de fond `SearchRebuild` s'il en faut une (`search.rs`).
    fn sync_search(
        self: &Arc<Self>,
        session: &Arc<Session>,
        d: &mut session::Data,
        media: &Arc<dyn MediaFile>,
    ) {
        let locale = self.settings.get().ui.language.locale();
        if d.state == SessionState::Closed {
            return;
        }
        let Some(token) = d.search.request(locale) else {
            return;
        };
        let spec = JobSpec {
            session: session.id,
            kind: JobKind::SearchRebuild,
            priority: Priority::Background,
            file_pass: false,
            replaces: None,
            waits_for_index: false,
        };
        let work = search::worker(
            Arc::downgrade(self),
            Arc::clone(session),
            Arc::clone(media.store()),
            token,
        );
        // À la suite de la précédente : `jobs()` n'en voit jamais deux en vie (`search.rs`).
        let job = self.sched.submit_after(spec, d.search.last_job(), work);
        d.search.submitted(job);
    }

    /// Message du journal.
    pub(crate) fn log(&self, m: crate::api::LifecycleMessage) {
        self.journal.push(m);
    }

    /// Mémorise `ext → format` (rangée par [`normalize_extension`]) ; les messages de l'écriture
    /// vont au journal.
    fn remember(&self, ext: &str, format: FormatChoice) {
        let ext = normalize_extension(ext);
        if ext.is_empty() {
            return;
        }
        // Lue et écrite sous le verrou des écritures : un `set_settings` concurrent n'est pas
        // écrasé par une valeur lue avant lui.
        let (_, messages) = self.settings.update(|s| {
            s.formats.extensions.insert(ext, format);
        });
        self.journal.push_all(messages);
    }

    /// Ferme le média (sans rien attendre) et signale les fichiers que la suppression a laissés.
    fn close_media(&self, media: &dyn MediaFile) {
        media.close();
        let failures = media.store().remove_failures();
        if failures > 0 {
            self.journal.push(lifecycle::remove_failed(failures));
        }
    }

    /// Fermeture d'une session déjà passée à `Closed` : tâches annulées et oubliées ; sur
    /// `ma-reaper`, fil `ma-frames` arrêté (son service d'images lâché) sur un fil court dédié
    /// attendu au plus [`FRAMES_STOP`] (un décodeur pendu ne retient pas la suite), puis média
    /// fermé une fois les tâches de fond arrêtées (au plus [`RETIRE_WAIT`]).
    fn retire(
        self: &Arc<Self>,
        id: SessionId,
        media: Option<Arc<dyn MediaFile>>,
        frames: Option<Arc<Frames>>,
    ) {
        self.sched.close_session(id);
        if media.is_none() && frames.is_none() {
            return;
        }
        let core = Arc::clone(self);
        self.reaper.give(Box::new(move || {
            if let Some(frames) = frames {
                let stop = spawn_chore("ma-frames-stop", Box::new(move || frames.stop()));
                finished_within(stop, FRAMES_STOP);
            }
            if let Some(media) = media {
                core.sched.wait_session(id, RETIRE_WAIT);
                core.close_media(media.as_ref());
            }
        }));
    }

    /// Ce que reçoit le fil `ma-frames` de `session` (le cœur et la session n'y sont tenus que
    /// faiblement).
    fn frames_env(self: &Arc<Self>, session: &Arc<Session>) -> image::Env {
        let settings = Arc::downgrade(self);
        let launcher = (Arc::downgrade(self), Arc::downgrade(session));
        image::Env {
            hub: Arc::clone(&self.hub),
            decoders: Arc::clone(&self.decoders),
            tickets: Arc::clone(&self.frame_tickets),
            video: Box::new(move || {
                settings
                    .upgrade()
                    .map(|c| c.settings.get().video)
                    .unwrap_or_default()
            }),
            // Jamais sur `ma-reaper` : un service au décodeur pendu ne retient pas la fermeture
            // des médias qui suit.
            retire: Box::new(|chore: Chore| drop(spawn_chore("ma-svc-drop", chore))),
            mode_changed: Box::new(move || {
                if let (Some(core), Some(session)) = (launcher.0.upgrade(), launcher.1.upgrade()) {
                    core.decide(&session);
                }
            }),
            log: Arc::clone(&session.decode_log),
            #[cfg(feature = "bench")]
            nav_cache_frames: self.nav_cache_frames,
        }
    }
}

/// Piste `video` décodable : une variante chiffrée (index sans AU lisibles) est refusée
/// (`Unsupported { Encrypted }`, M8a).
pub(crate) fn decodable(media: &dyn MediaFile, video: u32) -> Result<(), ApiError> {
    if media.source(video).is_none() && media.index_source(video).is_some() {
        return Err(convert::unsupported(
            crate::api::UnsupportedReason::Encrypted,
        ));
    }
    Ok(())
}

/// D'où viennent les ressources d'un manifeste ouvert.
#[derive(Clone)]
enum Origin {
    /// Manifeste local ordinaire : fichiers, et HTTP(S).
    Local,
    /// Manifeste distant : HTTP(S) seulement (décision 11).
    Remote,
    /// Copie locale : sa table dit où est chaque adresse.
    Copy(Arc<LocalCopy>),
}

impl Origin {
    /// Origine du manifeste `m`, déjà ouvert.
    fn of(m: &OttManifest) -> Origin {
        match (m.copy(), &m.location) {
            (Some(copy), _) => Origin::Copy(Arc::clone(copy)),
            (None, Location::Url(u)) if u.scheme() != "file" => Origin::Remote,
            _ => Origin::Local,
        }
    }

    /// Celle de la variante `which` : une playlist lue en HTTP(S) sous un maître local ne désigne
    /// que du HTTP(S). Les adresses d'une copie, elles, passent toutes par sa table.
    fn variant(self, m: &OttManifest, which: Option<VariantRef>) -> Origin {
        match self {
            Origin::Local if which.is_some_and(|w| cites_web(m, w)) => Origin::Remote,
            origin => origin,
        }
    }
}

/// La playlist de `which` est lue en HTTP(S) : ce qu'elle cite l'est aussi (décision 11).
fn cites_web(m: &OttManifest, which: VariantRef) -> bool {
    if m.dash().is_some() {
        return false;
    }
    let uri = match which {
        VariantRef::Variant(v) => m.variants.get(v as usize).map(|v| v.uri.as_str()),
        VariantRef::Rendition(r) => m.renditions.get(r as usize).and_then(|r| r.uri.as_deref()),
    };
    uri.is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"))
}

/// Nature d'une ressource à ouvrir ([`sniff`]).
enum Sniffed {
    Hls,
    /// MPD, lu en entier.
    Mpd(ReadIf),
    Other,
}

/// Échec de [`sniff`].
enum SniffError {
    /// MPD refusé.
    Mpd(OpenError),
    Io(ma_io::IoError),
}

/// Nature de `loc` d'après son début, en **une** requête : playlist HLS (`#EXTM3U`, BOM UTF-8
/// permis), MPD (alors lu en entier, il ne sera jamais relu : DASH.LIVE.01), ou autre chose
/// (lecture abandonnée après sa tête).
fn sniff(resolver: &Arc<dyn Resolver>, loc: &Location) -> Result<Sniffed, SniffError> {
    let max = ma_open::ott::MAX_MPD_BYTES;
    let read = match resolver.read_if(loc, max, ma_open::ott::sniff_mpd) {
        Ok(r) => r,
        // Seul un MPD est lu en entier.
        Err(ma_io::IoError::Net {
            kind: ma_io::NetErrorKind::TooLarge,
            ..
        }) => {
            let limit = "MAX_MPD_BYTES";
            let e = ma_open::ott::DashError::TooLarge { limit };
            return Err(SniffError::Mpd(OpenError::Dash(e)));
        }
        Err(e) => return Err(SniffError::Io(e)),
    };
    let head = &read.bytes;
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    Ok(if text.starts_with(b"#EXTM3U") {
        Sniffed::Hls
    } else if read.whole && ma_open::ott::is_mpd(head) {
        Sniffed::Mpd(read)
    } else {
        Sniffed::Other
    })
}

/// Média d'une session OTT, son état de manifeste et la piste vidéo montrée.
type OttMedia = (Arc<dyn MediaFile>, Option<Arc<ManifestState>>, Option<u32>);

/// Ouverture d'un contenu OTT (M8a) : manifeste lu une fois, état de manifeste et contrôle de
/// fond, puis session de la variante (ou du manifeste seul). Tout se fait sur le fil
/// `ma-session` de la session, annulable par son jeton (levé à la fermeture).
impl Core {
    /// Borne de l'espace de travail (`workspace.max_size_mib`, WORK.MAX.01) appliquée aux
    /// espaces ouverts ; changée, la place libre du disque est revue (`store-workspace-low-disk`
    /// au journal). Section absente des réglages : borne de l'espace laissée telle quelle (par
    /// défaut `ma_store::DEFAULT_MAX_BYTES`, égale au défaut du réglage ; ou celle d'un espace
    /// fourni par l'appelant).
    pub(crate) fn apply_workspace_max(&self) {
        let Some(ws_settings) = self.settings.get().workspace else {
            return;
        };
        let max = Some(u64::from(ws_settings.max_size_mib) << 20);
        let custom = self
            .custom_workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|(_, ws)| Arc::clone(ws));
        for ws in std::iter::once(Arc::clone(&self.workspace)).chain(custom) {
            if ws.max_bytes() == max {
                continue;
            }
            ws.set_max_bytes(max);
            if let Some(m) = ws.low_disk() {
                self.journal.push(crate::api::LifecycleMessage {
                    seq: 0,
                    severity: convert::severity(m.severity),
                    message: convert::message(&m),
                });
            }
        }
    }

    /// Manifeste `loc` et sa partie DASH : une playlist HLS, lue ici, ou le MPD déjà lu `mpd`.
    /// L'heure d'un direct est fixée d'abord, à la réception du MPD.
    fn read_manifest(
        &self,
        loc: &Location,
        mpd: Option<ReadIf>,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
    ) -> Result<(Arc<OttManifest>, Option<DashState>), ApiError> {
        let failed = |e: OpenError| convert::open_error(&e);
        let copy = resolver.local_copy();
        // Copie : le format du manifeste d'origine.
        let read = match copy.map(|c| c.head.format) {
            Some(ManifestKind::Hls) => None,
            Some(ManifestKind::Dash) => Some(None),
            None => mpd.map(Some),
        };
        let Some(read) = read else {
            return Ok((open_manifest(loc, resolver, cancel).map_err(failed)?, None));
        };
        let indexes = Arc::new(DashIndexes::default());
        // Copie d'un direct : ses fenêtres restent celles de l'heure de la copie.
        let copied = copy.map(|c| c.head.at);
        let clock: Arc<dyn DashClock> = match copied {
            Some(at) => Arc::new(CopyClock(at)),
            None => Arc::clone(&self.dash_clock),
        };
        indexes.live_time(clock.as_ref());
        let manifest = match read {
            Some(read) => open_dash_manifest_bytes(loc, read, cancel),
            None => open_dash_manifest(loc, resolver, cancel),
        }
        .map_err(failed)?;
        // Avant le contrôle : un serveur sans `Range` n'envoie un fichier qu'une fois.
        let workspace = self.session_workspace()?;
        indexes
            .whole_files(&workspace)
            .map_err(|e| convert::workspace_error(&e))?;
        let model = manifest.dash().ok_or_else(internal)?;
        let dash = DashState::new(model, indexes, clock, cancel).ok_or(ApiError::Cancelled)?;
        Ok((manifest, Some(dash)))
    }

    /// Client réseau selon les réglages `[network]` courants (reconstruit à chaque ouverture).
    fn http_client(&self) -> Result<Arc<HttpClient>, ApiError> {
        let n = self.settings.get().network.unwrap_or_default();
        HttpClient::new(HttpConfig {
            connect_timeout: Duration::from_millis(u64::from(n.connect_timeout_ms)),
            read_timeout: Duration::from_millis(u64::from(n.read_timeout_ms)),
            retries: n.retries,
            ca_file: n.ca_file.filter(|f| !f.is_empty()).map(PathBuf::from),
            insecure: n.insecure_tls,
        })
        .map(Arc::new)
        .map_err(|e| ApiError::Io {
            kind: crate::api::IoKind::Other,
            net: Some(convert::net_failure(&e.kind, &e.url)),
        })
    }

    /// Résolveur d'une session (Ruling 2) : manifeste distant ⇒ HTTP(S) seulement ; local ⇒
    /// fichiers aussi ; copie locale ⇒ sa table. `cancel` : jeton de la session (ou du contrôle).
    fn net_resolver(
        &self,
        client: &Arc<HttpClient>,
        cancel: &Arc<AtomicBool>,
        origin: &Origin,
    ) -> Arc<dyn Resolver> {
        let (client, cancel, files) = (
            Arc::clone(client),
            Arc::clone(cancel),
            Arc::clone(&self.resolver),
        );
        match origin {
            Origin::Local => Arc::new(NetResolver::local(client, cancel, files)),
            Origin::Remote => Arc::new(NetResolver::remote(client, cancel, files)),
            Origin::Copy(copy) => {
                let online = NetResolver::remote(client, cancel, files);
                Arc::new(CopyResolver::new(Arc::clone(copy), online))
            }
        }
    }

    /// Manifeste `loc` (MPD déjà lu : `mpd`) : lu (annulable), état de manifeste créé, contrôle
    /// lancé, puis session de la variante ouverte d'office (`OttManifest::auto_variant`) ou du
    /// manifeste seul.
    fn follow_manifest(
        self: &Arc<Self>,
        session: &Arc<Session>,
        loc: &Location,
        origin: &Origin,
        mpd: Option<ReadIf>,
    ) {
        let client = match self.http_client() {
            Ok(c) => c,
            Err(e) => return self.fail(session, e),
        };
        session.lock().net.register(&client);
        let resolver = self.net_resolver(&client, &session.cancel, origin);
        let (manifest, dash) = match self.read_manifest(loc, mpd, &resolver, &session.cancel) {
            Ok(m) => m,
            Err(_) if session.is_closed() => return,
            Err(e) => return self.fail(session, e),
        };
        let ott = self.settings.get().ott.unwrap_or_default();
        let state = ManifestState::new(
            Arc::clone(&manifest),
            f64::from(ott.align_tolerance_ms),
            Arc::clone(&client),
            dash,
        );
        // Client du contrôle : le même (connexions non vérifiées relevées une fois), jeton à lui.
        let control = self.net_resolver(&client, &state.control_cancel, origin);
        {
            let mut d = session.lock();
            if d.state == SessionState::Closed {
                return;
            }
            d.ott = Some(OttCtx {
                state: Arc::clone(&state),
                which: None,
            });
        }
        let which = manifest.auto_variant();
        let first = match which {
            Some(VariantRef::Variant(v)) => Some(v),
            _ => None,
        };
        state.start_control(control, ott.reconstruct, first);
        // Fermée entre-temps sans changement de variante : le contrôle s'arrête.
        if session.is_closed() && !session.keeps_control() {
            state.cancel_control();
        }
        {
            let mut d = session.lock();
            if let Some(ctx) = d.ott.as_mut() {
                ctx.which = which;
            }
        }
        // Spec §3.3 bis : la variante attend la 1re phase du contrôle pour elle (segments
        // reconstitués repris) ; le manifeste répond pendant ce temps.
        let reconstructed = match which {
            Some(VariantRef::Variant(v)) => {
                if !state.wait_settled(v, &session.cancel) {
                    return;
                }
                state.reconstructed_of(v)
            }
            _ => None,
        };
        self.open_ott(session, &state, which, reconstructed, &client);
    }

    /// Session d'une variante (ou du manifeste seul, `which` absent) du manifeste de `state` :
    /// base créée, analyse `Manifest` ouverte et nourrie avant toute indexation (H9), variante
    /// ouverte par `Registry::open_variant` sur le même manifeste (aucune relecture de playlist),
    /// puis `Ready`.
    fn open_ott(
        self: &Arc<Self>,
        session: &Arc<Session>,
        state: &Arc<ManifestState>,
        which: Option<VariantRef>,
        reconstructed: Option<Arc<ma_open::ott::Reconstructed>>,
        client: &Arc<HttpClient>,
    ) {
        let workspace = match self.session_workspace() {
            Ok(ws) => ws,
            Err(e) => return self.fail(session, e),
        };
        let locale = self.settings.get().ui.language.locale();
        {
            let mut d = session.lock();
            if d.state == SessionState::Closed {
                return;
            }
            d.search.created(locale);
            d.net.register(client);
            d.net.register(&state.control_client);
            d.ott = Some(OttCtx {
                state: Arc::clone(state),
                which,
            });
        }
        // Relevé TLS à chaque avancée du contrôle de fond, pour la dernière session ouverte sur
        // ce manifeste (indépendant de l'indexation).
        let (core, weak) = (Arc::downgrade(self), Arc::downgrade(session));
        state.set_tick(Arc::new(move || {
            if let (Some(core), Some(s)) = (core.upgrade(), weak.upgrade()) {
                core.tls_check(&s);
            }
        }));
        // Règle d'origine par playlist (décision 11) : variante dont la playlist est lue en
        // HTTP(S) ⇒ résolveur distant, même sous un maître local.
        // DASH : l'origine est celle du MPD seul, ses URL sont déjà confinées.
        let origin = Origin::of(&state.manifest).variant(&state.manifest, which);
        let store = match workspace.create_store(self.store_options(locale)) {
            Ok(s) => s,
            Err(e) => return self.fail(session, convert::workspace_error(&e)),
        };
        if let Err(e) = state.attach(&store) {
            store.discard();
            return self.fail(session, convert::store_error(&e));
        }
        let media: Result<Box<dyn MediaFile>, ApiError> = match which {
            None => Ok(manifest_media(
                &state.manifest,
                store,
                Arc::clone(&session.cancel),
            )),
            Some(w) => match workspace.create_seg_cache() {
                Err(e) => {
                    store.discard();
                    Err(convert::workspace_error(&e))
                }
                Ok(cache) => {
                    let input = VariantInput {
                        resolver: self.net_resolver(client, &session.cancel, &origin),
                        cache,
                        cancel: Arc::clone(&session.cancel),
                        workspace,
                        reconstructed,
                        dash_indexes: state.dash.as_ref().map(|d| Arc::clone(&d.indexes)),
                    };
                    self.registry()
                        .open_variant(&state.manifest, w, input, store)
                        .map_err(|e| convert::open_error(&e))
                }
            },
        };
        match media {
            Ok(media) => {
                self.ready(session, Arc::from(media), None);
                self.tls_check(session);
            }
            Err(_) if session.is_closed() => {}
            Err(e) => self.fail(session, e),
        }
    }

    /// Connexions non vérifiées de la session (NET.TLS.02) : une fois par hôte et par session,
    /// `Event::TlsInsecure` et un avertissement `net-tls-insecure` au rapport.
    pub(crate) fn tls_check(&self, session: &Session) {
        // Relevé sous le verrou de la session ; écriture et événement hors de lui (une file
        // bornée qui attend ne bloque jamais `close`).
        let (store, fresh) = {
            let mut d = session.lock();
            if d.state == SessionState::Closed {
                return;
            }
            // Sans base (pas encore ouverte) : relevé plus tard, au prochain passage.
            let Some(store) = d.media.as_ref().map(|m| Arc::clone(m.store())) else {
                return;
            };
            let ctx = &mut d.net;
            let mut fresh: Vec<(String, String)> = Vec::new();
            let read = ctx.clients.iter().flat_map(|c| c.insecure_events());
            for (host, reason) in ctx.inherited.iter().cloned().chain(read) {
                if !ctx.tls_seen.contains(&host) && !fresh.iter().any(|(h, _)| *h == host) {
                    fresh.push((host, reason));
                }
            }
            for (host, _) in &fresh {
                ctx.tls_seen.insert(host.clone());
            }
            (store, fresh)
        };
        if fresh.is_empty() {
            return;
        }
        let mut sink = store.message_sink();
        for (host, reason) in fresh {
            use ma_core::MessageSink as _;
            sink.push(
                ma_core::Message::new(
                    &ma_net::messages::NET_TLS_INSECURE,
                    ma_core::Severity::Warning,
                    ma_core::Family::File,
                    "Network",
                )
                .param("host", ma_core::Param::Text(host.clone()))
                .param("detail", ma_core::Param::Text(reason)),
            );
            self.hub.emit(Event::TlsInsecure {
                session: session.id,
                host,
            });
        }
    }

    /// Ouverture d'une URL HTTP(S) : tête lue ; manifeste (HLS, MPD) ⇒ session de manifeste, sinon
    /// ressource ouverte par l'ouvreur (lue par plages, résolveur réseau de la session).
    fn follow_url(self: &Arc<Self>, session: &Arc<Session>, url: url::Url) {
        let loc = Location::Url(url);
        let client = match self.http_client() {
            Ok(c) => c,
            Err(e) => return self.fail(session, e),
        };
        session.lock().net.register(&client);
        let resolver = self.net_resolver(&client, &session.cancel, &Origin::Remote);
        match sniff(&resolver, &loc) {
            Ok(Sniffed::Hls) => return self.follow_manifest(session, &loc, &Origin::Remote, None),
            Ok(Sniffed::Mpd(read)) => {
                return self.follow_manifest(session, &loc, &Origin::Remote, Some(read));
            }
            Ok(Sniffed::Other) => {}
            Err(_) if session.is_closed() => return,
            Err(SniffError::Mpd(e)) => return self.fail(session, convert::open_error(&e)),
            Err(SniffError::Io(e)) => return self.fail(session, convert::io_error(&e)),
        }
        let workspace = match self.session_workspace() {
            Ok(ws) => ws,
            Err(e) => return self.fail(session, e),
        };
        let locale = self.settings.get().ui.language.locale();
        {
            let mut d = session.lock();
            d.search.created(locale);
        }
        let opener = Opener::new(
            Arc::new(self.registry()),
            workspace,
            resolver,
            self.store_options(locale),
        );
        let task = opener.start_as(loc, None);
        loop {
            if session.is_closed() {
                return;
            }
            if task.wait(OPEN_SLICE) != OpenStatus::Opening {
                break;
            }
        }
        match task.take_ready() {
            Some(Ok(media)) => {
                self.ready(session, media, None);
                self.tls_check(session);
            }
            Some(Err(e)) => self.fail(session, convert::open_error(&e)),
            None => self.fail(session, internal()),
        }
    }

    /// Nouvelle session d'une variante du manifeste de `state` (`analyze_variant`,
    /// `analyze_rendition`, `reconstruct`) : `reconstruct` d'abord reconstitue la variante
    /// (1re phase du contrôle pour elle seule, annulable par le jeton de la session).
    fn follow_variant(
        self: &Arc<Self>,
        session: &Arc<Session>,
        state: &Arc<ManifestState>,
        which: Option<VariantRef>,
        reconstruct: bool,
    ) {
        let client = match self.http_client() {
            Ok(c) => c,
            Err(e) => return self.fail(session, e),
        };
        {
            let mut d = session.lock();
            d.net.register(&client);
            d.net.register(&state.control_client);
        }
        let reconstructed = match which {
            Some(VariantRef::Variant(v)) if reconstruct => {
                // Ruling 14 : après la 1re phase du contrôle (ses reconstitutions comptées dans
                // `already`, budget du manifeste jamais dépassé).
                if !state.wait_phase1(&session.cancel) {
                    return;
                }
                // Déjà reconstituée (par le contrôle ou une demande précédente) : reprise telle
                // quelle, une seule reconstitution par variante.
                // DASH : seul le contrôle reconstitue (un direct) ; rien d'autre à chercher.
                let known = state.reconstructed_of(v);
                if known.is_some() || state.dash.is_some() {
                    return self.open_ott(session, state, which, known, &client);
                }
                let origin = Origin::of(&state.manifest).variant(&state.manifest, which);
                let resolver = self.net_resolver(&client, &session.cancel, &origin);
                let already = state.reconstructed_elsewhere(v);
                match reconstruct_variant(
                    &state.manifest,
                    VariantRef::Variant(v),
                    &resolver,
                    &session.cancel,
                    already,
                ) {
                    Ok((r, msgs)) => {
                        state.push(msgs);
                        if let Some(r) = &r {
                            state.set_reconstructed(v, Arc::clone(r));
                        }
                        r.or_else(|| state.reconstructed_of(v))
                    }
                    Err(_) if session.is_closed() => return,
                    Err(e) => return self.fail(session, convert::io_error(&e)),
                }
            }
            Some(VariantRef::Variant(v)) => {
                if !state.wait_settled(v, &session.cancel) {
                    return;
                }
                state.reconstructed_of(v)
            }
            // Manifeste seul (rien à attendre) ou rendu : rien de reconstitué à reprendre.
            None | Some(VariantRef::Rendition(_)) => None,
        };
        self.open_ott(session, state, which, reconstructed, &client);
    }
}

/// Travail de la tâche `Index` : relève l'avancement (progression `bytes_done / bytes_total`,
/// `Event::IndexProgress` avec les images publiées de chaque piste) et la génération de la
/// structure d'un TS (`Event::StructureChanged` quand elle avance) jusqu'à la fin de
/// l'indexation. Finit `Done` sur un index complet (les analyses qui l'attendaient sont admises,
/// puis la décision de lancement est tentée, `launch.rs`), `Failed` (erreur typée de
/// l'indexation : `Io`, `Workspace`…) si l'indexation s'arrête sur une erreur ; annulée, elle
/// arrête l'indexation (`MediaFile::cancel_index`) sans fermer le fichier et finit `Cancelled`.
/// Indexation arrêtée par la borne de l'espace de travail (`OpenError::WorkspaceFull`) : comme
/// une annulation (index vu `cancelled`, tâche `Cancelled`, index partiel gardé).
/// Arrêtée sans index complet, les analyses qui l'attendaient finissent `Cancelled`.
fn index_work(
    core: Weak<Core>,
    session: Arc<Session>,
    media: Arc<dyn MediaFile>,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    // Tâche annulée en attente (jamais exécutée) : sa fermeture est lâchée hors du verrou de
    // l'ordonnanceur, et la garde arrête l'indexation à sa place.
    let mut guard = IndexGuard {
        core,
        session,
        media,
        ran: false,
    };
    move |ctx| {
        guard.ran = true;
        let IndexGuard {
            core,
            session,
            media,
            ..
        } = &guard;
        let Some(hub) = core.upgrade().map(|c| Arc::clone(&c.hub)) else {
            return Err(ApiError::Cancelled);
        };
        let store = Arc::clone(media.store());
        let mut last = None;
        let mut last_generation = None;
        let mut last_counts: Option<Instant> = None;
        loop {
            // Fin lue avant l'avancement : un fil fini a déjà publié son état final.
            let end = media.index_end();
            let p = media.progress();
            // Lues après l'avancement : un index complet a déjà publié ses images et sa
            // structure finales.
            let frames = session::video_frames(media.as_ref());
            // TS : génération de sa structure ; MP4 (M8b) : celle de la structure relevée.
            let generation = media
                .ts_structure()
                .map(|(_, g)| g)
                .or_else(|| media.bmff().map(|b| b.structure().1));
            let progressed = last.as_ref() != Some(&(p, frames.clone()));
            if progressed || generation != last_generation {
                let d = session.lock();
                // Une session fermée ne rend plus son avancement ni sa structure. La structure
                // précède l'avancement : la fin (`complete`) suit la dernière structure.
                if d.state != SessionState::Closed {
                    if let Some(g) = generation.filter(|_| generation != last_generation) {
                        hub.emit(Event::StructureChanged {
                            session: session.id,
                            generation: g,
                        });
                    }
                    if progressed {
                        hub.emit(Event::IndexProgress {
                            session: session.id,
                            index: IndexInfo {
                                bytes_done: p.bytes_done,
                                bytes_total: p.bytes_total,
                                complete: p.complete,
                                cancelled: d.index_cancelled,
                            },
                            frames: frames.clone(),
                        });
                    }
                }
                drop(d);
                last = Some((p, frames));
                last_generation = generation;
            }
            // Compteurs du rapport (messages de l'indexation) : par tranches, et à la fin.
            if p.complete || last_counts.is_none_or(|t| t.elapsed() >= TRACK_SLICE) {
                // Connexions non vérifiées de la lecture des segments (NET.TLS.02).
                if let Some(core) = core.upgrade() {
                    core.tls_check(session);
                }
                transport::emit_report_counts(session, &store, &hub);
                last_counts = Some(Instant::now());
            }
            if p.complete {
                if let Some(core) = core.upgrade() {
                    core.index_complete(session);
                }
                return Ok(JobResult::Unit);
            }
            if ctx.cancel.is_cancelled() {
                media.cancel_index();
                if let Some(core) = core.upgrade() {
                    core.index_stopped(session, true);
                }
                return Err(ApiError::Cancelled);
            }
            if let Some(end) = end {
                transport::emit_report_counts(session, &store, &hub);
                // Borne de l'espace de travail (WORK.MAX.01) : indexation arrêtée comme par une
                // annulation, index partiel gardé ; jamais un échec.
                let full = matches!(end, Err(OpenError::WorkspaceFull));
                if let Some(core) = core.upgrade() {
                    core.index_stopped(session, full);
                }
                // `WorkspaceFull` finit `Cancelled` (`convert::open_error`).
                return Err(index_failure(end.err()));
            }
            ctx.progress(
                fraction(p.bytes_done, p.bytes_total),
                Some(JobStep::Reading),
            );
            thread::sleep(INDEX_POLL);
        }
    }
}

/// Garde de la tâche d'indexation : lâchée sans avoir tourné (tâche annulée en attente, ou
/// trouvée annulée par son fil), elle fait ce que la tâche aurait fait de son annulation :
/// indexation arrêtée et analyses retenues annulées ; un index déjà complet est pris comme tel.
/// Lâchée par une panique de la tâche (la tâche finit `Failed`, `Internal`), elle arrête
/// l'indexation, que plus rien ne suit, comme un échec (`index_stopped(false)`). Lâchée hors du
/// verrou de l'ordonnanceur (et de celui de la session, déjà rendu par le déroulement) : elle
/// prend celui de la session.
struct IndexGuard {
    core: Weak<Core>,
    session: Arc<Session>,
    media: Arc<dyn MediaFile>,
    ran: bool,
}

impl Drop for IndexGuard {
    fn drop(&mut self) {
        let panicked = thread::panicking();
        if self.ran && !panicked {
            return;
        }
        let Some(core) = self.core.upgrade() else {
            return;
        };
        if panicked {
            self.media.cancel_index();
            core.index_stopped(&self.session, false);
        } else if self.media.progress().complete {
            core.index_complete(&self.session);
        } else {
            self.media.cancel_index();
            core.index_stopped(&self.session, true);
        }
    }
}

/// Erreur d'une indexation finie sans index complet, sa tâche n'étant pas annulée : arrêtée par
/// la borne de l'espace de travail (`WorkspaceFull`), `Cancelled`. Arrêtée par
/// une annulation ou une fermeture (`Abandoned`), ou finie sans erreur ni index complet : seule
/// la tâche arrête l'indexation, et la fermeture annule la tâche avant de fermer le média ; c'est
/// donc une erreur interne (un ordre de fermeture rompu), jamais rapportée comme une annulation.
fn index_failure(e: Option<OpenError>) -> ApiError {
    match e {
        Some(e) if !matches!(e, OpenError::Abandoned) => convert::open_error(&e),
        _ => internal(),
    }
}

/// Fil `ma-frames` mort : oublié par la session, la demande suivante en relance un (le fil mort
/// est déjà fini : rien à arrêter).
fn forget_frames(s: &Session, frames: &Arc<Frames>) {
    let mut d = s.lock();
    if d.frames.as_ref().is_some_and(|f| Arc::ptr_eq(f, frames)) {
        d.frames = None;
    }
}

/// Taille de sortie non nulle.
fn check_out(out_width: u32, out_height: u32) -> Result<(), ApiError> {
    let field = match (out_width, out_height) {
        (0, _) => RequestField::OutWidth,
        (_, 0) => RequestField::OutHeight,
        _ => return Ok(()),
    };
    Err(ApiError::InvalidRequest { field })
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "fraction d'avancement, de 0 à 1"
)]
fn fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64) as f32
    }
}

/// Session, son média et la source d'une de ses pistes vidéo.
type VideoSource = (Arc<Session>, Arc<dyn MediaFile>, Arc<dyn AuSource>);
/// Session ouverte, son média et l'accès à la syntaxe d'une piste.
type SyntaxSource = (Arc<Session>, Arc<dyn MediaFile>, Arc<ma_open::SyntaxAccess>);

/// Session courante (la dernière ouverte, même fermée ou en échec) et compteur des identifiants.
#[derive(Default)]
struct Current {
    session: Option<Arc<Session>>,
    last_id: u64,
}

/// Moteur applicatif (voir la documentation du module) ; `Send + Sync`.
pub struct Engine {
    core: Arc<Core>,
    current: Mutex<Current>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("session", &self.session())
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Démarre le moteur : réglages lus, espace de travail ouvert, fils lancés ; les messages du
    /// démarrage (nettoyage, repli, réglages) sont déjà dans `lifecycle()` et dans le canal rendu.
    ///
    /// # Errors
    /// `ConfigDirMissing`, `Workspace` (espace partagé indisponible), `Internal` (fil).
    pub fn start(opts: EngineOptions) -> Result<(Engine, EventReceiver), StartError> {
        let EngineOptions {
            config_dir,
            workspace,
            decoders,
            resolver,
            test,
            downloads_dir,
            versions,
        } = opts;
        let user_downloads = downloads_dir.or_else(|| {
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
            let xdg = std::env::var_os("XDG_CONFIG_HOME").filter(|x| !x.is_empty());
            ma_net::download::user_downloads_dir(Path::new(&home), xdg.as_deref().map(Path::new))
        });
        let dir = config_dir
            .or_else(|| {
                config_dir_from(
                    std::env::var_os("XDG_CONFIG_HOME"),
                    std::env::var_os("HOME"),
                )
            })
            .ok_or(StartError::ConfigDirMissing)?;
        let default_dir = workspace.is_none().then(default_work_dir).flatten();
        let (workspace, report): (Arc<Workspace>, Option<CleanupReport>) = match workspace {
            Some(ws) => (ws, test.cleanup),
            None => shared_workspace()
                .map_err(|e| StartError::Workspace(convert::workspace_error(&e)))?,
        };
        let (hub, rx) = EventHub::new();
        let hub = Arc::new(hub);
        let gate = NavGate::default();
        #[cfg(feature = "bench")]
        let gate = test
            .gate_free
            .map_or(gate, |(bytes, time)| NavGate::with_free(bytes, time));
        let gate = Arc::new(gate);
        let thread_error = |_| StartError::Internal(internal());
        let sched = Scheduler::new(Arc::clone(&hub), Arc::clone(&gate)).map_err(thread_error)?;
        let reaper = Reaper::start().map_err(thread_error)?;
        let journal = Arc::new(Journal::new(Arc::clone(&hub)));
        let sink = Arc::clone(&journal);
        let (settings, settings_messages) = SettingsStore::load(
            &dir,
            Arc::new(move |m| sink.push_all(m)),
            test.settings_write,
        )
        .map_err(thread_error)?;
        journal.push_all(lifecycle::startup(&workspace, report.as_ref()));
        journal.push_all(settings_messages);
        let core = Arc::new(Core {
            sched,
            hub,
            journal,
            settings,
            gate,
            workspace,
            custom_workspace: Mutex::new(None),
            default_dir,
            resolver,
            decoders,
            frame_tickets: Arc::new(AtomicU64::new(0)),
            registry: test.registry,
            store_options: test.store_options,
            decode_mode: test.decode_mode,
            tracking_stopped: test.tracking_stopped,
            serial_analyses: test.serial_analyses,
            timing_step: test.timing_step,
            buffers_step: test.buffers_step,
            search_rebuild: test.search_rebuild,
            export_point: test.export_point,
            offset_read: test.offset_read,
            fallback_dir: test.fallback_dir,
            dash_clock: test.dash_clock.unwrap_or_else(|| Arc::new(SystemClock)),
            is_remote: test.is_remote,
            downloads: Arc::default(),
            user_downloads,
            versions,
            #[cfg(feature = "bench")]
            nav_cache_frames: test.nav_cache_frames,
            #[cfg(feature = "bench")]
            no_declared: test.no_declared,
            reaper,
        });
        core.apply_workspace_max();
        let engine = Engine {
            core,
            current: Mutex::new(Current::default()),
        };
        Ok((engine, rx))
    }

    fn lock(&self) -> MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ferme la session courante si elle ne l'est pas déjà. `keep_control` : changement de
    /// variante d'un manifeste, son contrôle de fond continue ; sinon il est arrêté.
    fn close_current(&self, cur: &Current, keep_control: bool) {
        let Some(s) = &cur.session else {
            return;
        };
        if keep_control {
            s.keep_control();
        } else {
            let state = s.lock().ott.as_ref().map(|c| Arc::clone(&c.state));
            if let Some(state) = state {
                state.cancel_control();
            }
        }
        if let Some(retired) = s.close(&self.core.hub) {
            self.core.retire(s.id, retired.media, retired.frames);
        }
    }

    /// Ferme le contenu courant (voir [`Engine::close_current`]) et crée la session suivante
    /// (`Opening` émis).
    fn new_session(&self, path: &Path, keep_control: bool) -> Arc<Session> {
        self.new_session_with(path, keep_control, None)
    }

    /// [`Engine::new_session`] ; `ott` : manifeste de la session dès sa création (variante
    /// d'un manifeste déjà ouvert) : sa fermeture arrête le contrôle de fond dès l'ouverture,
    /// et les requêtes du manifeste répondent pendant l'ouverture.
    fn new_session_with(
        &self,
        path: &Path,
        keep_control: bool,
        ott: Option<OttCtx>,
    ) -> Arc<Session> {
        let mut cur = self.lock();
        self.close_current(&cur, keep_control);
        cur.last_id += 1;
        let id = SessionId(cur.last_id);
        let session = Arc::new(Session::new(id, path));
        session.lock().ott = ott;
        self.core.hub.emit(Event::Session {
            session: Some(id),
            state: SessionState::Opening,
            error: None,
        });
        cur.session = Some(Arc::clone(&session));
        session
    }

    /// Lance le fil `ma-session` de `session` ; fil impossible à créer : `Failed`.
    fn spawn_session(
        &self,
        session: &Arc<Session>,
        f: impl FnOnce(&Arc<Core>, &Arc<Session>) + Send + 'static,
    ) {
        let core = Arc::clone(&self.core);
        let follower = Arc::clone(session);
        let spawned = thread::Builder::new()
            .name("ma-session".into())
            .spawn(move || f(&core, &follower));
        if spawned.is_err() {
            self.core.fail(session, internal());
        }
    }

    /// La session courante si c'est `session` et qu'elle est ouverte.
    fn open_session(&self, session: SessionId) -> Result<Arc<Session>, ApiError> {
        let cur = self.lock();
        match &cur.session {
            None => Err(ApiError::NoSession),
            Some(s) if s.id == session && !s.is_closed() => Ok(Arc::clone(s)),
            Some(_) => Err(ApiError::SessionClosed { session }),
        }
    }

    /// Ferme le fichier courant, puis lance l'ouverture ; rend l'identifiant de la nouvelle
    /// session sans attendre (voir la documentation du module). Méthode globale du moteur : elle
    /// ne prend pas de session, elle en crée une. Un chemin qui n'est pas de l'UTF-8 est refusé :
    /// session `Failed` avec `Unsupported { PathNotUtf8 }`.
    pub fn open(&self, path: &Path, format: Option<FormatChoice>) -> SessionId {
        self.open_as(path, format, true)
    }

    /// [`Engine::open`] ; `remember` faux : un format imposé sur une extension inconnue n'est pas
    /// mémorisé dans `formats.extensions` (méthode `open` du contrat, champ `remember`).
    pub(crate) fn open_as(
        &self,
        path: &Path,
        format: Option<FormatChoice>,
        remember: bool,
    ) -> SessionId {
        let session = self.new_session(path, false);
        let id = session.id;
        // Le chemin passe le contrat en chaîne (`FileInfo::path`) : sans perte, ou refusé.
        if path.to_str().is_none() {
            self.core.fail(
                &session,
                convert::unsupported(UnsupportedReason::PathNotUtf8),
            );
            return id;
        }
        session.lock().net.inherited = self.core.downloads.insecure_of(path);
        let plan = self.core.plan(path, format, remember);
        self.spawn_session(&session, move |core, s| core.follow(s, plan));
        id
    }

    /// Ferme la session : `Closed` émis, tâches annulées, base supprimée hors du fil appelant.
    ///
    /// # Errors
    /// `SessionClosed` si `session` n'est pas la session courante ouverte ; `NoSession`.
    pub fn close(&self, session: SessionId) -> Result<(), ApiError> {
        let cur = self.lock();
        match &cur.session {
            None => Err(ApiError::NoSession),
            Some(s) if s.id == session && !s.is_closed() => {
                self.close_current(&cur, false);
                Ok(())
            }
            Some(_) => Err(ApiError::SessionClosed { session }),
        }
    }

    /// Ferme le contenu courant, puis ouvre l'URL `url` (M8a) : `http`/`https` (manifeste HLS
    /// reconnu à sa tête `#EXTM3U`, sinon ressource ouverte comme un fichier, lue par plages),
    /// `file` (comme [`Engine::open`]). Rend la nouvelle session sans attendre.
    ///
    /// # Errors
    /// `InvalidRequest { url }` : URL illisible, ou d'un autre schéma (rien n'est fermé).
    pub fn open_url(&self, url: &str) -> Result<SessionId, ApiError> {
        let bad = || ApiError::InvalidRequest {
            field: RequestField::Url,
        };
        let parsed = url::Url::parse(url).map_err(|_| bad())?;
        match parsed.scheme() {
            "file" => {
                let path = parsed.to_file_path().map_err(|()| bad())?;
                return Ok(self.open(&path, None));
            }
            "http" | "https" => {}
            _ => return Err(bad()),
        }
        let shown = ma_open::ott::shown_url(&parsed);
        let session = self.new_session(Path::new(&shown), false);
        let id = session.id;
        self.spawn_session(&session, move |core, s| core.follow_url(s, parsed));
        Ok(id)
    }

    /// Manifeste de la session ouverte `session`.
    fn ott_ctx(&self, session: SessionId) -> Result<(Arc<Session>, OttCtx), ApiError> {
        let s = self.open_session(session)?;
        let d = s.lock();
        let ctx = match (&d.ott, d.state) {
            (Some(ctx), _) => ctx.clone(),
            // Manifeste pas encore lu : on ne sait pas encore si c'en est un.
            (None, SessionState::Opening) => {
                return Err(ApiError::NotReady {
                    reason: NotReadyReason::Opening,
                });
            }
            (None, _) => return Err(ott::not_ott()),
        };
        drop(d);
        Ok((s, ctx))
    }

    /// Ouvre une variante ou un rendu du manifeste de la session dans une nouvelle session.
    fn reopen(
        &self,
        session: SessionId,
        which: Option<VariantRef>,
        reconstruct: bool,
    ) -> Result<SessionId, ApiError> {
        let (s, ctx) = self.ott_ctx(session)?;
        let m = &ctx.state.manifest;
        match which {
            Some(VariantRef::Variant(v)) if (v as usize) >= m.variants.len() => {
                return Err(ApiError::InvalidRequest {
                    field: RequestField::Variant,
                });
            }
            Some(VariantRef::Rendition(r)) if (r as usize) >= m.renditions.len() => {
                return Err(ApiError::InvalidRequest {
                    field: RequestField::Rendition,
                });
            }
            _ => {}
        }
        let state = ctx.state;
        let next = self.new_session_with(
            &s.path,
            true,
            Some(OttCtx {
                state: Arc::clone(&state),
                which,
            }),
        );
        next.same_file_as(&s);
        let inherited = s.lock().net.inherited.clone();
        next.lock().net.inherited = inherited;
        let id = next.id;
        self.spawn_session(&next, move |core, n| {
            core.follow_variant(n, &state, which, reconstruct);
        });
        Ok(id)
    }

    /// Analyse la variante `variant` du manifeste de la session (M8a) : la session est fermée
    /// sans arrêter le contrôle de fond, une nouvelle s'ouvre sur le même manifeste (aucune
    /// playlist relue) avec les segments reconstitués déjà connus de la variante.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`, `InvalidRequest { variant }`.
    pub fn analyze_variant(
        &self,
        session: SessionId,
        variant: Option<u32>,
    ) -> Result<SessionId, ApiError> {
        self.reopen(session, variant.map(VariantRef::Variant), false)
    }

    /// Ouvre le rendu `rendition` du manifeste (M8a) : sa table des segments ; un rendu audio
    /// est analysé en M9.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`, `InvalidRequest { rendition }`.
    pub fn analyze_rendition(
        &self,
        session: SessionId,
        rendition: u32,
    ) -> Result<SessionId, ApiError> {
        self.reopen(session, Some(VariantRef::Rendition(rendition)), false)
    }

    /// Reconstitue les segments de la variante `variant` (même VOD ; 1re phase du contrôle pour
    /// elle seule, annulable par la fermeture), puis la rouvre avec eux (M8a, HLS.RECON.04).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`, `InvalidRequest { variant }`.
    pub fn reconstruct(&self, session: SessionId, variant: u32) -> Result<SessionId, ApiError> {
        self.reopen(session, Some(VariantRef::Variant(variant)), true)
    }

    /// Session OTT ouverte, son média, son manifeste et la piste montrée.
    fn ott_media(&self, session: SessionId) -> Result<OttMedia, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        let d = s.lock();
        let state = d.ott.as_ref().map(|c| Arc::clone(&c.state));
        let video = d.video;
        drop(d);
        if media.ott().is_none() {
            return Err(ott::not_ott());
        }
        Ok((media, state, video))
    }

    /// Comme [`Self::ott_media`], un fMP4 local compris (ses fragments sont ses segments, M8b),
    /// et le nom du fichier.
    fn segment_media(&self, session: SessionId) -> Result<(OttMedia, String), ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        let name = s
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let d = s.lock();
        let state = d.ott.as_ref().map(|c| Arc::clone(&c.state));
        let video = d.video;
        drop(d);
        if media.ott().is_none() && crate::bmff::local_fragments(media.as_ref()).is_none() {
            return Err(ott::not_ott());
        }
        Ok(((media, state, video), name))
    }

    /// Comme [`Self::ott_media`], un fichier MP4 seul compris (ses événements `emsg` et `emib`,
    /// MP4.EVENT.01) : `Unsupported { NotOtt }` pour un autre format sans variante OTT.
    fn event_media(&self, session: SessionId) -> Result<OttMedia, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        let d = s.lock();
        let state = d.ott.as_ref().map(|c| Arc::clone(&c.state));
        let video = d.video;
        drop(d);
        if media.ott().is_none() && !matches!(media.format(), ma_open::FormatKind::Bmff(_)) {
            return Err(ott::not_ott());
        }
        Ok((media, state, video))
    }

    /// Page de la table des segments de la variante ouverte (M8a, SEG.TABLE.01) : `count`
    /// lignes au plus (500) à partir du rang `from`. Lit la base (compteurs,
    /// événements, 1re image), donc différable (créneau `"segments"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotOtt }`, erreurs
    /// de la base.
    pub fn segments(
        &self,
        session: SessionId,
        from: u32,
        count: u32,
    ) -> Result<Reply<crate::api::SegmentPage>, ApiError> {
        let reply = self
            .segment_media(session)
            .and_then(|((media, state, video), name)| {
                self.core.sched.query_api(
                    session,
                    "segments",
                    |value| JobResult::Segments { value },
                    JobResult::into_segments,
                    move |ctx| {
                        let cancel = || ctx.cancel.is_cancelled();
                        // fMP4 local (M8b) : ses fragments.
                        if crate::bmff::local_fragments(media.as_ref()).is_some() {
                            return crate::bmff::fragment_segments(
                                media.as_ref(),
                                &name,
                                video,
                                (from, count),
                                &cancel,
                            );
                        }
                        ott::segments(
                            media.as_ref(),
                            state.as_deref(),
                            video,
                            from,
                            count,
                            &cancel,
                        )
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Détail du segment `segment` (M8a) : paquets des événements d'octets et événements.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotOtt }`,
    /// `InvalidRequest { segment }`, erreurs de la base.
    pub fn segment_detail(
        &self,
        session: SessionId,
        segment: u32,
    ) -> Result<Reply<crate::api::SegmentDetail>, ApiError> {
        let reply = self
            .segment_media(session)
            .and_then(|((media, _, video), _)| {
                self.core.sched.query_api(
                    session,
                    "segment_detail",
                    |value| JobResult::SegmentDetail { value },
                    JobResult::into_segment_detail,
                    move |ctx| {
                        ott::segment_detail(media.as_ref(), video, segment, ctx.cancel.flag())
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Média ISO BMFF ouvert de la session et la piste montrée (M8b).
    fn bmff_media(
        &self,
        session: SessionId,
    ) -> Result<(Arc<dyn MediaFile>, Option<u32>), ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        let video = s.lock().video;
        crate::bmff::bmff_of(media.as_ref())?;
        Ok((media, video))
    }

    /// Un niveau de l'arbre des boîtes (M8b, UI.BOX.01) : premier niveau de la portée `scope`
    /// (`path` vide) ou filles de la boîte au chemin `path`, `MAX_BOX_PAGE` au plus. Lit des
    /// en-têtes (jamais la charge d'un `mdat`), donc différable et annulable (créneau `"boxes"`).
    /// `from` : à partir de la boîte de rang `from` du niveau (1er niveau au-delà de
    /// `MAX_BOX_PAGE`, page d'un groupe de `box_groups`, `mfra` final).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotMp4 }`,
    /// `InvalidRequest { segment }` (portée absente), `InvalidRequest { path }`, `Io`,
    /// `Cancelled`, erreurs de la base.
    pub fn boxes(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        path: Vec<u32>,
        from: Option<u32>,
    ) -> Result<Reply<BoxPage>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "boxes",
                |value| JobResult::Boxes { value },
                JobResult::into_boxes,
                move |ctx| {
                    crate::bmff::boxes(
                        media.as_ref(),
                        scope,
                        (&path, from.unwrap_or(0)),
                        ctx.cancel.flag(),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Détail de la boîte au chemin `path` (M8b, UI.BOX.01) par le registre et ses décodeurs :
    /// nom, norme, champs, page `from..from + count` de sa table d'entrées, événements d'un
    /// `emsg`, message placé à son offset (créneau `"box_detail"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`] ; `InvalidRequest { count }` au-delà de `MAX_BOX_ENTRIES`.
    pub fn box_detail(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        path: Vec<u32>,
        from: u64,
        count: u32,
    ) -> Result<Reply<BoxDetail>, ApiError> {
        if count > crate::api::MAX_BOX_ENTRIES {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Count,
            });
        }
        let reply = self.bmff_media(session).and_then(|(media, video)| {
            self.core.sched.query_api(
                session,
                "box_detail",
                |value| JobResult::BoxDetail { value },
                JobResult::into_box_detail,
                move |ctx| {
                    crate::bmff::box_detail(
                        media.as_ref(),
                        video,
                        scope,
                        &path,
                        (from, count),
                        ctx.cancel.flag(),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Octets de la boîte au chemin `path` (M8b) : `len` au plus (`MAX_BOX_BYTES_PAGE`) à
    /// partir de `from` (depuis son 1er octet), en hexadécimal ; le début d'un `mdat` compris
    /// (créneau `"box_bytes"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`] ; `InvalidRequest { len }` au-delà de `MAX_BOX_BYTES_PAGE`.
    pub fn box_bytes(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        path: Vec<u32>,
        from: u64,
        len: u32,
    ) -> Result<Reply<BoxBytes>, ApiError> {
        if len > crate::api::MAX_BOX_BYTES_PAGE {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Len,
            });
        }
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "box_bytes",
                |value| JobResult::BoxBytes { value },
                JobResult::into_box_bytes,
                move |ctx| {
                    crate::bmff::box_bytes(
                        media.as_ref(),
                        scope,
                        &path,
                        (from, len),
                        ctx.cancel.flag(),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Carte des boîtes (M8b, G1, UI.BOX.01) : boîtes de 1er niveau de la portée `scope` et un
    /// étage (filles) par boîte du chemin `path`, avec LED et nombre d'événements ; lit des
    /// en-têtes, différable et annulable (créneau `"box_map"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`].
    pub fn box_map(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        path: Vec<u32>,
    ) -> Result<Reply<BoxMap>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "box_map",
                |value| JobResult::BoxMap { value },
                JobResult::into_box_map,
                move |ctx| crate::bmff::box_map(media.as_ref(), scope, &path, ctx.cancel.flag()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Entrelacement des pistes dans le `mdat` d'un MP4 non fragmenté (M8b, G2) : octets par
    /// piste et par tranche de `INTERLEAVE_SLICE_S`, d'après les tables lues par pages (jamais
    /// le `mdat`) ; vide pour un fMP4 (créneau `"interleave"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotMp4 }`, `Io`,
    /// `Cancelled`.
    pub fn interleave(&self, session: SessionId) -> Result<Reply<Interleave>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "interleave",
                |value| JobResult::Interleave { value },
                JobResult::into_interleave,
                move |ctx| crate::bmff::interleave(media.as_ref(), ctx.cancel.flag()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Frise des fragments (M8b, G3, MP4.PARSE.03) qui recoupent `from_s..to_s` : au plus
    /// `MAX_TIMELINE_BLOCKS` blocs, agrégats au-delà (créneau `"fragment_timeline"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotMp4 }`,
    /// `Cancelled`.
    pub fn fragment_timeline(
        &self,
        session: SessionId,
        from_s: Option<f64>,
        to_s: Option<f64>,
    ) -> Result<Reply<FragmentTimeline>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "fragment_timeline",
                |value| JobResult::FragmentTimeline { value },
                JobResult::into_fragment_timeline,
                move |ctx| {
                    crate::bmff::fragment_timeline(
                        media.as_ref(),
                        (from_s, to_s),
                        ctx.cancel.flag(),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Groupes de l'arbre d'un fMP4 local (M8b, Q4 · B) : par heure puis par dix minutes
    /// (`tfdt`), sinon par `BOX_GROUP_COUNT` fragments ; `group` : sous-groupes d'une heure
    /// (créneau `"box_groups"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`].
    pub fn box_groups(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        group: Option<u32>,
    ) -> Result<Reply<BoxGroups>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "box_groups",
                |value| JobResult::BoxGroups { value },
                JobResult::into_box_groups,
                move |ctx| crate::bmff::box_groups(media.as_ref(), scope, group, ctx.cancel.flag()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// « Aller à » (M8b) : chemin et place (offset, fragment) de la boîte la plus profonde qui
    /// contient l'offset, ou du `moof` du fragment qui contient l'instant ; `None` hors de la
    /// portée ou des fragments
    /// (créneau `"box_goto"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`].
    pub fn box_goto(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        target: BoxTarget,
    ) -> Result<Reply<Option<BoxLocation>>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "box_goto",
                |value| JobResult::BoxGoto { value },
                JobResult::into_box_goto,
                move |ctx| crate::bmff::box_goto(media.as_ref(), scope, target, ctx.cancel.flag()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Recherche des boîtes de type `kind` sur toute la portée (M8b), et seulement de celles
    /// que vise un message si `with_message` : en-têtes seulement (jamais le `mdat`), au plus
    /// `MAX_SEARCH_HITS` occurrences, page de `SEARCH_PAGE` chemins à partir de `from` ;
    /// différée et annulable (créneau `"box_search"`).
    ///
    /// # Errors
    /// Comme [`Self::boxes`].
    pub fn box_search(
        &self,
        session: SessionId,
        scope: BoxScopeRef,
        kind: Option<String>,
        with_message: bool,
        from: u32,
    ) -> Result<Reply<BoxSearchPage>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "box_search",
                |value| JobResult::BoxSearch { value },
                JobResult::into_box_search,
                move |ctx| {
                    crate::bmff::box_search(
                        media.as_ref(),
                        scope,
                        (kind.as_deref(), with_message, from),
                        ctx.cancel.flag(),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Résumé d'un MP4 (M8b, MP4.OPEN.01) : forme, pistes (sans la pseudo-piste des
    /// événements), fragments (créneau `"mp4_summary"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotMp4 }`.
    pub fn mp4_summary(&self, session: SessionId) -> Result<Reply<Mp4Summary>, ApiError> {
        let reply = self.bmff_media(session).and_then(|(media, _)| {
            self.core.sched.query_api(
                session,
                "mp4_summary",
                |value| JobResult::Mp4Summary { value },
                JobResult::into_mp4_summary,
                move |_ctx| crate::bmff::summary(media.as_ref()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Rouvre le fragment seul de la session avec le segment d'initialisation `init` (chemin ou
    /// URL ; M8b, MP4.FRAG.01, UI.MP4.FRAG.01) : init contrôlé et fragment ouvert dans une
    /// nouvelle base (`Registry::open_with_init`) ; accepté, la session du fragment est fermée
    /// et la nouvelle rendue (comme `analyze_variant`) ; refusé, la session du fragment reste
    /// ouverte. Lit les têtes du fragment et de l'init avant de rendre la main.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotFragment }`,
    /// `InvalidRequest { path }` (init vide ou URL illisible), `InitIncompatible`
    /// (`mp4-init-incompatible`), `Io`, `Workspace`.
    pub fn set_init_segment(&self, session: SessionId, init: &str) -> Result<SessionId, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        if media.bmff().is_none()
            || crate::bmff::kind_of(media.as_ref()) != ma_open::BmffKind::Fragment
        {
            return Err(ApiError::Unsupported {
                reason: UnsupportedReason::NotFragment,
            });
        }
        drop(media);
        let bad = || ApiError::InvalidRequest {
            field: RequestField::Path,
        };
        let fragment = location_of(&s.path.to_string_lossy()).ok_or_else(bad)?;
        let init = location_of(init).ok_or_else(bad)?;
        // Résolveur choisi d'après le fragment seul : un fragment local peut désigner un init
        // local ou distant ; la règle d'origine (fragment distant ⇒ pas d'init local, Ruling 11
        // de M8a) est appliquée par `Registry::open_with_init`.
        let origin = match &fragment {
            Location::Url(u) if u.scheme() != "file" => Origin::Remote,
            _ => Origin::Local,
        };
        let core = &self.core;
        let workspace = core.session_workspace()?;
        let locale = core.settings.get().ui.language.locale();
        let store = workspace
            .create_store(core.store_options(locale))
            .map_err(|e| convert::workspace_error(&e))?;
        let cache = match workspace.create_seg_cache() {
            Ok(c) => c,
            Err(e) => {
                store.discard();
                return Err(convert::workspace_error(&e));
            }
        };
        let client = match core.http_client() {
            Ok(c) => c,
            Err(e) => {
                store.discard();
                return Err(e);
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let input = VariantInput {
            resolver: core.net_resolver(&client, &cancel, &origin),
            cache,
            cancel,
            workspace,
            reconstructed: None,
            dash_indexes: None,
        };
        let media: Arc<dyn MediaFile> = Arc::from(
            core.registry()
                .open_with_init(&fragment, &init, input, store)
                .map_err(|e| convert::open_error(&e))?,
        );
        // La session du fragment a pu être fermée pendant le contrôle.
        if let Err(e) = self.open_session(session) {
            core.close_media(media.as_ref());
            return Err(e);
        }
        let inherited = s.lock().net.inherited.clone();
        let next = self.new_session_with(&s.path, false, None);
        next.same_file_as(&s);
        {
            let mut d = next.lock();
            d.search.created(locale);
            d.net.register(&client);
            d.net.inherited = inherited;
        }
        let id = next.id;
        self.spawn_session(&next, move |core, n| core.ready(n, media, None));
        Ok(id)
    }

    /// Page des événements (M8a, SEG.EVENT.01, SEG.EVENT.02) à partir du rang `from`, ceux du
    /// segment `segment` s'il est donné (octets du segment et balises de sa playlist) ; aussi
    /// ceux d'un fichier MP4 seul (`emsg`, `emib`, MP4.EVENT.01 ; sans table, `segment` donné :
    /// `Unsupported { NotOtt }`). Ordre `order` (Tâche 19) : par temps, `from` est un rang ;
    /// `at_seq` (par temps) : page qui commence à cet événement, son rang dans `EventPage::from`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotOtt }` (ni
    /// variante OTT ni MP4), `InvalidRequest { segment }`, erreurs de la base.
    pub fn events(
        &self,
        session: SessionId,
        from: u64,
        count: u32,
        segment: Option<u32>,
        order: Option<crate::api::EventOrder>,
        at_seq: Option<u64>,
    ) -> Result<Reply<crate::api::EventPage>, ApiError> {
        let reply = self.event_media(session).and_then(|(media, _, video)| {
            self.core.sched.query_api(
                session,
                "events",
                |value| JobResult::Events { value },
                JobResult::into_events,
                move |_ctx| {
                    ott::events(
                        media.as_ref(),
                        video,
                        (from, count),
                        segment,
                        (order.unwrap_or_default(), at_seq),
                    )
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Marques de la barre de position de la variante (M8a) : limites des segments, événements
    /// en `buckets` cases (1 à 10 000), zones reconstituées.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NotOtt }`,
    /// `InvalidRequest { buckets }`, erreurs de la base.
    pub fn ott_marks(
        &self,
        session: SessionId,
        buckets: u32,
    ) -> Result<Reply<crate::api::OttMarks>, ApiError> {
        let reply = self.ott_media(session).and_then(|(media, _, _)| {
            self.core.sched.query_api(
                session,
                "ott_marks",
                |value| JobResult::OttMarks { value },
                JobResult::into_ott_marks,
                move |ctx| {
                    let cancel = || ctx.cancel.is_cancelled();
                    ott::ott_marks(media.as_ref(), buckets, &cancel)
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Texte d'une playlist du manifeste (M8a) : texte d'origine intact, lignes des segments
    /// reconstitués insérées à leur place (HLS.RECON.07), messages par ligne. En mémoire.
    /// `original` : texte d'origine à part, que plus aucune copie n'a (une copie s'ouvre par le texte
    /// reçu) ; toujours refusé.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`, `InvalidRequest { playlist }`
    /// (playlist absente, ou `original`).
    pub fn manifest_text(
        &self,
        session: SessionId,
        playlist: crate::api::ManifestRef,
        original: bool,
    ) -> Result<Reply<crate::api::ManifestText>, ApiError> {
        let value = self
            .ott_ctx(session)
            .and_then(|(_, ctx)| ott::manifest_text(&ctx.state, playlist, original));
        self.still_open(session)?;
        value.map(|value| Reply::Ready { session, value })
    }

    /// Tolérance de l'alignement des segments en vigueur (ms ; 0 : automatique).
    fn align_tolerance(&self) -> f64 {
        f64::from(
            self.core
                .settings
                .get()
                .ott
                .unwrap_or_default()
                .align_tolerance_ms,
        )
    }

    /// Résumé des variantes et rendus du manifeste (M8a). En mémoire.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`.
    pub fn variants(
        &self,
        session: SessionId,
    ) -> Result<Reply<crate::api::VariantsSummary>, ApiError> {
        let tolerance = self.align_tolerance();
        let value = self
            .ott_ctx(session)
            .map(|(_, ctx)| ott::variants(&ctx.state, ctx.which, tolerance));
        self.still_open(session)?;
        value.map(|value| Reply::Ready { session, value })
    }

    /// Messages par ligne d'une playlist (M8d), sans son texte : ceux que compte `manifest_text`,
    /// relus à chaque changement du rapport. En mémoire.
    ///
    /// # Errors
    /// Ceux de [`Engine::manifest_text`].
    pub fn manifest_counts(
        &self,
        session: SessionId,
        playlist: crate::api::ManifestRef,
    ) -> Result<Reply<crate::api::ManifestCounts>, ApiError> {
        let value = self
            .ott_ctx(session)
            .and_then(|(_, ctx)| ott::manifest_counts(&ctx.state, playlist));
        self.still_open(session)?;
        value.map(|value| Reply::Ready { session, value })
    }

    /// Page des segments calculés d'un MPD (M8d, DASH.SEG.02), à partir du rang `from` : de la
    /// variante `variant`, ou du rendu `rendition` s'il est donné ; vide pour une Representation qui
    /// n'en a pas (HLS, `SegmentList`, `SegmentBase`).
    /// Un segment dont l'URL n'est pas calculable n'a pas de ligne, son rang manque. En mémoire.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`, `InvalidRequest { count }` (plus de
    /// `MAX_COMPUTED_PAGE`), `InvalidRequest { variant }`, `InvalidRequest { rendition }`.
    pub fn computed_segments(
        &self,
        session: SessionId,
        variant: u32,
        rendition: Option<u32>,
        from: u32,
        count: u32,
    ) -> Result<Reply<crate::api::ComputedPage>, ApiError> {
        let value = self.ott_ctx(session).and_then(|(_, ctx)| {
            if count > crate::api::MAX_COMPUTED_PAGE {
                return Err(ApiError::InvalidRequest {
                    field: RequestField::Count,
                });
            }
            let which = rendition.map_or(VariantRef::Variant(variant), VariantRef::Rendition);
            ott::computed_segments(&ctx.state, which, from, count)
        });
        self.still_open(session)?;
        value.map(|value| Reply::Ready { session, value })
    }

    /// Alignement des segments entre variantes (M8a, HLS.CHECK.07), sous la tolérance en
    /// vigueur. En mémoire.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `Unsupported { NotOtt }`.
    pub fn segment_alignment(
        &self,
        session: SessionId,
        from: u32,
        count: u32,
    ) -> Result<Reply<crate::api::AlignmentPage>, ApiError> {
        let tolerance = self.align_tolerance();
        let value = self
            .ott_ctx(session)
            .map(|(_, ctx)| ott::alignment_page(&ctx.state, from, count, tolerance));
        self.still_open(session)?;
        value.map(|value| Reply::Ready { session, value })
    }

    /// Espace de travail des ouvertures (celui de `logs.work_dir` s'il est ouvert, sinon celui
    /// du démarrage).
    fn current_workspace(&self) -> Arc<Workspace> {
        self.custom_workspace()
            .unwrap_or_else(|| Arc::clone(&self.core.workspace))
    }

    /// Occupation de l'espace de travail (M8a, méthode globale).
    ///
    /// # Errors
    /// `Workspace` : dossier illisible.
    pub fn workspace_usage(&self) -> Result<crate::api::WorkspaceUsageView, ApiError> {
        let ws = self.current_workspace();
        let u = ws.usage().map_err(|e| convert::workspace_error(&e))?;
        let open = self.lock().session.as_ref().is_some_and(|s| !s.is_closed());
        Ok(crate::api::WorkspaceUsageView {
            used_bytes: u.used_bytes,
            max_bytes: u.max_bytes,
            free_disk_bytes: u.free_disk_bytes,
            can_empty: !open,
        })
    }

    /// Vide l'espace de travail (M8a, WORK.EMPTY.01, méthode globale) : bases et caches des
    /// instances arrêtées et de celle-ci. Refusé tant qu'un contenu est ouvert.
    ///
    /// # Errors
    /// `Workspace` (`store-workspace-busy` : contenu ouvert, ou base pas encore supprimée).
    pub fn empty_workspace(&self) -> Result<crate::api::CleanupSummary, ApiError> {
        let busy = || ApiError::Workspace {
            message: MsgRef {
                id: ma_store::WORKSPACE_BUSY.id.to_owned(),
                params: Vec::new(),
            },
        };
        if self.lock().session.as_ref().is_some_and(|s| !s.is_closed()) {
            return Err(busy());
        }
        // Tenue jusqu'au bout : un téléchargement lancé pendant le vidage ne perd pas ses fichiers.
        let Some(_idle) = self.core.downloads.idle() else {
            return Err(busy());
        };
        let ws = self.current_workspace();
        let before = ws.usage().map_or(0, |u| u.used_bytes);
        let report = ws.empty().map_err(|e| match e {
            ma_store::StoreError::Busy => busy(),
            e => convert::workspace_error(&e),
        })?;
        let after = ws.usage().map_or(0, |u| u.used_bytes);
        Ok(crate::api::CleanupSummary {
            removed_files: u32::try_from(report.removed.len()).unwrap_or(u32::MAX),
            freed_bytes: before.saturating_sub(after),
        })
    }

    /// Télécharge la ressource `request.url` (`http`, `https`) dans la destination
    /// `request.dest` (M8c, `NET.DL.01`, méthode globale), sur un fil dédié : rend
    /// l'identifiant sans attendre ; l'état suit par `Event::Download` (`running` d'abord) et
    /// `download_info`. Réglages réseau courants (délais, reprises, CA, certificats ignorés).
    /// Fini, `DownloadInfo::path` est le fichier à ouvrir par `open`. Voir `crate::download`.
    ///
    /// # Errors
    /// `InvalidRequest { url }` : URL illisible, ou d'un autre schéma que `http`, `https` ;
    /// `InvalidRequest { dash }` : copies HLS et DASH demandées ensemble ; `InvalidRequest { folder }` :
    /// nom de dossier que l'application n'a pas pu annoncer. Les autres
    /// échecs (espace, client, réseau, place) rendent le téléchargement `failed`.
    // Signature fixée par le plan M8c (Tâche 9b) : la requête du contrat, passée par valeur.
    #[allow(clippy::needless_pass_by_value)]
    pub fn download_start(&self, request: DownloadRequest) -> Result<DownloadId, ApiError> {
        let url = url::Url::parse(&request.url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .ok_or(ApiError::InvalidRequest {
                field: RequestField::Url,
            })?;
        let copy = match (&request.hls, &request.dash) {
            (Some(_), Some(_)) => {
                return Err(ApiError::InvalidRequest {
                    field: RequestField::Dash,
                });
            }
            (Some(c), None) => Some(download::LocalCopy::hls(c)),
            (None, Some(c)) => Some(download::LocalCopy::dash(c)),
            (None, None) => None,
        };
        let folder = match &request.folder {
            Some(f) => Some(CopyName::parse(f).ok_or(ApiError::InvalidRequest {
                field: RequestField::Folder,
            })?),
            None => None,
        };
        let core = &self.core;
        let entry = core
            .downloads
            .create(&request.url, request.dest, copy.is_some());
        let id = entry.info().id;
        download::emit(&core.hub, entry.info());
        let target = match request.dest {
            DownloadDest::Workspace => match core.session_workspace() {
                Ok(ws) => download::Target::Workspace(ws),
                Err(e) => {
                    download::fail_now(&core.hub, &entry, e);
                    return Ok(id);
                }
            },
            DownloadDest::Downloads => download::Target::Dir(core.user_downloads.clone()),
        };
        let client = match core.http_client() {
            Ok(c) => c,
            Err(e) => {
                download::fail_now(&core.hub, &entry, e);
                return Ok(id);
            }
        };
        let read_timeout_ms = core
            .settings
            .get()
            .network
            .unwrap_or_default()
            .read_timeout_ms;
        download::spawn(download::Job {
            entry,
            downloads: Arc::clone(&core.downloads),
            url,
            client,
            target,
            hub: Arc::clone(&core.hub),
            journal: Arc::clone(&core.journal),
            read_timeout_ms,
            copy,
            folder,
        });
        Ok(id)
    }

    /// Plan d'une copie locale HLS (M8c, `NET.DL.02`) : lit le maître (ou la playlist média)
    /// `url` et les playlists des variantes, rend les variantes proposées, l'estimation de la
    /// taille de `choice`, la place disponible dans `dest` et le dossier où la copie s'écrira, au nom
    /// de la date `date`. Délai borné (réglages réseau, et 60 s pour l'ensemble).
    ///
    /// # Errors
    /// `InvalidRequest { url }` : URL autre que `http(s)` ; `InvalidRequest { date }` : pas un jour
    /// « AAAA-MM-JJ » ; `Io { net }` : lecture impossible
    /// (`Protocol` si ce n'est pas une playlist HLS) ; `Workspace` : destination introuvable ;
    /// `Download` : manifeste hors budget, ou dossier choisi que des lecteurs liraient autrement.
    // Signature de la table des méthodes : la requête est passée par valeur.
    #[allow(clippy::needless_pass_by_value)]
    pub fn download_plan(
        &self,
        url: String,
        choice: HlsCopyChoice,
        dest: DownloadDest,
        date: Option<String>,
    ) -> Result<HlsCopyPlanView, ApiError> {
        let copy = download::LocalCopy::hls(&choice);
        let planned = self.copy_plan(&url, copy, dest, date.as_deref())?;
        Ok(download::plan_view(planned))
    }

    /// Retire les fichiers partiels de téléchargements laissés par une instance tuée (`NET.DL.01`,
    /// décision du porteur du 2026-12-26) : dans l'espace de travail, celui choisi dans les réglages
    /// s'il y en a un, et le dossier Téléchargements. À appeler une fois, au lancement de
    /// l'application ; rend la main aussitôt (fil à part) et n'échoue jamais. Pas fait par
    /// [`Engine::start`] : un moteur de test ne lit pas le vrai dossier Téléchargements.
    pub fn sweep_unfinished_downloads(&self) {
        let core = &self.core;
        let chosen = core.settings.get().logs.and_then(|l| l.work_dir);
        let chosen = chosen.map(PathBuf::from).filter(|d| d.is_absolute());
        let work = [Some(core.workspace.dir().to_owned()), chosen];
        download::sweep_unfinished(work, core.user_downloads.clone());
    }

    /// Plan d'une copie locale DASH (M8d, `NET.DL.03`) : lit le MPD `url`, rend ses
    /// Representations, l'estimation de la taille de `choice` et la place disponible dans `dest`.
    /// Mêmes délais que [`Self::download_plan`].
    ///
    /// # Errors
    /// Celles de [`Self::download_plan`] (`Protocol` si ce n'est pas un MPD).
    // Signature de la table des méthodes : la requête est passée par valeur.
    #[allow(clippy::needless_pass_by_value)]
    pub fn download_plan_dash(
        &self,
        url: String,
        choice: DashCopyChoiceView,
        dest: DownloadDest,
        date: Option<String>,
    ) -> Result<DashCopyPlanView, ApiError> {
        let copy = download::LocalCopy::dash(&choice);
        let planned = self.copy_plan(&url, copy, dest, date.as_deref())?;
        Ok(download::plan_view_dash(planned))
    }

    /// Plan de la copie `copy` de `url`, son dossier et la place disponible dans `dest`.
    fn copy_plan(
        &self,
        url: &str,
        copy: download::LocalCopy,
        dest: DownloadDest,
        date: Option<&str>,
    ) -> Result<download::Planned, ApiError> {
        let url = url::Url::parse(url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .ok_or(ApiError::InvalidRequest {
                field: RequestField::Url,
            })?;
        let name = download::copy_name(&url, date)?;
        let core = &self.core;
        let target = match dest {
            DownloadDest::Workspace => download::Target::Workspace(core.session_workspace()?),
            DownloadDest::Downloads => download::Target::Dir(core.user_downloads.clone()),
        };
        let client = core.http_client()?;
        download::plan(&core.downloads, &client, &url, copy, &target, name)
    }

    /// Arrête le téléchargement `download` (M8c) : son fichier partiel est supprimé, l'état
    /// `cancelled` suit en moins de 500 ms. Sans effet s'il est fini.
    ///
    /// # Errors
    /// `InvalidRequest { download }` : téléchargement inconnu.
    pub fn download_cancel(&self, download: DownloadId) -> Result<(), ApiError> {
        self.core.downloads.cancel(download)
    }

    /// État du téléchargement `download` (M8c).
    ///
    /// # Errors
    /// `InvalidRequest { download }` : téléchargement inconnu (ou oublié : seuls les 64 derniers
    /// finis sont gardés).
    pub fn download_info(&self, download: DownloadId) -> Result<DownloadInfo, ApiError> {
        self.core.downloads.get(download).map(|e| e.info())
    }

    /// Session courante, ou la dernière (fermée, ou en échec avec son erreur) jusqu'à
    /// l'ouverture suivante ; `Idle` avant la première. Méthode globale du moteur : la session
    /// est dans la réponse (`api::Session::session`).
    #[must_use]
    pub fn session(&self) -> ApiSession {
        // Verrou du moteur rendu avant de lire le média (`ma-open`).
        let current = self.lock().session.clone();
        current.map_or_else(session::idle, |s| s.info())
    }

    /// Messages du cycle de vie, les [`lifecycle::LIFECYCLE_CAP`] derniers. Méthode globale du
    /// moteur (journal de toutes les sessions) : la réponse ne cite pas de session.
    #[must_use]
    pub fn lifecycle(&self) -> Lifecycle {
        Lifecycle {
            messages: self.core.journal.messages(),
        }
    }

    /// Espace de travail ouvert pour `logs.work_dir` (dossier personnalisé), s'il y en a un.
    /// Hors du contrat de l'interface : le binaire le prend avant d'arrêter le moteur, et attend
    /// d'en être le dernier détenteur (bases de la session supprimées) avant de le lâcher, ce
    /// qui rend son verrou d'instance (comme pour l'espace partagé).
    #[must_use]
    pub fn custom_workspace(&self) -> Option<Arc<Workspace>> {
        self.core
            .custom_workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|(_, ws)| Arc::clone(ws))
    }

    /// Vérifie, après un travail, que `session` est encore la session courante ouverte.
    fn still_open(&self, session: SessionId) -> Result<(), ApiError> {
        self.open_session(session).map(|_| ())
    }

    /// Tâches de la session.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`.
    pub fn jobs(&self, session: SessionId) -> Result<Answer<Jobs>, ApiError> {
        self.open_session(session)?;
        let value = Jobs {
            jobs: self.core.sched.jobs(session),
        };
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Annule la tâche `job` de la session ; rend la main sans attendre son arrêt.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `UnknownJob` (tâche inconnue ou d'une autre session).
    pub fn cancel_job(&self, session: SessionId, job: JobId) -> Result<(), ApiError> {
        let s = self.open_session(session)?;
        if self.core.sched.job_session(job) != Some(session) {
            return Err(ApiError::UnknownJob { job });
        }
        Core::buffers_stopped(&mut s.lock(), job);
        self.core.sched.cancel(job)
    }

    /// Résultat d'une tâche finie ou d'une requête différée (`Reply::Deferred`) ;
    /// `NotReady { reason: JobRunning }` tant qu'elle tourne. Pris une seule fois.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `UnknownJob`, `NotReady`, ou l'erreur de la tâche.
    pub fn job_result(
        &self,
        session: SessionId,
        job: JobId,
    ) -> Result<Answer<JobResult>, ApiError> {
        self.open_session(session)?;
        if self.core.sched.job_session(job) != Some(session) {
            return Err(ApiError::UnknownJob { job });
        }
        let value = self.core.sched.take_result::<JobResult>(job)?;
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Réglages courants. Méthode globale du moteur (sans session) : la réponse ne cite pas de
    /// session.
    #[must_use]
    pub fn settings(&self) -> Settings {
        self.core.settings.get()
    }

    /// Valide, ramène aux bornes et applique en mémoire ; rend la valeur gardée. Les messages des
    /// valeurs ramenées (`settings-clamped`) passent par `lifecycle()` et `Event::Lifecycle`
    /// avant le retour. Méthode globale du moteur (sans session), sous 100 ms comme les autres :
    /// l'écriture atomique du fichier (fichier temporaire, `fsync`, `rename`) se fait sur le fil
    /// `ma-settings`, la dernière valeur demandée gagnant ; son échec arrive plus tard au journal
    /// (`settings-write-failed`), la valeur restant appliquée. Le reste (service d'images,
    /// relance TR, index de recherche) part en tâche de fond.
    ///
    /// # Errors
    /// Aucune aujourd'hui (les valeurs hors bornes sont ramenées, pas refusées) ; le `Result`
    /// réserve au contrat les refus de validation (`InvalidRequest`).
    ///
    /// Décodage matériel et `jump_gops` s'appliquent aussitôt (D15) : le service d'images de la
    /// session est reconstruit. Un changement de `[tr101290]` relance l'analyse TR de la session
    /// s'il y en a une (et les débits s'ils ont été lancés avec elle, `launch.rs`). Un changement
    /// de langue reconstruit l'index de recherche du rapport en tâche de fond (`SearchRebuild`).
    pub fn set_settings(&self, s: Settings) -> Result<Settings, ApiError> {
        self.set_settings_if(s, None)
    }

    /// [`Engine::set_settings`] conditionnelle (méthode `set_settings` du contrat, champ
    /// `expected`) : avec `expected`, la valeur n'est appliquée que si les réglages courants
    /// valent `expected`, la valeur lue sur laquelle `s` a été calculée ; comparaison et
    /// application se font sous le même verrou que la mémorisation d'une extension à
    /// l'ouverture (`remember`), qu'une écriture de l'interface ne peut donc plus effacer.
    ///
    /// # Errors
    /// `SettingsChanged` : les réglages courants diffèrent de `expected` ; rien n'est appliqué
    /// ni écrit, aucun message.
    pub(crate) fn set_settings_if(
        &self,
        s: Settings,
        expected: Option<Settings>,
    ) -> Result<Settings, ApiError> {
        let (kept, messages) = match expected {
            None => self.core.settings.set(s),
            Some(e) => self
                .core
                .settings
                .set_if(&e, s)
                .ok_or(ApiError::SettingsChanged)?,
        };
        self.core.journal.push_all(messages);
        // Borne de l'espace de travail : tout de suite (WORK.MAX.01).
        self.core.apply_workspace_max();
        // `ma-frames` compare aux réglages de son service et ne le reconstruit que s'ils
        // diffèrent.
        // Toujours : la comparaison se fait sous le verrou de la session (`launch.rs`).
        let current = self.lock().session.clone();
        if let Some(session) = &current {
            self.core.tr_settings_changed(session);
            self.core.timing_settings_changed(session);
            // Le réglage de lancement peut demander la passe ; une règle changée, jamais.
            self.core.auto_buffers(session);
            self.core.language_changed(session);
            // Sourdine du rapport : vaut tout de suite pour la base de la session ouverte.
            if let Some(media) = session.media() {
                let mute = kept.report.mute_after;
                media.store().set_mute_after((mute != 0).then_some(mute));
            }
        }
        let frames = current.and_then(|s| s.lock().frames.clone());
        if let Some(f) = frames {
            f.video_changed();
        }
        Ok(kept)
    }

    /// Arbre de structure du fichier et état agrégé de chaque nœud (STRUCT.TREE.07, voir
    /// `structure.rs`) ; lit la base (compteurs et états TR des analyses courantes), donc
    /// différable. Accesseur de l'état fusionné par `Event::StructureChanged`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }` (fichier pas encore ouvert), erreurs
    /// de la base.
    pub fn structure(&self, session: SessionId) -> Result<Reply<Structure>, ApiError> {
        let s = self.open_session(session)?;
        let Some(media) = s.media() else {
            // Manifeste lu, variante pas encore ouverte (attente de sa reconstitution) : arbre
            // du manifeste tout de suite (PERF.OTT.OPEN.01).
            let ott = s.lock().ott.clone();
            return match ott {
                Some(ctx) => Ok(Reply::Ready {
                    session,
                    value: ott::manifest_only_structure(&ctx.state, ctx.which),
                }),
                None => Err(ApiError::NotReady {
                    reason: NotReadyReason::Opening,
                }),
            };
        };
        let ott = s
            .lock()
            .ott
            .as_ref()
            .map(|c| (Arc::clone(&c.state), c.which));
        drop(s);
        let reply = self.core.sched.query_api(
            session,
            "structure",
            |value| JobResult::Structure { value },
            JobResult::into_structure,
            move |_ctx| {
                let inner = structure::read(media.as_ref())?;
                Ok(match ott {
                    // Session de manifeste (M8a) : racine `manifest`, variantes et rendus.
                    Some((state, which)) => {
                        ott::manifest_structure(inner, &state, which, media.progress().complete)
                    }
                    None => inner,
                })
            },
        );
        self.still_open(session)?;
        reply
    }

    /// Session ouverte `session`, son média et la source de sa piste `video` ; verrous du moteur
    /// et de la session rendus.
    fn video_source(&self, session: SessionId, video: u32) -> Result<VideoSource, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        // Variante chiffrée (SAMPLE-AES) : index du TS, AU jamais lues (M8a).
        let src = media
            .index_source(video)
            .ok_or(ApiError::UnknownVideo { video })?;
        Ok((s, media, src))
    }

    /// Rend `video` piste montrée de la session (`FileInfo::video`) ; la réponse cite la session.
    /// Elle situe désormais les messages de son programme qui ne sont à aucune vidéo (RPT.VIDEO.01) :
    /// les images du rapport et des occurrences TR 101 290 sont à relire. Le contrôle vidéo la prend juste
    /// après celle en cours.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`.
    pub fn select_video(&self, session: SessionId, video: u32) -> Result<Answer<()>, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        // Lu hors du verrou de la session (code de `ma-open`).
        if media.index_source(video).is_none() {
            return Err(ApiError::UnknownVideo { video });
        }
        let mut d = s.lock();
        if d.state == SessionState::Closed {
            return Err(ApiError::SessionClosed { session });
        }
        d.video = Some(video);
        // La passe des buffers de la précédente s'arrête.
        self.core.leave_buffers(&mut d, video);
        // Son timing, s'il part seul (pendant l'indexation : à sa fin).
        if d.index_done {
            self.core.auto_timing(&s, &mut d, &media);
        }
        drop(d);
        self.core.auto_buffers(&s);
        // Contrôlée juste après celle en cours (P1).
        if let Some(sa) = media.syntax_analysis() {
            sa.prefer(video);
        }
        Ok(Answer { session, value: () })
    }

    /// `count` images du mode à partir de l'image `pres_idx`, `count` ≤ `MAX_WINDOW`, en ordre de
    /// présentation (vignettes, voir `frames.rs`) ; lit le détail des images en base, donc
    /// différable.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`,
    /// `InvalidRequest { field: "count" }`, erreurs de la base.
    pub fn frames_window(
        &self,
        session: SessionId,
        video: u32,
        mode: NavMode,
        pres_idx: u32,
        count: u32,
    ) -> Result<Reply<FramesWindow>, ApiError> {
        let (_, media, src) = self.video_source(session, video)?;
        if count > MAX_WINDOW {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Count,
            });
        }
        let reply = self.core.sched.query_api(
            session,
            "frames_window",
            |value| JobResult::FramesWindow { value },
            JobResult::into_frames_window,
            move |ctx| {
                frames::window(
                    media.as_ref(),
                    src.as_ref(),
                    video,
                    mode,
                    pres_idx,
                    count,
                    &ctx.cancel,
                )
            },
        );
        self.still_open(session)?;
        reply
    }

    /// Cibles des six boutons depuis l'image `pres_idx` dans le mode `mode` (NAV.BTN.01, voir
    /// `frames.rs`) ; ne lit que la table d'images en mémoire, sur le fil appelant, chaque marche
    /// et chaque recherche bornée à `MAX_NAV_SCAN` entrées ; les bouts décodables sont gardés
    /// dans la session, un jeu par piste.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`.
    pub fn nav_targets(
        &self,
        session: SessionId,
        video: u32,
        mode: NavMode,
        pres_idx: u32,
    ) -> Result<Answer<NavTargets>, ApiError> {
        let (s, media, src) = self.video_source(session, video)?;
        // Lu avant la table : un index complet a déjà publié toutes ses images.
        let complete = media.progress().complete;
        let cached = s.lock().nav_ends(video);
        // Calculé hors du verrou de la session (table de `ma-open`).
        let (value, ends) = frames::targets(src.as_ref(), video, complete, cached, mode, pres_idx);
        s.lock().keep_nav_ends(ends);
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// « Aller à l'image N » : `Frame` si publiée, `None` au-delà de la dernière d'un index
    /// fini, `Unknown` si pas encore indexée.
    ///
    /// Une image publiée mais non décodable (image de tête sautable du premier RAP, image d'avant
    /// le premier RAP) rend aussi `Frame` : la demande de son image peut alors échouer. Un index
    /// arrêté avant la fin (tâche annulée, échec) n'est jamais complet : au-delà de la partie
    /// publiée, la réponse reste `Unknown`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`.
    pub fn goto_frame(
        &self,
        session: SessionId,
        video: u32,
        pres_idx: u32,
    ) -> Result<Answer<GotoFrame>, ApiError> {
        let (_, media, src) = self.video_source(session, video)?;
        let complete = media.progress().complete;
        let value = GotoFrame {
            video,
            pres_idx,
            target: frames::goto(src.as_ref(), complete, pres_idx),
        };
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Images de la session ouverte `session` (fil `ma-frames` lancé à la première demande).
    fn frames_of(
        &self,
        s: &Arc<Session>,
        media: Arc<dyn MediaFile>,
    ) -> Result<Arc<Frames>, ApiError> {
        let mut d = s.lock();
        if d.state == SessionState::Closed {
            return Err(ApiError::SessionClosed { session: s.id });
        }
        if let Some(f) = &d.frames {
            return Ok(Arc::clone(f));
        }
        let f =
            Arc::new(Frames::start(s.id, media, self.core.frames_env(s)).map_err(|_| internal())?);
        d.frames = Some(Arc::clone(&f));
        Ok(f)
    }

    /// Images de la session ouverte `session`, si une image y a été demandée.
    fn frames_if_any(&self, session: SessionId) -> Result<Option<Arc<Frames>>, ApiError> {
        let s = self.open_session(session)?;
        let f = s.lock().frames.clone();
        Ok(f)
    }

    /// Demande une image de la vue ; rend aussitôt son ticket. L'issue arrive par `Event::Frame`
    /// (et se relit par `wait_frame`) ; une demande plus récente rend les précédentes
    /// `Cancelled` (voir `image.rs`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`,
    /// `InvalidRequest { field }` (`out_width`, `out_height` nuls, ou `region` vide).
    pub fn request_frame(
        &self,
        session: SessionId,
        req: FrameRequest,
    ) -> Result<Answer<FrameTicket>, ApiError> {
        let (s, media, _) = self.video_source(session, req.video)?;
        decodable(media.as_ref(), req.video)?;
        check_out(req.out_width, req.out_height)?;
        if req.region.is_some_and(|r| r.width == 0 || r.height == 0) {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Region,
            });
        }
        let frames = self.frames_of(&s, media)?;
        let (value, alive) = frames.request_frame(req, self.core.gate.nav_begin());
        if !alive {
            forget_frames(&s, &frames);
        }
        drop(s);
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Vignettes : demandes « proches » de l'image entière de chaque `pres_idx` (au plus
    /// [`MAX_THUMBNAILS`]) à la taille `out_width × out_height`, servies quand la vue n'attend
    /// rien. Remplace l'ensemble demandé : les demandes hors du nouvel ensemble finissent
    /// `Cancelled`. Une vignette déjà demandée garde son ticket (voir `image.rs`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`,
    /// `InvalidRequest { field }` (`pres_idx` trop long, `out_width` ou `out_height` nuls).
    pub fn request_thumbnails(
        &self,
        session: SessionId,
        video: u32,
        pres_idx: Vec<u32>,
        out_width: u32,
        out_height: u32,
    ) -> Result<Answer<Thumbnails>, ApiError> {
        let (s, media, _) = self.video_source(session, video)?;
        decodable(media.as_ref(), video)?;
        if pres_idx.len() > MAX_THUMBNAILS {
            return Err(ApiError::InvalidRequest {
                field: RequestField::PresIdx,
            });
        }
        check_out(out_width, out_height)?;
        let frames = self.frames_of(&s, media)?;
        let (tickets, alive) = frames.request_thumbnails(video, pres_idx, (out_width, out_height));
        let value = Thumbnails { tickets };
        if !alive {
            forget_frames(&s, &frames);
        }
        drop(s);
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Issue du ticket : attend au plus `min(timeout, QUERY_BUDGET)` ; `value == None` si elle
    /// n'est pas encore là (l'appelant rappelle, ou suit `Event::Frame`).
    ///
    /// Après une panique du fil d'images de la session, son registre est oublié à la demande
    /// suivante : sur les tickets qu'il portait, `wait_frame` rend alors `InvalidRequest
    /// { field: "ticket" }`, alors que leur issue (`Internal`) a bien été rendue, une fois, par
    /// `Event::Frame`. L'événement fait foi.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `InvalidRequest { field: "ticket" }` (ticket inconnu ou
    /// oublié), ou l'erreur de la demande (`Cancelled`, `Io`, `NotDecodable`, `Decode`,
    /// `UnknownFrame` (`FrameIndex::Pres`), `Unsupported { Codec }`,
    /// `InvalidRequest { field: "region" }`…).
    pub fn wait_frame(
        &self,
        session: SessionId,
        ticket: FrameTicket,
        timeout: Duration,
    ) -> Result<Answer<Option<FrameDescriptor>>, ApiError> {
        let frames = self
            .frames_if_any(session)?
            .ok_or(ApiError::InvalidRequest {
                field: RequestField::Ticket,
            })?;
        let value = frames.wait(ticket, timeout.min(QUERY_BUDGET))?;
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Octets de l'image d'un ticket encore gardé (les 2 dernières images de la vue, les 256
    /// vignettes les plus récentes) ; `None` sinon. Hors JSON, sans `Answer`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`.
    pub fn frame_pixels(
        &self,
        session: SessionId,
        ticket: FrameTicket,
    ) -> Result<Option<Arc<FramePixels>>, ApiError> {
        let value = self.frames_if_any(session)?.and_then(|f| f.pixels(ticket));
        self.still_open(session)?;
        Ok(value)
    }

    /// Mode de décodage effectif du service d'images de la session (`Unknown` avant la première
    /// image, `Unavailable` si l'ouverture du décodeur a été refusée) ; accesseur de l'état
    /// fusionné par `Event::DecodeMode`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`.
    pub fn decode_mode(&self, session: SessionId) -> Result<Answer<DecodeModeName>, ApiError> {
        let value = self
            .frames_if_any(session)?
            .map_or(DecodeModeName::Unknown, |f| f.mode());
        self.still_open(session)?;
        Ok(Answer { session, value })
    }

    /// Session ouverte `session`, son média et l'accès à la syntaxe de sa piste `video` (gardé
    /// dans la session) ; verrous du moteur et de la session rendus.
    fn syntax_access(&self, session: SessionId, video: u32) -> Result<SyntaxSource, ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        let acc = syntax::access(&s, media.as_ref(), video)?;
        Ok((s, media, acc))
    }

    /// Syntaxe de l'image `decode_idx` de la piste `video` : jeux en vigueur à la fin de l'entrée
    /// (arbre de gauche, chaque unité située dans l'AU qui porte le jeu), unités de l'image
    /// (arbre de droite), voir `syntax.rs`. Relit l'AU et les jeux en base, donc différable
    /// (créneau `"syntax_frame"`) et annulable. Les octets lus (l'AU de l'image et celles qui
    /// portent ses jeux en vigueur) sont gardés pour [`Engine::syntax_bytes`].
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `NotReady { NotCommitted }` (lignes
    /// de l'entrée pas encore validées), `UnknownVideo`, `UnknownFrame` (`FrameIndex::Decode`),
    /// `Unsupported { NoSyntax }` (format sans arbres), `Cancelled`, `Io`.
    pub fn syntax_frame(
        &self,
        session: SessionId,
        video: u32,
        decode_idx: u32,
    ) -> Result<Reply<SyntaxFrame>, ApiError> {
        let reply = self
            .syntax_access(session, video)
            .and_then(|(s, media, acc)| {
                let job = syntax::FrameJob {
                    acc,
                    media,
                    aus: Some(Arc::clone(&s.aus)),
                    video,
                    decode_idx,
                    lane: ReadLane::Query,
                    journal: Arc::clone(&self.core.journal),
                    offset_read: self.core.offset_read.clone(),
                };
                drop(s);
                self.core.sched.query_api(
                    session,
                    "syntax_frame",
                    |value| JobResult::SyntaxFrame { value },
                    JobResult::into_syntax_frame,
                    move |ctx| job.run(&|| ctx.cancel.is_cancelled()),
                )
            });
        // Toute issue, erreur comprise, est vérifiée après coup (une lecture qui échoue sous un
        // fichier fermé devient `SessionClosed`).
        self.still_open(session)?;
        reply
    }

    /// Données Séquence et Image de l'image `decode_idx` de la piste `video` (DATA.SEQ.01,
    /// DATA.PIC.01), grilles des tranches et tiles ; le POC est calculé depuis le point de
    /// reprise. Différable (créneau `"frame_data"`) et annulable.
    ///
    /// # Errors
    /// Celles de [`Engine::syntax_frame`].
    pub fn frame_data(
        &self,
        session: SessionId,
        video: u32,
        decode_idx: u32,
    ) -> Result<Reply<FrameData>, ApiError> {
        let reply = self
            .syntax_access(session, video)
            .and_then(|(_, media, acc)| {
                self.core.sched.query_api(
                    session,
                    "frame_data",
                    |value| JobResult::FrameData { value },
                    JobResult::into_frame_data,
                    move |ctx| {
                        let mut data =
                            syntax::data(&acc, video, decode_idx, ReadLane::Query, &|| {
                                ctx.cancel.is_cancelled()
                            })?;
                        // Variante OTT : segment de l'image et événements actifs (M8a).
                        if media.ott().is_some() {
                            data.segment = ott::frame_segment(media.as_ref(), video, decode_idx);
                            let segment = data.segment.as_ref().map(|b| b.index);
                            data.events =
                                ott::frame_events(media.as_ref(), video, decode_idx, segment);
                        } else if matches!(media.format(), ma_open::FormatKind::Bmff(_)) {
                            // MP4 seul : événements `emsg`/`emib` par l'alignement (MP4.EVENT.01).
                            data.events =
                                ott::frame_events(media.as_ref(), video, decode_idx, None);
                        }
                        // MP4 (M8b) : échantillon de l'image.
                        data.mp4 = crate::bmff::sample_view(media.as_ref(), video, decode_idx);
                        Ok(data)
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Nombre d'images, durée et débit moyen de la piste `video` (DATA.SEQ.01). Presque toujours
    /// en temps constant, mais tant que la fréquence d'images n'est pas fixée, la recherche lit
    /// jusqu'à 16 entrées validées et leurs jeux sur la voie « requêtes » de la base, qui peut
    /// être occupée : différable (créneau `"seq_stats"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`,
    /// `Unsupported { NoSyntax }`, `Io`.
    pub fn seq_stats(&self, session: SessionId, video: u32) -> Result<Reply<SeqStats>, ApiError> {
        let reply = self.syntax_access(session, video).and_then(|(_, _, acc)| {
            self.core.sched.query_api(
                session,
                "seq_stats",
                |value| JobResult::SeqStats { value },
                JobResult::into_seq_stats,
                move |_ctx| syntax::stats(&acc, video),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Séquences de la piste `video` parmi les images indexées, dans l'ordre de décodage. Lit la base et
    /// quelques images, donc différable (créneau `"video_sequences"`) et annulable.
    ///
    /// # Errors
    /// Celles de [`Engine::seq_stats`], `Cancelled`, erreurs de la base.
    pub fn video_sequences(
        &self,
        session: SessionId,
        video: u32,
    ) -> Result<Reply<VideoSequences>, ApiError> {
        let reply = self.syntax_access(session, video).and_then(|(_, _, acc)| {
            self.core.sched.query_api(
                session,
                "video_sequences",
                |value| JobResult::VideoSequences { value },
                JobResult::into_video_sequences,
                move |ctx| sheet::sequences(&acc, video, &|| ctx.cancel.is_cancelled()),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Fiche de la séquence `sequence` de la piste `video` : faits déclarés et mesurés, verdict des règles
    /// de conformité ligne par ligne, avant la fin du contrôle comme après (voir `sheet.rs`). À relire
    /// quand le contrôle avance (`Event::Job` de sa tâche, `Event::ReportCounts`). Lit la base et une image,
    /// donc différable (créneau `"video_sheet"`) et annulable.
    ///
    /// # Errors
    /// Celles de [`Engine::seq_stats`], `NotReady { NotCommitted }` (aucune séquence encore validée,
    /// indexation en cours), `InvalidRequest { field: "sequence" }` (séquence inconnue des images
    /// validées ; toutes le sont dans un flux sans jeu de paramètres, une fois indexé),
    /// `Cancelled`, erreurs de la base.
    pub fn video_sheet(
        &self,
        session: SessionId,
        video: u32,
        sequence: u32,
    ) -> Result<Reply<VideoSheet>, ApiError> {
        let reply = self
            .syntax_access(session, video)
            .and_then(|(s, media, acc)| {
                let core = Arc::clone(&self.core);
                self.core.sched.query_api(
                    session,
                    "video_sheet",
                    |value| JobResult::VideoSheet { value },
                    JobResult::into_video_sheet,
                    move |ctx| {
                        // Relevé au départ de la requête, avant de lire la base.
                        let pass = core.pass(&s, media.as_ref(), video);
                        let at = (video, sequence);
                        sheet::sheet(media.as_ref(), &acc, at, &pass, &|| {
                            ctx.cancel.is_cancelled()
                        })
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Vue de l'onglet Timing de la piste `video` : état de l'analyse, courbes disponibles, ruptures, défauts
    /// et verdict ; à relire quand sa tâche avance (`Event::Job`). Lance l'analyse de timing qui attendait, jamais
    /// celle que l'utilisateur a arrêtée ; `opened` : l'onglet est ouvert, la passe des buffers de la vidéo
    /// choisie de même (voir `buffers.rs`). Différable (créneau `"timing_view"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `UnknownVideo`, `Unsupported { NoVideo }` (format
    /// sans analyse de timing), `Cancelled`, erreurs de la base.
    pub fn timing_view(
        &self,
        session: SessionId,
        video: u32,
        opened: bool,
    ) -> Result<Reply<TimingView>, ApiError> {
        let reply = self.video_source(session, video).and_then(|(s, media, _)| {
            self.core.timing_opened(&s, &media, video);
            if opened {
                self.core.buffers_opened(&s, &media, video);
            }
            let core = Arc::clone(&self.core);
            self.core.sched.query_api(
                session,
                "timing_view",
                |value| JobResult::TimingView { value },
                JobResult::into_timing_view,
                move |ctx| {
                    let cancel = || ctx.cancel.is_cancelled();
                    timing::view(&core, &s, media.as_ref(), video, &cancel)
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Courbes de timing sur une fenêtre de l'axe : points et chiffres clés, déjà pendant l'analyse
    /// (`TimingSeries::complete_to`). Une autre piste audio que celle de l'analyse la relance. Différable
    /// (créneau `"timing_series"`).
    ///
    /// # Errors
    /// Celles de [`Engine::timing_view`] ; `InvalidRequest` (`points`, `curves`, `to`, `audio`).
    pub fn timing_series(
        &self,
        session: SessionId,
        query: SeriesQuery,
    ) -> Result<Reply<TimingSeries>, ApiError> {
        let reply = self
            .video_source(session, query.video)
            .and_then(|(s, media, _)| {
                timing::check(&query)?;
                self.core.timing_opened(&s, &media, query.video);
                let core = Arc::clone(&self.core);
                self.core.sched.query_api(
                    session,
                    "timing_series",
                    |value| JobResult::TimingSeries { value },
                    JobResult::into_timing_series,
                    move |ctx| {
                        let cancel = || ctx.cancel.is_cancelled();
                        timing::series(&core, &s, &media, &query, &cancel)
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Horodatages, arrivée et marge de l'image `decode_idx` de la piste `video`, lus dans l'index, sans
    /// analyse. `eb_delay` : aussi son temps dans EB, d'après la passe des buffers, en relisant quelques secondes
    /// du média. Différable (créneau `"timing_picture"`).
    ///
    /// # Errors
    /// Celles de [`Engine::timing_view`] ; `UnknownFrame`, `NotReady { NotCommitted }` (indexation pas finie),
    /// `NotReady { IndexIncomplete }` (indexation arrêtée).
    pub fn timing_picture(
        &self,
        session: SessionId,
        video: u32,
        decode_idx: u32,
        eb_delay: bool,
    ) -> Result<Reply<PictureTiming>, ApiError> {
        let reply = self.video_source(session, video).and_then(|(s, media, _)| {
            let core = Arc::clone(&self.core);
            self.core.sched.query_api(
                session,
                "timing_picture",
                |value| JobResult::TimingPicture { value },
                JobResult::into_timing_picture,
                move |ctx| {
                    let cancel = || ctx.cancel.is_cancelled();
                    let of = (video, decode_idx);
                    timing::picture(&core, &s, media.as_ref(), of, eb_delay, &cancel)
                },
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Unités des autres pistes du programme rattachées à l'image `pres_idx` de la piste `video`
    /// (ES brut : aucune piste, `order == Decode`). Lit la base, donc différable (créneau
    /// `"alignment"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `NotReady { NotPublished }`,
    /// `UnknownVideo`, `Unsupported { NotReferenceVideo }` (vidéo déclarée par aucun
    /// programme), `Cancelled`, erreurs de la base. Toute vidéo d'un programme est alignée dans
    /// son propre repère (M8-0) : plus de refus « sans image de référence » ; près d'une rupture
    /// de PTS ambiguë, l'image n'a aucune unité (`NearDiscontinuity`).
    pub fn alignment(
        &self,
        session: SessionId,
        video: u32,
        pres_idx: u32,
    ) -> Result<Reply<Alignment>, ApiError> {
        let reply = self.open_session(session).and_then(|s| {
            let media = s.media().ok_or(ApiError::NotReady {
                reason: NotReadyReason::Opening,
            })?;
            drop(s);
            self.core.sched.query_api(
                session,
                "alignment",
                |value| JobResult::Alignment { value },
                JobResult::into_alignment,
                move |ctx| syntax::alignment(media.as_ref(), video, pres_idx, &ctx.cancel),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Octets de l'entrée `decode_idx` de la piste `video` (vue hexadécimale), hors JSON, sans
    /// `Reply` ni `Answer`, en temps constant : rendus depuis les AU gardées par les réponses de
    /// [`Engine::syntax_frame`] (l'image et les AU qui portent ses jeux en vigueur ; au plus
    /// [`crate::AU_CACHE_ENTRIES`] AU et [`crate::AU_CACHE_BYTES`] octets, les plus récentes),
    /// jamais relus du fichier. Une AU fait au plus [`crate::MAX_SYNTAX_BYTES`] octets (borne que
    /// les lecteurs TS et ES imposent à l'indexation).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { AuNotLoaded }` (AU pas gardée : demander
    /// d'abord `syntax_frame`).
    pub fn syntax_bytes(
        &self,
        session: SessionId,
        video: u32,
        decode_idx: u32,
    ) -> Result<Arc<[u8]>, ApiError> {
        let bytes = self.open_session(session).and_then(|s| {
            s.aus.get(video, decode_idx).ok_or(ApiError::NotReady {
                reason: NotReadyReason::AuNotLoaded,
            })
        });
        self.still_open(session)?;
        bytes
    }

    /// Lance (ou relance) les analyses `kinds` ; `Tr101290` et `Bitrate` demandés ensemble font une
    /// seule passe (une tâche `Transport`), `Syntax` la suivante (une tâche `SyntaxCheck`). Rend
    /// les tâches créées sans attendre ; demandées avant la fin de l'indexation, elles attendent
    /// l'index (`JobStep::WaitingForIndex`). Voir `launch.rs` et `transport.rs`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `NotReady { IndexIncomplete }`
    /// (indexation arrêtée), `InvalidRequest { field: "kinds" }` (liste vide),
    /// `InvalidRequest { field: "tr101290" }` (réglages refusés), `Unsupported` (genre
    /// indisponible pour ce format : `NoTransport` pour TR 101 290 et débits sur un ES brut,
    /// `NoSyntax`).
    #[expect(
        clippy::needless_pass_by_value,
        reason = "signature du contrat (valeurs possédées, comme les commandes de M6)"
    )]
    pub fn start_analysis(
        &self,
        session: SessionId,
        kinds: Vec<AnalysisKind>,
    ) -> Result<Answer<StartedAnalyses>, ApiError> {
        let jobs = self.open_session(session).and_then(|s| {
            if kinds.is_empty() {
                return Err(ApiError::InvalidRequest {
                    field: RequestField::Kinds,
                });
            }
            let media = s.media().ok_or(ApiError::NotReady {
                reason: NotReadyReason::Opening,
            })?;
            let mut d = s.lock();
            self.core.submit_analyses(&s, &mut d, &media, &kinds, true)
        });
        self.still_open(session)?;
        jobs.map(|jobs| Answer {
            session,
            value: StartedAnalyses { jobs },
        })
    }

    /// État de chaque genre d'analyse (`Tr101290`, `Bitrate`, `Syntax`, `Timing` et `Buffers` de la vidéo
    /// choisie) : disponible pour ce
    /// format, dernière analyse lancée (état relevé par sa tâche, sans lire la base), décision de
    /// lancement automatique.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`.
    pub fn analyses(&self, session: SessionId) -> Result<Answer<Analyses>, ApiError> {
        let value = self.open_session(session).and_then(|s| {
            let media = s.media().ok_or(ApiError::NotReady {
                reason: NotReadyReason::Opening,
            })?;
            let available = transport::available(media.as_ref());
            let videos = self.core.video_checks(&s, media.as_ref());
            let buffers = self.core.buffers_start(media.as_ref());
            let d = s.lock();
            // Contrôle du manifeste (M8a) : seulement pour une session de manifeste, relevé
            // sur son état (jamais lancé par `start_analysis`).
            let manifest = d.ott.as_ref().map(|c| {
                let p = c.state.progress();
                AnalysisRef {
                    kind: AnalysisKind::Manifest,
                    run: media
                        .store()
                        .current_run(ma_store::RunKind::Manifest)
                        .unwrap_or(0),
                    state: match p.end {
                        None => RunState::Running,
                        Some(ControlEnd::Complete) => RunState::Complete,
                        Some(ControlEnd::Cancelled) => RunState::Cancelled,
                        Some(ControlEnd::Aborted) => RunState::Failed,
                    },
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    bytes_done: (f64::from(p.fraction.clamp(0.0, 1.0)) * 1000.0).round() as u64,
                    bytes_total: 1000,
                    job: None,
                }
            });
            let analyses = transport::KINDS
                .iter()
                .filter(|&&kind| kind != AnalysisKind::Manifest || manifest.is_some())
                .map(|&kind| {
                    let auto = match kind {
                        AnalysisKind::Syntax => d.syntax_auto,
                        AnalysisKind::Timing => d.timing_auto,
                        AnalysisKind::Buffers => self.core.buffers_decision(&d, buffers),
                        _ => d.auto,
                    };
                    let available = available.contains(&kind);
                    let current = if kind == AnalysisKind::Manifest {
                        manifest
                    } else {
                        transport::snapshot(&self.core.sched, &d, kind).map(|snap| snap.memory())
                    };
                    AnalysisStatus {
                        kind,
                        available,
                        current,
                        auto: auto.map(|a| a.is_ok()),
                        wait: auto
                            .and_then(Result::err)
                            .filter(|_| available && current.is_none()),
                    }
                })
                .collect();
            let mut timings: Vec<_> = (d.timings.iter())
                .map(|(&video, l)| TimingJob {
                    video,
                    job: l.r.job,
                })
                .collect();
            timings.sort_unstable_by_key(|t| t.video);
            let buffers: Vec<_> = (d.buffers.iter())
                .map(|(&video, l)| TimingJob {
                    video,
                    job: l.r.job,
                })
                .collect();
            Ok(Analyses {
                analyses,
                videos,
                timings: (!timings.is_empty()).then_some(timings),
                buffers: (!buffers.is_empty()).then_some(buffers),
            })
        });
        self.still_open(session)?;
        value.map(|value| Answer { session, value })
    }

    /// Exporte le rapport sous `req.filter` (analyses courantes) dans `req.path`, en CSV machine
    /// ou en texte lisible dans la langue `req.lang` (absente : celle des réglages), en tâche de
    /// fond (`JobKind::Export`, file de fond, hors des passes de fichier) : rend sans attendre la
    /// tâche, suivie par `Event::Job` (progression : lignes écrites sur le total relevé au début)
    /// et annulable par `cancel_job`. Le fichier est écrit à côté puis renommé : annulé ou en
    /// échec, l'export ne laisse rien à ce chemin ; réussi, il le remplace (voir `export/mod.rs`).
    /// `job_result` de la tâche finie : `JobResult::Unit`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `InvalidRequest { field: "path" }`
    /// (chemin qui n'est pas absolu). La tâche, elle, finit `Failed` avec `Io { NotFound }`
    /// (dossier absent), `Io { AccessDenied }` (droits), `Io { Other }`, ou une erreur de la base.
    pub fn export_report(
        &self,
        session: SessionId,
        req: ReportExport,
    ) -> Result<Answer<ExportReport>, ApiError> {
        let job = Self::export_path(&req.path)
            .and_then(|()| self.session_and_media(session))
            .map(|(s, media)| {
                let locale = req
                    .lang
                    .unwrap_or_else(|| self.core.settings.get().ui.language.locale());
                let checks = self.core.video_checks(&s, media.as_ref());
                let job = export::ExportJob {
                    checks: checks.unwrap_or_default(),
                    media,
                    video: s.lock().video,
                    file: s.path.to_string_lossy().into_owned(),
                    export: req,
                    locale,
                    core: Arc::clone(&self.core),
                    session: Arc::clone(&s),
                };
                let spec = JobSpec {
                    session,
                    kind: JobKind::Export,
                    priority: Priority::Background,
                    file_pass: false,
                    replaces: None,
                    waits_for_index: false,
                };
                let hook = self.core.export_point.clone();
                self.core
                    .sched
                    .submit(spec, move |ctx| export::run(ctx, &job, hook.as_ref()))
            });
        self.still_open(session)?;
        job.map(|job| Answer {
            session,
            value: ExportReport { job },
        })
    }

    /// Exporte le contenu de la vue `req.view` (structure, arbre syntaxique d'une image, données
    /// Séquence et Image, résumé TR 101 290, débits) dans `req.path`, en CSV machine ou en texte
    /// lisible dans la langue `req.lang` (absente : celle des réglages), en tâche de fond comme
    /// [`Engine::export_report`] (`JobKind::Export`, progression, annulation, aucun fichier
    /// partiel). Les données sont celles de la requête de la vue, lues sur la voie des analyses
    /// de la base (voir `export/views.rs`). `job_result` de la tâche finie : `JobResult::Unit`.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `InvalidRequest { field: "path" }`
    /// (chemin qui n'est pas absolu) ; arbre syntaxique et données d'image : `UnknownVideo`,
    /// `Unsupported { NoSyntax }` ; résumé TR 101 290 et débits : `Unsupported { NoTransport }`
    /// (ES brut) ; onglet Timing : ceux de [`Engine::timing_series`], `NotReady { IndexIncomplete }` (indexation
    /// arrêtée). La tâche, elle, finit `Failed` avec les erreurs de la lecture de la vue
    /// (`NotReady { NotCommitted }`, `UnknownFrame`, erreurs de la base, `Io`) ou de
    /// l'écriture (`Io { NotFound | AccessDenied | IsDirectory | Other }`).
    pub fn export_view(
        &self,
        session: SessionId,
        req: ViewExport,
    ) -> Result<Answer<ExportView>, ApiError> {
        if let Some(what) = export::timing::What::of(&req.view) {
            let job = Self::export_path(&req.path)
                .and_then(|()| self.video_source(session, what.video))
                .and_then(|(s, media, _)| self.submit_timing_export(&s, media, req, what));
            self.still_open(session)?;
            return job.map(|job| Answer {
                session,
                value: ExportView { job },
            });
        }
        let job = Self::export_path(&req.path)
            .and_then(|()| self.session_and_media(session))
            .and_then(|(s, media)| {
                let source = self.view_source(session, &req.view)?;
                Ok((media, s, source))
            })
            .map(|(media, s, source)| {
                let locale = req
                    .lang
                    .unwrap_or_else(|| self.core.settings.get().ui.language.locale());
                let job = export::views::ViewJob {
                    media,
                    file: s.path.to_string_lossy().into_owned(),
                    session: s,
                    export: req,
                    locale,
                    source,
                };
                let spec = JobSpec {
                    session,
                    kind: JobKind::Export,
                    priority: Priority::Background,
                    file_pass: false,
                    replaces: None,
                    waits_for_index: false,
                };
                let hook = self.core.export_point.clone();
                self.core.sched.submit(spec, move |ctx| {
                    export::views::run(ctx, &job, hook.as_ref())
                })
            });
        self.still_open(session)?;
        job.map(|job| Answer {
            session,
            value: ExportView { job },
        })
    }

    /// Exporte dans `req.path` de quoi étudier un défaut (versions, structure, en-têtes de paquets, index,
    /// messages, journal, décodage), en texte à noms fabriqués, en tâche de fond comme
    /// [`Engine::export_report`] (voir `export/diagnostic.rs`). Aucun décodage n'est lancé.
    ///
    /// Une session en cours d'ouverture, sans format ou en échec s'exporte aussi, tant qu'elle n'est ni
    /// fermée ni remplacée.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `InvalidRequest { field: "path" }` (chemin qui n'est pas absolu).
    /// La tâche, elle, finit `Failed` avec une erreur d'écriture (`Io`) ; une donnée illisible est dite
    /// dans le fichier.
    pub fn export_diagnostic(
        &self,
        session: SessionId,
        req: DiagnosticExport,
    ) -> Result<Answer<ExportDiagnostic>, ApiError> {
        let job = Self::export_path(&req.path)
            .and_then(|()| self.open_session(session))
            .map(|s| {
                let settings = self.core.settings.get();
                let job = export::diagnostic::DiagnosticJob {
                    locale: req.lang.unwrap_or_else(|| settings.ui.language.locale()),
                    export: req,
                    versions: self.core.versions.clone(),
                    hw_decode: settings.video.hw_decode,
                    journal: self.core.journal.messages(),
                    // Une session d'URL garde l'URL pour chemin.
                    local: (!s.path.starts_with("http:") && !s.path.starts_with("https:"))
                        .then(|| s.path.clone()),
                    resolver: Arc::clone(&self.core.resolver),
                    session: s,
                };
                let spec = JobSpec {
                    session,
                    kind: JobKind::Export,
                    priority: Priority::Background,
                    file_pass: false,
                    replaces: None,
                    waits_for_index: false,
                };
                let hook = self.core.export_point.clone();
                self.core.sched.submit(spec, move |ctx| {
                    export::diagnostic::run(ctx, &job, hook.as_ref())
                })
            });
        self.still_open(session)?;
        job.map(|job| Answer {
            session,
            value: ExportDiagnostic { job },
        })
    }

    /// Export de l'onglet Timing : il attend l'index ; un CSV, qui refait la passe des buffers, est une passe de
    /// fichier de plus, donc après celle déjà demandée.
    fn submit_timing_export(
        &self,
        s: &Arc<Session>,
        media: Arc<dyn MediaFile>,
        req: ViewExport,
        what: export::timing::What,
    ) -> Result<JobId, ApiError> {
        let ta = timing::timing_of(media.as_ref())?;
        if let Some(audio) = what.audio
            && !ta
                .audio_tracks(what.video)
                .map_err(timing::db)?
                .contains(&audio)
        {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Audio,
            });
        }
        if what.from >= what.to {
            return Err(ApiError::InvalidRequest {
                field: RequestField::To,
            });
        }
        let asked = self
            .core
            .buffers_now(s, media.as_ref(), what.video)
            .launched
            .is_some();
        let locale = req
            .lang
            .unwrap_or_else(|| self.core.settings.get().ui.language.locale());
        let file_pass = asked && req.format == ExportFormat::Csv;
        let job = export::timing::TimingJob {
            core: Arc::clone(&self.core),
            session: Arc::clone(s),
            file: s.path.to_string_lossy().into_owned(),
            media,
            path: req.path,
            format: req.format,
            locale,
            what,
        };
        let hook = self.core.export_point.clone();
        // Verrou tenu jusqu'à la soumission : l'admission des tâches retenues par l'index ne passe pas entre
        // les deux.
        let d = s.lock();
        if d.index_cancelled || d.index_failed {
            return Err(ApiError::NotReady {
                reason: NotReadyReason::IndexIncomplete,
            });
        }
        let spec = JobSpec {
            session: s.id,
            kind: JobKind::Export,
            priority: Priority::Background,
            file_pass,
            replaces: None,
            waits_for_index: !d.index_done,
        };
        Ok(self.core.sched.submit(spec, move |ctx| {
            export::timing::run(ctx, &job, hook.as_ref())
        }))
    }

    /// Source des données de la vue `view` (mêmes contrôles, en mémoire, que sa requête) ;
    /// verrous du moteur et de la session rendus.
    fn view_source(
        &self,
        session: SessionId,
        view: &ExportedView,
    ) -> Result<export::views::ViewSource, ApiError> {
        use export::views::ViewSource;
        Ok(match *view {
            ExportedView::Structure => ViewSource::Structure,
            ExportedView::SyntaxTree { video, decode_idx } => {
                let (media, acc) = self.background_syntax(session, video)?;
                // Rien de gardé : l'export ne chasse pas les AU de l'écran.
                ViewSource::SyntaxTree(syntax::FrameJob {
                    acc,
                    media,
                    aus: None,
                    video,
                    decode_idx,
                    lane: ReadLane::Analysis,
                    journal: Arc::clone(&self.core.journal),
                    offset_read: self.core.offset_read.clone(),
                })
            }
            ExportedView::FrameData { video, decode_idx } => {
                let (_, acc) = self.background_syntax(session, video)?;
                ViewSource::FrameData {
                    acc,
                    video,
                    decode_idx,
                }
            }
            ExportedView::TrSummary { ref pids } => {
                let (_, snap) = self.transport_source(session, AnalysisKind::Tr101290)?;
                ViewSource::TrSummary {
                    snap,
                    pids: pids.clone(),
                }
            }
            ExportedView::Bitrates { window_ms } => {
                let (_, snap) = self.transport_source(session, AnalysisKind::Bitrate)?;
                ViewSource::Bitrates { snap, window_ms }
            }
            // Il a sa propre tâche ([`Engine::submit_timing_export`]).
            ExportedView::Timing { .. } => return Err(convert::internal()),
        })
    }

    /// Accès **de fond** à la syntaxe de la piste `video` (export d'une vue, neuf, jamais gardé
    /// dans la session) : AU relues par le lecteur des passes de fond, parcours de POC propre
    /// (`MediaFile::syntax_background`) ; mêmes refus que [`Engine::syntax_frame`].
    fn background_syntax(
        &self,
        session: SessionId,
        video: u32,
    ) -> Result<(Arc<dyn MediaFile>, Arc<ma_open::SyntaxAccess>), ApiError> {
        let (s, media) = self.session_and_media(session)?;
        drop(s);
        let acc = syntax::background_access(media.as_ref(), video)?;
        Ok((media, acc))
    }

    /// Média de la session ouverte `session` (`NotReady { Opening }` avant qu'il le soit) ;
    /// verrous du moteur et de la session rendus.
    fn session_media(&self, session: SessionId) -> Result<Arc<dyn MediaFile>, ApiError> {
        self.session_and_media(session).map(|(_, media)| media)
    }

    /// [`Engine::session_media`] et la session elle-même.
    fn session_and_media(
        &self,
        session: SessionId,
    ) -> Result<(Arc<Session>, Arc<dyn MediaFile>), ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        Ok((s, media))
    }

    /// Chemin d'un export : absolu (`InvalidRequest { field: "path" }` sinon).
    fn export_path(path: &str) -> Result<(), ApiError> {
        if Path::new(path).is_absolute() {
            Ok(())
        } else {
            Err(ApiError::InvalidRequest {
                field: RequestField::Path,
            })
        }
    }

    /// Page du rapport sous `filter` (analyses courantes), à partir de `from`, `limit` lignes au
    /// plus ([`crate::api::MAX_PAGE`]) : les six colonnes de RPT.TABLE.01, `total` des lignes sous
    /// le filtre et rang de la 1re ligne pour `Start` et `Row` (voir `report.rs`). Lit la base,
    /// donc différable (créneau `"report_page"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `InvalidRequest { field: "limit" }`
    /// (au-delà de `MAX_PAGE`), erreurs de la base.
    pub fn report_page(
        &self,
        session: SessionId,
        filter: ReportFilter,
        from: ReportFrom,
        limit: u32,
    ) -> Result<Reply<ReportPage>, ApiError> {
        let reply = report::check_limit(limit)
            .and_then(|()| self.session_and_media(session))
            .and_then(|(s, media)| {
                let chosen = s.lock().video;
                self.core.sched.query_api(
                    session,
                    "report_page",
                    |value| JobResult::ReportPage { value },
                    JobResult::into_report_page,
                    move |_ctx| report::page(media.as_ref(), &filter, from, limit, chosen),
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Compteurs du rapport sous `filter` (analyses courantes) : messages enregistrés par gravité
    /// et occurrences en sourdine. Avec le filtre vide, accesseur de l'état fusionné par
    /// `Event::ReportCounts` (à relire après un `Event::Resync`) : la valeur en base, jamais plus
    /// ancienne que le dernier événement. Lue entre deux tranches, elle peut être brièvement plus
    /// récente qu'un événement qui arrive après elle (relevé avant la lecture, émis après) ; la
    /// tranche suivante, ou la fin de la tâche, rétablit l'accord. Différable (créneau
    /// `"report_counts"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, erreurs de la base.
    pub fn report_counts(
        &self,
        session: SessionId,
        filter: ReportFilter,
    ) -> Result<Reply<ReportCounts>, ApiError> {
        let reply = self.session_media(session).and_then(|media| {
            self.core.sched.query_api(
                session,
                "report_counts",
                |value| JobResult::ReportCounts { value },
                JobResult::into_report_counts,
                move |_ctx| report::counts(media.store(), &filter),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Groupes `(id, pid)` du rapport sous `filter` (analyses courantes), par première
    /// occurrence (RPT.GROUP.01), les [`crate::api::MAX_GROUPS`] premiers (`truncated` s'il y en
    /// a d'autres), avec les analyses comptées. Différable (créneau `"report_groups"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, erreurs de la base.
    pub fn report_groups(
        &self,
        session: SessionId,
        filter: ReportFilter,
    ) -> Result<Reply<ReportGroups>, ApiError> {
        let reply = self.session_media(session).and_then(|media| {
            self.core.sched.query_api(
                session,
                "report_groups",
                |value| JobResult::ReportGroups { value },
                JobResult::into_report_groups,
                move |_ctx| report::groups(media.store(), &filter),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Messages de l'image `decode_idx` de la piste `video` (ceux dont la colonne « Image » est
    /// cette image : rattachés à l'image sur son PID ou dans son programme, ou situés par leur
    /// seule position ; ES brut : sans PID), par `seq`, `limit` au plus ([`crate::api::MAX_PAGE`] ; `more` s'il y en a d'autres).
    /// Différable (créneau `"report_of_frame"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `InvalidRequest { field: "limit" }`,
    /// `UnknownVideo`, erreurs de la base.
    pub fn report_of_frame(
        &self,
        session: SessionId,
        video: u32,
        decode_idx: u32,
        limit: u32,
    ) -> Result<Reply<ReportOfFrame>, ApiError> {
        let reply = report::check_limit(limit)
            .and_then(|()| self.session_media(session))
            .and_then(|media| {
                self.core.sched.query_api(
                    session,
                    "report_of_frame",
                    |value| JobResult::ReportOfFrame { value },
                    JobResult::into_report_of_frame,
                    move |_ctx| report::of_frame(media.as_ref(), video, decode_idx, limit),
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Image à rendre courante pour le message `seq` (RPT.NAV.01, côté moteur) : celle de sa
    /// colonne « Image » ; `None` pour un message global, ou inconnu (analyse remplacée depuis).
    /// Différable (créneau `"report_target"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, erreurs de la base.
    pub fn report_target(
        &self,
        session: SessionId,
        seq: u64,
    ) -> Result<Reply<Option<FrameRef>>, ApiError> {
        let reply = self.session_and_media(session).and_then(|(s, media)| {
            let chosen = s.lock().video;
            self.core.sched.query_api(
                session,
                "report_target",
                |value| JobResult::ReportTarget { value },
                JobResult::into_report_target,
                move |_ctx| report::target(media.as_ref(), seq, chosen),
            )
        });
        self.still_open(session)?;
        reply
    }

    /// Média de la session ouverte `session`, qui doit avoir une analyse de transport (TS), et
    /// analyse reflétée du genre `kind` ; verrous du moteur et de la session rendus.
    fn transport_source(
        &self,
        session: SessionId,
        kind: AnalysisKind,
    ) -> Result<(Arc<dyn MediaFile>, Option<transport::Snapshot>), ApiError> {
        let s = self.open_session(session)?;
        let media = s.media().ok_or(ApiError::NotReady {
            reason: NotReadyReason::Opening,
        })?;
        if media.transport().is_none() {
            return Err(convert::unsupported(UnsupportedReason::NoTransport));
        }
        let d = s.lock();
        let snap = transport::snapshot(&self.core.sched, &d, kind);
        Ok((media, snap))
    }

    /// Tableau de bord TR 101 290 de l'analyse TR reflétée : états des indicateurs (« en cours »
    /// tant qu'ils ne sont pas évalués, clés périmées filtrées) et résumés, pour les PID `pids`
    /// (vide : tous, lignes sans PID comprises). `analysis == None` sans analyse TR lancée. Lit la
    /// base, donc différable (créneau `"tr_dashboard"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NoTransport }`
    /// (ES brut), erreurs de la base.
    pub fn tr_dashboard(
        &self,
        session: SessionId,
        pids: Vec<u16>,
    ) -> Result<Reply<TrDashboard>, ApiError> {
        let reply = self
            .transport_source(session, AnalysisKind::Tr101290)
            .and_then(|(media, snap)| {
                let s = self.open_session(session)?;
                let outdated = self.core.tr_outdated(&s, media.as_ref());
                self.core.sched.query_api(
                    session,
                    "tr_dashboard",
                    |value| JobResult::TrDashboard { value },
                    JobResult::into_tr_dashboard,
                    move |_ctx| {
                        let d = transport::dashboard(media.as_ref(), snap, &pids, ReadLane::Query)?;
                        Ok(TrDashboard { outdated, ..d })
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Histogramme des occurrences de l'indicateur `indicator` sur `pid` et `pids` réunis
    /// (aucun : tous les PID ; plusieurs : histogrammes des PID sommés part à part) de l'analyse
    /// TR reflétée, ramené à `points` sommes (au plus
    /// `ma_store::HIST_BUCKETS`). Différable (créneau `"tr_histogram"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NoTransport }`,
    /// erreurs de la base. Sans analyse TR lancée : prête, `analysis: None` et `buckets` vide.
    pub fn tr_histogram(
        &self,
        session: SessionId,
        indicator: TrIndicatorCode,
        pid: Option<u16>,
        pids: Vec<u16>,
        points: u32,
    ) -> Result<Reply<TrHistogram>, ApiError> {
        let reply = self
            .transport_source(session, AnalysisKind::Tr101290)
            .and_then(|(media, snap)| {
                let ind = indicator.indicator();
                self.core.sched.query_api(
                    session,
                    "tr_histogram",
                    |value| JobResult::TrHistogram { value },
                    JobResult::into_tr_histogram,
                    move |_ctx| transport::histogram(media.as_ref(), snap, ind, pid, &pids, points),
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Informations PCR du PID `pid` de l'analyse TR reflétée, ramenées à `points` groupes (au
    /// plus `ma_store::MAX_PCR_POINTS`).
    /// Différable (créneau `"pcr_info"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NoTransport }`,
    /// erreurs de la base. Sans analyse lancée : prête, `analysis: None` et contenu vide.
    pub fn pcr_info(
        &self,
        session: SessionId,
        pid: u16,
        points: u32,
    ) -> Result<Reply<PcrInfo>, ApiError> {
        let reply = self
            .transport_source(session, AnalysisKind::Tr101290)
            .and_then(|(media, snap)| {
                self.core.sched.query_api(
                    session,
                    "pcr_info",
                    |value| JobResult::PcrInfo { value },
                    JobResult::into_pcr_info,
                    move |_ctx| transport::pcr(media.store(), snap, pid, points),
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Débits de l'analyse de débits reflétée : parts, débit du multiplex et de chaque PID,
    /// extrêmes sur une fenêtre glissante de `window_ms` (tranches de 100 ms, arrondi supérieur,
    /// au moins une). `analysis == None` sans analyse de débits lancée. Différable (créneau
    /// `"bitrate_stats"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NoTransport }`,
    /// erreurs de la base.
    pub fn bitrate_stats(
        &self,
        session: SessionId,
        window_ms: u32,
    ) -> Result<Reply<BitrateStats>, ApiError> {
        let reply = self
            .transport_source(session, AnalysisKind::Bitrate)
            .and_then(|(media, snap)| {
                self.core.sched.query_api(
                    session,
                    "bitrate_stats",
                    |value| JobResult::BitrateStats { value },
                    JobResult::into_bitrate_stats,
                    move |_ctx| {
                        transport::bitrate_stats(media.store(), snap, window_ms, ReadLane::Query)
                    },
                )
            });
        self.still_open(session)?;
        reply
    }

    /// Série du graphe des débits de l'analyse reflétée pour `pids` (vide : tous), ramenée à
    /// `points` points (plafonné à `ma_store::MAX_SERIES_POINTS`) ; chaque point situé dans les
    /// images de la piste `video` si elle est donnée (`SeriesPointView::frame`). Différable
    /// (créneau `"bitrate_series"`).
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }`, `Unsupported { NoTransport }`,
    /// erreurs de la base. Sans analyse lancée : prête, `analysis: None` et contenu vide.
    pub fn bitrate_series(
        &self,
        session: SessionId,
        pids: Vec<u16>,
        points: u32,
        video: Option<u32>,
    ) -> Result<Reply<BitrateSeries>, ApiError> {
        let reply = self
            .transport_source(session, AnalysisKind::Bitrate)
            .and_then(|(media, snap)| {
                self.core.sched.query_api(
                    session,
                    "bitrate_series",
                    |value| JobResult::BitrateSeries { value },
                    JobResult::into_bitrate_series,
                    move |_ctx| transport::bitrate_series(&*media, snap, &pids, points, video),
                )
            });
        self.still_open(session)?;
        reply
    }

    #[cfg(feature = "test-hooks")]
    /// Crochet de test : compteurs du navigateur et images prêtes du service d'images de la
    /// session, au dernier relevé.
    #[doc(hidden)]
    #[must_use]
    pub fn test_frame_stats(&self, session: SessionId) -> Option<(NavStats, Readiness)> {
        self.frames_if_any(session).ok()??.stats()
    }

    #[cfg(feature = "test-hooks")]
    /// Crochet de test : média de la session (lancer une analyse, écrire des messages, ralentir
    /// une requête).
    #[doc(hidden)]
    #[must_use]
    pub fn test_media(&self, session: SessionId) -> Option<Arc<dyn MediaFile>> {
        self.open_session(session).ok()?.media()
    }

    #[cfg(feature = "test-hooks")]
    /// Crochet de test : tâche de fond (`Query`, session 0) qui occupe un fil `ma-bg` jusqu'à ce
    /// que `release` rende ou soit lâché ; rend une fois la tâche commencée (au plus 30 s).
    #[doc(hidden)]
    pub fn test_occupy_background(&self, release: mpsc::Receiver<()>) -> JobId {
        let (started, begun) = mpsc::channel();
        let spec = JobSpec {
            session: SessionId(0),
            kind: JobKind::Query,
            priority: Priority::Background,
            file_pass: false,
            replaces: None,
            waits_for_index: false,
        };
        let job = self.core.sched.submit(spec, move |_ctx| {
            let _ = started.send(());
            let _ = release.recv();
            Ok(JobResult::Unit)
        });
        let _ = begun.recv_timeout(Duration::from_secs(30));
        job
    }

    #[cfg(feature = "test-hooks")]
    /// Crochet de test : requête du chemin normal (`Scheduler::query`, créneau `"test"`) qui dort
    /// `ms` sur la voie `Query` de la base de la session.
    ///
    /// # Errors
    /// `SessionClosed`, `NoSession`, `NotReady { Opening }` (pas encore de base), erreurs de la
    /// base.
    #[doc(hidden)]
    pub fn test_query(&self, session: SessionId, ms: u32) -> Result<Reply<u32>, ApiError> {
        let s = self.open_session(session)?;
        let store = s
            .media()
            .map(|m| Arc::clone(m.store()))
            .ok_or(ApiError::NotReady {
                reason: NotReadyReason::Opening,
            })?;
        drop(s);
        let reply = self.core.sched.query(session, "test", move |_ctx| {
            store
                .sleep_on(ReadLane::Query, ms)
                .map_err(|e| convert::store_error(&e))?;
            Ok(ms)
        });
        self.still_open(session)?;
        reply
    }
}

impl Drop for Engine {
    /// Ferme la session courante, arrête l'ordonnanceur (au plus `SHUTDOWN_TIMEOUT`, plus la
    /// sortie des fils déjà comptés sortis) puis le fil `ma-reaper` (au plus `REAPER_STOP`), et
    /// enfin le fil `ma-settings` après sa dernière écriture (au plus `SETTINGS_STOP`) ; un fil
    /// qui ne s'arrête pas à temps reste détaché (celui de `ma-settings`, puits coupé : il ne
    /// tient plus le journal). Les fils de l'ordonnanceur restés en vie sont consignés au journal
    /// (`lifecycle-threads-stuck`, émis en `Event::Lifecycle` : le récepteur survit au moteur).
    fn drop(&mut self) {
        let cur = self.lock();
        self.close_current(&cur, false);
        drop(cur);
        if let Err(stuck) = self.core.sched.shutdown(SHUTDOWN_TIMEOUT) {
            self.core.journal.push(lifecycle::threads_stuck(&stuck));
        }
        self.core.reaper.stop(REAPER_STOP);
        self.core.downloads.stop_all(DOWNLOADS_STOP);
        self.core.settings.stop(SETTINGS_STOP);
    }
}

/// Emplacement désigné par l'interface (M8b, `set_init_segment`) : URL `http(s)` ou `file`, ou
/// chemin ; `None` pour une chaîne vide ou une URL `file` illisible.
fn location_of(text: &str) -> Option<Location> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    match url::Url::parse(text) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => Some(Location::Url(u)),
        Ok(u) if u.scheme() == "file" => u.to_file_path().ok().map(Location::File),
        _ => Some(Location::File(PathBuf::from(text))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_is_send_and_sync() {
        fn check<T: Send + Sync>() {}
        check::<Engine>();
    }

    #[test]
    fn reaper_runs_chores_in_order_and_inline_once_stopped() {
        let reaper = Reaper::start().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        for i in 0..3 {
            let seen = Arc::clone(&seen);
            reaper.give(Box::new(move || seen.lock().unwrap().push(i)));
        }
        // Une tâche qui panique n'arrête pas le fil.
        reaper.give(Box::new(|| panic!("fermeture qui panique")));
        let s = Arc::clone(&seen);
        reaper.give(Box::new(move || s.lock().unwrap().push(3)));
        reaper.stop(Duration::from_secs(5));
        assert_eq!(*seen.lock().unwrap(), vec![0, 1, 2, 3]);
        let s = Arc::clone(&seen);
        reaper.give(Box::new(move || s.lock().unwrap().push(4)));
        assert_eq!(seen.lock().unwrap().last(), Some(&4));
    }

    #[test]
    fn fraction_is_bounded() {
        assert!(fraction(0, 0).abs() < f32::EPSILON);
        assert!((fraction(5, 10) - 0.5).abs() < f32::EPSILON);
    }
}
