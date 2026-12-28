//! Interprétations des valeurs lues : noms normatifs (`Interp::Name`), messages communs de
//! `ma-bits` (rapport, fréquence, réservé) et messages propres (`picture_structure`).

pub use ma_bits::labels::video_format;
use ma_bits::labels::{delay, msg};
use ma_bits::rules::{RATE, RATIO, RESERVED};
use ma_core::{Interp, MsgDef};

fn reserved() -> Interp {
    msg(RESERVED, [0, 0])
}

/// `picture_structure` = 1 (table 6-14).
pub const TOP_FIELD: MsgDef = MsgDef {
    id: "syn-mpeg2-top-field",
    params: &[],
};
/// `picture_structure` = 2.
pub const BOTTOM_FIELD: MsgDef = MsgDef {
    id: "syn-mpeg2-bottom-field",
    params: &[],
};
/// `picture_structure` = 3.
pub const FRAME_PICTURE: MsgDef = MsgDef {
    id: "syn-mpeg2-frame-picture",
    params: &[],
};

/// `vbv_delay` = 0xFFFF : aucun délai donné, le VBV se remplit selon H.262 §C.3.2.
pub const VBV_DELAY_NONE: MsgDef = MsgDef {
    id: "syn-mpeg2-vbv-delay-none",
    params: &[],
};

/// Rapport d'`aspect_ratio_information` (table 6-3) : 1 ⇒ rapport d'échantillon 1:1 ; 2 à 4 ⇒
/// rapport d'affichage.
#[must_use]
pub fn aspect_ratio(code: u8) -> Option<(u32, u32)> {
    match code {
        1 => Some((1, 1)),
        2 => Some((4, 3)),
        3 => Some((16, 9)),
        4 => Some((221, 100)),
        _ => None,
    }
}

/// `aspect_ratio_information` : rapport (`syn-ratio`) ou réservé.
pub fn aspect_ratio_interp(code: u8) -> Interp {
    aspect_ratio(code).map_or_else(reserved, |(n, d)| msg(RATIO, [i64::from(n), i64::from(d)]))
}

/// Fréquence d'images de `frame_rate_code` (table 6-4).
#[must_use]
pub fn frame_rate(code: u8) -> Option<(u32, u32)> {
    match code {
        1 => Some((24000, 1001)),
        2 => Some((24, 1)),
        3 => Some((25, 1)),
        4 => Some((30000, 1001)),
        5 => Some((30, 1)),
        6 => Some((50, 1)),
        7 => Some((60000, 1001)),
        8 => Some((60, 1)),
        _ => None,
    }
}

/// `frame_rate_code` : fréquence (`syn-rate`) ou réservé.
pub fn frame_rate_interp(code: u8) -> Interp {
    frame_rate(code).map_or_else(reserved, |(n, d)| msg(RATE, [i64::from(n), i64::from(d)]))
}

/// Profil et niveau de `profile_and_level_indication` (§8, tables 8-2, 8-3 et 8-6 ; niveau `HighP`
/// de l'amendement 3 de 2009, défini pour le seul profil Main), sous la
/// forme « profil@niveau » ; `None` si le profil ou le niveau est réservé.
#[must_use]
pub fn profile_and_level(v: u8) -> Option<&'static str> {
    // Profils 1 à 5 (High, Spatially Scalable, SNR Scalable, Main, Simple) × niveaux 4, 6, 8,
    // 10 (High, High 1440, Main, Low).
    const TABLE: [[&str; 4]; 5] = [
        ["High@High", "High@High 1440", "High@Main", "High@Low"],
        [
            "Spatially Scalable@High",
            "Spatially Scalable@High 1440",
            "Spatially Scalable@Main",
            "Spatially Scalable@Low",
        ],
        [
            "SNR Scalable@High",
            "SNR Scalable@High 1440",
            "SNR Scalable@Main",
            "SNR Scalable@Low",
        ],
        ["Main@High", "Main@High 1440", "Main@Main", "Main@Low"],
        [
            "Simple@High",
            "Simple@High 1440",
            "Simple@Main",
            "Simple@Low",
        ],
    ];
    if v == 0x42 {
        return Some("Main@HighP");
    }
    if v & 0x80 != 0 {
        // Échappement (table 8-6) : 4:2:2 et multivue.
        return match v {
            0x82 => Some("4:2:2@High"),
            0x85 => Some("4:2:2@Main"),
            0x8A => Some("Multi-view@High"),
            0x8B => Some("Multi-view@High 1440"),
            0x8D => Some("Multi-view@Main"),
            0x8E => Some("Multi-view@Low"),
            _ => None,
        };
    }
    let profile = usize::from((v >> 4) & 0x7);
    let level = match v & 0x0F {
        4 => 0,
        6 => 1,
        8 => 2,
        10 => 3,
        _ => return None,
    };
    TABLE.get(profile.checked_sub(1)?)?.get(level).copied()
}

/// `profile_and_level_indication` : nom « profil@niveau » ou réservé.
pub fn profile_and_level_interp(v: u8) -> Interp {
    profile_and_level(v).map_or_else(reserved, Interp::Name)
}

/// `chroma_format` (table 6-5).
pub fn chroma_format(v: u8) -> Interp {
    match v {
        1 => Interp::Name("4:2:0"),
        2 => Interp::Name("4:2:2"),
        3 => Interp::Name("4:4:4"),
        _ => reserved(),
    }
}

/// `picture_coding_type` (table 6-12).
pub fn picture_coding_type(v: u8) -> Interp {
    match v {
        1 => Interp::Name("I"),
        2 => Interp::Name("P"),
        3 => Interp::Name("B"),
        4 => Interp::Name("D"),
        _ => reserved(),
    }
}

/// `picture_structure` (table 6-14).
pub fn picture_structure(v: u8) -> Interp {
    match v {
        1 => msg(TOP_FIELD, [0, 0]),
        2 => msg(BOTTOM_FIELD, [0, 0]),
        3 => msg(FRAME_PICTURE, [0, 0]),
        _ => reserved(),
    }
}

/// `vbv_delay`, en périodes de l'horloge à 90 kHz (§6.3.9).
pub fn vbv_delay(v: u16) -> Option<Interp> {
    match v {
        u16::MAX => Some(msg(VBV_DELAY_NONE, [])),
        _ => delay(u64::from(v), 1, 90_000),
    }
}
