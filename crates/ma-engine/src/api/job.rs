//! Tâches de l'ordonnanceur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    AlignmentView, ApiError, BitrateSeries, BitrateView, FrameDataView, FrameRef, FrameWindow,
    JobId, PcrInfoView, ReportCountsView, ReportGroup, ReportPage, ReportRow, SeqStatsView,
    SessionId, StructureTree, SyntaxFrame, TrDashboard, TrHistogram,
};

/// Priorité d'une tâche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Interactive,
    Near,
    Background,
}

/// Genre de tâche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Index,
    Transport,
    SyntaxCheck,
    Export,
    SearchRebuild,
    Query,
}

/// État d'une tâche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Pending,
    Running,
    Done,
    Cancelled,
    Failed,
}

/// Étape d'une tâche en cours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum JobStep {
    WaitingForIndex,
    WaitingForSlot,
    Reading,
    Writing,
    Finishing,
}

/// Genre d'analyse enregistrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisKind {
    Tr,
    Bitrate,
    Syntax,
}

/// Analyse enregistrée produite par une tâche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RunRef {
    pub kind: AnalysisKind,
    pub run: u32,
}

/// Description d'une tâche.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct JobInfo {
    pub job: JobId,
    pub session: SessionId,
    pub kind: JobKind,
    pub priority: Priority,
    pub state: JobState,
    /// De 0 à 1 ; `None` si la tâche n'a pas de mesure d'avancement.
    pub progress: Option<f32>,
    pub step: Option<JobStep>,
    pub runs: Vec<RunRef>,
    pub error: Option<ApiError>,
}

/// Résultat d'une tâche finie, pris par `Engine::job_result`. Chaque requête différable y ajoute
/// sa variante (portant `value`), nommée comme sa méthode (`frames_window` ⇒ `FramesWindow`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[expect(
    clippy::large_enum_variant,
    reason = "forme du contrat (valeur non enveloppée) ; un résultat est rendu seul, jamais tenu en tableau"
)]
pub enum JobResult {
    /// Tâche finie sans valeur (indexation, analyse, export, reconstruction de la recherche).
    Unit,
    /// Réponse différée de `Engine::structure`.
    Structure { value: StructureTree },
    /// Réponse différée de `Engine::frames_window`.
    FramesWindow { value: FrameWindow },
    /// Réponse différée de `Engine::syntax_frame`.
    SyntaxFrame { value: SyntaxFrame },
    /// Réponse différée de `Engine::frame_data`.
    FrameData { value: FrameDataView },
    /// Réponse différée de `Engine::alignment`.
    Alignment { value: AlignmentView },
    /// Réponse différée de `Engine::seq_stats`.
    SeqStats { value: SeqStatsView },
    /// Réponse différée de `Engine::tr_dashboard`.
    TrDashboard { value: TrDashboard },
    /// Réponse différée de `Engine::tr_histogram`.
    TrHistogram { value: TrHistogram },
    /// Réponse différée de `Engine::pcr_info`.
    PcrInfo { value: PcrInfoView },
    /// Réponse différée de `Engine::bitrate_stats`.
    BitrateStats { value: BitrateView },
    /// Réponse différée de `Engine::bitrate_series`.
    BitrateSeries { value: BitrateSeries },
    /// Réponse différée de `Engine::report_page`.
    ReportPage { value: ReportPage },
    /// Réponse différée de `Engine::report_counts`.
    ReportCounts { value: ReportCountsView },
    /// Réponse différée de `Engine::report_groups`.
    ReportGroups { value: Vec<ReportGroup> },
    /// Réponse différée de `Engine::report_of_frame`.
    ReportOfFrame { value: Vec<ReportRow> },
    /// Réponse différée de `Engine::report_target`.
    ReportTarget { value: Option<FrameRef> },
}
