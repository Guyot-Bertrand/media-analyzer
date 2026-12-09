//! Analyses de transport (TR 101 290, débits) et contrôle de syntaxe : état des analyses, tableau
//! de bord TR 101 290, histogramme, informations PCR, débits (TS.TR.PARTIAL.01, PERF.JOB.01).
//!
//! Chaque réponse dit quelle analyse elle reflète ([`AnalysisRef`]) : celle que la session a
//! lancée en dernier pour ce genre, jamais la précédente.
//!
//! Règle « pas d'analyse », unique : toute réponse d'une analyse de transport (tableau de bord
//! `tr_dashboard`, histogramme `tr_histogram`, informations PCR `pcr_info`, débits
//! `bitrate_stats`, série `bitrate_series`) porte `analysis: Option<AnalysisRef>` ; sans analyse
//! du genre lancée pour ce fichier, elle est prête (`Reply::Ready`) avec `analysis: None` et un
//! contenu vide (listes vides, compteurs à 0), jamais une erreur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AnalysisKind, FrameRef, JobId};

/// État d'une analyse enregistrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Complete,
    /// Annulée : résultats partiels gardés.
    Cancelled,
    /// Interrompue sur erreur : résultats partiels gardés.
    Failed,
}

/// Analyse que la réponse reflète : la dernière lancée par la session pour ce genre.
///
/// `run == 0` : analyse demandée mais pas encore commencée (tâche en attente de l'index, de la
/// passe en cours ou de l'arrêt de l'analyse qu'elle remplace) ; les listes de la réponse sont
/// alors vides, comme tant que la ligne de l'analyse n'est pas validée en base (`Running`,
/// `bytes_done == 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalysisRef {
    pub kind: AnalysisKind,
    pub run: u32,
    pub state: RunState,
    #[ts(type = "number")]
    pub bytes_done: u64,
    #[ts(type = "number")]
    pub bytes_total: u64,
    /// Tâche qui l'a lancée.
    pub job: Option<JobId>,
}

/// État d'une analyse pour la session (`Engine::analyses`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AnalysisStatus {
    pub kind: AnalysisKind,
    /// Disponible pour ce format (TS : les trois ; ES brut : `Syntax` seule).
    pub available: bool,
    /// Dernière analyse lancée par la session (état relevé par sa tâche, sans lire la base).
    pub current: Option<AnalysisRef>,
    /// Lancement automatique retenu pour cette session ; `None` tant que la décision n'est pas
    /// prise (index pas fini, ou mode de décodage pas encore connu).
    pub auto: Option<bool>,
}

/// État d'un indicateur TR 101 290.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorStateName {
    /// Pas encore évalué (pas assez de données).
    Pending,
    Correct,
    /// Non évaluable (pas de base de temps, format hors périmètre…).
    NotEvaluable,
    Warning,
    Error,
    /// Désactivé par les réglages.
    Disabled,
}

/// État d'un indicateur sur un PID, un programme ou le flux.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IndicatorRow {
    /// Code normatif, « 1.4 », « 2.3a » (non traduit).
    pub indicator: String,
    pub pid: Option<u16>,
    pub program: Option<u16>,
    pub state: IndicatorStateName,
    /// Contrôles faits (créneaux évalués).
    #[ts(type = "number")]
    pub checks: u64,
    /// Débit moyen mesuré par 2.4, en bit/s.
    #[ts(type = "number | null")]
    pub mean_bps: Option<u64>,
}

/// Position d'une occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OccurrenceRef {
    /// Numéro du paquet (rang dans le fichier, à partir de 0).
    #[ts(type = "number")]
    pub packet: u64,
    /// Offset de l'octet 0x47 du paquet.
    #[ts(type = "number")]
    pub offset: u64,
    /// Instant d'arrivée, en ticks de 27 MHz.
    #[ts(type = "number | null")]
    pub arrival: Option<i64>,
    /// Image de la vidéo de référence du programme de l'occurrence qui contient sa position
    /// (comme `ReportRow::frame`) ; `None` sans image situable.
    pub frame: Option<FrameRef>,
}

/// Résumé d'un (indicateur, PID) : total exact (hors sourdine), première et dernière occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SummaryRow {
    pub indicator: String,
    pub pid: Option<u16>,
    #[ts(type = "number")]
    pub total: u64,
    pub first: OccurrenceRef,
    pub last: OccurrenceRef,
}

/// Tableau de bord TR 101 290 : états des indicateurs (clés périmées filtrées, lignes sans PID
/// gardées) et résumés.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrDashboard {
    /// `None` : aucune analyse TR lancée pour ce fichier.
    pub analysis: Option<AnalysisRef>,
    pub states: Vec<IndicatorRow>,
    pub summary: Vec<SummaryRow>,
}

/// Histogramme des occurrences de l'indicateur `indicator` (sur `pid`, ou tous les PID) le long
/// du fichier, en octets : les `buckets` découpent `[offset_from, offset_to)` (de la 1re synchro
/// à la fin du fichier) en parts contiguës, par offset croissant. L'histogramme est tenu sur
/// 1 024 tranches égales de cette étendue ; la part `i` sur `n` en somme les tranches
/// `⌊i × 1024 / n⌋` à `⌊(i + 1) × 1024 / n⌋` exclue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrHistogram {
    /// `None` : aucune analyse TR lancée pour ce fichier (`buckets` vide).
    pub analysis: Option<AnalysisRef>,
    /// Code normatif de la requête, « 1.4 ».
    pub indicator: String,
    pub pid: Option<u16>,
    #[ts(type = "number")]
    pub offset_from: u64,
    #[ts(type = "number")]
    pub offset_to: u64,
    #[ts(type = "Array<number>")]
    pub buckets: Vec<u64>,
}

/// Informations PCR d'un PID sur un groupe de tranches de 100 ms d'arrivée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PcrInfoRowView {
    pub pid: u16,
    /// Tranche (arrivée / 100 ms) du groupe.
    #[ts(type = "number")]
    pub slice: i64,
    /// Débit moyen (pente de la droite de la dernière minute), en bit/s.
    #[ts(type = "number")]
    pub mean_bps: u64,
    /// Écarts extrêmes à cette droite, en ns, signés.
    #[ts(type = "number")]
    pub dev_min_ns: i64,
    #[ts(type = "number")]
    pub dev_max_ns: i64,
    /// PCR jugés.
    pub pcrs: u32,
}

/// Informations PCR d'un PID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PcrInfoView {
    /// `None` : aucune analyse TR lancée pour ce fichier (`rows` vide).
    pub analysis: Option<AnalysisRef>,
    pub pid: u16,
    pub rows: Vec<PcrInfoRowView>,
}

/// Débits d'un PID.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct PidRateView {
    pub pid: u16,
    #[ts(type = "number")]
    pub packets: u64,
    /// Part en paquets (somme des parts = 1).
    pub share: f64,
    /// `share × mux_bps` ; `None` sans base de temps.
    pub mean_bps: Option<f64>,
    /// Extrêmes sur la fenêtre glissante ; `None` sans base de temps ou sans tranche.
    pub min_bps: Option<f64>,
    pub max_bps: Option<f64>,
}

/// Débits de l'analyse de débits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BitrateView {
    /// `None` : aucune analyse de débits lancée pour ce fichier.
    pub analysis: Option<AnalysisRef>,
    #[ts(type = "number")]
    pub total_packets: u64,
    /// Débit du multiplex ; `None` sans base de temps.
    pub mux_bps: Option<f64>,
    /// Par PID croissant.
    pub pids: Vec<PidRateView>,
}

/// Débit moyen d'un PID sur un point de la série.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct PidBpsView {
    pub pid: u16,
    pub bps: f64,
}

/// Point de la série des débits : tranches `[slice_from, slice_to)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SeriesPointView {
    #[ts(type = "number")]
    pub slice_from: i64,
    #[ts(type = "number")]
    pub slice_to: i64,
    /// Premier paquet du groupe (ou, groupe vide, de la première tranche qui suit).
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub packet: u64,
    /// Débit moyen de chaque PID demandé, par PID croissant.
    pub bps: Vec<PidBpsView>,
    /// Débit du multiplex sur le groupe.
    pub total_bps: f64,
}

/// Série du graphe des débits (au plus `ma_store::MAX_SERIES_POINTS` points).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BitrateSeries {
    /// `None` : aucune analyse de débits lancée pour ce fichier (`points` vide).
    pub analysis: Option<AnalysisRef>,
    pub points: Vec<SeriesPointView>,
}

/// Compteurs du rapport sous les analyses courantes (`Engine::report_counts`, sous un filtre) :
/// messages enregistrés par gravité, occurrences en sourdine (`muted`, 0 sous une recherche plein
/// texte). Sous le filtre vide, ceux que relève le suivi d'une analyse (`Event::ReportCounts`),
/// relus après un `Event::Resync`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportCountsView {
    #[ts(type = "number")]
    pub errors: u64,
    #[ts(type = "number")]
    pub warnings: u64,
    #[ts(type = "number")]
    pub infos: u64,
    #[ts(type = "number")]
    pub muted: u64,
    /// Analyses comptées : l'indexation (0) et l'analyse courante de chaque genre, par numéro
    /// croissant (comme `ReportPage::runs`).
    pub runs: Vec<u32>,
}
