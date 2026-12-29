//! Tâches de l'ordonnanceur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    Alignment, ApiError, BitrateSeries, BitrateStats, FrameData, FrameRef, FramesWindow, JobId,
    PcrInfo, ReportCounts, ReportGroups, ReportOfFrame, ReportPage, SeqStats, SessionId, Structure,
    SyntaxFrame, TrDashboard, TrHistogram, VideoSequences, VideoSheet,
};
use super::{
    AlignmentPage, ComputedPage, EventPage, ManifestCounts, ManifestText, OttMarks, SegmentDetail,
    SegmentPage, VariantsSummary,
};
use super::{BoxBytes, BoxDetail, BoxPage, Mp4Summary};
use super::{BoxGroups, BoxLocation, BoxMap, BoxSearchPage, FragmentTimeline, Interleave};
use super::{PictureTiming, TimingSeries, TimingView};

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
    /// Ajout v1 (M8f) : analyse de timing d'une vidéo, d'après l'index (ne lit pas le fichier).
    Timing,
    /// Ajout v1 (M8f) : passe des buffers d'une vidéo.
    Buffers,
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
    /// TR 101 290.
    Tr101290,
    Bitrate,
    Syntax,
    /// Ajout v1 (M8a) : contrôle du manifeste OTT ouvert (tâche de fond rattachée au manifeste ;
    /// messages recopiés dans chaque session).
    Manifest,
    /// Ajout v1 (M8f) : timing d'une vidéo ; `Engine::analyses` et `Engine::start_analysis` portent sur la
    /// vidéo choisie.
    Timing,
    /// Ajout v1 (M8f) : buffers d'une vidéo.
    Buffers,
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
    /// De 0 à 1 ; `None` si le genre de tâche n'a pas de mesure d'avancement (requête,
    /// reconstruction de la recherche) ; présent dès la soumission sinon (0 en attente, 1 à la
    /// fin réussie ; une tâche annulée ou en échec garde sa dernière valeur).
    pub progress: Option<f32>,
    pub step: Option<JobStep>,
    pub runs: Vec<RunRef>,
    pub error: Option<ApiError>,
}

/// Tâches de la session (`Engine::jobs`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct Jobs {
    pub jobs: Vec<JobInfo>,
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
    Structure { value: Structure },
    /// Réponse différée de `Engine::frames_window`.
    FramesWindow { value: FramesWindow },
    /// Réponse différée de `Engine::syntax_frame`.
    SyntaxFrame { value: SyntaxFrame },
    /// Réponse différée de `Engine::frame_data`.
    FrameData { value: FrameData },
    /// Réponse différée de `Engine::alignment`.
    Alignment { value: Alignment },
    /// Réponse différée de `Engine::seq_stats`.
    SeqStats { value: SeqStats },
    /// Réponse différée de `Engine::video_sequences`.
    VideoSequences { value: VideoSequences },
    /// Réponse différée de `Engine::video_sheet`.
    VideoSheet { value: VideoSheet },
    /// Réponse différée de `Engine::tr_dashboard`.
    TrDashboard { value: TrDashboard },
    /// Réponse différée de `Engine::tr_histogram`.
    TrHistogram { value: TrHistogram },
    /// Réponse différée de `Engine::pcr_info`.
    PcrInfo { value: PcrInfo },
    /// Réponse différée de `Engine::bitrate_stats`.
    BitrateStats { value: BitrateStats },
    /// Réponse différée de `Engine::bitrate_series`.
    BitrateSeries { value: BitrateSeries },
    /// Réponse différée de `Engine::report_page`.
    ReportPage { value: ReportPage },
    /// Réponse différée de `Engine::report_counts`.
    ReportCounts { value: ReportCounts },
    /// Réponse différée de `Engine::report_groups`.
    ReportGroups { value: ReportGroups },
    /// Réponse différée de `Engine::report_of_frame`.
    ReportOfFrame { value: ReportOfFrame },
    /// Réponse différée de `Engine::report_target`.
    ReportTarget { value: Option<FrameRef> },
    /// Ajout v1 (M8a) : réponse différée de `Engine::segments`.
    Segments { value: SegmentPage },
    /// Ajout v1 (M8a) : réponse différée de `Engine::segment_detail`.
    SegmentDetail { value: SegmentDetail },
    /// Ajout v1 (M8a) : réponse différée de `Engine::events`.
    Events { value: EventPage },
    /// Ajout v1 (M8a) : réponse différée de `Engine::ott_marks`.
    OttMarks { value: OttMarks },
    /// Ajout v1 (M8a) : réponse différée de `Engine::manifest_text`.
    ManifestText { value: ManifestText },
    /// Ajout v1 (M8a) : réponse différée de `Engine::variants`.
    Variants { value: VariantsSummary },
    /// Ajout v1 (M8a) : réponse différée de `Engine::segment_alignment`.
    SegmentAlignment { value: AlignmentPage },
    /// Ajout v1 (M8d) : réponse différée de `Engine::computed_segments`.
    ComputedSegments { value: ComputedPage },
    /// Ajout v1 (M8d) : réponse différée de `Engine::manifest_counts`.
    ManifestCounts { value: ManifestCounts },
    /// Ajout v1 (M8b) : réponse différée de `Engine::boxes`.
    Boxes { value: BoxPage },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_detail`.
    BoxDetail { value: BoxDetail },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_bytes`.
    BoxBytes { value: BoxBytes },
    /// Ajout v1 (M8b) : réponse différée de `Engine::mp4_summary`.
    Mp4Summary { value: Mp4Summary },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_map`.
    BoxMap { value: BoxMap },
    /// Ajout v1 (M8b) : réponse différée de `Engine::interleave`.
    Interleave { value: Interleave },
    /// Ajout v1 (M8b) : réponse différée de `Engine::fragment_timeline`.
    FragmentTimeline { value: FragmentTimeline },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_groups`.
    BoxGroups { value: BoxGroups },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_goto`.
    BoxGoto { value: Option<BoxLocation> },
    /// Ajout v1 (M8b) : réponse différée de `Engine::box_search`.
    BoxSearch { value: BoxSearchPage },
    /// Ajout v1 (M8f) : réponse différée de `Engine::timing_view`.
    TimingView { value: TimingView },
    /// Ajout v1 (M8f) : réponse différée de `Engine::timing_series`.
    TimingSeries { value: TimingSeries },
    /// Ajout v1 (M8f) : réponse différée de `Engine::timing_picture`.
    TimingPicture { value: PictureTiming },
}

/// `JobResult::into_<variante>` pour chaque variante qui porte une valeur.
macro_rules! into_variant {
    ($($method:ident => $variant:ident : $ty:ty),* $(,)?) => {
        impl JobResult {
            $(
                #[doc = concat!(
                    "Valeur de `JobResult::", stringify!($variant), "` ; `None` pour une autre ",
                    "variante."
                )]
                #[must_use]
                pub fn $method(self) -> Option<$ty> {
                    match self {
                        JobResult::$variant { value } => Some(value),
                        _ => None,
                    }
                }
            )*
        }
    };
}

into_variant! {
    into_structure => Structure: Structure,
    into_frames_window => FramesWindow: FramesWindow,
    into_syntax_frame => SyntaxFrame: SyntaxFrame,
    into_frame_data => FrameData: FrameData,
    into_alignment => Alignment: Alignment,
    into_seq_stats => SeqStats: SeqStats,
    into_video_sequences => VideoSequences: VideoSequences,
    into_video_sheet => VideoSheet: VideoSheet,
    into_tr_dashboard => TrDashboard: TrDashboard,
    into_tr_histogram => TrHistogram: TrHistogram,
    into_pcr_info => PcrInfo: PcrInfo,
    into_bitrate_stats => BitrateStats: BitrateStats,
    into_bitrate_series => BitrateSeries: BitrateSeries,
    into_report_page => ReportPage: ReportPage,
    into_report_counts => ReportCounts: ReportCounts,
    into_report_groups => ReportGroups: ReportGroups,
    into_report_of_frame => ReportOfFrame: ReportOfFrame,
    into_report_target => ReportTarget: Option<FrameRef>,
    into_segments => Segments: SegmentPage,
    into_segment_detail => SegmentDetail: SegmentDetail,
    into_events => Events: EventPage,
    into_ott_marks => OttMarks: OttMarks,
    into_manifest_text => ManifestText: ManifestText,
    into_variants => Variants: VariantsSummary,
    into_segment_alignment => SegmentAlignment: AlignmentPage,
    into_computed_segments => ComputedSegments: ComputedPage,
    into_manifest_counts => ManifestCounts: ManifestCounts,
    into_boxes => Boxes: BoxPage,
    into_box_detail => BoxDetail: BoxDetail,
    into_box_bytes => BoxBytes: BoxBytes,
    into_mp4_summary => Mp4Summary: Mp4Summary,
    into_box_map => BoxMap: BoxMap,
    into_interleave => Interleave: Interleave,
    into_fragment_timeline => FragmentTimeline: FragmentTimeline,
    into_box_groups => BoxGroups: BoxGroups,
    into_box_goto => BoxGoto: Option<BoxLocation>,
    into_box_search => BoxSearch: BoxSearchPage,
    into_timing_view => TimingView: TimingView,
    into_timing_series => TimingSeries: TimingSeries,
    into_timing_picture => TimingPicture: PictureTiming,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn into_variant_takes_only_its_own_value() {
        let counts = ReportCounts::default();
        let r = JobResult::ReportCounts {
            value: counts.clone(),
        };
        assert_eq!(r.clone().into_report_counts(), Some(counts));
        assert_eq!(r.clone().into_report_target(), None);
        assert_eq!(r.into_report_page(), None);
        let target = JobResult::ReportTarget { value: None };
        assert_eq!(target.into_report_target(), Some(None));
        assert_eq!(JobResult::Unit.into_structure(), None);
    }
}
