//! Requêtes des méthodes du moteur : un type par méthode, dont les champs sont les paramètres de
//! la méthode (noms du contrat : `session`, `job`, `video`, `pid`, `pres_idx`, `decode_idx` ;
//! durées en millisecondes, `timeout_ms`). [`EngineRequest`] relie chaque requête à sa méthode
//! (`METHOD`, nom de la méthode d'[`Engine`]) et à sa réponse ; l'appel ([`EngineRequest::call`])
//! appelle la méthode, si bien que la table `EngineMethods` du TypeScript, tirée de ce lien, suit
//! les signatures d'[`Engine`] à la compilation.
//!
//! Erreurs : toute méthode qui rend un `Result` échoue en [`ApiError`] (rejet de la commande en
//! M6) ; `open`, `session`, `lifecycle` et `settings` n'échouent jamais. Les octets hors JSON
//! (`frame_pixels`, `syntax_bytes`) ont une requête, mais pas de réponse JSON.
//!
//! Un champ facultatif (`Option`, liste qui peut être vide, filtre) porte `#[serde(default)]` :
//! absent du JSON, il prend sa valeur par défaut.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    Alignment, Analyses, AnalysisKind, Answer, ApiError, BitrateSeries, BitrateStats,
    DecodeModeName, FormatChoice, FrameData, FrameDescriptor, FramePixels, FrameRef, FrameRequest,
    FrameTicket, FramesWindow, GotoFrame, JobId, JobResult, Jobs, Lifecycle, NavMode, NavTargets,
    PcrInfo, Reply, ReportCounts, ReportFilter, ReportFrom, ReportGroups, ReportOfFrame,
    ReportPage, SeqStats, Session, SessionId, Settings, StartedAnalyses, Structure, SyntaxFrame,
    Thumbnails, TrDashboard, TrHistogram, TrIndicatorCode,
};
use crate::Engine;

/// Requête d'une méthode du moteur.
pub trait EngineRequest {
    /// Nom de la méthode d'[`Engine`] (`"frames_window"`), clé de `EngineMethods`.
    const METHOD: &'static str;
    /// Réponse de la méthode.
    type Response;
    /// Appelle la méthode avec les paramètres de la requête.
    ///
    /// # Errors
    /// Celles de la méthode.
    fn call(self, engine: &Engine) -> Result<Self::Response, ApiError>;
}

/// Déclare la requête `$req` de la méthode `$method`, de réponse `$resp`.
macro_rules! request {
    ($req:ty, $method:literal, $resp:ty, |$s:ident, $e:ident| $body:expr) => {
        impl EngineRequest for $req {
            const METHOD: &'static str = $method;
            type Response = $resp;
            fn call(self, $e: &Engine) -> Result<$resp, ApiError> {
                let $s = self;
                $body
            }
        }
    };
}

/// `open` : ouvre `path` (chaîne UTF-8 ; format imposé par `format`, sinon détecté).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenRequest {
    pub path: String,
    #[serde(default)]
    pub format: Option<FormatChoice>,
}
request!(OpenRequest, "open", SessionId, |r, e| Ok(
    e.open(Path::new(&r.path), r.format)
));

/// `close` : ferme la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CloseRequest {
    pub session: SessionId,
}
request!(CloseRequest, "close", (), |r, e| e.close(r.session));

/// `session` : session courante (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SessionRequest {}
request!(SessionRequest, "session", Session, |_r, e| Ok(e.session()));

/// `lifecycle` : journal du cycle de vie (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LifecycleRequest {}
request!(LifecycleRequest, "lifecycle", Lifecycle, |_r, e| Ok(
    e.lifecycle()
));

/// `jobs` : tâches de la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobsRequest {
    pub session: SessionId,
}
request!(JobsRequest, "jobs", Answer<Jobs>, |r, e| e.jobs(r.session));

/// `cancel_job` : annule la tâche `job`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CancelJobRequest {
    pub session: SessionId,
    pub job: JobId,
}
request!(CancelJobRequest, "cancel_job", (), |r, e| e
    .cancel_job(r.session, r.job));

/// `job_result` : résultat d'une tâche finie ou d'une requête différée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobResultRequest {
    pub session: SessionId,
    pub job: JobId,
}
request!(JobResultRequest, "job_result", Answer<JobResult>, |r, e| e
    .job_result(r.session, r.job));

/// `settings` : réglages courants (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SettingsRequest {}
request!(SettingsRequest, "settings", Settings, |_r, e| Ok(
    e.settings()
));

/// `set_settings` : applique `settings` (méthode globale).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SetSettingsRequest {
    pub settings: Settings,
}
request!(SetSettingsRequest, "set_settings", Settings, |r, e| e
    .set_settings(r.settings));

/// `structure` : arbre de structure du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StructureRequest {
    pub session: SessionId,
}
request!(StructureRequest, "structure", Reply<Structure>, |r, e| e
    .structure(r.session));

/// `select_video` : piste montrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SelectVideoRequest {
    pub session: SessionId,
    pub video: u32,
}
request!(SelectVideoRequest, "select_video", Answer<()>, |r, e| e
    .select_video(r.session, r.video));

/// `frames_window` : `count` images du mode `mode` à partir de l'image `pres_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FramesWindowRequest {
    pub session: SessionId,
    pub video: u32,
    pub mode: NavMode,
    pub pres_idx: u32,
    pub count: u32,
}
request!(
    FramesWindowRequest,
    "frames_window",
    Reply<FramesWindow>,
    |r, e| e.frames_window(r.session, r.video, r.mode, r.pres_idx, r.count)
);

/// `nav_targets` : cibles des boutons depuis l'image `pres_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NavTargetsRequest {
    pub session: SessionId,
    pub video: u32,
    pub mode: NavMode,
    pub pres_idx: u32,
}
request!(
    NavTargetsRequest,
    "nav_targets",
    Answer<NavTargets>,
    |r, e| e.nav_targets(r.session, r.video, r.mode, r.pres_idx)
);

/// `goto_frame` : « aller à l'image `pres_idx` ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GotoFrameRequest {
    pub session: SessionId,
    pub video: u32,
    pub pres_idx: u32,
}
request!(GotoFrameRequest, "goto_frame", Answer<GotoFrame>, |r, e| e
    .goto_frame(r.session, r.video, r.pres_idx));

/// `request_frame` : demande l'image `request` de la vue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RequestFrameRequest {
    pub session: SessionId,
    pub request: FrameRequest,
}
request!(
    RequestFrameRequest,
    "request_frame",
    Answer<FrameTicket>,
    |r, e| e.request_frame(r.session, r.request)
);

/// `request_thumbnails` : vignettes des images `pres_idx` à la taille `out_width × out_height`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RequestThumbnailsRequest {
    pub session: SessionId,
    pub video: u32,
    #[serde(default)]
    pub pres_idx: Vec<u32>,
    pub out_width: u32,
    pub out_height: u32,
}
request!(
    RequestThumbnailsRequest,
    "request_thumbnails",
    Answer<Thumbnails>,
    |r, e| e.request_thumbnails(r.session, r.video, r.pres_idx, r.out_width, r.out_height)
);

/// `wait_frame` : issue du ticket, attendue au plus `timeout_ms` (ramené à `QUERY_BUDGET`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WaitFrameRequest {
    pub session: SessionId,
    pub ticket: FrameTicket,
    #[serde(default)]
    pub timeout_ms: u32,
}
request!(
    WaitFrameRequest,
    "wait_frame",
    Answer<Option<FrameDescriptor>>,
    |r, e| e.wait_frame(
        r.session,
        r.ticket,
        Duration::from_millis(u64::from(r.timeout_ms))
    )
);

/// `frame_pixels` : octets de l'image d'un ticket, hors JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FramePixelsRequest {
    pub session: SessionId,
    pub ticket: FrameTicket,
}
request!(
    FramePixelsRequest,
    "frame_pixels",
    Option<Arc<FramePixels>>,
    |r, e| e.frame_pixels(r.session, r.ticket)
);

/// `decode_mode` : mode de décodage effectif.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DecodeModeRequest {
    pub session: SessionId,
}
request!(
    DecodeModeRequest,
    "decode_mode",
    Answer<DecodeModeName>,
    |r, e| e.decode_mode(r.session)
);

/// `syntax_frame` : syntaxe de l'image `decode_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SyntaxFrameRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(
    SyntaxFrameRequest,
    "syntax_frame",
    Reply<SyntaxFrame>,
    |r, e| e.syntax_frame(r.session, r.video, r.decode_idx)
);

/// `frame_data` : données Séquence et Image de l'image `decode_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameDataRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(FrameDataRequest, "frame_data", Reply<FrameData>, |r, e| e
    .frame_data(r.session, r.video, r.decode_idx));

/// `seq_stats` : nombre d'images, durée et débit moyen de la piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeqStatsRequest {
    pub session: SessionId,
    pub video: u32,
}
request!(SeqStatsRequest, "seq_stats", Reply<SeqStats>, |r, e| e
    .seq_stats(r.session, r.video));

/// `alignment` : unités des autres pistes rattachées à l'image `pres_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AlignmentRequest {
    pub session: SessionId,
    pub video: u32,
    pub pres_idx: u32,
}
request!(AlignmentRequest, "alignment", Reply<Alignment>, |r, e| e
    .alignment(r.session, r.video, r.pres_idx));

/// `syntax_bytes` : octets de l'entrée `decode_idx`, hors JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SyntaxBytesRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(SyntaxBytesRequest, "syntax_bytes", Arc<[u8]>, |r, e| e
    .syntax_bytes(r.session, r.video, r.decode_idx));

/// `start_analysis` : lance les analyses `kinds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StartAnalysisRequest {
    pub session: SessionId,
    pub kinds: Vec<AnalysisKind>,
}
request!(
    StartAnalysisRequest,
    "start_analysis",
    Answer<StartedAnalyses>,
    |r, e| e.start_analysis(r.session, r.kinds)
);

/// `analyses` : état de chaque genre d'analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalysesRequest {
    pub session: SessionId,
}
request!(AnalysesRequest, "analyses", Answer<Analyses>, |r, e| e
    .analyses(r.session));

/// `report_page` : page du rapport sous `filter`, à partir de `from`, `limit` lignes au plus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportPageRequest {
    pub session: SessionId,
    #[serde(default)]
    pub filter: ReportFilter,
    pub from: ReportFrom,
    pub limit: u32,
}
request!(
    ReportPageRequest,
    "report_page",
    Reply<ReportPage>,
    |r, e| e.report_page(r.session, r.filter, r.from, r.limit)
);

/// `report_counts` : compteurs du rapport sous `filter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportCountsRequest {
    pub session: SessionId,
    #[serde(default)]
    pub filter: ReportFilter,
}
request!(
    ReportCountsRequest,
    "report_counts",
    Reply<ReportCounts>,
    |r, e| e.report_counts(r.session, r.filter)
);

/// `report_groups` : groupes `(id, pid)` du rapport sous `filter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportGroupsRequest {
    pub session: SessionId,
    #[serde(default)]
    pub filter: ReportFilter,
}
request!(
    ReportGroupsRequest,
    "report_groups",
    Reply<ReportGroups>,
    |r, e| e.report_groups(r.session, r.filter)
);

/// `report_of_frame` : messages de l'image `decode_idx`, `limit` au plus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportOfFrameRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
    pub limit: u32,
}
request!(
    ReportOfFrameRequest,
    "report_of_frame",
    Reply<ReportOfFrame>,
    |r, e| e.report_of_frame(r.session, r.video, r.decode_idx, r.limit)
);

/// `report_target` : image à rendre courante pour le message `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportTargetRequest {
    pub session: SessionId,
    #[ts(type = "number")]
    pub seq: u64,
}
request!(
    ReportTargetRequest,
    "report_target",
    Reply<Option<FrameRef>>,
    |r, e| e.report_target(r.session, r.seq)
);

/// `tr_dashboard` : tableau de bord TR 101 290 pour les PID `pids` (vide : tous).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrDashboardRequest {
    pub session: SessionId,
    #[serde(default)]
    pub pids: Vec<u16>,
}
request!(
    TrDashboardRequest,
    "tr_dashboard",
    Reply<TrDashboard>,
    |r, e| e.tr_dashboard(r.session, r.pids)
);

/// `tr_histogram` : histogramme de l'indicateur `indicator` sur `pid` (absent : tous), en
/// `points` sommes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrHistogramRequest {
    pub session: SessionId,
    pub indicator: TrIndicatorCode,
    #[serde(default)]
    pub pid: Option<u16>,
    pub points: u32,
}
request!(
    TrHistogramRequest,
    "tr_histogram",
    Reply<TrHistogram>,
    |r, e| e.tr_histogram(r.session, r.indicator, r.pid, r.points)
);

/// `pcr_info` : informations PCR du PID `pid`, en `points` groupes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PcrInfoRequest {
    pub session: SessionId,
    pub pid: u16,
    pub points: u32,
}
request!(PcrInfoRequest, "pcr_info", Reply<PcrInfo>, |r, e| e
    .pcr_info(r.session, r.pid, r.points));

/// `bitrate_stats` : débits, extrêmes sur une fenêtre glissante de `window_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BitrateStatsRequest {
    pub session: SessionId,
    pub window_ms: u32,
}
request!(
    BitrateStatsRequest,
    "bitrate_stats",
    Reply<BitrateStats>,
    |r, e| e.bitrate_stats(r.session, r.window_ms)
);

/// `bitrate_series` : série du graphe des débits pour `pids` (vide : tous), en `points` points.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BitrateSeriesRequest {
    pub session: SessionId,
    #[serde(default)]
    pub pids: Vec<u16>,
    pub points: u32,
}
request!(
    BitrateSeriesRequest,
    "bitrate_series",
    Reply<BitrateSeries>,
    |r, e| e.bitrate_series(r.session, r.pids, r.points)
);
