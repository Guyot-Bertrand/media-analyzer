//! Contrat de l'API du moteur : types `serde` distincts des types internes, dont le TypeScript est
//! tiré par [`ts`].
//!
//! Règle des énumérations : une énumération dont une variante au moins porte des données est
//! étiquetée (`#[serde(tag = "type")]`, variantes struct ou unitaires) ; une énumération toute
//! unitaire s'écrit comme une chaîne (`"error"`) et devient une union de chaînes en TypeScript.
//! Les chaînes sont en `snake_case`, sauf `PictureKind` (`"I" | "P" | "B"`, en capitales).
//! Les entiers de 64 bits sont déclarés `number` : les valeurs du moteur restent sous 2^53.

mod error;
mod event;
mod frames;
mod ids;
mod image;
mod job;
mod message;
mod report;
mod session;
pub(crate) mod settings;
mod structure;
mod syntax;
mod transport;
pub mod ts;

pub use error::{ApiError, IoKind, NotDecodableReason, NotReadyReason, UnsupportedReason};
pub use event::{Event, LifecycleMessage, VideoFrames};
pub use frames::{
    FrameItem, FrameWindow, LeadingName, NavAction, NavMode, NavTarget, NavTargets, ParamSetName,
    PictureKind, RapName,
};
pub use ids::{JobId, SessionId};
pub use image::{
    DecodeModeName, DecodeNotice, FrameDescriptor, FrameOutcome, FramePixels, FrameRequest,
    FrameTicket, PixelLayoutName, PlaneDesc, ViewRect,
};
pub use job::{AnalysisKind, JobInfo, JobKind, JobResult, JobState, JobStep, Priority, RunRef};
pub use message::{MsgRef, ParamValue, Severity};
pub use report::{
    CauseRef, FamilyName, FrameRef, Locale, MAX_GROUPS, MAX_PAGE, PidFilter, ReportFilter,
    ReportFrom, ReportGroup, ReportGroups, ReportPage, ReportRow, ReportRows,
};
pub use session::{
    Answer, CodecName, FileInfo, IndexInfo, Reply, RootInfo, SessionInfo, SessionState, VideoInfo,
};
pub use settings::{
    AnalysisSettings, FormatChoice, FormatSettings, HwDecode, Language, LaunchPolicy,
    ReportSettings, SETTINGS_VERSION, Settings, Theme, TrSettings, UiSettings, VideoSettings,
};
pub use structure::{NodeKind, NodeState, StreamKindName, StructureNode, StructureTree};
pub use syntax::{
    ActiveParamView, AlignRuleName, AlignStatusName, AlignmentView, AuUnitView, AudioCodecName,
    BlockRunView, ChromaName, FrameDataView, FrameEntryView, InterpView, NodeValue, ParamUnitView,
    PicInfoView, PicStructureName, PtsOrderName, RatioView, ScanName, SeqInfoView, SeqStatsView,
    SliceAreaView, SliceGridView, SliceShapeName, SyntaxFrame, SyntaxNodeView, TileGridView,
    TimeKindName, TimecodeView, TrackKindName, TrackUnitsView, TreeEnd, UnitKindName, UnitTreeView,
    UnitView,
};
pub use transport::{
    AnalysisRef, AnalysisStatus, BitrateSeries, BitrateView, IndicatorRow, IndicatorStateName,
    OccurrenceRef, PcrInfoRowView, PcrInfoView, PidBpsView, PidRateView, ReportCountsView,
    RunState, SeriesPointView, SummaryRow, TrDashboard, TrHistogram,
};

/// Version du contrat ; incrémentée à toute rupture après le gel.
pub const API_VERSION: u32 = 1;
