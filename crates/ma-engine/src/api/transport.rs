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

use ma_core::Indicator;

use super::{AnalysisKind, FrameRef, JobId, VideoCheck};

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
    ///
    /// Depuis M8e, propre à chaque genre : le contrôle vidéo (`Syntax`) n'attend pas le mode de
    /// décodage.
    pub auto: Option<bool>,
    /// Ajout v1 (M8e, Tâche 12) : pourquoi l'analyse attend une demande (`Engine::start_analysis`) ;
    /// absent tant que la décision n'est pas prise, si elle a été lancée ou si elle n'est pas
    /// disponible.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<AnalysisWait>,
}

/// Pourquoi une analyse disponible n'a pas été lancée seule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisWait {
    /// MP4 ou fMP4 distant, ou fichier TS en HTTP simple : jamais lancé seul. D'un MP4 en HTTP,
    /// l'indexation n'a lu que les en-têtes et le contrôle télécharge le média ; un TS est
    /// retéléchargé en entier par chaque passe. D'une variante HLS ou DASH en fMP4, les segments lus à
    /// l'indexation l'ont été en entier et restent en cache : seuls ceux qui n'y sont plus sont
    /// redemandés.
    RemoteMedia,
    /// Réglage `analysis.launch` : jamais lancée seule. Pour les buffers, aussi le réglage
    /// `timing.buffers = on_open`, le défaut : la passe part à l'ouverture de l'onglet Timing, sans qu'aucun
    /// réglage n'ait changé.
    OnDemand,
    /// Pas de décodage matériel : elle ralentirait la navigation.
    SoftwareDecoding,
    /// Ajout v1 (M8e) : réglage `conformance.auto` coupé quand le lancement a été décidé, ou toutes les règles
    /// l'étaient et ne le sont plus ; la conformité se demande.
    ConformanceOff,
    /// Ajout v1 (M8e) : toutes les règles de conformité sont coupées dans les réglages : aucun
    /// contrôle n'en jugerait. Rendu par la fiche (`VideoSheet::wait`), et ici si le contrôle n'est pas
    /// parti seul pour cette raison.
    NoRule,
    /// Ajout v1 (M8e) : l'indexation s'est arrêtée avant la fin ; aucun contrôle ne peut partir. Rendu par
    /// la fiche et par la vue de timing (`TimingView::timing_wait`).
    IndexIncomplete,
    /// Ajout v1 (M8f) : la première image n'est pas décodée. Son mode de décodage dit si l'analyse du transport
    /// part seule, et celle-ci passe avant les buffers. Rendu par la vue de timing (`TimingView::buffers_wait`).
    DecodeMode,
}

/// État de chaque genre d'analyse (`Engine::analyses`), dans l'ordre `Tr101290`, `Bitrate`, `Syntax`,
/// `Manifest` (session OTT seulement), `Timing` et `Buffers` (de la vidéo choisie).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Analyses {
    pub analyses: Vec<AnalysisStatus>,
    /// Ajout v1 (M8e) : contrôle de conformité de chaque vidéo, dans l'ordre du fichier ; absent sans vidéo.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub videos: Option<Vec<VideoCheck>>,
    /// Ajout v1 (M8f) : dernière analyse de timing demandée pour chaque vidéo, choisie ou non ; absent sans
    /// aucune. Lire `timing_view` d'une vidéo listée ne lance rien.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timings: Option<Vec<TimingJob>>,
    /// Ajout v1 (M8f) : de même, dernière passe des buffers demandée pour chaque vidéo.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers: Option<Vec<TimingJob>>,
}

/// Analyse de timing, ou des buffers, demandée pour une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingJob {
    pub video: u32,
    pub job: JobId,
}

/// Tâches créées par `Engine::start_analysis`, une par genre demandé, dans l'ordre de la demande.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct StartedAnalyses {
    pub jobs: Vec<JobId>,
}

/// Code normatif d'un indicateur TR 101 290 (« 1.1 » … « 2.6 », « 2.3a », « 2.3b ») : identifiant
/// non traduit, union de chaînes en TypeScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub enum TrIndicatorCode {
    #[serde(rename = "1.1")]
    SyncLoss,
    #[serde(rename = "1.2")]
    SyncByte,
    #[serde(rename = "1.3")]
    Pat,
    #[serde(rename = "1.4")]
    Continuity,
    #[serde(rename = "1.5")]
    Pmt,
    #[serde(rename = "1.6")]
    PidMissing,
    #[serde(rename = "2.1")]
    TransportError,
    #[serde(rename = "2.2")]
    Crc,
    #[serde(rename = "2.3a")]
    PcrRepetition,
    #[serde(rename = "2.3b")]
    PcrDiscontinuity,
    #[serde(rename = "2.4")]
    PcrAccuracy,
    #[serde(rename = "2.5")]
    Pts,
    #[serde(rename = "2.6")]
    Cat,
}

impl TrIndicatorCode {
    /// Indicateur du moteur TR 101 290.
    #[must_use]
    pub fn indicator(self) -> Indicator {
        match self {
            Self::SyncLoss => Indicator::SyncLoss,
            Self::SyncByte => Indicator::SyncByte,
            Self::Pat => Indicator::Pat,
            Self::Continuity => Indicator::Continuity,
            Self::Pmt => Indicator::Pmt,
            Self::PidMissing => Indicator::PidMissing,
            Self::TransportError => Indicator::TransportError,
            Self::Crc => Indicator::Crc,
            Self::PcrRepetition => Indicator::PcrRepetition,
            Self::PcrDiscontinuity => Indicator::PcrDiscontinuity,
            Self::PcrAccuracy => Indicator::PcrAccuracy,
            Self::Pts => Indicator::Pts,
            Self::Cat => Indicator::Cat,
        }
    }

    /// Code de l'indicateur `i`.
    #[must_use]
    pub fn of(i: Indicator) -> TrIndicatorCode {
        Indicator::ALL
            .into_iter()
            .zip(Self::ALL)
            .find_map(|(j, c)| (j == i).then_some(c))
            .unwrap_or(Self::SyncLoss)
    }

    /// Les 13 codes, dans l'ordre de la norme (celui de `Indicator::ALL`).
    pub const ALL: [TrIndicatorCode; 13] = [
        Self::SyncLoss,
        Self::SyncByte,
        Self::Pat,
        Self::Continuity,
        Self::Pmt,
        Self::PidMissing,
        Self::TransportError,
        Self::Crc,
        Self::PcrRepetition,
        Self::PcrDiscontinuity,
        Self::PcrAccuracy,
        Self::Pts,
        Self::Cat,
    ];

    /// Code normatif, « 1.4 » (celui du JSON).
    #[must_use]
    pub fn code(self) -> &'static str {
        self.indicator().code()
    }

    /// Priorité de la norme de l'indicateur.
    #[must_use]
    pub fn priority(self) -> TrPriority {
        if self.indicator().priority() == 1 {
            TrPriority::P1
        } else {
            TrPriority::P2
        }
    }
}

/// Priorité TR 101 290 : sous-famille des messages de la famille `tr101290` (`p1`, `p2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TrPriority {
    P1,
    P2,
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
    pub indicator: TrIndicatorCode,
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
    /// Image de la vidéo par défaut du programme où l'analyse a situé l'occurrence (celui de
    /// son PID, à défaut le premier de la PAT en vigueur à cet instant) qui contient sa position
    /// (comme `ReportRow::frame`) ; `None` sans image situable.
    pub frame: Option<FrameRef>,
}

/// Résumé d'un (indicateur, PID) : total exact (hors sourdine), première et dernière occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SummaryRow {
    pub indicator: TrIndicatorCode,
    pub pid: Option<u16>,
    #[ts(type = "number")]
    pub total: u64,
    pub first: OccurrenceRef,
    pub last: OccurrenceRef,
}

/// Un indicateur sur les PID de la requête, tous réunis : la ligne du tableau de bord.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IndicatorView {
    pub indicator: TrIndicatorCode,
    /// Priorité de la norme (section du tableau de bord).
    pub priority: TrPriority,
    /// Pire état de ses lignes `states` (`IndicatorState::worst` : `Disabled` l'emporte, puis
    /// `Error` > `Warning` > `NotEvaluable` > `Correct` > `Pending`) ; `Disabled` aussi quand
    /// l'indicateur est désactivé et que le filtre de PID écarte sa ligne sans PID. Sans aucune
    /// ligne (jamais contrôlé sur ces PID) : `None` (sans objet pour ces PID) seulement si
    /// l'analyse est `Complete` ; `Pending` sinon (en cours, annulée ou en échec : le fichier n'a
    /// pas été lu en entier).
    pub state: Option<IndicatorStateName>,
    /// Occurrences de ses résumés réunis (somme des `SummaryRow::total`).
    #[ts(type = "number")]
    pub total: u64,
    /// Première occurrence (plus petit numéro de paquet de ses résumés) ; `None` sans occurrence.
    pub first: Option<OccurrenceRef>,
    /// Dernière occurrence (plus grand numéro de paquet de ses résumés) ; `None` sans occurrence.
    pub last: Option<OccurrenceRef>,
}

/// Tableau de bord TR 101 290 : états des indicateurs (clés périmées filtrées, lignes sans PID
/// gardées) et résumés.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrDashboard {
    /// `None` : aucune analyse TR lancée pour ce fichier.
    pub analysis: Option<AnalysisRef>,
    pub states: Vec<IndicatorRow>,
    pub summary: Vec<SummaryRow>,
    /// Les 13 indicateurs, dans l'ordre de la norme, chacun sur les PID de la requête réunis
    /// (vide sans analyse TR lancée).
    pub indicators: Vec<IndicatorView>,
    /// Les réglages `[tr101290]` ont changé depuis que l'analyse a été lancée, et elle ne repart pas seule :
    /// elle retéléchargerait le média. Une demande (`Engine::start_analysis`) la relance ; absent : faux.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub outdated: bool,
}

/// Histogramme des occurrences de l'indicateur `indicator` (sur `pid` et `pids` réunis, ou tous les
/// PID si aucun n'est donné) le long
/// du fichier, en octets : les `buckets` découpent `[offset_from, offset_to)` (de la 1re synchro
/// à la fin du fichier) en parts contiguës, par offset croissant. L'histogramme est tenu sur
/// 1 024 tranches égales de cette étendue ; la part `i` sur `n` en somme les tranches
/// `⌊i × 1024 / n⌋` à `⌊(i + 1) × 1024 / n⌋` exclue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrHistogram {
    /// `None` : aucune analyse TR lancée pour ce fichier (`buckets` vide).
    pub analysis: Option<AnalysisRef>,
    /// Indicateur de la requête.
    pub indicator: TrIndicatorCode,
    pub pid: Option<u16>,
    /// `pids` de la requête (les parts somment les occurrences de `pid` et de `pids` réunis).
    pub pids: Vec<u16>,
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
pub struct PcrInfo {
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
pub struct BitrateStats {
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

/// Point de la série des débits : tranches de 100 ms d'arrivée (arrivée / 100 ms)
/// `[slice_from, slice_to)`.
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
    /// Image de la piste `video` de la requête qui contient `offset` (par la vidéo par défaut
    /// de son programme ; index fini, la dernière image contient tout ce qui la suit) ; `None`
    /// sans `video` demandée, piste qui n'est la vidéo par défaut d'aucun programme, position
    /// avant sa première image, ou pas encore indexée (`frame_pending`).
    pub frame: Option<FrameRef>,
    /// `frame` est `None` parce que la position n'est pas encore indexée, l'indexation étant en
    /// cours : l'image se saura quand elle avancera. Jamais vrai une fois l'indexation finie
    /// (complète : la dernière image contient la fin du fichier ; annulée ou en échec : `frame`
    /// reste `None`).
    pub frame_pending: bool,
}

/// Série du graphe des débits (au plus `MAX_SERIES_POINTS` points).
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
pub struct ReportCounts {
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
