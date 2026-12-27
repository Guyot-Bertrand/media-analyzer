//! Règles d'horodatage et leurs messages (identifiants Fluent, jamais de phrase), famille
//! [`Family::Video`]. Valeurs des épisodes en ticks de 27 MHz.
//!
//! Paramètres communs : `worst` et `frac`, la pire valeur sans son signe, en millisecondes entières
//! et en microsecondes restantes (texte de trois chiffres, à écrire après la virgule) ; `picture`, son
//! image (ordre de décodage, à partir de 0) ; `count`, le nombre d'images ; `duration`, la durée de l'épisode en millisecondes.

use ma_core::{
    Episode, EpisodeRule, Family, Message, MsgDef, Param, Severity, TICKS_PER_SECOND, Worst,
};

const TICKS_PER_US: u64 = TICKS_PER_SECOND.unsigned_abs() / 1_000_000;

macro_rules! rule {
    ($(#[$doc:meta])* $name:ident, $id:literal, $params:expr, $severity:ident, $sub:literal,
     $clause:literal, $worst:ident) => {
        $(#[$doc])*
        pub static $name: EpisodeRule = EpisodeRule {
            def: MsgDef { id: $id, params: &$params },
            hint: concat!($id, "-hint"),
            severity: Severity::$severity,
            sub: $sub,
            clause: $clause,
            worst: Worst::$worst,
        };
    };
}

rule!(
    /// Marge avant décodage positive, sous le seuil `threshold` (ms). Aucune norme ne fixe cette
    /// limite : avertissement par décision du porteur.
    MARGIN_LOW, "tim-margin-low",
    ["threshold", "worst", "frac", "picture", "count", "duration"],
    Warning, "timing", "", Lowest
);
rule!(
    /// Valeur : PTS − DTS.
    PTS_BEFORE_DTS, "tim-pts-before-dts",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, "timing", "H.222.0 §2.4.3.7", Lowest
);
rule!(
    /// Valeur : DTS moins celui de l'image datée précédente. Un DTS absent vaut le PTS.
    /// `change` : `same` ou `back`.
    DTS_NOT_INCREASING, "tim-dts-not-increasing",
    ["change", "worst", "frac", "picture", "count", "duration", "clause"],
    Error, "timing", "H.222.0 §2.4.3.7", Lowest
);
rule!(
    /// `PTS_DTS_flags` = 01, ou DTS lu sans PTS.
    DTS_WITHOUT_PTS, "tim-dts-without-pts", ["count", "duration", "clause"],
    Error, "timing", "H.222.0 §2.4.3.7", First
);
rule!(
    /// DTS présent et égal au PTS.
    DTS_REDUNDANT, "tim-dts-redundant", ["count", "duration", "clause"],
    Error, "timing", "H.222.0 §2.7.5", First
);
rule!(
    /// Un épisode par image. Valeur : 0 pour la première image de la vidéo, 1 après une
    /// discontinuité de décodage. `place` : `start` ou `break`.
    PTS_MISSING, "tim-pts-missing", ["place", "clause"],
    Error, "timing", "H.222.0 §2.7.5", First
);
rule!(
    /// Écart à la cadence au-delà du seuil. `side` : `late` ou `early`.
    CADENCE_DRIFT, "tim-cadence-drift",
    ["side", "threshold", "worst", "frac", "picture", "count", "duration"],
    Info, "timing", "", Farthest
);
rule!(
    /// Marche de l'écart à la cadence, d'une demi-image au moins. `side` : `late` ou `early`.
    CADENCE_STEP, "tim-cadence-step",
    ["side", "worst", "frac", "picture", "count", "duration"],
    Info, "timing", "", Farthest
);
rule!(
    /// Variation de l'écart audio/vidéo au-delà du seuil. `side` : `late` ou `early`, pour l'audio.
    AV_DRIFT, "tim-av-drift",
    ["side", "threshold", "worst", "frac", "picture", "count", "duration"],
    Info, "timing", "", Farthest
);
rule!(
    /// Image arrivée après son DTS. Valeur : marge, négative.
    LATE, "buf-late", ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, "buffer", "H.222.0 §2.4.2.7, §2.14.3.1, §2.17.2", Lowest
);

/// Règles jugées par [`crate::TimingRules`].
pub static RULES: [&EpisodeRule; 10] = [
    &MARGIN_LOW,
    &PTS_BEFORE_DTS,
    &DTS_NOT_INCREASING,
    &DTS_WITHOUT_PTS,
    &DTS_REDUNDANT,
    &PTS_MISSING,
    &CADENCE_DRIFT,
    &CADENCE_STEP,
    &AV_DRIFT,
    &LATE,
];

/// Message d'un épisode d'une règle de [`RULES`], placé sur sa première image. `threshold_ms` :
/// seuil donné à [`crate::TimingRules::new`].
#[must_use]
pub fn message(e: &Episode, threshold_ms: u32) -> Message {
    let rule = e.rule;
    // Une marge basse est arrondie vers zéro, donc jamais égale au seuil ; tout autre écart en
    // s'éloignant de zéro, donc jamais nul.
    let ticks = e.worst.unsigned_abs();
    let us = if rule.def.id == MARGIN_LOW.def.id {
        ticks / TICKS_PER_US
    } else {
        ticks.div_ceil(TICKS_PER_US)
    };
    let duration = e.end.0.saturating_sub(e.start.0).max(0).unsigned_abs();
    let either = |on: bool, yes: &str, no: &str| Param::Text(if on { yes } else { no }.to_owned());
    let m = Message::new(&rule.def, rule.severity, Family::Video, rule.sub).frame(e.first_idx);
    rule.def.params.iter().fold(m, |m, &name| {
        let value = match name {
            "threshold" => Param::UInt(threshold_ms.into()),
            "worst" => Param::UInt(us / 1000),
            "frac" => Param::Text(format!("{:03}", us % 1000)),
            "picture" => Param::UInt(e.worst_idx.into()),
            "count" => Param::UInt(e.count),
            "duration" => Param::UInt(duration / (TICKS_PER_US * 1000)),
            "clause" => Param::Text(rule.clause.to_owned()),
            "change" => either(e.worst == 0, "same", "back"),
            "place" => either(e.worst == 0, "start", "break"),
            "side" => either(e.worst > 0, "late", "early"),
            _ => unreachable!("paramètre {name} d'une règle de ce module"),
        };
        m.param(name, value)
    })
}
