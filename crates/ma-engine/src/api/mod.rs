//! Contrat de l'API du moteur : types `serde` distincts des types internes, dont le TypeScript est
//! tiré par [`ts`].
//!
//! Règle des énumérations : une énumération dont une variante au moins porte des données est
//! étiquetée (`#[serde(tag = "type")]`, variantes struct ou unitaires) ; une énumération toute
//! unitaire s'écrit comme une chaîne (`"error"`) et devient une union de chaînes en TypeScript.
//! Les chaînes sont en `snake_case`, sauf `PictureKind` (`"I" | "P" | "B" | "UNKNOWN"`, en capitales).
//! Exception d'étiquette : `FrameIndex` est étiquetée par `order` (`"pres"`, `"decode"`), l'ordre
//! du numéro qu'elle porte. Les entiers de 64 bits sont déclarés `number` : les valeurs du moteur
//! restent sous 2^53.
//!
//! Règle des noms : le type de la réponse d'une méthode porte le nom de la méthode
//! (`structure` → `Structure`, `goto_frame` → `GotoFrame`, `session` → `Session`), et la
//! variante de `JobResult` de même. Les types imbriqués gardent leur nom (`…View`, `NavTarget`,
//! `FrameRef`). Exceptions, qui ne rendent pas une structure propre à la méthode : un
//! identifiant (`open` → `SessionId`, `request_frame` → `FrameTicket`), un ensemble fermé
//! (`decode_mode` → `DecodeModeName`, aussi porté par `Event::DecodeMode`), une valeur partagée
//! ou absente (`wait_frame` → `Option<FrameDescriptor>`, celui de `Event::Frame` ;
//! `report_target` → `Option<FrameRef>` ; `set_settings` → `Settings`, comme `settings` ;
//! `select_video`, `close`, `cancel_job` → `()`), et les octets hors JSON (`frame_pixels`, `syntax_bytes`).

mod bmff;
mod boxes;
#[cfg(feature = "dispatch")]
pub mod dispatch;
mod download;
mod error;
mod event;
mod export;
mod frames;
mod ids;
mod image;
mod job;
mod message;
pub mod methods;
mod ott;
mod report;
mod session;
pub(crate) mod settings;
mod sheet;
mod structure;
mod syntax;
mod timing;
mod transport;
pub mod ts;

pub use bmff::{
    BmffKindName, BoxBytes, BoxDetail, BoxEntriesView, BoxFieldView, BoxKnownName, BoxPage,
    BoxScopeRef, BoxStateName, BoxView, MAX_BOX_BYTES_PAGE, MAX_BOX_ENTRIES, MAX_BOX_PAGE,
    Mp4FragmentSummary, Mp4Layout, Mp4SampleView, Mp4Summary, Mp4TrackRow, Mp4Untracked,
};
pub use boxes::{
    BOX_GROUP_COUNT, BoxGroupKind, BoxGroupView, BoxGroups, BoxLocation, BoxMap, BoxMapBlock,
    BoxPlace, BoxSearchPage, BoxTarget, FragmentAggregate, FragmentBlock, FragmentTimeline,
    INTERLEAVE_SLICE_S, Interleave, InterleaveSlice, MAX_INTERLEAVE_SLICES, MAX_SEARCH_HITS,
    MAX_TIMELINE_BLOCKS, SEARCH_PAGE,
};
pub use download::{
    CopyFolder, CopyPathRisk, DashCopyChoiceView, DashCopyPlanView, DashRepChoice, DashRepKey,
    DownloadDest, DownloadId, DownloadInfo, DownloadRequest, DownloadState, HlsCopyChoice,
    HlsCopyPlanView, HlsVariantChoice, MissingCause, MissingResource,
};
pub use error::{
    ApiError, FrameIndex, IoKind, NotDecodableReason, NotReadyReason, RequestField,
    UnsupportedReason,
};
pub use event::{Event, Lifecycle, LifecycleMessage, VideoFrames};
pub use export::{
    DIAG_AROUND_PACKETS, DIAG_FIRST_PACKETS, DIAG_MAX_BYTES, DiagnosticExport, DiagnosticPicture,
    EXPORT_PAGE, ExportDiagnostic, ExportFormat, ExportReport, ExportView, ExportedView,
    ReportExport, ViewExport,
};
pub use frames::{
    CountDoubtName, DegradedBy, FrameItem, FramesWindow, GotoFrame, LeadingName, LostCountView,
    LostPicture, NavAction, NavMode, NavTarget, NavTargets, ParamSetName, PictureKind, RapName,
};
pub use ids::{JobId, SessionId};
pub use image::{
    ColorMatrixName, DecodeModeName, DecodeNotice, FrameDescriptor, FrameOutcome, FramePixels,
    FrameRequest, FrameTicket, PixelLayoutName, PlaneDesc, Thumbnails, ViewRect,
};
pub use job::{
    AnalysisKind, JobInfo, JobKind, JobResult, JobState, JobStep, Jobs, Priority, RunRef,
};
pub use message::{MsgRef, ParamValue, Severity};
pub use methods::{
    AlignmentRequest, AnalysesRequest, BitrateSeriesRequest, BitrateStatsRequest, CancelJobRequest,
    CloseRequest, DecodeModeRequest, EngineRequest, ExportDiagnosticRequest, ExportReportRequest,
    ExportViewRequest, FrameDataRequest, FramePixelsRequest, FramesWindowRequest, GotoFrameRequest,
    JobResultRequest, JobsRequest, LifecycleRequest, NavTargetsRequest, OpenRequest,
    PcrInfoRequest, ReportCountsRequest, ReportGroupsRequest, ReportOfFrameRequest,
    ReportPageRequest, ReportTargetRequest, RequestFrameRequest, RequestThumbnailsRequest,
    SelectVideoRequest, SeqStatsRequest, SessionRequest, SetSettingsRequest, SettingsRequest,
    StartAnalysisRequest, StructureRequest, SyntaxBytesRequest, SyntaxFrameRequest,
    TrDashboardRequest, TrHistogramRequest, VideoSequencesRequest, VideoSheetRequest,
    WaitFrameRequest,
};
pub use methods::{
    AnalyzeRenditionRequest, AnalyzeVariantRequest, ComputedSegmentsRequest, EmptyWorkspaceRequest,
    EventsRequest, ManifestCountsRequest, ManifestTextRequest, OpenUrlRequest, OttMarksRequest,
    ReconstructRequest, SegmentAlignmentRequest, SegmentDetailRequest, SegmentsRequest,
    VariantsRequest, WorkspaceUsageRequest,
};
pub use methods::{
    BoxBytesRequest, BoxDetailRequest, BoxesRequest, Mp4SummaryRequest, SetInitSegmentRequest,
};
pub use methods::{
    BoxGotoRequest, BoxGroupsRequest, BoxMapRequest, BoxSearchRequest, FragmentTimelineRequest,
    InterleaveRequest,
};
pub use methods::{
    DownloadCancelRequest, DownloadDashPlanRequest, DownloadInfoRequest, DownloadPlanRequest,
    DownloadStartRequest,
};
pub use methods::{TimingPictureRequest, TimingSeriesRequest, TimingViewRequest};
pub use ott::{
    AddressingName, AlignmentPage, AlignmentRow, CleanupSummary, ComputedPage, ComputedSegmentLine,
    DashContentName, DashRepInfo, EventKindName, EventOrder, EventPage, EventSourceView, EventView,
    LineCounts, MAX_COMPUTED_PAGE, ManifestCounts, ManifestElement, ManifestLine, ManifestLineKind,
    ManifestPos, ManifestRef, ManifestText, NetErrorName, NetFailure, OttEventBucket,
    OttFormatName, OttMarks, PeriodMark, PeriodSummary, PsiPacketView, RenditionKindName,
    RenditionSummaryRow, SegmentBrief, SegmentDetail, SegmentMarkName, SegmentOriginName,
    SegmentPage, SegmentPlace, SegmentStateName, SegmentTally, SegmentView, SetSummary,
    VariantSummaryRow, VariantsSummary, WorkspaceUsageView,
};
pub use report::{
    BoxPosView, CauseRef, FamilyName, FrameRef, Locale, MAX_GROUPS, MAX_PAGE, PidFilter,
    ReportFilter, ReportFrom, ReportGroup, ReportGroups, ReportOfFrame, ReportPage, ReportRow,
    SegmentUnit, SegmentUnitKind,
};
pub use session::{
    Answer, ArrivalSource, CodecName, FileInfo, IndexInfo, Reply, RootInfo, Session, SessionState,
    VideoInfo,
};
pub use settings::{
    AnalysisSettings, BuffersLaunch, ConformanceSettings, FormatChoice, FormatSettings, HwDecode,
    Language, LaunchPolicy, LogSettings, Mp4Settings, NetworkSettings, OttSettings, ReportSettings,
    SETTINGS_VERSION, Settings, Theme, TimingSettings, TrSettings, UiSettings, VideoSettings,
    WorkspaceSettings,
};
pub use sheet::{
    DoviView, EntropyName, FactName, FactUnitName, FieldTarget, HdrNatureName, HrdRateView,
    PassState, PictureCodingName, RawField, RuleFamilyName, RuleFamilyState, SheetFacts, SheetRow,
    SheetTheme, SheetValue, UnjudgedReason, UnjudgedRule, VbvView, Verdict, VideoCheck,
    VideoSequenceView, VideoSequences, VideoSheet,
};
pub use structure::{
    NodeKind, NodeState, StreamAnalysisName, StreamKindName, Structure, StructureNode,
};
pub use syntax::{
    ActiveParamView, AlignRuleName, AlignStatusName, Alignment, AuUnitView, AudioCodecName,
    BlockRunView, ChromaName, FrameData, FrameEntryView, InterpView, LostWhyName, NodeValue,
    ParamUnitView, PicInfoView, PicStructureName, PtsOrderName, RatioView, ScanName, SeqInfoView,
    SeqStats, SliceAreaView, SliceGridView, SliceShapeName, SyntaxFrame, SyntaxNodeView,
    TileGridView, TimeKindName, TimecodeView, TrackKindName, TrackUnitsView, TreeEnd, UnitKindName,
    UnitTreeView, UnitView,
};
pub use timing::{
    Assumptions, AudioChoice, BreakCauseName, BreakView, BuffersRulesView, CadenceSourceName,
    CadenceView, CpbTest, CurveInfo, CurveName, CurveUnit, EpisodeGroup, EpisodeView,
    MAX_CURVE_POINTS, MAX_LISTED_EPISODES, NoSlope, PictureMark, PictureTiming, Series,
    SeriesPoint, SeriesQuery, SeriesStats, TimingReason, TimingRulesView, TimingSeries,
    TimingUnjudged, TimingView,
};
pub use transport::{
    Analyses, AnalysisRef, AnalysisStatus, AnalysisWait, BitrateSeries, BitrateStats, IndicatorRow,
    IndicatorStateName, IndicatorView, OccurrenceRef, PcrInfo, PcrInfoRowView, PidBpsView,
    PidRateView, ReportCounts, RunState, SeriesPointView, StartedAnalyses, SummaryRow, TimingJob,
    TrDashboard, TrHistogram, TrIndicatorCode, TrPriority,
};

/// Version du contrat ; incrémentée à toute rupture après le gel.
pub const API_VERSION: u32 = 1;
