//! TypeScript du contrat, assemblé à partir de `TS::decl` de chaque type, dans l'ordre d'une
//! liste unique ([`TYPES`]) ; vérifié contre `contract/engine-api.ts` par un test de fraîcheur.

use std::fmt::Write as _;

use ts_rs::{Config, Dummy, TS};

use super::{
    API_VERSION, ActiveParamView, AlignRuleName, AlignStatusName, Alignment, Analyses,
    AnalysisKind, AnalysisRef, AnalysisSettings, AnalysisStatus, Answer, ApiError, AuUnitView,
    AudioCodecName, BitrateSeries, BitrateStats, BlockRunView, CauseRef, ChromaName, CodecName,
    DecodeModeName, DecodeNotice, Event, FamilyName, FileInfo, FormatChoice, FormatSettings,
    FrameData, FrameDescriptor, FrameEntryView, FrameIndex, FrameItem, FrameOutcome, FrameRef,
    FrameRequest, FrameTicket, FramesWindow, GotoFrame, HwDecode, IndexInfo, IndicatorRow,
    IndicatorStateName, InterpView, IoKind, JobId, JobInfo, JobKind, JobResult, JobState, JobStep,
    Jobs, Language, LaunchPolicy, LeadingName, Lifecycle, LifecycleMessage, Locale, MsgRef,
    NavAction, NavMode, NavTarget, NavTargets, NodeKind, NodeState, NodeValue, NotDecodableReason,
    NotReadyReason, OccurrenceRef, ParamSetName, ParamUnitView, ParamValue, PcrInfo,
    PcrInfoRowView, PicInfoView, PicStructureName, PictureKind, PidBpsView, PidFilter, PidRateView,
    PixelLayoutName, PlaneDesc, Priority, PtsOrderName, RapName, RatioView, Reply, ReportCounts,
    ReportFilter, ReportFrom, ReportGroup, ReportGroups, ReportOfFrame, ReportPage, ReportRow,
    ReportSettings, RequestField, RootInfo, RunRef, RunState, ScanName, SeqInfoView, SeqStats,
    SeriesPointView, Session, SessionId, SessionState, Settings, Severity, SliceAreaView,
    SliceGridView, SliceShapeName, StartedAnalyses, StreamKindName, Structure, StructureNode,
    SummaryRow, SyntaxFrame, SyntaxNodeView, Theme, Thumbnails, TileGridView, TimeKindName,
    TimecodeView, TrDashboard, TrHistogram, TrIndicatorCode, TrPriority, TrSettings, TrackKindName,
    TrackUnitsView, TreeEnd, UiSettings, UnitKindName, UnitTreeView, UnitView, UnsupportedReason,
    VideoFrames, VideoInfo, VideoSettings, ViewRect,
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
    Settings,
    CodecName,
    RootInfo,
    IndexInfo,
    VideoInfo,
    FileInfo,
    Session,
    NodeState,
    StreamKindName,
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
    PtsOrderName,
    AudioCodecName,
    TrackKindName,
    UnitKindName,
    TimeKindName,
    AlignRuleName,
    AlignStatusName,
    UnitView,
    TrackUnitsView,
    Alignment,
    RunState,
    AnalysisRef,
    AnalysisStatus,
    Analyses,
    StartedAnalyses,
    TrIndicatorCode,
    TrPriority,
    IndicatorStateName,
    IndicatorRow,
    OccurrenceRef,
    SummaryRow,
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
    ReportRow,
    ReportPage,
    ReportGroup,
    ReportGroups,
    ReportOfFrame,
    Locale,
];

/// Contenu de `contract/engine-api.ts`.
#[must_use]
pub fn declarations() -> String {
    let mut out = String::from(
        "// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.\n\n",
    );
    let _ = writeln!(out, "export const API_VERSION = {API_VERSION};");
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
    out
}
