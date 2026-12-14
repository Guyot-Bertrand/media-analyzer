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
//! Un champ facultatif (`Option`, liste qui peut être vide, filtre, délai) porte
//! `#[serde(default)]` et `#[ts(optional = nullable)]` : facultatif en TypeScript (`pids?:`),
//! absent du JSON, il prend sa valeur par défaut. Un champ ajouté à une requête après le gel est
//! toujours facultatif (garde `contract_only_grows`, voir `contract/README.md`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    Alignment, Analyses, AnalysisKind, Answer, ApiError, BitrateSeries, BitrateStats,
    DecodeModeName, ExportReport, ExportView, FormatChoice, FrameData, FrameDescriptor,
    FramePixels, FrameRef, FrameRequest, FrameTicket, FramesWindow, GotoFrame, JobId, JobResult,
    Jobs, Lifecycle, NavMode, NavTargets, PcrInfo, Reply, ReportCounts, ReportExport, ReportFilter,
    ReportFrom, ReportGroups, ReportOfFrame, ReportPage, SeqStats, Session, SessionId, Settings,
    StartedAnalyses, Structure, SyntaxFrame, Thumbnails, TrDashboard, TrHistogram, TrIndicatorCode,
    ViewExport,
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

/// Déclare la requête `$req` de la méthode `$m` d'[`Engine`], de réponse `$resp` : le nom
/// (`METHOD`, `stringify!($m)`) et l'appel (`engine.$m(…)`) viennent du même identifiant.
/// `ok` : méthode qui n'échoue pas (réponse sans `Result`).
macro_rules! request {
    ($req:ty, $m:ident -> $resp:ty, |$r:pat_param| ($($arg:expr),* $(,)?)) => {
        impl EngineRequest for $req {
            const METHOD: &'static str = stringify!($m);
            type Response = $resp;
            fn call(self, engine: &Engine) -> Result<$resp, ApiError> {
                let $r = self;
                engine.$m($($arg),*)
            }
        }
    };
    ($req:ty, $m:ident -> $resp:ty, ok |$r:pat_param| ($($arg:expr),* $(,)?)) => {
        impl EngineRequest for $req {
            const METHOD: &'static str = stringify!($m);
            type Response = $resp;
            fn call(self, engine: &Engine) -> Result<$resp, ApiError> {
                let $r = self;
                Ok(engine.$m($($arg),*))
            }
        }
    };
}

/// `open` : ouvre `path` (chaîne UTF-8 ; format imposé par `format`, sinon détecté).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenRequest {
    pub path: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub format: Option<FormatChoice>,
    /// Format imposé sur une extension inconnue : `false` ouvre sans mémoriser l'association
    /// (case « toujours pour cette extension » décochée) ; absent ou `true` : mémorisée une fois
    /// le fichier ouvert (STRUCT.OPEN.05).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub remember: Option<bool>,
}
// Méthode `open` du contrat, appelée par `Engine::open_as` (le champ `remember` en plus).
impl EngineRequest for OpenRequest {
    const METHOD: &'static str = "open";
    type Response = SessionId;
    fn call(self, engine: &Engine) -> Result<SessionId, ApiError> {
        Ok(engine.open_as(
            Path::new(&self.path),
            self.format,
            self.remember.unwrap_or(true),
        ))
    }
}

/// `close` : ferme la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CloseRequest {
    pub session: SessionId,
}
request!(CloseRequest, close -> (), |r| (r.session));

/// `session` : session courante (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SessionRequest {}
request!(SessionRequest, session -> Session, ok |_| ());

/// `lifecycle` : journal du cycle de vie (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LifecycleRequest {}
request!(LifecycleRequest, lifecycle -> Lifecycle, ok |_| ());

/// `jobs` : tâches de la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobsRequest {
    pub session: SessionId,
}
request!(JobsRequest, jobs -> Answer<Jobs>, |r| (r.session));

/// `cancel_job` : annule la tâche `job`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CancelJobRequest {
    pub session: SessionId,
    pub job: JobId,
}
request!(CancelJobRequest, cancel_job -> (), |r| (r.session, r.job));

/// `job_result` : résultat d'une tâche finie ou d'une requête différée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct JobResultRequest {
    pub session: SessionId,
    pub job: JobId,
}
request!(JobResultRequest, job_result -> Answer<JobResult>, |r| (r.session, r.job));

/// `settings` : réglages courants (méthode globale, sans paramètre).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SettingsRequest {}
request!(SettingsRequest, settings -> Settings, ok |_| ());

/// `set_settings` : applique `settings` (méthode globale).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SetSettingsRequest {
    pub settings: Settings,
    /// Écriture conditionnelle : les réglages lus (méthode `settings`) sur lesquels ce
    /// `settings` a été calculé ; s'ils ont changé depuis (extension mémorisée à l'ouverture, autre écriture),
    /// rien n'est écrit et l'appel échoue en `ApiError::SettingsChanged`. Absent : écriture
    /// inconditionnelle (tout est remplacé).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub expected: Option<Settings>,
}
// Méthode `set_settings` du contrat, appelée par `Engine::set_settings_if` (le champ `expected`
// en plus).
impl EngineRequest for SetSettingsRequest {
    const METHOD: &'static str = "set_settings";
    type Response = Settings;
    fn call(self, engine: &Engine) -> Result<Settings, ApiError> {
        engine.set_settings_if(self.settings, self.expected)
    }
}

/// `structure` : arbre de structure du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StructureRequest {
    pub session: SessionId,
}
request!(StructureRequest, structure -> Reply<Structure>, |r| (r.session));

/// `select_video` : piste montrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SelectVideoRequest {
    pub session: SessionId,
    pub video: u32,
}
request!(SelectVideoRequest, select_video -> Answer<()>, |r| (r.session, r.video));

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
    frames_window -> Reply<FramesWindow>,
    |r| (r.session, r.video, r.mode, r.pres_idx, r.count)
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
    nav_targets -> Answer<NavTargets>,
    |r| (r.session, r.video, r.mode, r.pres_idx)
);

/// `goto_frame` : « aller à l'image `pres_idx` ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct GotoFrameRequest {
    pub session: SessionId,
    pub video: u32,
    pub pres_idx: u32,
}
request!(GotoFrameRequest, goto_frame -> Answer<GotoFrame>, |r| (r.session, r.video, r.pres_idx));

/// `request_frame` : demande l'image `request` de la vue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RequestFrameRequest {
    pub session: SessionId,
    pub request: FrameRequest,
}
request!(RequestFrameRequest, request_frame -> Answer<FrameTicket>, |r| (r.session, r.request));

/// `request_thumbnails` : vignettes des images `pres_idx` à la taille `out_width × out_height`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RequestThumbnailsRequest {
    pub session: SessionId,
    pub video: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pres_idx: Vec<u32>,
    pub out_width: u32,
    pub out_height: u32,
}
request!(
    RequestThumbnailsRequest,
    request_thumbnails -> Answer<Thumbnails>,
    |r| (r.session, r.video, r.pres_idx, r.out_width, r.out_height)
);

/// `wait_frame` : issue du ticket, attendue au plus `timeout_ms` (ramené à `QUERY_BUDGET_MS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WaitFrameRequest {
    pub session: SessionId,
    pub ticket: FrameTicket,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub timeout_ms: u32,
}
request!(
    WaitFrameRequest,
    wait_frame -> Answer<Option<FrameDescriptor>>,
    |r| (r.session, r.ticket, Duration::from_millis(u64::from(r.timeout_ms)))
);

/// `frame_pixels` : octets de l'image d'un ticket, hors JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FramePixelsRequest {
    pub session: SessionId,
    pub ticket: FrameTicket,
}
request!(FramePixelsRequest, frame_pixels -> Option<Arc<FramePixels>>, |r| (r.session, r.ticket));

/// `decode_mode` : mode de décodage effectif.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DecodeModeRequest {
    pub session: SessionId,
}
request!(DecodeModeRequest, decode_mode -> Answer<DecodeModeName>, |r| (r.session));

/// `syntax_frame` : syntaxe de l'image `decode_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SyntaxFrameRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(
    SyntaxFrameRequest,
    syntax_frame -> Reply<SyntaxFrame>,
    |r| (r.session, r.video, r.decode_idx)
);

/// `frame_data` : données Séquence et Image de l'image `decode_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameDataRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(FrameDataRequest, frame_data -> Reply<FrameData>, |r| (r.session, r.video, r.decode_idx));

/// `seq_stats` : nombre d'images, durée et débit moyen de la piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeqStatsRequest {
    pub session: SessionId,
    pub video: u32,
}
request!(SeqStatsRequest, seq_stats -> Reply<SeqStats>, |r| (r.session, r.video));

/// `alignment` : unités des autres pistes rattachées à l'image `pres_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AlignmentRequest {
    pub session: SessionId,
    pub video: u32,
    pub pres_idx: u32,
}
request!(AlignmentRequest, alignment -> Reply<Alignment>, |r| (r.session, r.video, r.pres_idx));

/// `syntax_bytes` : octets de l'entrée `decode_idx`, hors JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SyntaxBytesRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
}
request!(SyntaxBytesRequest, syntax_bytes -> Arc<[u8]>, |r| (r.session, r.video, r.decode_idx));

/// `start_analysis` : lance les analyses `kinds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StartAnalysisRequest {
    pub session: SessionId,
    pub kinds: Vec<AnalysisKind>,
}
request!(StartAnalysisRequest, start_analysis -> Answer<StartedAnalyses>, |r| (r.session, r.kinds));

/// `analyses` : état de chaque genre d'analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalysesRequest {
    pub session: SessionId,
}
request!(AnalysesRequest, analyses -> Answer<Analyses>, |r| (r.session));

/// `report_page` : page du rapport sous `filter`, à partir de `from`, `limit` lignes au plus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportPageRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub filter: ReportFilter,
    pub from: ReportFrom,
    pub limit: u32,
}
request!(
    ReportPageRequest,
    report_page -> Reply<ReportPage>,
    |r| (r.session, r.filter, r.from, r.limit)
);

/// `report_counts` : compteurs du rapport sous `filter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportCountsRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub filter: ReportFilter,
}
request!(ReportCountsRequest, report_counts -> Reply<ReportCounts>, |r| (r.session, r.filter));

/// `report_groups` : groupes `(id, pid)` du rapport sous `filter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportGroupsRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub filter: ReportFilter,
}
request!(ReportGroupsRequest, report_groups -> Reply<ReportGroups>, |r| (r.session, r.filter));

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
    report_of_frame -> Reply<ReportOfFrame>,
    |r| (r.session, r.video, r.decode_idx, r.limit)
);

/// `report_target` : image à rendre courante pour le message `seq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportTargetRequest {
    pub session: SessionId,
    #[ts(type = "number")]
    pub seq: u64,
}
request!(ReportTargetRequest, report_target -> Reply<Option<FrameRef>>, |r| (r.session, r.seq));

/// `tr_dashboard` : tableau de bord TR 101 290 pour les PID `pids` (vide : tous).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrDashboardRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pids: Vec<u16>,
}
request!(TrDashboardRequest, tr_dashboard -> Reply<TrDashboard>, |r| (r.session, r.pids));

/// `tr_histogram` : histogramme de l'indicateur `indicator` sur `pid` et `pids` réunis (aucun :
/// tous les PID), en `points` sommes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrHistogramRequest {
    pub session: SessionId,
    pub indicator: TrIndicatorCode,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pid: Option<u16>,
    /// PID ajoutés à `pid` (par exemple ceux d'un programme) : les parts somment leurs
    /// occurrences. Vide : absent du JSON (requêtes d'avant ce champ inchangées).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional = nullable)]
    pub pids: Vec<u16>,
    pub points: u32,
}
request!(
    TrHistogramRequest,
    tr_histogram -> Reply<TrHistogram>,
    |r| (r.session, r.indicator, r.pid, r.pids, r.points)
);

/// `pcr_info` : informations PCR du PID `pid`, en `points` groupes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PcrInfoRequest {
    pub session: SessionId,
    pub pid: u16,
    pub points: u32,
}
request!(PcrInfoRequest, pcr_info -> Reply<PcrInfo>, |r| (r.session, r.pid, r.points));

/// `bitrate_stats` : débits, extrêmes sur une fenêtre glissante de `window_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BitrateStatsRequest {
    pub session: SessionId,
    pub window_ms: u32,
}
request!(BitrateStatsRequest, bitrate_stats -> Reply<BitrateStats>, |r| (r.session, r.window_ms));

/// `bitrate_series` : série du graphe des débits pour `pids` (vide : tous), en `points` points ;
/// chaque point situé dans les images de la piste `video` s'il est donné (`SeriesPointView::frame`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BitrateSeriesRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub pids: Vec<u16>,
    pub points: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub video: Option<u32>,
}
request!(
    BitrateSeriesRequest,
    bitrate_series -> Reply<BitrateSeries>,
    |r| (r.session, r.pids, r.points, r.video)
);

/// `export_report` : exporte le rapport filtré dans `export.path` (tâche de fond).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportReportRequest {
    pub session: SessionId,
    pub export: ReportExport,
}
request!(
    ExportReportRequest,
    export_report -> Answer<ExportReport>,
    |r| (r.session, r.export)
);

/// `export_view` : exporte le contenu d'une vue dans `export.path` (tâche de fond).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportViewRequest {
    pub session: SessionId,
    pub export: ViewExport,
}
request!(
    ExportViewRequest,
    export_view -> Answer<ExportView>,
    |r| (r.session, r.export)
);

/// Liste unique des requêtes des méthodes à réponse JSON, dans l'ordre de `EngineMethods` :
/// appelle la macro `$cb` avec ces types (chemins complets, sans import chez l'appelant). Les
/// tables du TypeScript ([`super::ts`]) et le répartiteur (`dispatch`) en sont tirés.
macro_rules! with_json_methods {
    ($cb:ident) => {
        $cb![
            $crate::api::methods::OpenRequest,
            $crate::api::methods::CloseRequest,
            $crate::api::methods::SessionRequest,
            $crate::api::methods::LifecycleRequest,
            $crate::api::methods::JobsRequest,
            $crate::api::methods::CancelJobRequest,
            $crate::api::methods::JobResultRequest,
            $crate::api::methods::SettingsRequest,
            $crate::api::methods::SetSettingsRequest,
            $crate::api::methods::StructureRequest,
            $crate::api::methods::SelectVideoRequest,
            $crate::api::methods::FramesWindowRequest,
            $crate::api::methods::NavTargetsRequest,
            $crate::api::methods::GotoFrameRequest,
            $crate::api::methods::RequestFrameRequest,
            $crate::api::methods::RequestThumbnailsRequest,
            $crate::api::methods::WaitFrameRequest,
            $crate::api::methods::DecodeModeRequest,
            $crate::api::methods::SyntaxFrameRequest,
            $crate::api::methods::FrameDataRequest,
            $crate::api::methods::SeqStatsRequest,
            $crate::api::methods::AlignmentRequest,
            $crate::api::methods::StartAnalysisRequest,
            $crate::api::methods::AnalysesRequest,
            $crate::api::methods::ReportPageRequest,
            $crate::api::methods::ReportCountsRequest,
            $crate::api::methods::ReportGroupsRequest,
            $crate::api::methods::ReportOfFrameRequest,
            $crate::api::methods::ReportTargetRequest,
            $crate::api::methods::TrDashboardRequest,
            $crate::api::methods::TrHistogramRequest,
            $crate::api::methods::PcrInfoRequest,
            $crate::api::methods::BitrateStatsRequest,
            $crate::api::methods::BitrateSeriesRequest,
            $crate::api::methods::ExportReportRequest,
            $crate::api::methods::ExportViewRequest
        ]
    };
}

/// Liste unique des requêtes des méthodes à octets hors JSON, dans l'ordre de
/// `EngineByteMethods` (voir `with_json_methods!`).
macro_rules! with_byte_methods {
    ($cb:ident) => {
        $cb![
            $crate::api::methods::FramePixelsRequest,
            $crate::api::methods::SyntaxBytesRequest
        ]
    };
}

pub(crate) use {with_byte_methods, with_json_methods};
