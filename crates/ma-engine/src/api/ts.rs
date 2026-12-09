//! TypeScript du contrat, assemblé à partir de `TS::decl` de chaque type, dans l'ordre d'une
//! liste unique ([`TYPES`]) ; vérifié contre `contract/engine-api.ts` par un test de fraîcheur.

use std::fmt::Write as _;

use ts_rs::{Config, Dummy, TS};

use super::{
    API_VERSION, ActiveParamView, AlignRuleName, AlignStatusName, AlignmentView, AnalysisKind,
    AnalysisRef, AnalysisSettings, AnalysisStatus, Answer, ApiError, AuUnitView, AudioCodecName,
    BitrateSeries, BitrateView, BlockRunView, CauseRef, ChromaName, CodecName, DecodeModeName,
    DecodeNotice, Event, FamilyName, FileInfo, FormatChoice, FormatSettings, FrameDataView,
    FrameDescriptor, FrameEntryView, FrameItem, FrameOutcome, FrameRef, FrameRequest, FrameTicket,
    FrameWindow, HwDecode, IndexInfo, IndicatorRow, IndicatorStateName, InterpView, IoKind, JobId,
    JobInfo, JobKind, JobResult, JobState, JobStep, Language, LaunchPolicy, LeadingName,
    LifecycleMessage, Locale, MsgRef, NavAction, NavMode, NavTarget, NavTargets, NodeKind,
    NodeState, NodeValue, NotDecodableReason, NotReadyReason, OccurrenceRef, ParamSetName,
    ParamUnitView, ParamValue, PcrInfoRowView, PcrInfoView, PicInfoView, PicStructureName,
    PictureKind, PidBpsView, PidFilter, PidRateView, PixelLayoutName, PlaneDesc, Priority,
    PtsOrderName, RapName, RatioView, Reply, ReportCountsView, ReportFilter, ReportFrom,
    ReportGroup, ReportGroups, ReportPage, ReportRow, ReportRows, ReportSettings, RootInfo, RunRef,
    RunState, ScanName, SeqInfoView, SeqStatsView, SeriesPointView, SessionId, SessionInfo,
    SessionState, Settings, Severity, SliceAreaView, SliceGridView, SliceShapeName, StreamKindName,
    StructureNode, StructureTree, SummaryRow, SyntaxFrame, SyntaxNodeView, Theme, TileGridView,
    TimeKindName, TimecodeView, TrDashboard, TrHistogram, TrSettings, TrackKindName,
    TrackUnitsView, TreeEnd, UiSettings, UnitKindName, UnitTreeView, UnitView, UnsupportedReason,
    VideoFrames, VideoInfo, VideoSettings, ViewRect,
};

/// Type du contrat : nom TypeScript, déclaration, dépendances (noms TypeScript).
pub struct TypeEntry {
    pub name: fn() -> String,
    pub decl: fn() -> String,
    pub dependencies: fn() -> Vec<String>,
}

fn name<T: TS + 'static>() -> String {
    T::ident(&Config::default())
}

fn decl<T: TS + 'static>() -> String {
    T::decl(&Config::default())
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
    JobResult,
    LifecycleMessage,
    VideoFrames,
    FrameTicket,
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
    SessionInfo,
    NodeState,
    StreamKindName,
    NodeKind,
    StructureNode,
    StructureTree,
    NavMode,
    NavAction,
    NavTarget,
    NavTargets,
    PictureKind,
    RapName,
    LeadingName,
    ParamSetName,
    FrameItem,
    FrameWindow,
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
    FrameDataView,
    SeqStatsView,
    PtsOrderName,
    AudioCodecName,
    TrackKindName,
    UnitKindName,
    TimeKindName,
    AlignRuleName,
    AlignStatusName,
    UnitView,
    TrackUnitsView,
    AlignmentView,
    RunState,
    AnalysisRef,
    AnalysisStatus,
    IndicatorStateName,
    IndicatorRow,
    OccurrenceRef,
    SummaryRow,
    TrDashboard,
    TrHistogram,
    PcrInfoRowView,
    PcrInfoView,
    PidRateView,
    BitrateView,
    PidBpsView,
    SeriesPointView,
    BitrateSeries,
    ReportCountsView,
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
    ReportRows,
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
        out.push_str("\nexport ");
        // `ts-rs` laisse une espace avant le commentaire d'un champ documenté.
        for line in (entry.decl)().lines() {
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }
    out
}
