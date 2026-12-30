//! TypeScript du contrat : en-tête, version, bornes ([`BOUNDS`]), puis `TS::decl` de chaque type
//! dans l'ordre d'une liste unique ([`TYPES`]), puis les tables de méthodes ([`JSON_METHODS`] :
//! `EngineMethods`, [`BYTE_METHODS`] : `EngineByteMethods`) ; vérifié contre
//! `contract/engine-api.ts` par un test de fraîcheur. [`names`] en tire les lignes typées du
//! contrat (types, champs, variantes, méthodes, bornes) ; [`breaks`] les compare à
//! `contract/v<API_VERSION>-names.txt` (garde « ajouts seulement »).
use std::fmt::Write as _;

use std::collections::BTreeSet;

use ts_rs::{Config, Dummy, TS};

use super::methods::{
    AlignmentRequest, AnalysesRequest, BitrateSeriesRequest, BitrateStatsRequest, CancelJobRequest,
    CloseRequest, DecodeModeRequest, EngineRequest, ExportDiagnosticRequest, ExportReportRequest,
    ExportViewRequest, FrameDataRequest, FramePixelsRequest, FramesWindowRequest, GotoFrameRequest,
    JobResultRequest, JobsRequest, LifecycleRequest, NavTargetsRequest, OpenRequest,
    PcrInfoRequest, ReportCountsRequest, ReportGroupsRequest, ReportOfFrameRequest,
    ReportPageRequest, ReportTargetRequest, RequestFrameRequest, RequestThumbnailsRequest,
    SelectVideoRequest, SeqStatsRequest, SessionRequest, SetSettingsRequest, SettingsRequest,
    StartAnalysisRequest, StructureRequest, SyntaxBytesRequest, SyntaxFrameRequest,
    TrDashboardRequest, TrHistogramRequest, WaitFrameRequest, with_byte_methods, with_json_methods,
};
use super::methods::{
    AnalyzeRenditionRequest, AnalyzeVariantRequest, ComputedSegmentsRequest, EmptyWorkspaceRequest,
    EventsRequest, ManifestCountsRequest, ManifestTextRequest, OpenUrlRequest, OttMarksRequest,
    ReconstructRequest, SegmentAlignmentRequest, SegmentDetailRequest, SegmentsRequest,
    VariantsRequest, WorkspaceUsageRequest,
};
use super::methods::{
    BoxBytesRequest, BoxDetailRequest, BoxesRequest, Mp4SummaryRequest, SetInitSegmentRequest,
};
use super::methods::{
    BoxGotoRequest, BoxGroupsRequest, BoxMapRequest, BoxSearchRequest, FragmentTimelineRequest,
    InterleaveRequest,
};
use super::methods::{
    DownloadCancelRequest, DownloadDashPlanRequest, DownloadInfoRequest, DownloadPlanRequest,
    DownloadStartRequest,
};
use super::methods::{TimingPictureRequest, TimingSeriesRequest, TimingViewRequest};
use super::methods::{VideoSequencesRequest, VideoSheetRequest};
use super::settings::{
    ALIGN_TOLERANCE_MS, BITRATE_TOLERANCE_PCT, CONNECT_TIMEOUT_MS, DEFAULT_BITRATE_TOLERANCE_PCT,
    DEFAULT_CONNECT_TIMEOUT_MS, DEFAULT_DRIFT_THRESHOLD_MS, DEFAULT_MAX_SIZE_MIB,
    DEFAULT_READ_TIMEOUT_MS, DEFAULT_RETRIES, DRIFT_THRESHOLD_MS, JUMP_GOPS, MAX_SIZE_MIB,
    MEAN_RATE_WINDOW_S, READ_TIMEOUT_MS, RETRIES,
};
use super::{
    API_VERSION, ActiveParamView, AlignRuleName, AlignStatusName, Alignment, Analyses,
    AnalysisKind, AnalysisRef, AnalysisSettings, AnalysisStatus, AnalysisWait, Answer, ApiError,
    ArrivalSource, AuUnitView, AudioCodecName, BitrateSeries, BitrateStats, BlockRunView, CauseRef,
    ChromaName, CodecName, ColorMatrixName, CountDoubtName, DecodeModeName, DecodeNotice,
    DegradedBy, DiagnosticExport, DiagnosticPicture, Event, ExportDiagnostic, ExportFormat,
    ExportReport, ExportView, ExportedView, FamilyName, FileInfo, FormatChoice, FormatSettings,
    FrameData, FrameDescriptor, FrameEntryView, FrameIndex, FrameItem, FrameOutcome, FrameRef,
    FrameRequest, FrameTicket, FramesWindow, GotoFrame, HwDecode, IndexInfo, IndicatorRow,
    IndicatorStateName, IndicatorView, InterpView, IoKind, JobId, JobInfo, JobKind, JobResult,
    JobState, JobStep, Jobs, Language, LaunchPolicy, LeadingName, Lifecycle, LifecycleMessage,
    Locale, LogSettings, LostCountView, LostPicture, LostWhyName, MsgRef, NavAction, NavMode,
    NavTarget, NavTargets, NodeKind, NodeState, NodeValue, NotDecodableReason, NotReadyReason,
    OccurrenceRef, ParamSetName, ParamUnitView, ParamValue, PcrInfo, PcrInfoRowView, PicInfoView,
    PicStructureName, PictureKind, PidBpsView, PidFilter, PidRateView, PixelLayoutName, PlaneDesc,
    Priority, PtsOrderName, RapName, RatioView, Reply, ReportCounts, ReportExport, ReportFilter,
    ReportFrom, ReportGroup, ReportGroups, ReportOfFrame, ReportPage, ReportRow, ReportSettings,
    RequestField, RootInfo, RunRef, RunState, ScanName, SeqInfoView, SeqStats, SeriesPointView,
    Session, SessionId, SessionState, Settings, Severity, SliceAreaView, SliceGridView,
    SliceShapeName, StartedAnalyses, StreamAnalysisName, StreamKindName, Structure, StructureNode,
    SummaryRow, SyntaxFrame, SyntaxNodeView, Theme, Thumbnails, TileGridView, TimeKindName,
    TimecodeView, TimingJob, TrDashboard, TrHistogram, TrIndicatorCode, TrPriority, TrSettings,
    TrackKindName, TrackUnitsView, TreeEnd, UiSettings, UnitKindName, UnitTreeView, UnitView,
    UnsupportedReason, VideoFrames, VideoInfo, VideoSettings, ViewExport, ViewRect,
};
use super::{
    AddressingName, AlignmentPage, AlignmentRow, BoxPosView, CleanupSummary, ComputedPage,
    ComputedSegmentLine, DashContentName, DashRepInfo, EventKindName, EventOrder, EventPage,
    EventSourceView, EventView, LineCounts, ManifestCounts, ManifestElement, ManifestLine,
    ManifestLineKind, ManifestPos, ManifestRef, ManifestText, Mp4Settings, NetErrorName,
    NetFailure, NetworkSettings, OttEventBucket, OttFormatName, OttMarks, OttSettings, PeriodMark,
    PeriodSummary, PsiPacketView, RenditionKindName, RenditionSummaryRow, SegmentBrief,
    SegmentDetail, SegmentMarkName, SegmentOriginName, SegmentPage, SegmentPlace, SegmentStateName,
    SegmentTally, SegmentUnit, SegmentUnitKind, SegmentView, SetSummary, VariantSummaryRow,
    VariantsSummary, WorkspaceSettings, WorkspaceUsageView,
};
use super::{
    Assumptions, AudioChoice, BreakCauseName, BreakView, BuffersLaunch, BuffersRulesView,
    CadenceSourceName, CadenceView, CpbTest, CurveInfo, CurveName, CurveUnit, EpisodeGroup,
    EpisodeView, NoSlope, PictureMark, PictureTiming, Series, SeriesPoint, SeriesQuery,
    SeriesStats, TimingReason, TimingRulesView, TimingSeries, TimingSettings, TimingUnjudged,
    TimingView,
};
use super::{
    BmffKindName, BoxBytes, BoxDetail, BoxEntriesView, BoxFieldView, BoxKnownName, BoxPage,
    BoxScopeRef, BoxStateName, BoxView, Mp4FragmentSummary, Mp4Layout, Mp4SampleView, Mp4Summary,
    Mp4TrackRow, Mp4Untracked,
};
use super::{
    BoxGroupKind, BoxGroupView, BoxGroups, BoxLocation, BoxMap, BoxMapBlock, BoxPlace,
    BoxSearchPage, BoxTarget, FragmentAggregate, FragmentBlock, FragmentTimeline, Interleave,
    InterleaveSlice,
};
use super::{
    ConformanceSettings, DoviView, EntropyName, FactName, FactUnitName, FieldTarget, HdrNatureName,
    HrdRateView, PassState, PictureCodingName, RawField, RuleFamilyName, RuleFamilyState,
    SheetFacts, SheetRow, SheetTheme, SheetValue, UnjudgedReason, UnjudgedRule, VbvView, Verdict,
    VideoCheck, VideoSequenceView, VideoSequences, VideoSheet,
};
use super::{
    CopyFolder, CopyPathRisk, DashCopyChoiceView, DashCopyPlanView, DashRepChoice, DashRepKey,
    DownloadDest, DownloadId, DownloadInfo, DownloadRequest, DownloadState, HlsCopyChoice,
    HlsCopyPlanView, HlsVariantChoice, MissingCause, MissingResource,
};

/// Type du contrat : nom TypeScript, déclaration, commentaire du type (`JSDoc`), dépendances
/// (noms TypeScript).
pub struct TypeEntry {
    pub name: fn() -> String,
    pub decl: fn() -> String,
    pub docs: fn() -> Option<String>,
    pub dependencies: fn() -> Vec<String>,
}

fn name<T: TS + 'static>() -> String {
    T::ident(&Config::default())
}

/// Nom complet, arguments génériques compris (`Reply<Structure>`, `FrameRef | null`).
fn full_name<T: TS + 'static>() -> String {
    T::name(&Config::default())
}

fn decl<T: TS + 'static>() -> String {
    T::decl(&Config::default())
}

fn docs<T: TS + 'static>() -> Option<String> {
    T::docs()
}

fn dependencies<T: TS + 'static>() -> Vec<String> {
    T::dependencies(&Config::default())
        .into_iter()
        .map(|d| d.ts_name)
        .collect()
}

macro_rules! contract_types {
    ($($t:ty),* $(,)?) => {
        &[$(TypeEntry {
            name: name::<$t>,
            decl: decl::<$t>,
            docs: docs::<$t>,
            dependencies: dependencies::<$t>,
        }),*]
    };
}

/// Tous les types du contrat, dans l'ordre du fichier généré.
pub const TYPES: &[TypeEntry] = contract_types![
    SessionId,
    JobId,
    ParamValue,
    MsgRef,
    Severity,
    IoKind,
    NotReadyReason,
    UnsupportedReason,
    NotDecodableReason,
    RequestField,
    FrameIndex,
    ApiError,
    Reply<Dummy>,
    Answer<Dummy>,
    SessionState,
    Priority,
    JobKind,
    JobState,
    JobStep,
    AnalysisKind,
    RunRef,
    JobInfo,
    Jobs,
    JobResult,
    LifecycleMessage,
    Lifecycle,
    VideoFrames,
    FrameTicket,
    Thumbnails,
    ViewRect,
    FrameRequest,
    PixelLayoutName,
    ColorMatrixName,
    DecodeModeName,
    PlaneDesc,
    FrameDescriptor,
    FrameOutcome,
    DecodeNotice,
    Event,
    Language,
    Theme,
    HwDecode,
    LaunchPolicy,
    FormatChoice,
    UiSettings,
    VideoSettings,
    AnalysisSettings,
    ReportSettings,
    TrSettings,
    FormatSettings,
    LogSettings,
    Settings,
    CodecName,
    ArrivalSource,
    RootInfo,
    IndexInfo,
    VideoInfo,
    FileInfo,
    Session,
    NodeState,
    StreamKindName,
    StreamAnalysisName,
    NodeKind,
    StructureNode,
    Structure,
    NavMode,
    NavAction,
    NavTarget,
    NavTargets,
    GotoFrame,
    PictureKind,
    RapName,
    LeadingName,
    ParamSetName,
    CountDoubtName,
    LostCountView,
    LostPicture,
    DegradedBy,
    FrameItem,
    FramesWindow,
    InterpView,
    NodeValue,
    SyntaxNodeView,
    TreeEnd,
    UnitTreeView,
    ParamUnitView,
    ActiveParamView,
    AuUnitView,
    SyntaxFrame,
    FrameEntryView,
    RatioView,
    ScanName,
    ChromaName,
    PicStructureName,
    TimecodeView,
    SeqInfoView,
    PicInfoView,
    BlockRunView,
    SliceShapeName,
    SliceAreaView,
    SliceGridView,
    TileGridView,
    FrameData,
    SeqStats,
    DoviView,
    EntropyName,
    FactName,
    FactUnitName,
    FieldTarget,
    HdrNatureName,
    HrdRateView,
    PassState,
    PictureCodingName,
    RawField,
    RuleFamilyName,
    RuleFamilyState,
    SheetFacts,
    SheetRow,
    SheetTheme,
    SheetValue,
    UnjudgedReason,
    UnjudgedRule,
    VbvView,
    Verdict,
    VideoCheck,
    VideoSequenceView,
    VideoSequences,
    VideoSheet,
    // Ajouts M8f : timing.
    AudioChoice,
    Assumptions,
    BreakCauseName,
    BreakView,
    BuffersRulesView,
    CpbTest,
    EpisodeGroup,
    PictureMark,
    CadenceSourceName,
    CadenceView,
    CurveInfo,
    CurveName,
    CurveUnit,
    EpisodeView,
    PictureTiming,
    Series,
    SeriesPoint,
    SeriesQuery,
    SeriesStats,
    NoSlope,
    TimingReason,
    TimingRulesView,
    TimingSeries,
    TimingUnjudged,
    TimingView,
    PtsOrderName,
    AudioCodecName,
    TrackKindName,
    UnitKindName,
    TimeKindName,
    AlignRuleName,
    AlignStatusName,
    LostWhyName,
    UnitView,
    TrackUnitsView,
    Alignment,
    RunState,
    AnalysisRef,
    AnalysisStatus,
    AnalysisWait,
    Analyses,
    StartedAnalyses,
    TimingJob,
    TrIndicatorCode,
    TrPriority,
    IndicatorStateName,
    IndicatorRow,
    OccurrenceRef,
    SummaryRow,
    IndicatorView,
    TrDashboard,
    TrHistogram,
    PcrInfoRowView,
    PcrInfo,
    PidRateView,
    BitrateStats,
    PidBpsView,
    SeriesPointView,
    BitrateSeries,
    ReportCounts,
    FamilyName,
    PidFilter,
    ReportFilter,
    ReportFrom,
    FrameRef,
    CauseRef,
    SegmentUnitKind,
    SegmentUnit,
    BoxPosView,
    ReportRow,
    ReportPage,
    ReportGroup,
    ReportGroups,
    ReportOfFrame,
    Locale,
    ExportFormat,
    ReportExport,
    ExportReport,
    ExportedView,
    ViewExport,
    ExportView,
    DiagnosticPicture,
    DiagnosticExport,
    ExportDiagnostic,
    // Ajouts M8a : sources OTT, réseau, espace de travail.
    NetErrorName,
    NetFailure,
    NetworkSettings,
    WorkspaceSettings,
    OttSettings,
    // Ajout M8c : contrôles MP4.
    Mp4Settings,
    ConformanceSettings,
    BuffersLaunch,
    TimingSettings,
    OttFormatName,
    RenditionKindName,
    SegmentStateName,
    SegmentMarkName,
    SegmentView,
    SegmentPage,
    PsiPacketView,
    EventKindName,
    EventSourceView,
    EventView,
    EventPage,
    EventOrder,
    SegmentDetail,
    SegmentBrief,
    OttEventBucket,
    OttMarks,
    ManifestRef,
    ManifestPos,
    ManifestLineKind,
    ManifestElement,
    ManifestLine,
    ManifestText,
    VariantSummaryRow,
    RenditionSummaryRow,
    VariantsSummary,
    AlignmentRow,
    AlignmentPage,
    WorkspaceUsageView,
    CleanupSummary,
    // DASH (M8d).
    SegmentOriginName,
    DashContentName,
    AddressingName,
    DashRepInfo,
    PeriodSummary,
    SetSummary,
    ComputedSegmentLine,
    ComputedPage,
    LineCounts,
    ManifestCounts,
    SegmentTally,
    SegmentPlace,
    PeriodMark,
    // MP4 (M8b).
    BmffKindName,
    BoxScopeRef,
    BoxStateName,
    BoxKnownName,
    BoxView,
    BoxPage,
    BoxFieldView,
    BoxEntriesView,
    BoxDetail,
    BoxBytes,
    Mp4TrackRow,
    Mp4FragmentSummary,
    Mp4Summary,
    Mp4Untracked,
    Mp4Layout,
    Mp4SampleView,
    // Onglet Boîtes (M8b, Tâche 17b).
    BoxMapBlock,
    BoxMap,
    InterleaveSlice,
    Interleave,
    FragmentBlock,
    FragmentAggregate,
    FragmentTimeline,
    BoxGroupKind,
    BoxGroupView,
    BoxGroups,
    BoxTarget,
    BoxSearchPage,
    BoxPlace,
    BoxLocation,
    // Téléchargement (M8c, NET.DL.01).
    DownloadDest,
    DownloadId,
    DownloadRequest,
    DownloadState,
    DownloadInfo,
    HlsCopyChoice,
    HlsVariantChoice,
    HlsCopyPlanView,
    MissingResource,
    MissingCause,
    DashRepKey,
    CopyFolder,
    CopyPathRisk,
    DashCopyChoiceView,
    DashRepChoice,
    DashCopyPlanView,
    // Requêtes des méthodes (`methods.rs`), dans l'ordre des tables de méthodes.
    OpenRequest,
    CloseRequest,
    SessionRequest,
    LifecycleRequest,
    JobsRequest,
    CancelJobRequest,
    JobResultRequest,
    SettingsRequest,
    SetSettingsRequest,
    StructureRequest,
    SelectVideoRequest,
    FramesWindowRequest,
    NavTargetsRequest,
    GotoFrameRequest,
    RequestFrameRequest,
    RequestThumbnailsRequest,
    WaitFrameRequest,
    DecodeModeRequest,
    SyntaxFrameRequest,
    FrameDataRequest,
    SeqStatsRequest,
    VideoSequencesRequest,
    VideoSheetRequest,
    TimingViewRequest,
    TimingSeriesRequest,
    TimingPictureRequest,
    AlignmentRequest,
    StartAnalysisRequest,
    AnalysesRequest,
    ReportPageRequest,
    ReportCountsRequest,
    ReportGroupsRequest,
    ReportOfFrameRequest,
    ReportTargetRequest,
    TrDashboardRequest,
    TrHistogramRequest,
    PcrInfoRequest,
    BitrateStatsRequest,
    BitrateSeriesRequest,
    ExportReportRequest,
    ExportViewRequest,
    ExportDiagnosticRequest,
    OpenUrlRequest,
    AnalyzeVariantRequest,
    AnalyzeRenditionRequest,
    SegmentsRequest,
    SegmentDetailRequest,
    EventsRequest,
    OttMarksRequest,
    ReconstructRequest,
    ManifestTextRequest,
    ManifestCountsRequest,
    VariantsRequest,
    SegmentAlignmentRequest,
    ComputedSegmentsRequest,
    WorkspaceUsageRequest,
    EmptyWorkspaceRequest,
    BoxesRequest,
    BoxDetailRequest,
    BoxBytesRequest,
    Mp4SummaryRequest,
    SetInitSegmentRequest,
    BoxMapRequest,
    InterleaveRequest,
    FragmentTimelineRequest,
    BoxGroupsRequest,
    BoxGotoRequest,
    BoxSearchRequest,
    DownloadStartRequest,
    DownloadCancelRequest,
    DownloadInfoRequest,
    DownloadPlanRequest,
    DownloadDashPlanRequest,
    FramePixelsRequest,
    SyntaxBytesRequest,
];

/// Méthode du moteur : nom, type de sa requête, type de sa réponse JSON (`None` : octets hors
/// JSON), tirés de [`EngineRequest`].
pub struct MethodEntry {
    pub method: &'static str,
    pub request: fn() -> String,
    pub response: Option<fn() -> String>,
}

/// Entrées de méthodes à réponse JSON.
macro_rules! json_methods {
    ($($r:ty),* $(,)?) => {
        [$(MethodEntry {
            method: <$r as EngineRequest>::METHOD,
            request: name::<$r>,
            response: Some(full_name::<<$r as EngineRequest>::Response>),
        }),*]
    };
}

/// Entrées de méthodes à octets hors JSON.
macro_rules! byte_methods {
    ($($r:ty),* $(,)?) => {
        [$(MethodEntry {
            method: <$r as EngineRequest>::METHOD,
            request: name::<$r>,
            response: None,
        }),*]
    };
}

/// Méthodes du moteur à réponse JSON, dans l'ordre de `EngineMethods` (liste unique de
/// `with_json_methods!` de `methods`).
pub const JSON_METHODS: &[MethodEntry] = &with_json_methods!(json_methods);

/// Méthodes du moteur qui rendent des octets hors JSON, dans l'ordre de `EngineByteMethods`
/// (liste unique de `with_byte_methods!` de `methods`).
pub const BYTE_METHODS: &[MethodEntry] = &with_byte_methods!(byte_methods);

/// Toutes les méthodes : à réponse JSON, puis à octets.
pub fn methods() -> impl Iterator<Item = &'static MethodEntry> {
    JSON_METHODS.iter().chain(BYTE_METHODS)
}

/// Borne du contrat exportée en TypeScript (`export const NAME = valeur;`).
pub struct Bound {
    pub name: &'static str,
    pub value: u64,
    pub doc: &'static str,
}

/// Bornes du contrat, tirées des constantes du moteur et des crates qu'il pilote.
pub const BOUNDS: &[Bound] = &[
    Bound {
        name: "SETTINGS_VERSION",
        value: super::SETTINGS_VERSION as u64,
        doc: "Version du schéma des réglages (`Settings.version`).",
    },
    Bound {
        name: "MAX_PAGE",
        value: super::MAX_PAGE as u64,
        doc: "`limit` maximal de `report_page` et `report_of_frame`.",
    },
    Bound {
        name: "MAX_COMPUTED_PAGE",
        value: super::MAX_COMPUTED_PAGE as u64,
        doc: "`count` maximal de `computed_segments`.",
    },
    Bound {
        name: "MAX_GROUPS",
        value: super::MAX_GROUPS as u64,
        doc: "Groupes rendus au plus par `report_groups` (`truncated` au-delà).",
    },
    Bound {
        name: "EXPORT_PAGE",
        value: super::EXPORT_PAGE as u64,
        doc: "Messages lus par page par `export_report` (mémoire de l'export bornée, \
              annulation consultée à chaque page).",
    },
    Bound {
        name: "DIAG_FIRST_PACKETS",
        value: super::DIAG_FIRST_PACKETS as u64,
        doc: "Premiers paquets du fichier décrits par `export_diagnostic`.",
    },
    Bound {
        name: "DIAG_AROUND_PACKETS",
        value: super::DIAG_AROUND_PACKETS as u64,
        doc: "Paquets décrits par `export_diagnostic` avant l'image choisie, et autant après.",
    },
    Bound {
        name: "DIAG_MAX_BYTES",
        value: super::DIAG_MAX_BYTES,
        doc: "Taille maximale du fichier de `export_diagnostic`.",
    },
    Bound {
        name: "MAX_WINDOW",
        value: crate::frames::MAX_WINDOW as u64,
        doc: "`count` maximal de `frames_window`.",
    },
    Bound {
        name: "MAX_THUMBNAILS",
        value: crate::image::MAX_THUMBNAILS as u64,
        doc: "Longueur maximale de `pres_idx` dans `request_thumbnails`.",
    },
    Bound {
        name: "MAX_DETAILED_UNITS",
        value: ma_es::MAX_DETAILED_UNITS as u64,
        doc: "Unités détaillées au plus par image dans `syntax_frame` et `frame_data` \
              (les premières).",
    },
    Bound {
        name: "HIST_BUCKETS",
        value: ma_store::HIST_BUCKETS as u64,
        doc: "`points` maximal de `tr_histogram`.",
    },
    Bound {
        name: "MAX_PCR_POINTS",
        value: ma_store::MAX_PCR_POINTS as u64,
        doc: "`points` maximal de `pcr_info`.",
    },
    Bound {
        name: "MAX_SERIES_POINTS",
        value: ma_store::MAX_SERIES_POINTS as u64,
        doc: "`points` maximal de `bitrate_series`.",
    },
    Bound {
        name: "LIFECYCLE_CAP",
        value: crate::lifecycle::LIFECYCLE_CAP as u64,
        doc: "Messages gardés au plus par le journal du cycle de vie (`lifecycle`, les derniers).",
    },
    Bound {
        name: "QUERY_BUDGET_MS",
        value: crate::query::QUERY_BUDGET.as_secs() * 1000
            + crate::query::QUERY_BUDGET.subsec_millis() as u64,
        doc: "Budget d'une réponse bornée (ms) : au-delà, `Reply` différée ; plafond du \
              `timeout_ms` de\n`wait_frame`.",
    },
    Bound {
        name: "JUMP_GOPS_MIN",
        value: *JUMP_GOPS.start() as u64,
        doc: "Valeur minimale de `video.jump_gops` (ramenée à la borne).",
    },
    Bound {
        name: "JUMP_GOPS_MAX",
        value: *JUMP_GOPS.end() as u64,
        doc: "Valeur maximale de `video.jump_gops` (ramenée à la borne).",
    },
    Bound {
        name: "MEAN_RATE_WINDOW_S_MIN",
        value: *MEAN_RATE_WINDOW_S.start() as u64,
        doc: "Valeur minimale de `tr101290.mean_rate_window_s` (ramenée à la borne).",
    },
    Bound {
        name: "MEAN_RATE_WINDOW_S_MAX",
        value: *MEAN_RATE_WINDOW_S.end() as u64,
        doc: "Valeur maximale de `tr101290.mean_rate_window_s` (ramenée à la borne).",
    },
    Bound {
        name: "CONNECT_TIMEOUT_MS_MIN",
        value: *CONNECT_TIMEOUT_MS.start() as u64,
        doc: "Valeur minimale de `network.connect_timeout_ms` (ramenée à la borne).",
    },
    Bound {
        name: "CONNECT_TIMEOUT_MS_MAX",
        value: *CONNECT_TIMEOUT_MS.end() as u64,
        doc: "Valeur maximale de `network.connect_timeout_ms` (ramenée à la borne).",
    },
    Bound {
        name: "CONNECT_TIMEOUT_MS_DEFAULT",
        value: DEFAULT_CONNECT_TIMEOUT_MS as u64,
        doc: "Valeur de `network.connect_timeout_ms` quand la section `network` est absente.",
    },
    Bound {
        name: "READ_TIMEOUT_MS_MIN",
        value: *READ_TIMEOUT_MS.start() as u64,
        doc: "Valeur minimale de `network.read_timeout_ms` (ramenée à la borne).",
    },
    Bound {
        name: "READ_TIMEOUT_MS_MAX",
        value: *READ_TIMEOUT_MS.end() as u64,
        doc: "Valeur maximale de `network.read_timeout_ms` (ramenée à la borne).",
    },
    Bound {
        name: "READ_TIMEOUT_MS_DEFAULT",
        value: DEFAULT_READ_TIMEOUT_MS as u64,
        doc: "Valeur de `network.read_timeout_ms` quand la section `network` est absente.",
    },
    Bound {
        name: "RETRIES_MAX",
        value: *RETRIES.end() as u64,
        doc: "Valeur maximale de `network.retries` (ramenée à la borne ; minimum 0).",
    },
    Bound {
        name: "RETRIES_DEFAULT",
        value: DEFAULT_RETRIES as u64,
        doc: "Valeur de `network.retries` quand la section `network` est absente.",
    },
    Bound {
        name: "MAX_SIZE_MIB_MIN",
        value: *MAX_SIZE_MIB.start() as u64,
        doc: "Valeur minimale de `workspace.max_size_mib` (ramenée à la borne).",
    },
    Bound {
        name: "MAX_SIZE_MIB_MAX",
        value: *MAX_SIZE_MIB.end() as u64,
        doc: "Valeur maximale de `workspace.max_size_mib` (ramenée à la borne).",
    },
    Bound {
        name: "MAX_SIZE_MIB_DEFAULT",
        value: DEFAULT_MAX_SIZE_MIB as u64,
        doc: "Valeur de `workspace.max_size_mib` quand la section `workspace` est absente.",
    },
    Bound {
        name: "ALIGN_TOLERANCE_MS_MAX",
        value: *ALIGN_TOLERANCE_MS.end() as u64,
        doc: "Valeur maximale de `ott.align_tolerance_ms` (ramenée à la borne ; 0 : automatique).",
    },
    Bound {
        name: "BITRATE_TOLERANCE_PCT_MIN",
        value: *BITRATE_TOLERANCE_PCT.start() as u64,
        doc: "Valeur minimale de `mp4.bitrate_tolerance_pct` (ramenée à la borne).",
    },
    Bound {
        name: "BITRATE_TOLERANCE_PCT_MAX",
        value: *BITRATE_TOLERANCE_PCT.end() as u64,
        doc: "Valeur maximale de `mp4.bitrate_tolerance_pct` (ramenée à la borne).",
    },
    Bound {
        name: "BITRATE_TOLERANCE_PCT_DEFAULT",
        value: DEFAULT_BITRATE_TOLERANCE_PCT as u64,
        doc: "Valeur de `mp4.bitrate_tolerance_pct` quand la section `mp4` est absente.",
    },
    Bound {
        name: "DRIFT_THRESHOLD_MS_MAX",
        value: *DRIFT_THRESHOLD_MS.end() as u64,
        doc: "Valeur maximale de `timing.drift_threshold_ms` (ramenée à la borne ; 0 : règles de seuil coupées).",
    },
    Bound {
        name: "DRIFT_THRESHOLD_MS_DEFAULT",
        value: DEFAULT_DRIFT_THRESHOLD_MS as u64,
        doc: "Valeur de `timing.drift_threshold_ms` quand la section `timing` est absente.",
    },
    Bound {
        name: "MAX_CURVE_POINTS",
        value: super::MAX_CURVE_POINTS as u64,
        doc: "`points` maximal de `timing_series`.",
    },
    Bound {
        name: "MAX_LISTED_EPISODES",
        value: super::MAX_LISTED_EPISODES as u64,
        doc: "Défauts listés au plus par `timing_view` ; `episodes_total` et `groups` les comptent tous.",
    },
    Bound {
        name: "MAX_BOX_PAGE",
        value: super::MAX_BOX_PAGE as u64,
        doc: "Boîtes rendues au plus par `boxes` (`truncated` au-delà).",
    },
    Bound {
        name: "MAX_BOX_ENTRIES",
        value: super::MAX_BOX_ENTRIES as u64,
        doc: "`count` maximal de `box_detail` (entrées d'une table).",
    },
    Bound {
        name: "MAX_BOX_BYTES_PAGE",
        value: super::MAX_BOX_BYTES_PAGE as u64,
        doc: "`len` maximal de `box_bytes` (octets d'une page).",
    },
    Bound {
        name: "INTERLEAVE_SLICE_S",
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "durée entière et positive (30 s)"
        )]
        value: super::INTERLEAVE_SLICE_S as u64,
        doc: "Durée d'une tranche d'`interleave`, en secondes.",
    },
    Bound {
        name: "MAX_INTERLEAVE_SLICES",
        value: super::MAX_INTERLEAVE_SLICES as u64,
        doc: "Tranches rendues au plus par `interleave` (`truncated` au-delà).",
    },
    Bound {
        name: "MAX_TIMELINE_BLOCKS",
        value: super::MAX_TIMELINE_BLOCKS as u64,
        doc: "Blocs rendus au plus par `fragment_timeline` (agrégats au-delà).",
    },
    Bound {
        name: "BOX_GROUP_COUNT",
        value: super::BOX_GROUP_COUNT as u64,
        doc: "Fragments d'un groupe `count` de `box_groups`, et seuil de groupement.",
    },
    Bound {
        name: "MAX_SEARCH_HITS",
        value: super::MAX_SEARCH_HITS as u64,
        doc: "Occurrences comptées au plus par `box_search` (`capped` au-delà).",
    },
    Bound {
        name: "SEARCH_PAGE",
        value: super::SEARCH_PAGE as u64,
        doc: "Chemins rendus par page de `box_search`.",
    },
];

/// Commentaire `JSDoc` d'une ligne ou de plusieurs.
fn jsdoc(text: &str) -> String {
    let mut out = String::from("/**\n");
    for line in text.lines() {
        let _ = writeln!(out, " * {line}");
    }
    out.push_str(" */\n");
    out
}

/// Déclaration de `EngineMethods` : méthode → requête et réponse.
fn engine_methods() -> String {
    let mut out = jsdoc(
        "Méthodes du moteur à réponse JSON : pour chacune, sa requête (paramètres nommés) et sa\n\
         réponse. Toute méthode peut échouer en `ApiError`, sauf `open`, `session`, `lifecycle`\n\
         et `settings`.",
    );
    out.push_str("export type EngineMethods = {\n");
    for m in JSON_METHODS {
        let response = m.response.map_or_else(String::new, |r| r());
        let _ = writeln!(
            out,
            "  {}: {{ request: {}, response: {} }},",
            m.method,
            (m.request)(),
            response
        );
    }
    out.push_str("};\n");
    out
}

/// Déclaration de `EngineByteMethods` : méthode → requête (réponse : octets hors JSON).
fn engine_byte_methods() -> String {
    let mut out = jsdoc(
        "Méthodes du moteur qui rendent des octets hors JSON (pixels d'une image, octets d'une\n\
         AU) : leur requête seule. Échec en `ApiError`.",
    );
    out.push_str("export type EngineByteMethods = {\n");
    for m in BYTE_METHODS {
        let _ = writeln!(out, "  {}: {{ request: {} }},", m.method, (m.request)());
    }
    out.push_str("};\n");
    out
}

/// En-tête de `contract/engine-api.ts` : provenance, nombres, suffixes des noms.
const HEADER: &str = "\
// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.
//
// Nombres : tout `number` est un double IEEE 754 (JSON lu par JavaScript). Un entier Rust de
// 64 bits (`seq`, `row`, compteurs d'octets et de paquets, horodatages) y est exact au-dessous
// de 2^53 (`Number.MAX_SAFE_INTEGER`), arrondi au-delà ; les autres entiers (32 bits au plus)
// sont toujours exacts.
//
// Suffixes : `…View` : projection, pour l'interface, d'un type interne du moteur (champs
// choisis, noms du contrat) ; `…Name` : énumération en chaînes (`snake_case`) des valeurs d'une
// énumération interne. Les autres types sont propres au contrat.
//
// Évolution : voir contract/README.md (ajouts seulement ; champ de requête ajouté facultatif).

";

/// Contenu de `contract/engine-api.ts`.
#[must_use]
pub fn declarations() -> String {
    let mut out = String::from(HEADER);
    let _ = writeln!(out, "export const API_VERSION = {API_VERSION};");
    for bound in BOUNDS {
        out.push('\n');
        out.push_str(&jsdoc(bound.doc));
        let _ = writeln!(out, "export const {} = {};", bound.name, bound.value);
    }
    for entry in TYPES {
        out.push('\n');
        let docs = (entry.docs)().unwrap_or_default();
        let decl = format!("{docs}export {}", (entry.decl)());
        // `ts-rs` laisse une espace avant le commentaire d'un champ documenté.
        for line in decl.lines() {
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out.push('\n');
    out.push_str(&engine_methods());
    out.push('\n');
    out.push_str(&engine_byte_methods());
    out
}

/// Jeton d'une déclaration TypeScript.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

/// Découpe une déclaration en jetons, commentaires retirés.
fn tokens(decl: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = decl.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'*') => {
                let mut prev = ' ';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            '"' => {
                let mut s = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    s.push(c);
                }
                out.push(Token::Str(s));
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut s = String::from(c);
                while let Some(&n) = chars.peek() {
                    if !(n.is_alphanumeric() || n == '_') {
                        break;
                    }
                    s.push(n);
                    chars.next();
                }
                out.push(Token::Ident(s));
            }
            c if c.is_whitespace() => {}
            c => out.push(Token::Punct(c)),
        }
    }
    out
}

/// Texte canonique d'une suite de jetons (type d'un champ, corps d'un alias).
fn render(toks: &[Token]) -> String {
    let mut out = String::new();
    let mut prev_ident = false;
    for t in toks {
        match t {
            Token::Ident(s) => {
                if prev_ident {
                    out.push(' ');
                }
                out.push_str(s);
                prev_ident = true;
                continue;
            }
            Token::Str(s) => {
                let _ = write!(out, "\"{s}\"");
            }
            Token::Punct(c @ ('|' | '&')) => {
                let _ = write!(out, " {c} ");
            }
            Token::Punct(c @ (',' | ':')) => {
                out.push(*c);
                out.push(' ');
            }
            Token::Punct(c) => out.push(*c),
        }
        prev_ident = false;
    }
    out.trim().to_owned()
}

/// Fin du type qui commence à `toks[0]` : premier `,`, `;` ou fermant hors de toute imbrication.
fn type_end(toks: &[Token]) -> usize {
    let mut nest = 0_u32;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::Punct('{' | '[' | '(' | '<') => nest += 1,
            Token::Punct('}' | ']' | ')' | '>') => {
                if nest == 0 {
                    return i;
                }
                nest -= 1;
            }
            Token::Punct(',' | ';') if nest == 0 => return i,
            _ => {}
        }
    }
    toks.len()
}

/// Lignes d'une déclaration `type Nom = …` : le type avec ses paramètres génériques (`Nom`,
/// `Reply<T>`, ou `Nom = corps` pour un alias sans objet ni chaîne, `SessionId = number`), ses
/// champs typés (`Nom.champ: type`, `Nom.champ?: type` s'il est facultatif), ses variantes
/// (`Nom::variante`, membre d'une union de chaînes ou étiquette `type` / `order`) et les champs
/// typés d'une variante étiquetée (`Nom::variante.champ: type`).
fn decl_names(name: &str, decl: &str, out: &mut BTreeSet<String>) {
    let toks = tokens(decl);
    let Some(body) = toks.iter().position(|t| *t == Token::Punct('=')) else {
        out.insert(name.to_owned());
        return;
    };
    // Nom déclaré, paramètres génériques compris (`Reply<T>`) : ajouter, retirer ou renommer un
    // paramètre change la ligne du type.
    let declared = toks[..body]
        .iter()
        .position(|t| *t == Token::Ident(name.to_owned()))
        .map_or_else(|| name.to_owned(), |at| render(&toks[at..body]));
    let toks = &toks[body + 1..];
    let alias = toks
        .iter()
        .all(|t| !matches!(t, Token::Str(_) | Token::Punct('{')));
    // Requête sans paramètre (`Record<symbol, never>`) : son nom seul, pour qu'un champ
    // facultatif puisse s'y ajouter.
    let body = render(&toks[..type_end(toks)]);
    if alias && body != "Record<symbol, never>" {
        out.insert(format!("{declared} = {body}"));
        return;
    }
    out.insert(declared);
    let mut depth = 0_u32;
    let mut variant: Option<String> = None;
    let qualified = |variant: &Option<String>, field: &str| match variant {
        Some(v) => format!("{name}::{v}.{field}"),
        None => format!("{name}.{field}"),
    };
    for (i, t) in toks.iter().enumerate() {
        let next = |k: usize| toks.get(i + k);
        match t {
            Token::Punct('{') => depth += 1,
            Token::Punct('}') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    variant = None;
                }
            }
            // Étiquette d'une variante : `"type": "valeur"`.
            Token::Str(key) if next(1) == Some(&Token::Punct(':')) => {
                if let (true, Some(Token::Str(v))) = (key == "type" || key == "order", next(2)) {
                    out.insert(format!("{name}::{v}"));
                    variant = Some(v.clone());
                }
            }
            // Membre d'une union de chaînes.
            Token::Str(v) if depth == 0 => {
                out.insert(format!("{name}::{v}"));
            }
            Token::Ident(field) if depth == 1 => {
                let (optional, start) = match (next(1), next(2)) {
                    (Some(Token::Punct(':')), _) => (false, i + 2),
                    (Some(Token::Punct('?')), Some(Token::Punct(':'))) => (true, i + 3),
                    _ => continue,
                };
                let ty = &toks[start..];
                let ty = render(&ty[..type_end(ty)]);
                let mark = if optional { "?" } else { "" };
                out.insert(format!("{}{mark}: {ty}", qualified(&variant, field)));
            }
            _ => {}
        }
    }
}

/// Lignes du contrat, une par ligne de `contract/v<API_VERSION>-names.txt` : types (et corps
/// des alias), champs et champs de variantes typés, variantes (`Type::variante`), méthodes avec
/// leur requête et leur réponse (`EngineMethods.open(OpenRequest): SessionId`,
/// `EngineByteMethods.frame_pixels(…)`), bornes avec leur valeur (`const MAX_PAGE = 500`).
/// Triées.
#[must_use]
pub fn names() -> Vec<String> {
    let mut out = BTreeSet::new();
    for entry in TYPES {
        decl_names(&(entry.name)(), &(entry.decl)(), &mut out);
    }
    for m in JSON_METHODS {
        let response = m.response.map_or_else(String::new, |r| r());
        out.insert(format!(
            "EngineMethods.{}({}): {response}",
            m.method,
            (m.request)()
        ));
    }
    for m in BYTE_METHODS {
        out.insert(format!("EngineByteMethods.{}({})", m.method, (m.request)()));
    }
    for b in BOUNDS {
        out.insert(format!("const {} = {}", b.name, b.value));
    }
    out.into_iter().collect()
}

/// Clé d'une ligne du contrat : ce qu'elle nomme, sans son type ni sa valeur (`Session.state`,
/// `const MAX_PAGE`, `EngineMethods.open`).
fn line_key(line: &str) -> &str {
    let key = line.split(": ").next().unwrap_or(line);
    let key = key.split(" = ").next().unwrap_or(key);
    let key = key.split('(').next().unwrap_or(key);
    let key = key.split('<').next().unwrap_or(key);
    key.trim_end_matches('?')
}

/// Type d'une ligne de champ (`Type.champ: …`, `Type::variante.champ: …`) : `Type`.
fn owner(field: &str) -> &str {
    let base = field.split('.').next().unwrap_or(field);
    base.split("::").next().unwrap_or(base)
}

/// Types qu'un client **envoie** : les requêtes des méthodes et, de proche en proche, tout type
/// nommé dans le type d'un de leurs champs, champs de variante ou corps d'alias (`FrameRequest`,
/// `ViewRect`, `ReportFrom`, `Settings`…).
fn sent_types<'a>(lines: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    let mut sent: BTreeSet<&str> = lines
        .iter()
        .filter(|l| l.starts_with("EngineMethods.") || l.starts_with("EngineByteMethods."))
        .filter_map(|l| l.split_once('(')?.1.split_once(')').map(|(r, _)| r))
        .collect();
    loop {
        let before = sent.len();
        for line in lines {
            // Champ (`Type.champ: T`, `Type::variante.champ: T`) ou corps d'un alias
            // (`Type = A | B`) d'un type envoyé.
            let (from, ty) = match (line.split_once(": "), line.split_once(" = ")) {
                (Some((field, ty)), _) if field.contains('.') => (owner(field), ty),
                (None, Some((alias, body))) if !alias.starts_with("const ") => {
                    (line_key(alias), body)
                }
                _ => continue,
            };
            if !sent.contains(from) {
                continue;
            }
            for name in ty.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
                if name.starts_with(|c: char| c.is_ascii_uppercase())
                    && let Some(&known) = lines.iter().find(|l| line_key(l) == name)
                {
                    sent.insert(line_key(known));
                }
            }
        }
        if sent.len() == before {
            return sent;
        }
    }
}

/// Ruptures de `current` par rapport au contrat gelé `frozen` (lignes de [`names`]), vide si
/// `current` n'y fait qu'ajouter : ligne retirée ou renommée, type ou valeur changés (la même
/// clé, une autre ligne), champ obligatoire (sans `?`) ajouté à un type **envoyé** qui existait
/// au gel : une requête ou, de proche en proche, un type nommé dans ses champs (`ViewRect`,
/// variantes de `ReportFrom`, `Settings`) ; un client du contrat gelé ne l'envoie pas. Une
/// variante nouvelle d'un type envoyé, comme une requête nouvelle (méthode ajoutée), peut avoir
/// des champs obligatoires : le client gelé ne l'envoie pas.
#[must_use]
pub fn breaks(frozen: &[String], current: &[String]) -> Vec<String> {
    let was: BTreeSet<&str> = frozen.iter().map(String::as_str).collect();
    let now: BTreeSet<&str> = current.iter().map(String::as_str).collect();
    let was_keys: BTreeSet<&str> = was.iter().map(|l| line_key(l)).collect();
    let sent = sent_types(&was);
    let mut out = Vec::new();
    for old in was.difference(&now) {
        let key = line_key(old);
        match now.iter().find(|l| line_key(l) == key) {
            Some(new) => out.push(format!("changé : « {old} » devient « {new} »")),
            None => out.push(format!("retiré ou renommé : « {old} »")),
        }
    }
    for new in now.difference(&was) {
        let Some((field, _)) = new.split_once(": ") else {
            continue;
        };
        if !field.contains('.') || field.ends_with('?') {
            continue;
        }
        // Le type, ou la variante pour un champ de variante (`ReportFrom::after`) : seul un
        // champ ajouté à ce qui existait au gel est refusé ; une variante nouvelle, avec ses
        // champs, est un ajout.
        let base = field.split('.').next().unwrap_or(field);
        let existed = !base.contains("::") || was.contains(base);
        if !was_keys.contains(line_key(new)) && existed && sent.contains(owner(field)) {
            out.push(format!(
                "champ obligatoire ajouté à un type envoyé par le client (requête ou type de ses \
                 champs) : « {new} » (le rendre facultatif : #[serde(default)] et \
                 #[ts(optional = nullable)])"
            ));
        }
    }
    out
}
