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
    DecodeModeName, DiagnosticExport, ExportDiagnostic, ExportReport, ExportView, FormatChoice,
    FrameData, FrameDescriptor, FramePixels, FrameRef, FrameRequest, FrameTicket, FramesWindow,
    GotoFrame, JobId, JobResult, Jobs, Lifecycle, NavMode, NavTargets, PcrInfo, Reply,
    ReportCounts, ReportExport, ReportFilter, ReportFrom, ReportGroups, ReportOfFrame, ReportPage,
    SeqStats, Session, SessionId, Settings, StartedAnalyses, Structure, SyntaxFrame, Thumbnails,
    TrDashboard, TrHistogram, TrIndicatorCode, VideoSequences, VideoSheet, ViewExport,
};
use super::{
    AlignmentPage, CleanupSummary, ComputedPage, EventOrder, EventPage, ManifestCounts,
    ManifestRef, ManifestText, OttMarks, SegmentDetail, SegmentPage, VariantsSummary,
    WorkspaceUsageView,
};
use super::{BoxBytes, BoxDetail, BoxPage, BoxScopeRef, Mp4Summary};
use super::{
    BoxGroups, BoxLocation, BoxMap, BoxSearchPage, BoxTarget, FragmentTimeline, Interleave,
};
use super::{
    DashCopyChoiceView, DashCopyPlanView, DownloadDest, DownloadId, DownloadInfo, DownloadRequest,
    HlsCopyChoice, HlsCopyPlanView,
};
use super::{PictureTiming, SeriesQuery, TimingSeries, TimingView};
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

/// `video_sequences` : séquences de la piste, choix de la fiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoSequencesRequest {
    pub session: SessionId,
    pub video: u32,
}
request!(VideoSequencesRequest, video_sequences -> Reply<VideoSequences>, |r| (r.session, r.video));

/// `video_sheet` : fiche de la séquence `sequence` (`VideoSequenceView::index`) de la piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoSheetRequest {
    pub session: SessionId,
    pub video: u32,
    pub sequence: u32,
}
request!(VideoSheetRequest, video_sheet -> Reply<VideoSheet>, |r| (r.session, r.video, r.sequence));

/// `timing_view` : vue de l'onglet Timing de la vidéo ; lance l'analyse de timing si elle attendait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingViewRequest {
    pub session: SessionId,
    pub video: u32,
    /// L'onglet est ouvert : lance aussi la passe des buffers qui l'attendait. Absent : simple lecture (LED).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub opened: bool,
}
request!(TimingViewRequest, timing_view -> Reply<TimingView>, |r| (r.session, r.video, r.opened));

/// `timing_series` : points et chiffres clés des courbes sur une fenêtre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingSeriesRequest {
    pub session: SessionId,
    pub query: SeriesQuery,
}
request!(TimingSeriesRequest, timing_series -> Reply<TimingSeries>, |r| (r.session, r.query));

/// `timing_picture` : horodatages, arrivée et marge de l'image `decode_idx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingPictureRequest {
    pub session: SessionId,
    pub video: u32,
    pub decode_idx: u32,
    /// Calcule aussi `PictureTiming::eb_delay`, ce qui relit quelques secondes du média.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub eb_delay: bool,
}
request!(TimingPictureRequest, timing_picture -> Reply<PictureTiming>, |r| (r.session, r.video, r.decode_idx, r.eb_delay));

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

/// `export_diagnostic` : exporte dans `export.path` de quoi étudier un défaut, sans nom réel (tâche de
/// fond). Accepte aussi une session en cours d'ouverture ou en échec, tant qu'elle n'est pas fermée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ExportDiagnosticRequest {
    pub session: SessionId,
    pub export: DiagnosticExport,
}
request!(
    ExportDiagnosticRequest,
    export_diagnostic -> Answer<ExportDiagnostic>,
    |r| (r.session, r.export)
);

/// `open_url` (M8a) : ferme le contenu courant et ouvre l'URL `url` (`http`, `https` : manifeste
/// HLS ou ressource TS ; `file` : comme `open`). Rend la nouvelle session sans attendre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenUrlRequest {
    pub url: String,
}
request!(OpenUrlRequest, open_url -> SessionId, |r| (&r.url));

/// `analyze_variant` (M8a) : analyse la variante `variant` du manifeste de la session (nouvelle
/// session sur le même manifeste, contrôle de fond gardé). `variant` absent (`null`) : retour au
/// manifeste seul, aucune variante analysée (même état de manifeste : contrôle, reconstitutions et
/// client avec identifiants gardés) ; accepté aussi sur une session en ouverture, dont il annule
/// l'attente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalyzeVariantRequest {
    pub session: SessionId,
    #[serde(default)]
    pub variant: Option<u32>,
}
request!(AnalyzeVariantRequest, analyze_variant -> SessionId, |r| (r.session, r.variant));

/// `analyze_rendition` (M8a) : ouvre le rendu `rendition` du manifeste (table des segments ;
/// rendu audio : analyse en M9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalyzeRenditionRequest {
    pub session: SessionId,
    pub rendition: u32,
}
request!(
    AnalyzeRenditionRequest,
    analyze_rendition -> SessionId,
    |r| (r.session, r.rendition)
);

/// `segments` (M8a) : page de la table des segments de la variante ouverte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SegmentsRequest {
    pub session: SessionId,
    pub from: u32,
    pub count: u32,
}
request!(SegmentsRequest, segments -> Reply<SegmentPage>, |r| (r.session, r.from, r.count));

/// `segment_detail` (M8a) : paquets marquants et événements du segment `segment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SegmentDetailRequest {
    pub session: SessionId,
    pub segment: u32,
}
request!(
    SegmentDetailRequest,
    segment_detail -> Reply<SegmentDetail>,
    |r| (r.session, r.segment)
);

/// `events` (M8a) : page des événements à partir du rang `from` (à partir de 1), ceux du
/// segment `segment` s'il est donné.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EventsRequest {
    pub session: SessionId,
    #[ts(type = "number")]
    pub from: u64,
    pub count: u32,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub segment: Option<u32>,
    /// Ajout v1 (M8b, Tâche 19) : ordre de la liste (`seq` par défaut).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub order: Option<EventOrder>,
    /// Ajout v1 (M8b, Tâche 19) : avec `order: time`, page qui commence à l'événement de ce
    /// `seq` (`from` ignoré), son rang rendu dans `EventPage::from` ; sans effet dans l'ordre
    /// des `seq` (le rang d'un événement de la liste entière y est son `seq`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable, type = "number")]
    pub at_seq: Option<u64>,
}
request!(
    EventsRequest,
    events -> Reply<EventPage>,
    |r| (r.session, r.from, r.count, r.segment, r.order, r.at_seq)
);

/// `ott_marks` (M8a) : marques de la barre de position (limites des segments, événements en
/// `buckets` cases, zones reconstituées).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OttMarksRequest {
    pub session: SessionId,
    pub buckets: u32,
}
request!(OttMarksRequest, ott_marks -> Reply<OttMarks>, |r| (r.session, r.buckets));

/// `reconstruct` (M8a) : reconstitue les segments de la variante `variant` (même VOD) puis la
/// rouvre avec eux ; rend la nouvelle session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReconstructRequest {
    pub session: SessionId,
    pub variant: u32,
}
request!(ReconstructRequest, reconstruct -> SessionId, |r| (r.session, r.variant));

/// `manifest_text` (M8a) : texte d'une playlist du manifeste, lignes reconstituées insérées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestTextRequest {
    pub session: SessionId,
    pub playlist: ManifestRef,
    /// Texte d'origine gardé à part ([`ManifestText::has_original`]) : il n'y en a plus depuis M8g,
    /// `true` est refusé ; absent ou `false` : le texte montré.
    /// Ajout de la Tâche 9d (M8c ; le contrat ne fait que grandir).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub original: Option<bool>,
}
request!(
    ManifestTextRequest,
    manifest_text -> Reply<ManifestText>,
    |r| (r.session, r.playlist, r.original.unwrap_or(false))
);

/// `manifest_counts` (ajout v1, M8d) : messages par ligne d'une playlist, sans relire son texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestCountsRequest {
    pub session: SessionId,
    pub playlist: ManifestRef,
}
request!(ManifestCountsRequest, manifest_counts -> Reply<ManifestCounts>, |r| (r.session, r.playlist));

/// `variants` (M8a) : résumé des variantes et rendus du manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VariantsRequest {
    pub session: SessionId,
}
request!(VariantsRequest, variants -> Reply<VariantsSummary>, |r| (r.session));

/// `computed_segments` (ajout v1, M8d) : page des segments calculés de la variante `variant`, ou du
/// rendu `rendition` s'il est donné (`variant` est alors ignorée) (DASH.SEG.02), à partir du rang `from` (à partir de 0) ; au plus `MAX_COMPUTED_PAGE` lignes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ComputedSegmentsRequest {
    pub session: SessionId,
    pub variant: u32,
    pub from: u32,
    pub count: u32,
    /// Rendu (Representation audio) au lieu d'une variante.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rendition: Option<u32>,
}
request!(
    ComputedSegmentsRequest,
    computed_segments -> Reply<ComputedPage>,
    |r| (r.session, r.variant, r.rendition, r.from, r.count)
);

/// `segment_alignment` (M8a) : page de l'alignement des segments entre variantes (HLS.CHECK.07),
/// sans rapport avec `alignment` (pistes d'un programme sur une image).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SegmentAlignmentRequest {
    pub session: SessionId,
    pub from: u32,
    pub count: u32,
}
request!(
    SegmentAlignmentRequest,
    segment_alignment -> Reply<AlignmentPage>,
    |r| (r.session, r.from, r.count)
);

/// `workspace_usage` (M8a) : occupation de l'espace de travail (méthode globale).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkspaceUsageRequest {}
request!(WorkspaceUsageRequest, workspace_usage -> WorkspaceUsageView, |_| ());

/// `empty_workspace` (M8a) : vide l'espace de travail ; refusé tant qu'un contenu est ouvert
/// (WORK.EMPTY.01).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EmptyWorkspaceRequest {}
request!(EmptyWorkspaceRequest, empty_workspace -> CleanupSummary, |_| ());

/// `boxes` (M8b) : un niveau de l'arbre des boîtes : premier niveau de la portée `scope`
/// (`path` vide) ou filles de la boîte au chemin `path` (au plus `MAX_BOX_PAGE`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxesRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    pub path: Vec<u32>,
    /// Ajout (M8b, tour 1) : à partir de la boîte de rang `from` du niveau (absent : 0).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub from: Option<u32>,
}
request!(BoxesRequest, boxes -> Reply<BoxPage>, |r| (r.session, r.scope, r.path, r.from));

/// `box_detail` (M8b) : détail de la boîte au chemin `path` (registre, champs décodés), page
/// `from..from + count` de sa table d'entrées (`count` ≤ `MAX_BOX_ENTRIES`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxDetailRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    pub path: Vec<u32>,
    #[ts(type = "number")]
    pub from: u64,
    pub count: u32,
}
request!(
    BoxDetailRequest,
    box_detail -> Reply<BoxDetail>,
    |r| (r.session, r.scope, r.path, r.from, r.count)
);

/// `box_bytes` (M8b) : `len` octets (≤ `MAX_BOX_BYTES_PAGE`) de la boîte au chemin `path`, à
/// partir de `from` (depuis son 1er octet, en-tête compris).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxBytesRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    pub path: Vec<u32>,
    #[ts(type = "number")]
    pub from: u64,
    pub len: u32,
}
request!(
    BoxBytesRequest,
    box_bytes -> Reply<BoxBytes>,
    |r| (r.session, r.scope, r.path, r.from, r.len)
);

/// `mp4_summary` (M8b) : résumé d'un MP4 (pistes, fragments).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Mp4SummaryRequest {
    pub session: SessionId,
}
request!(Mp4SummaryRequest, mp4_summary -> Reply<Mp4Summary>, |r| (r.session));

/// `set_init_segment` (M8b) : rouvre le fragment seul de la session avec le segment
/// d'initialisation `init` (chemin ou URL) dans une nouvelle session, rendue ; refusé
/// (`mp4-init-incompatible`), la session du fragment reste ouverte.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SetInitSegmentRequest {
    pub session: SessionId,
    pub init: String,
}
request!(
    SetInitSegmentRequest,
    set_init_segment -> SessionId,
    |r| (r.session, &r.init)
);

/// `box_map` (M8b) : carte des boîtes de la portée `scope` : 1er niveau, et un étage (filles)
/// par boîte du chemin `path` (G1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxMapRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    pub path: Vec<u32>,
}
request!(BoxMapRequest, box_map -> Reply<BoxMap>, |r| (r.session, r.scope, r.path));

/// `interleave` (M8b) : octets par piste et par tranche de `INTERLEAVE_SLICE_S` du `mdat`
/// d'un MP4 non fragmenté (G2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct InterleaveRequest {
    pub session: SessionId,
}
request!(InterleaveRequest, interleave -> Reply<Interleave>, |r| (r.session));

/// `fragment_timeline` (M8b) : frise des fragments qui recoupent la fenêtre `from_s..to_s`
/// (toute la présentation sans borne), au plus `MAX_TIMELINE_BLOCKS` blocs (G3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct FragmentTimelineRequest {
    pub session: SessionId,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub from_s: Option<f64>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub to_s: Option<f64>,
}
request!(
    FragmentTimelineRequest,
    fragment_timeline -> Reply<FragmentTimeline>,
    |r| (r.session, r.from_s, r.to_s)
);

/// `box_groups` (M8b) : groupes de l'arbre d'un fMP4 local (Q4 · B) : 1er niveau des groupes
/// (`group` absent), ou sous-groupes du groupe `group`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxGroupsRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub group: Option<u32>,
}
request!(
    BoxGroupsRequest,
    box_groups -> Reply<BoxGroups>,
    |r| (r.session, r.scope, r.group)
);

/// `box_goto` (M8b) : chemin et place (offset, fragment) de la boîte la plus profonde qui
/// contient l'offset, ou du `moof` du fragment qui contient l'instant ; `null` hors de la
/// portée ou des fragments.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxGotoRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    pub target: BoxTarget,
}
request!(
    BoxGotoRequest,
    box_goto -> Reply<Option<BoxLocation>>,
    |r| (r.session, r.scope, r.target)
);

/// `box_search` (M8b) : boîtes de type `kind` (4CC ; toutes sans type) de toute la portée, et
/// seulement celles que vise un message si `with_message` ; page de `SEARCH_PAGE` chemins à
/// partir de l'occurrence `from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxSearchRequest {
    pub session: SessionId,
    pub scope: BoxScopeRef,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kind: Option<String>,
    pub with_message: bool,
    pub from: u32,
}
request!(
    BoxSearchRequest,
    box_search -> Reply<BoxSearchPage>,
    |r| (r.session, r.scope, r.kind, r.with_message, r.from)
);

/// `download_start` (M8c, NET.DL.01) : télécharge la ressource `request.url` dans la destination
/// `request.dest`, sur un fil dédié ; rend l'identifiant sans attendre (`Event::Download`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadStartRequest {
    pub request: DownloadRequest,
}
request!(
    DownloadStartRequest,
    download_start -> DownloadId,
    |r| (r.request)
);

/// `download_cancel` (M8c) : arrête le téléchargement `download` et supprime son fichier
/// partiel ; sans effet s'il est fini.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadCancelRequest {
    pub download: DownloadId,
}
request!(DownloadCancelRequest, download_cancel -> (), |r| (r.download));

/// `download_info` (M8c) : état du téléchargement `download`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadInfoRequest {
    pub download: DownloadId,
}
request!(DownloadInfoRequest, download_info -> DownloadInfo, |r| (r.download));

/// `download_plan` (M8c, NET.DL.02) : lit le maître (ou la playlist média) `url` et les
/// playlists des variantes, rend les variantes proposées, l'estimation de la taille de `choice`
/// et la place disponible dans `dest` ; délai borné.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadPlanRequest {
    pub url: String,
    pub choice: HlsCopyChoice,
    pub dest: DownloadDest,
    /// Date locale « AAAA-MM-JJ » du nom de dossier annoncé ; absente : date UTC. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub date: Option<String>,
}
request!(
    DownloadPlanRequest,
    download_plan -> HlsCopyPlanView,
    |r| (r.url, r.choice, r.dest, r.date)
);

/// `download_plan_dash` (M8d, NET.DL.03) : lit le MPD `url` (une requête, et la taille annoncée des
/// fichiers entiers), rend ses Representations, l'estimation de la taille de `choice` et la place
/// disponible dans `dest` ; délai borné.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadDashPlanRequest {
    pub url: String,
    pub choice: DashCopyChoiceView,
    pub dest: DownloadDest,
    /// Date locale « AAAA-MM-JJ » du nom de dossier annoncé ; absente : date UTC. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub date: Option<String>,
}
request!(
    DownloadDashPlanRequest,
    download_plan_dash -> DashCopyPlanView,
    |r| (r.url, r.choice, r.dest, r.date)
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
            $crate::api::methods::VideoSequencesRequest,
            $crate::api::methods::VideoSheetRequest,
            $crate::api::methods::TimingViewRequest,
            $crate::api::methods::TimingSeriesRequest,
            $crate::api::methods::TimingPictureRequest,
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
            $crate::api::methods::ExportViewRequest,
            $crate::api::methods::ExportDiagnosticRequest,
            $crate::api::methods::OpenUrlRequest,
            $crate::api::methods::AnalyzeVariantRequest,
            $crate::api::methods::AnalyzeRenditionRequest,
            $crate::api::methods::SegmentsRequest,
            $crate::api::methods::SegmentDetailRequest,
            $crate::api::methods::EventsRequest,
            $crate::api::methods::OttMarksRequest,
            $crate::api::methods::ReconstructRequest,
            $crate::api::methods::ManifestTextRequest,
            $crate::api::methods::ManifestCountsRequest,
            $crate::api::methods::VariantsRequest,
            $crate::api::methods::SegmentAlignmentRequest,
            $crate::api::methods::ComputedSegmentsRequest,
            $crate::api::methods::WorkspaceUsageRequest,
            $crate::api::methods::EmptyWorkspaceRequest,
            $crate::api::methods::BoxesRequest,
            $crate::api::methods::BoxDetailRequest,
            $crate::api::methods::BoxBytesRequest,
            $crate::api::methods::Mp4SummaryRequest,
            $crate::api::methods::SetInitSegmentRequest,
            $crate::api::methods::BoxMapRequest,
            $crate::api::methods::InterleaveRequest,
            $crate::api::methods::FragmentTimelineRequest,
            $crate::api::methods::BoxGroupsRequest,
            $crate::api::methods::BoxGotoRequest,
            $crate::api::methods::BoxSearchRequest,
            $crate::api::methods::DownloadStartRequest,
            $crate::api::methods::DownloadCancelRequest,
            $crate::api::methods::DownloadInfoRequest,
            $crate::api::methods::DownloadPlanRequest,
            $crate::api::methods::DownloadDashPlanRequest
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
