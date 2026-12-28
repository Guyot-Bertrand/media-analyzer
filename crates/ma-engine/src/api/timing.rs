//! Timing d'une vidéo (M8f) : vue de l'onglet, séries des courbes, horodatages d'une image. Aucun texte :
//! codes et valeurs.
//!
//! Tout instant et toute durée sont en ticks de 27 MHz. L'axe est le temps de décodage écoulé dans chaque
//! tronçon, tronçons bout à bout, depuis 0.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AnalysisWait, PassState, Severity, Verdict};

pub use ma_store::MAX_CURVE_POINTS;

/// Courbe d'une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CurveName {
    /// Marge avant décodage : instant de décodage moins arrivée du dernier octet.
    Margin,
    /// Écart à la cadence, hors images absentes : une image absente sans cadence déclarée est une marche,
    /// pas une dérive.
    Cadence,
    /// Écart audio/vidéo.
    Av,
}

/// Unité des valeurs d'une courbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CurveUnit {
    /// Ticks de 27 MHz.
    Ticks,
    /// Octets.
    Bytes,
}

/// Pourquoi une courbe manque, ou pourquoi une règle n'a pas jugé une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TimingReason {
    /// Hors d'un TS, aucun octet n'a d'instant d'arrivée.
    NoArrival,
    /// Le format n'a pas d'horodatage (flux élémentaire).
    NoTimestamps,
    /// Moins de deux images.
    TooFewPictures,
    /// Aucune cadence de référence : ni déclarée, ni constante. C'est aussi le cas après une image qui
    /// manque plus tôt dans la suite, et d'une suite dont les horodatages varient beaucoup d'une image à
    /// l'autre.
    VariableRate,
    /// Aucune piste audio comparable dans le programme.
    NoAudio,
    /// Niveau sans limites connues.
    UnknownLevel,
    /// Cadence seulement mesurée : elle ne peut pas servir de référence à l'audio.
    UnknownRate,
    /// Piste chiffrée.
    Encrypted,
    /// Paquets perdus à côté de l'image, ou dans l'intervalle de PCR qui la date.
    Loss,
    /// Des octets de l'image sont perdus.
    Damaged,
    /// Avant le premier point d'accès : bord normal d'une capture. Pour une seule image
    /// (`PictureTiming::margin_reason`), quelle que soit l'attente.
    BeforeAccess,
    /// Avant le premier point d'accès, qui vient après plus de 10 s de flux (`TimingView::first_access`) : ce
    /// n'est plus un bord normal.
    AccessLate,
    /// Avant le premier PCR : bord normal d'une capture.
    BeforePcr,
    /// Après le dernier PCR : bord normal d'une capture.
    AfterLastPcr,
    /// Plus d'une seconde de flux sans PCR.
    PcrAbsent,
    /// À cheval sur une rupture de l'horloge.
    ClockBreak,
    /// Trop de ruptures, ou de pertes : plus rien n'est daté.
    TooManySegments,
    /// L'image ne porte pas d'horodatage.
    NoStamp,
    /// Durée affichée d'une image d'avant inconnue.
    UnknownDuration,
    /// Le dernier octet n'est connu qu'au paquet près, et la réponse en dépend.
    UnknownByte,
    /// Paire de champs : l'instant de décodage du second est inconnu.
    SecondField,
    /// Peut-être une image de 24 heures, qui ne porte pas de PTS.
    Picture24h,
    /// Sans objet : faible délai déclaré, une image peut arriver après son DTS.
    LowDelay,
    /// Sans objet : mode « trick », une image peut arriver après son DTS.
    TrickMode,
    /// Raison que cette version du contrat ne nomme pas.
    Other,
}

/// Ce qui ouvre un tronçon de l'axe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BreakCauseName {
    /// Nouvelle base de temps annoncée (`discontinuity_indicator`).
    PcrDiscontinuity,
    /// Le programme a changé de PID de PCR : rien ne dit que la nouvelle horloge continue l'ancienne. Aucune
    /// discontinuité n'est annoncée, et ce n'est pas un défaut.
    PcrPid,
    /// Saut du PCR sans annonce.
    PcrAnomaly,
    /// Saut des horodatages.
    PtsDiscontinuity,
    /// Paquets ou fragments perdus.
    Loss,
    /// Période DASH suivante.
    Period,
    /// Nouvelle initialisation (échelle de temps différente).
    Init,
    Other,
}

/// D'où vient la cadence de référence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CadenceSourceName {
    /// Déclarée par le flux.
    Declared,
    /// Cadence usuelle la plus proche de la moyenne mesurée.
    Recognised,
    /// Moyenne mesurée : la pente de la courbe est nulle par construction, et n'est pas donnée.
    Measured,
}

/// Cadence de référence, en images par seconde, hors images absentes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CadenceView {
    #[ts(type = "number")]
    pub num: u64,
    #[ts(type = "number")]
    pub den: u64,
    pub source: CadenceSourceName,
    /// Écart de la moyenne mesurée à la cadence reconnue, en millionièmes.
    pub ppm: Option<i32>,
    /// Des tronçons ont une autre cadence ([`BreakView::cadence`]) ; celle-ci est celle du plus long.
    pub varies: bool,
}

/// Piste audio à laquelle la vidéo peut se comparer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AudioChoice {
    pub track: u32,
    /// Celle de la courbe `av`, faite ou demandée.
    pub compared: bool,
}

/// Rupture de l'axe : début d'un tronçon, hors du premier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BreakView {
    #[ts(type = "number")]
    pub at: i64,
    pub cause: BreakCauseName,
    /// Première image d'après, en ordre de décodage.
    pub first_idx: u32,
    /// Cadence de référence du tronçon qui commence ; absente si elle est inconnue ou sans objet.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<CadenceView>,
}

/// Ce que la vue dit d'une courbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CurveInfo {
    pub id: CurveName,
    /// Des points existent.
    pub available: bool,
    /// Pourquoi il n'y a aucun point ; absent tant que l'analyse n'est pas finie.
    pub reason: Option<TimingReason>,
    /// Courbe estimée : les limites du flux ne sont pas déclarées.
    pub estimated: bool,
    /// Plafond de la courbe ; `None` : elle n'en a pas.
    #[ts(type = "number | null")]
    pub max: Option<i64>,
    pub unit: CurveUnit,
    /// Référence des courbes `cadence` et `av`.
    pub cadence: Option<CadenceView>,
}

/// Images qu'une règle n'a pas jugées, pour une raison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingUnjudged {
    /// Identifiant du message de la règle.
    pub rule: String,
    pub why: TimingReason,
    /// Elle a jugé d'autres images.
    pub partial: bool,
    /// Bord normal d'une capture prise en cours de diffusion : dit, mais n'empêche pas « conforme » si la
    /// règle a jugé d'autres images. Exception, `tim-pts-missing` : même sans autre image jugée, car elle ne
    /// vise que la première image du flux et celle qui suit une discontinuité, et une capture n'a souvent ni
    /// l'une ni l'autre. Une autre règle doit alors avoir jugé quelque chose.
    pub edge: bool,
    /// La règle est sans objet pour ces images : ce n'est ni une lacune, ni « conforme ».
    pub exempt: bool,
    #[ts(type = "number")]
    pub count: u64,
}

/// Défaut : suite d'images voisines qui manquent à une même règle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EpisodeView {
    /// Identifiant de la règle et de son message.
    pub id: String,
    pub severity: Severity,
    /// Instants de la première et de la dernière image en défaut.
    #[ts(type = "number")]
    pub start: i64,
    #[ts(type = "number")]
    pub end: i64,
    /// Pire valeur, dans l'unité de la règle, et son image.
    #[ts(type = "number")]
    pub worst: i64,
    pub worst_idx: u32,
    pub first_idx: u32,
    /// Images en défaut.
    #[ts(type = "number")]
    pub count: u64,
    /// `seq` de son message au rapport ; `None` : en sourdine.
    #[ts(type = "number | null")]
    pub message: Option<u64>,
    /// Clé Fluent de la piste de solution.
    pub hint: String,
}

/// Règles jugées par une analyse de timing : seuil et sous-familles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingRulesView {
    /// 0 : les règles de seuil sont coupées.
    pub threshold_ms: u32,
    pub timing: bool,
    pub buffer: bool,
}

/// Vue de l'onglet Timing d'une vidéo (`Engine::timing_view`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimingView {
    pub video: u32,
    /// La première est celle que l'analyse prend sans autre demande.
    pub audio: Vec<AudioChoice>,
    /// Longueur de l'axe ; celle déjà calculée tant que l'analyse n'est pas finie.
    #[ts(type = "number")]
    pub duration: i64,
    pub breaks: Vec<BreakView>,
    pub curves: Vec<CurveInfo>,
    /// 1 000 par règle au plus ; `episodes_total` les compte tous.
    pub episodes: Vec<EpisodeView>,
    #[ts(type = "number")]
    pub episodes_total: u64,
    /// Ensemble des règles : `error` ou `warning`, le pire défaut ; `ok`, tout ce qui se juge l'a été, sans
    /// défaut, aux bords normaux d'une capture près ; `pending`, analyse pas finie ; `not_applicable`, rien
    /// n'a été jugé, ou pas assez pour conclure : `unjudged` dit pourquoi.
    pub verdict: Verdict,
    /// Règles de cette analyse : des réglages changés depuis se voient ici.
    pub rules: TimingRulesView,
    pub timing: PassState,
    pub buffers: PassState,
    /// Pourquoi l'analyse n'est pas partie (`timing` = `off`) ; absent sinon.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing_wait: Option<AnalysisWait>,
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers_wait: Option<AnalysisWait>,
    pub unjudged: Vec<TimingUnjudged>,
    /// Instant du premier point d'accès, s'il vient après plus de 10 s de flux ; `unjudged` compte alors les
    /// images d'avant (`access_late`).
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_access: Option<i64>,
    /// Aucune image n'est un point d'accès : toutes sont jugées quand même, `verdict` n'en dépend pas.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub no_access: bool,
    /// Le fichier a été réécrit depuis son ouverture : ces résultats ne sont plus les siens. Le rouvrir les
    /// refait.
    pub stale: bool,
}

/// Fenêtre demandée à `Engine::timing_series`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeriesQuery {
    pub video: u32,
    /// Piste audio de la courbe `av` ; absente : celle de l'analyse. Une autre relance l'analyse.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub audio: Option<u32>,
    pub curves: Vec<CurveName>,
    #[ts(type = "number")]
    pub from: i64,
    /// Exclu.
    #[ts(type = "number")]
    pub to: i64,
    /// Points qui portent des valeurs, au plus, par courbe : de 1 à `MAX_CURVE_POINTS`. Les points nuls des
    /// interruptions s'y ajoutent, un au plus après chacun : jusqu'à deux fois plus en tout.
    pub points: u32,
}

/// Point d'une série : valeurs extrêmes entre `t` et le point suivant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeriesPoint {
    #[ts(type = "number")]
    pub t: i64,
    /// `None`, comme `max` et `idx` : la courbe s'interrompt ici : rupture, ou plus d'une seconde sans
    /// valeur. À grande échelle, un trou qui tient dans un point ou à cheval sur deux ne se voit pas ; une
    /// rupture, toujours.
    #[ts(type = "number | null")]
    pub min: Option<i64>,
    #[ts(type = "number | null")]
    pub max: Option<i64>,
    /// Première image du point, en ordre de décodage.
    pub idx: Option<u32>,
    /// Une rupture tombe à l'intérieur du point : ses valeurs mêlent deux tronçons. Le tracer relierait les deux
    /// côtés, et il ne dit rien d'une image. Inconnu, donc absent, tant que l'analyse n'est pas finie.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub broken: bool,
}

/// Pourquoi une courbe n'a pas de pente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NoSlope {
    /// Analyse pas finie, ou arrêtée : ses tronçons ne sont pas connus.
    Unfinished,
    /// Aucune image jugée.
    Unjudged,
    /// Cadence mesurée sur le flux : l'écart y est nul en moyenne, par construction.
    Measured,
    /// Moins de 10 s jugées sans rupture.
    Short,
}

/// Chiffres clés d'une courbe sur la fenêtre, à une tranche de 100 ms près à ses bords.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct SeriesStats {
    #[ts(type = "number")]
    pub min: i64,
    #[ts(type = "number")]
    pub max: i64,
    /// `None` : `no_slope` dit pourquoi.
    pub slope_ms_per_hour: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub no_slope: Option<NoSlope>,
    /// Plus grande marche entre deux images voisines d'un même tronçon, avec son signe ; `None` : aucune image
    /// jugée sur une partie de l'axe.
    #[ts(type = "number | null")]
    pub max_step: Option<i64>,
    /// Des images qui ne se jugent pas sont laissées de côté. Sur une partie de l'axe, seules celles que la
    /// courbe montre comptent ; `TimingView::unjudged` les compte toutes.
    pub partial: bool,
}

/// Courbe sur la fenêtre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Series {
    pub curve: CurveName,
    pub points: Vec<SeriesPoint>,
    /// `None` : aucun point.
    pub stats: Option<SeriesStats>,
}

/// Réponse de `Engine::timing_series`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct TimingSeries {
    #[ts(type = "number")]
    pub from: i64,
    #[ts(type = "number")]
    pub to: i64,
    /// Dans l'ordre demandé.
    pub series: Vec<Series>,
    /// Analyse pas finie : les courbes sont complètes jusqu'à cet instant. `None` : elles le sont toutes.
    #[ts(type = "number | null")]
    pub complete_to: Option<i64>,
}

/// Horodatages d'une image (`Engine::timing_picture`), dans un même repère : arrivées et marge se comparent
/// au DTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PictureTiming {
    pub video: u32,
    pub decode_idx: u32,
    /// Arrivée du premier et du dernier octet, au paquet près ; `None` hors d'un TS, ou sans PCR pour la dater.
    #[ts(type = "number | null")]
    pub arrival_first: Option<i64>,
    #[ts(type = "number | null")]
    pub arrival_last: Option<i64>,
    #[ts(type = "number | null")]
    pub dts: Option<i64>,
    #[ts(type = "number | null")]
    pub pts: Option<i64>,
    /// L'image ne porte pas de DTS : c'est son PTS.
    pub dts_derived: bool,
    #[ts(type = "number | null")]
    pub margin: Option<i64>,
    /// Pourquoi la marge manque, ou ne se juge pas.
    pub margin_reason: Option<TimingReason>,
    /// Octet du fichier où commence son PES (TS).
    #[ts(type = "number | null")]
    pub pes: Option<u64>,
    /// Octets de l'image.
    pub size: u32,
    /// Son instant sur l'axe des courbes. `None` : analyse pas finie, image sans horodatage, ou DTS qui reculent
    /// avant elle dans son tronçon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub at: Option<i64>,
    /// Temps passé dans EB, d'après l'analyse des buffers ; `None` : pas calculé.
    #[ts(type = "number | null")]
    pub eb_delay: Option<i64>,
}
