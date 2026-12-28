//! Règles des buffers et leurs messages (identifiants Fluent, jamais de phrase), famille
//! [`Family::Video`], sous-famille « buffer ».
//!
//! Paramètres communs : `worst`, la pire valeur, en octets pour un débordement ou une image trop
//! grosse, sinon en millisecondes entières, avec ses microsecondes restantes dans `frac` (texte de
//! trois chiffres) ; `size`, la taille du buffer en octets ; `limit`, le délai permis en secondes ;
//! `picture`, l'image de la pire valeur (ordre de décodage, à partir de 0) ; `count`, le nombre
//! d'images ; `duration`, la durée de l'épisode en millisecondes.

use ma_core::{
    Clause, Codec, Episode, EpisodeRule, Family, Message, MsgDef, Param, Severity,
    TICKS_PER_SECOND, UnjudgedWhy, Worst,
};

use crate::TstdParams;

const TICKS_PER_US: u64 = TICKS_PER_SECOND.unsigned_abs() / 1_000_000;

const MANAGEMENT: Clause = Clause::PerCodec {
    mpeg2: "H.222.0 §2.4.2.7",
    h264: "H.222.0 §2.14.3.1",
    hevc: "H.222.0 §2.17.2",
};

macro_rules! rule {
    ($(#[$doc:meta])* $name:ident, $id:literal, $params:expr, $severity:ident, $clause:expr,
     $worst:ident) => {
        $(#[$doc])*
        pub static $name: EpisodeRule = EpisodeRule {
            def: MsgDef { id: $id, params: &$params },
            hint: concat!($id, "-hint"),
            severity: Severity::$severity,
            sub: "buffer",
            clause: $clause,
            worst: Worst::$worst,
        };
    };
}

rule!(
    /// Valeur : octets dans TB.
    TB_OVERFLOW, "buf-tb-overflow",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Valeur : octets dans MB, en-têtes PES compris.
    MB_OVERFLOW, "buf-mb-overflow",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Méthodes HRD et `vbv_delay` seulement : par fuite, EB plein retient les données dans MB.
    /// Valeur : octets dans EB. Image : celle qui en sort ensuite.
    EB_OVERFLOW, "buf-eb-overflow",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Image reçue à temps, mais dont le dernier octet entre dans EB après l'instant de décodage.
    /// Valeur : ce retard, en ticks.
    EB_UNDERFLOW, "buf-eb-underflow",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Méthodes HRD et `vbv_delay` seulement : un octet doit entrer dans EB alors qu'il n'est pas encore
    /// dans MB, sans que l'image manque son décodage. Valeur : le plus grand retard, en ticks.
    MB_UNDERFLOW, "buf-mb-underflow",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, Clause::PerCodec {
        mpeg2: "H.222.0 §2.4.2.7",
        h264: "H.222.0 §2.6.67",
        hevc: "H.222.0 §2.6.98",
    }, Highest
);
rule!(
    /// TB jamais vide pendant plus d'une seconde. Valeur : durée, en ticks.
    TB_NOT_EMPTY, "buf-tb-not-empty",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// MPEG-2 par fuite : MB jamais vide pendant plus d'une seconde. Valeur : durée, en ticks.
    MB_NOT_EMPTY, "buf-mb-not-empty",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Valeur : durée entre l'arrivée du premier octet de l'image et son décodage, en ticks.
    DELAY, "buf-delay",
    ["worst", "frac", "limit", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Valeur : octets de l'image.
    AU_TOO_LARGE, "buf-au-too-large",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, MANAGEMENT, Highest
);
rule!(
    /// Rien n'est jugé pour un temps ; `reason` : code de [`UnjudgedWhy`]. Message : [`unjudged`].
    UNJUDGED, "buf-unjudged", ["reason"], Info, Clause::None, First
);

/// Règles levées par [`crate::Tstd`].
pub static RULES: [&EpisodeRule; 9] = [
    &TB_OVERFLOW,
    &MB_OVERFLOW,
    &EB_OVERFLOW,
    &EB_UNDERFLOW,
    &MB_UNDERFLOW,
    &TB_NOT_EMPTY,
    &MB_NOT_EMPTY,
    &DELAY,
    &AU_TOO_LARGE,
];

/// Message d'un épisode d'une règle de [`RULES`], placé sur sa première image. `p` : paramètres du
/// modèle ; `codec` : celui de la vidéo, pour la clause.
#[must_use]
pub fn message(e: &Episode, p: &TstdParams, codec: Codec) -> Message {
    let rule = e.rule;
    let worst = e.worst.unsigned_abs();
    // Arrondi vers le haut : un dépassement ne s'affiche jamais égal à sa limite.
    let us = worst.div_ceil(TICKS_PER_US);
    let size = match rule.def.id {
        "buf-tb-overflow" => p.tb_bytes.into(),
        "buf-mb-overflow" => p.mb_bytes,
        _ => p.eb_bytes,
    };
    let in_bytes = rule.def.params.contains(&"size");
    let duration = e.end.0.saturating_sub(e.start.0).max(0).unsigned_abs();
    let m = Message::new(&rule.def, rule.severity, Family::Video, rule.sub).frame(e.first_idx);
    rule.def.params.iter().fold(m, |m, &name| {
        let value = match name {
            "worst" => Param::UInt(if in_bytes { worst } else { us / 1000 }),
            "frac" => Param::Text(format!("{:03}", us % 1000)),
            "size" => Param::UInt(size),
            "limit" => Param::UInt(p.max_delay.unsigned_abs() / TICKS_PER_SECOND.unsigned_abs()),
            "picture" => Param::UInt(e.worst_idx.into()),
            "count" => Param::UInt(e.count),
            "duration" => Param::UInt(duration / (TICKS_PER_US * 1000)),
            "clause" => Param::Text(rule.clause.of(codec).to_owned()),
            _ => unreachable!("paramètre {name} d'une règle de ce module"),
        };
        m.param(name, value)
    })
}

/// Message d'un arrêt du jugement ([`crate::Sink::unjudged`]), placé sur l'image où il commence.
#[must_use]
pub fn unjudged(why: UnjudgedWhy, decode_idx: u32) -> Message {
    Message::new(
        &UNJUDGED.def,
        UNJUDGED.severity,
        Family::Video,
        UNJUDGED.sub,
    )
    .frame(decode_idx)
    .param("reason", Param::Text(why.code().to_owned()))
}
