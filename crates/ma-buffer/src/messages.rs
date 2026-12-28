//! Règles des buffers et du HRD, et leurs messages (identifiants Fluent, jamais de phrase), famille
//! [`Family::Video`], sous-famille « buffer », ou « timing » pour les instants du HRD (`tim-hrd-*`).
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

use crate::wire::Wire;
use crate::{Assumptions, CpbParams, DpbClock, NoModel, TstdParams, VbvParams};

const TICKS_PER_US: u64 = TICKS_PER_SECOND.unsigned_abs() / 1_000_000;
const TICKS_PER_90K: u64 = TICKS_PER_SECOND.unsigned_abs() / 90_000;

const MANAGEMENT: Clause = Clause::PerCodec {
    mpeg2: "H.222.0 §2.4.2.7",
    h264: "H.222.0 §2.14.3.1",
    hevc: "H.222.0 §2.17.2",
};

/// DPB sans instants : l'ordre de sortie seul.
const OUTPUT_ORDER: Clause = Clause::PerCodec {
    mpeg2: "",
    h264: "H.264 §C.4",
    hevc: "H.265 §C.5",
};

const HRD_TESTS: Clause = Clause::PerCodec {
    mpeg2: "",
    h264: "H.264 §C.3",
    hevc: "H.265 §C.4",
};

const VBV: Clause = Clause::Any("H.262 annexe C");

macro_rules! rule {
    ($(#[$doc:meta])* $name:ident, $id:literal, $params:expr, $severity:ident, $clause:expr,
     $worst:ident) => {
        rule!($(#[$doc])* $name, $id, "buffer", $params, $severity, $clause, $worst);
    };
    ($(#[$doc:meta])* $name:ident, $id:literal, $sub:literal, $params:expr, $severity:ident,
     $clause:expr, $worst:ident) => {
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
    /// Un contrôle ne juge pas une image, ou s'arrête un temps ; `reason` : code de [`Reason`]. Message :
    /// [`unjudged`].
    UNJUDGED, "buf-unjudged", ["reason"], Info, Clause::None, First
);

rule!(
    /// Valeur : bits dans le CPB juste avant un retrait, arrondis vers le haut. Image : celle qui en sort.
    CPB_OVERFLOW, "buf-cpb-overflow",
    ["hrd", "index", "worst", "size", "picture", "count", "duration", "clause"],
    Error, HRD_TESTS, Highest
);
rule!(
    /// Hors faible délai : le dernier bit de l'image entre dans le CPB après son retrait nominal. Valeur :
    /// ce retard, en ticks.
    CPB_UNDERFLOW, "buf-cpb-underflow",
    ["hrd", "index", "worst", "frac", "picture", "count", "duration", "clause"],
    Error, HRD_TESTS, Highest
);
rule!(
    /// `initial_cpb_removal_delay` hors de C-15 et C-16 (H.265 : C-18 et C-19). Valeur, en périodes de
    /// 90 kHz : de combien il dépasse (positive), ou manque à débit constant (négative).
    CPB_INITIAL_DELAY, "buf-cpb-initial-delay",
    ["hrd", "index", "side", "worst", "frac", "picture", "count", "duration", "clause"],
    Error, HRD_TESTS, Farthest
);
rule!(
    /// `initial_cpb_removal_delay` nul, ou plus long que la durée du CPB au débit déclaré. Valeur : ce
    /// délai, en périodes de 90 kHz.
    CPB_INITIAL_RANGE, "buf-cpb-initial-range",
    ["hrd", "index", "kind", "worst", "frac", "max", "max_frac", "picture", "count", "duration", "clause"],
    Error, Clause::PerCodec { mpeg2: "", h264: "H.264 §D.2.2", hevc: "H.265 §D.3.2" }, Highest
);
rule!(
    /// [`CPB_INITIAL_RANGE`] pour les délais alternatifs d'HEVC (`initial_alt_cpb_removal_delay`).
    CPB_ALT_RANGE, "buf-cpb-initial-alt-range",
    ["hrd", "index", "kind", "worst", "frac", "max", "max_frac", "picture", "count", "duration", "clause"],
    Error, Clause::PerCodec { mpeg2: "", h264: "", hevc: "H.265 §D.3.2" }, Highest
);
rule!(
    /// Le DTS ne désigne pas le retrait nominal du CPB. Valeur : écart, en ticks ; positive s'il est trop
    /// tardif.
    HRD_DTS, "tim-hrd-dts", "timing",
    ["found", "found_frac", "expected", "expected_frac", "worst", "frac", "side", "picture", "count",
     "duration", "clause"],
    Error, Clause::Any("H.222.0 §2.4.3.7"), Farthest
);
rule!(
    /// Le PTS ne désigne pas la sortie nominale du DPB. Valeur : comme [`HRD_DTS`].
    HRD_PTS, "tim-hrd-pts", "timing",
    ["found", "found_frac", "expected", "expected_frac", "worst", "frac", "side", "picture", "count",
     "duration", "clause"],
    Error, Clause::Any("H.222.0 §2.4.3.7"), Farthest
);
rule!(
    /// Cadence fixe déclarée : l'image sort trop tôt ou trop tard après la précédente. Valeur : écart, en
    /// ticks ; positive si elle sort trop tard.
    HRD_OUTPUT, "tim-hrd-output", "timing",
    ["side", "worst", "frac", "picture", "count", "duration", "clause"],
    Error, Clause::PerCodec { mpeg2: "", h264: "H.264 §E.2.1", hevc: "H.265 §E.3.2" }, Farthest
);
rule!(
    /// CPB estimé vide avant la fin de l'image : une information, car rien n'est déclaré. Valeur : retard
    /// du dernier bit, en ticks.
    ESTIMATED_UNDERFLOW, "buf-estimated-underflow",
    ["source", "rate", "size", "worst", "frac", "picture", "count", "duration"],
    Info, Clause::None, Highest
);
rule!(
    /// Aucun HRD déclaré : il n'y a pas de CPB à simuler. Message : [`no_hrd`].
    NO_HRD, "buf-no-hrd", [], Info, Clause::None, First
);
rule!(
    /// HRD déclaré, mais sans les SEI que la norme demande avec lui. Message : [`no_hrd`]. Une
    /// information : la norme admet aussi de les transmettre autrement.
    HRD_NO_SEI, "buf-hrd-no-sei", ["clause"], Info,
    Clause::PerCodec { mpeg2: "", h264: "H.264 §D.2.2 et §D.2.3", hevc: "H.265 §D.3.2 et §D.3.3" }, First
);

rule!(
    /// Valeur : images que le DPB doit garder, avec l'image courante.
    DPB_OVERFLOW, "buf-dpb-overflow",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, HRD_TESTS, Highest
);
rule!(
    /// Valeur : bits dans le VBV juste avant un retrait, arrondis vers le haut ; en faible délai, bits
    /// d'une image plus grosse que le buffer.
    VBV_OVERFLOW, "buf-vbv-overflow",
    ["worst", "size", "picture", "count", "duration", "clause"],
    Error, VBV, Highest
);
rule!(
    /// Hors faible délai : l'image n'est pas entière à son retrait. Valeur : ce qu'il manque pour cela, en
    /// ticks.
    VBV_UNDERFLOW, "buf-vbv-underflow",
    ["worst", "frac", "picture", "count", "duration", "clause"],
    Error, VBV, Highest
);
rule!(
    /// Les `vbv_delay` de deux images demandent un débit plus grand que celui de la séquence. Valeur : ce
    /// débit, en bits par seconde, vers le haut.
    VBV_RATE, "buf-vbv-rate",
    ["worst", "limit", "picture", "count", "duration", "clause"],
    Error, VBV, Highest
);

/// Règles levées par [`crate::Vbv`].
pub static VBV_RULES: [&EpisodeRule; 3] = [&VBV_OVERFLOW, &VBV_UNDERFLOW, &VBV_RATE];

/// Règles levées par [`crate::Cpb`].
pub static CPB_RULES: [&EpisodeRule; 5] = [
    &CPB_OVERFLOW,
    &CPB_UNDERFLOW,
    &CPB_INITIAL_DELAY,
    &CPB_INITIAL_RANGE,
    &CPB_ALT_RANGE,
];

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

/// Toutes les règles de ce module.
pub fn all_rules() -> impl Iterator<Item = &'static EpisodeRule> {
    let own = [
        &HRD_DTS,
        &HRD_PTS,
        &HRD_OUTPUT,
        &ESTIMATED_UNDERFLOW,
        &DPB_OVERFLOW,
        &UNJUDGED,
        &NO_HRD,
        &HRD_NO_SEI,
    ];
    let lists = [&RULES[..], &CPB_RULES, &VBV_RULES];
    lists.into_iter().flatten().copied().chain(own)
}

/// Millisecondes entières, et microsecondes restantes en trois chiffres. Arrondi vers le haut : un
/// dépassement ne s'affiche jamais égal à sa limite.
fn millis(ticks: u64) -> (u64, String) {
    let us = ticks.div_ceil(TICKS_PER_US);
    (us / 1000, format!("{:03}", us % 1000))
}

/// Message de l'épisode `e`, placé sur sa première image. `own` : paramètres propres au modèle.
fn build(e: &Episode, codec: Codec, own: impl Fn(&str) -> Option<Param>) -> Message {
    let rule = e.rule;
    let late = millis(e.worst.unsigned_abs());
    let duration = e.end.0.saturating_sub(e.start.0).max(0).unsigned_abs();
    let m = Message::new(&rule.def, rule.severity, Family::Video, rule.sub).frame(e.first_idx);
    rule.def.params.iter().fold(m, |m, &name| {
        let value = own(name).unwrap_or_else(|| match name {
            "worst" => Param::UInt(late.0),
            "frac" => Param::Text(late.1.clone()),
            "side" => Param::Text(if e.worst < 0 { "early" } else { "late" }.to_owned()),
            "picture" => Param::UInt(e.worst_idx.into()),
            "count" => Param::UInt(e.count),
            "duration" => Param::UInt(duration / (TICKS_PER_US * 1000)),
            "clause" => Param::Text(rule.clause.of(codec).to_owned()),
            _ => unreachable!("paramètre {name} d'une règle de ce module"),
        });
        m.param(name, value)
    })
}

/// Message d'un épisode d'une règle de [`RULES`]. `p` : paramètres du modèle ; `codec` : celui de la
/// vidéo, pour la clause.
#[must_use]
pub fn message(e: &Episode, p: &TstdParams, codec: Codec) -> Message {
    let size = match e.rule.def.id {
        "buf-tb-overflow" => p.tb_bytes.into(),
        "buf-mb-overflow" => p.mb_bytes,
        _ => p.eb_bytes,
    };
    let in_bytes = e.rule.def.params.contains(&"size");
    build(e, codec, |name| match name {
        "worst" if in_bytes => Some(Param::UInt(e.worst.unsigned_abs())),
        "size" => Some(Param::UInt(size)),
        "limit" => Some(Param::UInt(
            p.max_delay.unsigned_abs() / TICKS_PER_SECOND.unsigned_abs(),
        )),
        _ => None,
    })
}

/// Message d'un épisode d'une règle de [`CPB_RULES`], pour le test de paramètres `p`. Débordement :
/// `worst` et `size` en bits.
#[must_use]
pub fn cpb_message(e: &Episode, p: &CpbParams, codec: Codec) -> Message {
    let id = e.rule.def.id;
    let in_90k = id.starts_with("buf-cpb-initial");
    let own = if in_90k {
        millis(e.worst.unsigned_abs().saturating_mul(TICKS_PER_90K))
    } else {
        millis(e.worst.unsigned_abs())
    };
    // Durée du CPB, vers le bas : le délai montré dépasse toujours cette limite.
    let full = u128::from(p.rate.cpb_size) * 1_000_000 / u128::from(p.rate.bit_rate.max(1));
    let full = u64::try_from(full).unwrap_or(u64::MAX);
    let text = |t: &str| Some(Param::Text(t.to_owned()));
    build(e, codec, |name| match name {
        "hrd" => text(if p.test.nal { "nal" } else { "vcl" }),
        "index" => Some(Param::UInt(p.test.index.into())),
        "size" => Some(Param::UInt(p.rate.cpb_size)),
        "worst" if id == "buf-cpb-overflow" => Some(Param::UInt(e.worst.unsigned_abs())),
        "worst" => Some(Param::UInt(own.0)),
        "frac" => Some(Param::Text(own.1.clone())),
        "side" => text(if e.worst < 0 { "short" } else { "long" }),
        "kind" => text(if e.worst == 0 { "zero" } else { "long" }),
        "max" => Some(Param::UInt(full / 1000)),
        "max_frac" => Some(Param::Text(format!("{:03}", full % 1000))),
        _ => None,
    })
}

/// Message d'un épisode de [`HRD_DTS`] ou de [`HRD_PTS`]. `found` : cet horodatage, déroulé, pour l'image
/// `e.worst_idx`, en ticks de 27 MHz. Instants en secondes, avec six décimales.
#[must_use]
pub fn stamp_message(e: &Episode, found: i64, codec: Codec) -> Message {
    let of = |t: i64| {
        let us = t.max(0).unsigned_abs() / TICKS_PER_US;
        (us / 1_000_000, format!("{:06}", us % 1_000_000))
    };
    let (found, expected) = (of(found), of(found.saturating_sub(e.worst)));
    build(e, codec, |name| match name {
        "found" => Some(Param::UInt(found.0)),
        "found_frac" => Some(Param::Text(found.1.clone())),
        "expected" => Some(Param::UInt(expected.0)),
        "expected_frac" => Some(Param::Text(expected.1.clone())),
        _ => None,
    })
}

/// Message d'un épisode de [`HRD_OUTPUT`].
#[must_use]
pub fn output_message(e: &Episode, codec: Codec) -> Message {
    build(e, codec, |_| None)
}

/// Message d'un épisode de [`ESTIMATED_UNDERFLOW`], avec ses hypothèses : `rate` en bits par seconde,
/// `size` en bits.
#[must_use]
pub fn estimated_message(e: &Episode, a: &Assumptions, codec: Codec) -> Message {
    build(e, codec, |name| match name {
        "source" => Some(Param::Text(
            if a.declared { "declared" } else { "level" }.to_owned(),
        )),
        "rate" => Some(Param::UInt(a.rate)),
        "size" => Some(Param::UInt(a.size)),
        _ => None,
    })
}

/// Message d'un épisode de [`DPB_OVERFLOW`], pour un DPB de `size` images suivi à l'horloge `clock`.
#[must_use]
pub fn dpb_message(e: &Episode, size: u32, codec: Codec, clock: DpbClock) -> Message {
    build(e, codec, |name| match name {
        "worst" => Some(Param::UInt(e.worst.unsigned_abs())),
        "size" => Some(Param::UInt(size.max(1).into())),
        "clause" => {
            let clause = match clock {
                DpbClock::Hrd => e.rule.clause,
                DpbClock::Stamps => MANAGEMENT,
                DpbClock::Order => OUTPUT_ORDER,
            };
            Some(Param::Text(clause.of(codec).to_owned()))
        }
        _ => None,
    })
}

/// Message d'un épisode d'une règle de [`VBV_RULES`] ; tailles en bits, débits en bits par seconde.
#[must_use]
pub fn vbv_message(e: &Episode, p: &VbvParams) -> Message {
    let raw = e.rule.def.id != "buf-vbv-underflow";
    build(e, Codec::Mpeg2, |name| match name {
        "worst" if raw => Some(Param::UInt(e.worst.unsigned_abs())),
        "size" => Some(Param::UInt(p.size_bits)),
        "limit" => Some(Param::UInt(p.rate)),
        _ => None,
    })
}

/// Ce qui manque pour simuler le CPB déclaré.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissingHrd {
    /// Aucun HRD dans les jeux de paramètres.
    Hrd,
    /// Un HRD, mais aucune SEI `buffering_period` ou `pic_timing`.
    Sei,
}

/// Le CPB déclaré est sans objet. Une SEI illisible ou un jeu de paramètres perdu n'en sont pas :
/// [`unjudged`].
#[must_use]
pub fn no_hrd(missing: MissingHrd, codec: Codec) -> Message {
    let rule = match missing {
        MissingHrd::Hrd => &NO_HRD,
        MissingHrd::Sei => &HRD_NO_SEI,
    };
    let m = Message::new(&rule.def, rule.severity, Family::Video, rule.sub);
    match missing {
        MissingHrd::Hrd => m,
        MissingHrd::Sei => m.param("clause", Param::Text(rule.clause.of(codec).to_owned())),
    }
}

/// Pourquoi un contrôle ne juge pas : cause d'un modèle, modèle impossible, ou limite de l'analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    Why(UnjudgedWhy),
    Model(NoModel),
    /// Contenu chiffré : ni en-têtes, ni délais.
    Encrypted,
    /// Profil hors des tableaux de limites.
    UnknownProfile,
    /// MPEG-1 : son buffer n'est pas simulé.
    Mpeg1,
    /// Peut-être une image fixe, admise 60 s dans les buffers, sans que la PMT le dise.
    MaybeStill,
}

impl From<UnjudgedWhy> for Reason {
    fn from(why: UnjudgedWhy) -> Reason {
        Reason::Why(why)
    }
}

impl From<NoModel> for Reason {
    fn from(why: NoModel) -> Reason {
        Reason::Model(why)
    }
}

impl Reason {
    /// Code rangé en base et donné à `buf-unjudged` ; un texte par code, dans chaque langue.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Reason::Why(why) => why.code(),
            Reason::Model(NoModel::LevelLimit) => "level-limit",
            Reason::Model(NoModel::NothingDeclared) => "nothing-declared",
            Reason::Model(NoModel::RateTooHigh) => "rate-too-high",
            Reason::Model(NoModel::BufferTooLarge) => "buffer-too-large",
            Reason::Model(NoModel::UnknownSchedule) => "unknown-schedule",
            Reason::Model(NoModel::SeveralCpbs) => "several-cpbs",
            Reason::Model(NoModel::NoClock) => "no-clock",
            Reason::Model(NoModel::Extreme) => "extreme",
            Reason::Model(NoModel::UnknownLevel) => "unknown-level",
            Reason::Model(NoModel::DpbTooLarge) => "dpb-too-large",
            Reason::Model(NoModel::UnknownRate) => "no-rate",
            Reason::Encrypted => "encrypted",
            Reason::UnknownProfile => "unknown-profile",
            Reason::Mpeg1 => "mpeg1",
            Reason::MaybeStill => "maybe-still",
        }
    }

    /// Bord normal d'une capture ([`UnjudgedWhy::is_edge`]).
    #[must_use]
    pub const fn is_edge(self) -> bool {
        matches!(self, Reason::Why(why) if why.is_edge())
    }

    /// Contrôle sans objet ([`UnjudgedWhy::is_exempt`]).
    #[must_use]
    pub const fn is_exempt(self) -> bool {
        matches!(self, Reason::Why(why) if why.is_exempt())
    }
}

/// Message d'un contrôle qui ne juge pas ([`crate::Sink::unjudged`]), placé sur sa première image.
#[must_use]
pub fn unjudged(why: impl Into<Reason>, decode_idx: u32) -> Message {
    Message::new(
        &UNJUDGED.def,
        UNJUDGED.severity,
        Family::Video,
        UNJUDGED.sub,
    )
    .frame(decode_idx)
    .param("reason", Param::Text(why.into().code().to_owned()))
}

/// Toutes les causes hors de [`UnjudgedWhy`], au rang qu'elles ont dans un état.
pub const OTHERS: [Reason; 15] = [
    Reason::Model(NoModel::LevelLimit),
    Reason::Model(NoModel::NothingDeclared),
    Reason::Model(NoModel::RateTooHigh),
    Reason::Model(NoModel::BufferTooLarge),
    Reason::Model(NoModel::UnknownSchedule),
    Reason::Model(NoModel::SeveralCpbs),
    Reason::Model(NoModel::NoClock),
    Reason::Model(NoModel::Extreme),
    Reason::Model(NoModel::UnknownLevel),
    Reason::Model(NoModel::DpbTooLarge),
    Reason::Model(NoModel::UnknownRate),
    Reason::Encrypted,
    Reason::UnknownProfile,
    Reason::Mpeg1,
    Reason::MaybeStill,
];

impl Wire for Reason {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Reason::Why(why) => Some(*why).put(out),
            other => {
                None::<UnjudgedWhy>.put(out);
                let at = OTHERS.iter().position(|o| o == other);
                debug_assert!(at.is_some(), "cause absente d'OTHERS");
                u8::try_from(at.unwrap_or(0)).unwrap_or(0).put(out);
            }
        }
    }

    fn get(from: &mut &[u8]) -> Option<Reason> {
        match Option::<UnjudgedWhy>::get(from)? {
            Some(why) => Some(Reason::Why(why)),
            None => OTHERS.get(usize::from(u8::get(from)?)).copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_survives_a_state() {
        let whys = UnjudgedWhy::ALL.iter().map(|&w| Reason::Why(w));
        for r in whys.chain(OTHERS) {
            let mut bytes = Vec::new();
            r.put(&mut bytes);
            let mut from = &bytes[..];
            assert_eq!(Reason::get(&mut from), Some(r));
            assert_eq!(from, [0_u8; 0]);
        }
    }
}
