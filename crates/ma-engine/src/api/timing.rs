//! Timing d'une vidéo (M8f) : vue de l'onglet, séries des courbes, horodatages d'une image. Aucun texte :
//! codes et valeurs.
//!
//! Tout instant et toute durée sont en ticks de 27 MHz. L'axe est le temps de décodage écoulé dans chaque
//! tronçon, tronçons bout à bout, depuis 0.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AnalysisWait, JobKind, PassState, PictureKind, Severity, Verdict};

pub use ma_store::MAX_CURVE_POINTS;

/// Défauts listés au plus par [`TimingView::episodes`].
pub const MAX_LISTED_EPISODES: usize = 2_000;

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
    /// Buffers du T-STD, dans l'ordre où les octets les traversent.
    Tb,
    Mb,
    Eb,
    /// CPB déclaré ; un flux peut en déclarer plusieurs : [`CpbTest`] dit lequel.
    Cpb,
    /// DPB, en images.
    Dpb,
    Vbv,
    /// CPB estimé, faute de HRD déclaré : une information, jamais une faute.
    CpbEstimated,
}

/// Un des CPB déclarés par le flux.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct CpbTest {
    /// HRD « VCL » ; sinon « NAL ».
    pub vcl: bool,
    /// Rang du CPB dans le HRD (`SchedSelIdx`), à partir de 0.
    pub index: u8,
}

/// Unité des valeurs d'une courbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CurveUnit {
    /// Ticks de 27 MHz.
    Ticks,
    /// Octets.
    Bytes,
    /// Images.
    Pictures,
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
    /// Copie locale : l'image n'y est pas. Aucun paquet n'est perdu pour autant.
    NotCopied,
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
    /// Trop de données en attente dans un buffer simulé : il est reparti vide.
    Backlog,
    /// Instant d'entrée dans le buffer (HRD ou `vbv_delay`) inconnu.
    NoSchedule,
    /// Avant la première SEI `buffering_period` : bord normal d'une capture.
    BeforeBuffering,
    /// De même, mais plus de 10 s après le début, ou sans date pour le dire.
    BufferingLate,
    /// Le délai de retrait du HRD n'avance pas, ou saute.
    HrdDelay,
    /// HRD par unité de décodage (HEVC) : seul celui par access unit est simulé.
    DecodingUnit,
    /// Taille d'origine de l'image inconnue (préfixes de longueur du MP4), et la réponse en dépend.
    UnknownSize,
    /// VBV, première ou dernière image du flux : bord normal.
    StreamEdge,
    /// VBV, début ou fin d'une séquence au milieu du flux, ou reprise après une perte.
    SequenceEdge,
    /// En-tête d'image, ou jeux de paramètres qu'il cite, absents ou illisibles.
    Unreadable,
    /// L'image dépend de références d'avant le début ou d'avant une perte.
    UnknownRefs,
    /// `vbv_delay` = 0xFFFF pour une partie seulement des images d'une séquence.
    MixedDelays,
    /// Faible délai : une image est retirée du VBV plus tard que prévu, et la suite n'est plus datée.
    RemovalLate,
    /// Limite du niveau nulle ou démesurée.
    LevelLimit,
    /// Débit ou taille de buffer déclarés nuls.
    NothingDeclared,
    /// Débit déclaré de plus de dix fois celui du niveau.
    RateTooHigh,
    /// Buffer déclaré plus grand que celui du niveau : la taille de MB n'est pas définie.
    BufferTooLarge,
    /// HEVC : `target_schedule_idx` au-delà des CPB déclarés.
    UnknownSchedule,
    /// HEVC : plusieurs CPB déclarés, et rien ne dit lequel le flux suit.
    SeveralCpbs,
    /// HRD sans horloge (`num_units_in_tick`, `time_scale`) : ses délais n'ont pas de durée.
    NoClock,
    /// Débit et horloge du HRD sans commune mesure raisonnable.
    Extreme,
    /// DPB déclaré de plus de 16 images.
    DpbTooLarge,
    /// Ni horodatage ni cadence déclarée : les images n'ont pas d'instant.
    NoRate,
    /// Profil hors des tableaux de limites.
    UnknownProfile,
    /// MPEG-1 : son buffer n'est pas simulé.
    Mpeg1,
    /// Peut-être une image fixe, admise 60 s dans les buffers, sans que la PMT le dise.
    MaybeStill,
    /// Aucun HRD déclaré : il n'y a pas de CPB à simuler.
    NoHrd,
    /// HRD déclaré, mais sans les SEI qui le pilotent.
    NoSei,
    /// VBV sans `vbv_delay` (0xFFFF), au début du fichier ou après une perte : son contenu est inconnu tant qu'il n'est
    /// pas plein à coup sûr, et une image qu'il ne porte peut-être pas n'est pas jugée. Jamais « conforme » alors.
    UnknownFill,
    /// Le début de l'image est perdu : elle n'est ni jugée, ni prise pour référence.
    StartLost,
    /// Première image, coupée par le début de la capture : bord normal.
    CaptureStart,
    /// Le début de l'image est avant la PMT qui déclare la vidéo : pas lu, qu'il ait été reçu ou non.
    BeforePmt,
    /// Ajout v1 (M8g) : de même, et cette PMT arrive moins de 0,5 s après le début de la capture : bord normal.
    NearPmt,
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
    /// Pourquoi il n'y a aucun point ; absent tant que l'analyse de la courbe n'est pas finie.
    pub reason: Option<TimingReason>,
    /// Courbe estimée : les limites du flux ne sont pas déclarées.
    pub estimated: bool,
    /// Taille du buffer, plafond de la courbe ; `None` : elle n'en a pas, ou pas encore (analyse en cours).
    #[ts(type = "number | null")]
    pub max: Option<i64>,
    pub unit: CurveUnit,
    /// Référence des courbes `cadence` et `av`.
    pub cadence: Option<CadenceView>,
    /// Le flux change de taille de buffer : la plus petite ; `max` est la plus grande. Le plafond n'est alors
    /// pas une ligne droite, et la courbe seule ne dit pas où il est dépassé : les défauts le disent.
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_least: Option<i64>,
    /// CPB de la courbe `cpb`.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpb: Option<CpbTest>,
    /// Défauts de la courbe `cpb`, une fois la passe finie : un défaut de la vue ne dit pas de quel CPB il vient.
    /// 0 : aucun n'est de celui-ci.
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faults: Option<u64>,
    /// La taille d'origine des images n'est connue qu'à peu près (MP4) : le remplissage de ce CPB est estimé, sans que
    /// ses limites le soient (`estimated`). Absent : elle est exacte.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes_estimated: Option<bool>,
    /// Hypothèses d'une courbe estimée.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumptions: Option<Assumptions>,
}

/// Hypothèses du CPB estimé, au début du flux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Assumptions {
    /// Débit d'entrée, en bits par seconde.
    #[ts(type = "number")]
    pub rate: u64,
    /// Taille du buffer, en bits.
    #[ts(type = "number")]
    pub size: u64,
    /// Débit et taille déclarés par le flux ; sinon, valeurs par défaut de son niveau.
    pub declared: bool,
    /// Attente avant le premier retrait.
    #[ts(type = "number")]
    pub start_delay: i64,
    /// Elles changent plus loin dans le flux.
    pub varies: bool,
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
    /// 0 : nombre inconnu (contenu tout chiffré : aucune image n'y a été trouvée ; `not_copied` : celles que la
    /// copie locale n'a pas).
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

/// Tous les défauts d'une règle, listés ou non.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct EpisodeGroup {
    /// Identifiant de la règle.
    pub id: String,
    pub severity: Severity,
    #[ts(type = "number")]
    pub episodes: u64,
    /// Ceux que donne `TimingView::episodes`.
    pub listed: u32,
}

/// Sous-familles jugées par une passe des buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BuffersRulesView {
    pub timing: bool,
    pub buffer: bool,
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
    /// Défauts des deux analyses, dans l'ordre du temps : [`MAX_LISTED_EPISODES`] au plus, partagés entre les
    /// règles, la pire valeur de chacune comprise ; `episodes_total` les compte tous, `groups` par règle.
    pub episodes: Vec<EpisodeView>,
    #[ts(type = "number")]
    pub episodes_total: u64,
    /// Ensemble des règles des deux analyses : `error` ou `warning`, le pire défaut de celles qui sont finies ;
    /// `ok`, tout ce qui se juge l'a été, sans défaut, aux bords normaux d'une capture près (si `rules.buffer`,
    /// la passe des buffers est donc finie, selon ces règles) ; `pending`, analyse de timing pas finie ;
    /// `not_applicable`, rien n'a été jugé, ou pas assez pour conclure : `buffers`, `buffers_rules`, `stale` et
    /// `unjudged` disent pourquoi.
    pub verdict: Verdict,
    /// Règles de cette analyse : des réglages changés depuis se voient ici.
    pub rules: TimingRulesView,
    pub timing: PassState,
    pub buffers: PassState,
    /// Pourquoi l'analyse n'est pas partie (`timing` = `off`) ; absent sinon.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing_wait: Option<AnalysisWait>,
    /// De même pour `buffers`. `remote_media` : elle relirait tout le média, donc jamais sans demande ;
    /// `on_demand` : elle part à la première ouverture de l'onglet (`TimingViewRequest::opened`). Avec `buffers`
    /// = `waiting`, `decode_mode` seul : elle partira après l'analyse du transport, ou tout de suite sur demande.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers_wait: Option<AnalysisWait>,
    /// `buffers` = `waiting` : tâche dont elle attend la fin, de cette session ou d'une autre ; absent si elle
    /// n'attend qu'un fil libre.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers_behind: Option<JobKind>,
    /// Sous-familles de la passe des buffers, si ce ne sont plus celles de `rules` : la relancer applique les
    /// réglages du moment. Absent sinon.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers_rules: Option<BuffersRulesView>,
    /// Défauts par règle, les plus graves puis les plus nombreux d'abord ; absent sans défaut.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<EpisodeGroup>>,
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
    /// CPB de la courbe `cpb` ; absent : le premier de [`TimingView::curves`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cpb: Option<CpbTest>,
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
    /// `None` : `no_slope` dit pourquoi, sauf pour un buffer, qui n'a jamais de pente.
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
    /// CPB de la courbe `cpb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cpb: Option<CpbTest>,
    /// Fenêtre d'une seconde au plus : points exacts de la simulation, à relier par des droites. Un retrait en
    /// donne deux au même instant : avant, puis après. Un point peut dépasser de chaque côté de la fenêtre.
    /// Faux aussi pour une fenêtre courte que le média ne permet plus de relire (fichier réécrit) : tranches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub exact: bool,
}

/// Image décodée dans la fenêtre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PictureMark {
    /// Son instant de décodage sur l'axe.
    #[ts(type = "number")]
    pub t: i64,
    pub decode_idx: u32,
    pub kind: PictureKind,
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
    /// Une des analyses n'est pas finie : les courbes sont complètes jusqu'à cet instant. `None` : elles le
    /// sont toutes.
    #[ts(type = "number | null")]
    pub complete_to: Option<i64>,
    /// Images de la fenêtre, avec les points exacts d'un buffer ([`Series::exact`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub pictures: Option<Vec<PictureMark>>,
}

/// Horodatages d'une image (`Engine::timing_picture`), dans un même repère : arrivées et marge se comparent
/// au DTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PictureTiming {
    pub video: u32,
    pub decode_idx: u32,
    /// Arrivée du premier et du dernier octet, au paquet près ; `None` hors d'un TS, sans PCR pour la dater,
    /// ou, pour le dernier, s'il vient après un saut d'horloge ou une perte : le DTS est d'avant.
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
    /// L'image arrive après son décodage, au-delà de l'arrondi des horodatages, et sa marge se juge.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub late: bool,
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
    /// Temps passé dans EB, de l'entrée de son premier octet à son retrait, d'après la passe des buffers ;
    /// `None` : pas demandé (`TimingPictureRequest::eb_delay`), passe pas finie, pas d'EB,
    /// `at` inconnu (famille `timing` coupée, DTS qui recule), séjour plus long que ce qui se relit, image
    /// pas encore dans EB à l'instant de son décodage (`buf-eb-underflow`), ou média illisible.
    #[ts(type = "number | null")]
    pub eb_delay: Option<i64>,
}
