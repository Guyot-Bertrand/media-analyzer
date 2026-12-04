//! Interprétations des valeurs lues : noms normatifs (`Interp::Name`) et messages communs.

use ma_bits::rules::{LEVEL, RATIO, RESERVED, UNSPECIFIED};
use ma_core::{Interp, Label, MsgDef};

fn msg(def: MsgDef, args: [i64; 2]) -> Interp {
    Interp::Msg(Label { id: def.id, args })
}

/// `nal_unit_type` (table 7-1) : nom de la table, `syn-reserved` pour les types réservés,
/// `syn-unspecified` pour 48 à 63.
#[must_use]
pub fn nal_unit_type(t: u8) -> Interp {
    const NAMES: [&str; 10] = [
        "TRAIL_N", "TRAIL_R", "TSA_N", "TSA_R", "STSA_N", "STSA_R", "RADL_N", "RADL_R", "RASL_N",
        "RASL_R",
    ];
    let name = match t {
        0..=9 => NAMES[usize::from(t)],
        16 => "BLA_W_LP",
        17 => "BLA_W_RADL",
        18 => "BLA_N_LP",
        19 => "IDR_W_RADL",
        20 => "IDR_N_LP",
        21 => "CRA_NUT",
        32 => "VPS_NUT",
        33 => "SPS_NUT",
        34 => "PPS_NUT",
        35 => "AUD_NUT",
        36 => "EOS_NUT",
        37 => "EOB_NUT",
        38 => "FD_NUT",
        39 => "PREFIX_SEI_NUT",
        40 => "SUFFIX_SEI_NUT",
        10..=15 | 22..=31 | 41..=47 => return msg(RESERVED, [0, 0]),
        _ => return msg(UNSPECIFIED, [0, 0]),
    };
    Interp::Name(name)
}

/// Drapeaux de contrainte des profils d'extension de plage (§A.3.5, table A.2), dans l'ordre
/// de la syntaxe : `max_12bit`, `max_10bit`, `max_8bit`, `max_422chroma`, `max_420chroma`,
/// `max_monochrome`, `intra`, `one_picture_only` (bit de poids fort en premier, 8 bits), puis
/// `lower_bit_rate` à part.
const RANGE_PROFILES: [(u8, &str); 21] = [
    (0b1111_1100, "Monochrome"),
    (0b1101_1100, "Monochrome 10"),
    (0b1001_1100, "Monochrome 12"),
    (0b0001_1100, "Monochrome 16"),
    (0b1001_1000, "Main 12"),
    (0b1101_0000, "Main 4:2:2 10"),
    (0b1001_0000, "Main 4:2:2 12"),
    (0b1110_0000, "Main 4:4:4"),
    (0b1100_0000, "Main 4:4:4 10"),
    (0b1000_0000, "Main 4:4:4 12"),
    (0b1111_1010, "Main Intra"),
    (0b1101_1010, "Main 10 Intra"),
    (0b1001_1010, "Main 12 Intra"),
    (0b1101_0010, "Main 4:2:2 10 Intra"),
    (0b1001_0010, "Main 4:2:2 12 Intra"),
    (0b1110_0010, "Main 4:4:4 Intra"),
    (0b1100_0010, "Main 4:4:4 10 Intra"),
    (0b1000_0010, "Main 4:4:4 12 Intra"),
    (0b0000_0010, "Main 4:4:4 16 Intra"),
    (0b1110_0011, "Main 4:4:4 Still Picture"),
    (0b0000_0011, "Main 4:4:4 16 Still Picture"),
];

/// Profil (annexe A) d'après `general_profile_idc` ; pour les extensions de plage (4), le
/// profil de la table A.2 que désignent les drapeaux de contrainte (`constraints` : les 8
/// drapeaux de `RANGE_PROFILES`, `lower_bit_rate` à part ; un profil non intra exige
/// `lower_bit_rate`). `None` : profil inconnu.
#[must_use]
pub fn profile(profile_idc: u8, constraints: u8, lower_bit_rate: bool) -> Option<Interp> {
    let name = match profile_idc {
        1 => "Main",
        2 => "Main 10",
        3 => "Main Still Picture",
        4 => RANGE_PROFILES
            .iter()
            .find(|(f, _)| *f == constraints && (lower_bit_rate || f & 0b10 != 0))
            .map_or("Range Extensions", |(_, n)| n),
        5 => "High Throughput",
        6 => "Multiview Main",
        7 => "Scalable Main",
        8 => "3D Main",
        9 => "Screen-Extended",
        10 => "Scalable Range Extensions",
        11 => "High Throughput Screen-Extended",
        _ => return None,
    };
    Some(Interp::Name(name))
}

/// `general_tier_flag` (§A.4.1).
#[must_use]
pub fn tier(high: bool) -> Interp {
    Interp::Name(if high { "High" } else { "Main" })
}

/// Niveau « major.minor » : `general_level_idc` = 30 × niveau (§A.4.1) ; 153 ⇒ 5.1.
#[must_use]
pub fn level(level_idc: u8) -> Interp {
    msg(
        LEVEL,
        [i64::from(level_idc / 30), i64::from(level_idc % 30 / 3)],
    )
}

/// `chroma_format_idc` (table 6-1) ; `None` au-delà de 3.
#[must_use]
pub fn chroma_format(idc: u32) -> Option<Interp> {
    let name = match idc {
        0 => "4:0:0",
        1 => "4:2:0",
        2 => "4:2:2",
        3 => "4:4:4",
        _ => return None,
    };
    Some(Interp::Name(name))
}

/// Rapport d'aspect d'échantillon de la table E-1 (1 à 16).
#[must_use]
pub fn sar_of(idc: u8) -> Option<(u32, u32)> {
    const TABLE: [(u32, u32); 16] = [
        (1, 1),
        (12, 11),
        (10, 11),
        (16, 11),
        (40, 33),
        (24, 11),
        (20, 11),
        (32, 11),
        (80, 33),
        (18, 11),
        (15, 11),
        (64, 33),
        (160, 99),
        (4, 3),
        (3, 2),
        (2, 1),
    ];
    TABLE.get(usize::from(idc).checked_sub(1)?).copied()
}

/// `aspect_ratio_idc` (table E-1).
#[must_use]
pub fn aspect_ratio(idc: u8) -> Interp {
    match (idc, sar_of(idc)) {
        (0, _) => msg(UNSPECIFIED, [0, 0]),
        (_, Some((n, d))) => msg(RATIO, [i64::from(n), i64::from(d)]),
        (255, None) => Interp::Name("EXTENDED_SAR"),
        _ => msg(RESERVED, [0, 0]),
    }
}

/// `slice_type` (table 7-7) : 0 B, 1 P, 2 I ; `None` au-delà.
#[must_use]
pub fn slice_type(t: u32) -> Option<Interp> {
    const NAMES: [&str; 3] = ["B", "P", "I"];
    NAMES.get(t as usize).map(|n| Interp::Name(n))
}

/// Nom du message SEI de type `t` (§7.3.5, annexe D et annexes F à I pour les types listés) ;
/// `None` pour un type non nommé ici.
#[must_use]
pub fn sei_payload_type(t: u32) -> Option<&'static str> {
    Some(match t {
        0 => "buffering_period",
        1 => "pic_timing",
        2 => "pan_scan_rect",
        3 => "filler_payload",
        4 => "user_data_registered_itu_t_t35",
        5 => "user_data_unregistered",
        6 => "recovery_point",
        9 => "scene_info",
        15 => "picture_snapshot",
        16 => "progressive_refinement_segment_start",
        17 => "progressive_refinement_segment_end",
        19 => "film_grain_characteristics",
        22 => "post_filter_hint",
        23 => "tone_mapping_info",
        45 => "frame_packing_arrangement",
        47 => "display_orientation",
        56 => "green_metadata",
        128 => "structure_of_pictures_info",
        129 => "active_parameter_sets",
        130 => "decoding_unit_info",
        131 => "temporal_sub_layer_zero_idx",
        132 => "decoded_picture_hash",
        133 => "scalable_nesting",
        134 => "region_refresh_info",
        135 => "no_display",
        136 => "time_code",
        137 => "mastering_display_colour_volume",
        138 => "segmented_rect_frame_packing_arrangement",
        139 => "temporal_motion_constrained_tile_sets",
        140 => "chroma_resampling_filter_hint",
        141 => "knee_function_info",
        142 => "colour_remapping_info",
        143 => "deinterlaced_field_identification",
        144 => "content_light_level_info",
        145 => "dependent_rap_indication",
        146 => "coded_region_completion",
        147 => "alternative_transfer_characteristics",
        148 => "ambient_viewing_environment",
        149 => "content_colour_volume",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(i: Option<Interp>) -> Option<&'static str> {
        match i? {
            Interp::Name(n) => Some(n),
            Interp::Msg(l) => Some(l.id),
        }
    }

    #[test]
    fn nal_unit_types_follow_table_7_1() {
        assert_eq!(nal_unit_type(19), Interp::Name("IDR_W_RADL"));
        assert_eq!(nal_unit_type(21), Interp::Name("CRA_NUT"));
        assert_eq!(nal_unit_type(0), Interp::Name("TRAIL_N"));
        assert_eq!(nal_unit_type(9), Interp::Name("RASL_R"));
        assert_eq!(nal_unit_type(32), Interp::Name("VPS_NUT"));
        assert_eq!(nal_unit_type(40), Interp::Name("SUFFIX_SEI_NUT"));
        for t in [10, 15, 22, 23, 31, 41, 47] {
            assert_eq!(name(Some(nal_unit_type(t))), Some("syn-reserved"), "{t}");
        }
        for t in [48, 63] {
            assert_eq!(name(Some(nal_unit_type(t))), Some("syn-unspecified"), "{t}");
        }
        let named = (0..64)
            .filter(|&t| matches!(nal_unit_type(t), Interp::Name(_)))
            .count();
        assert_eq!(named, 10 + 6 + 9);
    }

    #[test]
    fn profiles_of_table_a_2() {
        assert_eq!(name(profile(1, 0, false)), Some("Main"));
        assert_eq!(name(profile(2, 0, false)), Some("Main 10"));
        assert_eq!(name(profile(3, 0, false)), Some("Main Still Picture"));
        assert_eq!(name(profile(4, 0b1101_0000, true)), Some("Main 4:2:2 10"));
        assert_eq!(name(profile(4, 0b1110_0000, true)), Some("Main 4:4:4"));
        assert_eq!(name(profile(4, 0b1111_1100, true)), Some("Monochrome"));
        // Profil non intra sans lower_bit_rate : aucun profil de la table.
        assert_eq!(
            name(profile(4, 0b1110_0000, false)),
            Some("Range Extensions")
        );
        // Profil intra : lower_bit_rate indifférent.
        assert_eq!(name(profile(4, 0b1111_1010, false)), Some("Main Intra"));
        assert_eq!(
            name(profile(4, 0b0000_0011, true)),
            Some("Main 4:4:4 16 Still Picture")
        );
        assert_eq!(
            name(profile(4, 0b0101_0101, true)),
            Some("Range Extensions")
        );
        for p in 5..=11 {
            assert!(profile(p, 0, false).is_some(), "{p}");
        }
        assert_eq!(profile(0, 0, false), None);
        assert_eq!(profile(12, 0, false), None);
        assert_eq!(tier(false), Interp::Name("Main"));
        assert_eq!(tier(true), Interp::Name("High"));
    }

    #[test]
    fn levels_chroma_and_aspect() {
        let lvl = |l| match level(l) {
            Interp::Msg(m) => (m.id, m.args),
            Interp::Name(_) => unreachable!(),
        };
        assert_eq!(lvl(153), ("syn-level", [5, 1]));
        assert_eq!(lvl(120), ("syn-level", [4, 0]));
        assert_eq!(lvl(93), ("syn-level", [3, 1]));
        assert_eq!(lvl(30), ("syn-level", [1, 0]));
        assert_eq!(chroma_format(2), Some(Interp::Name("4:2:2")));
        assert_eq!(chroma_format(4), None);
        assert_eq!(name(Some(aspect_ratio(0))), Some("syn-unspecified"));
        assert_eq!(name(Some(aspect_ratio(1))), Some("syn-ratio"));
        assert_eq!(name(Some(aspect_ratio(17))), Some("syn-reserved"));
        assert_eq!(aspect_ratio(255), Interp::Name("EXTENDED_SAR"));
        assert_eq!(sar_of(16), Some((2, 1)));
        assert_eq!(sar_of(0), None);
    }

    #[test]
    fn slice_types_and_sei_payload_types() {
        assert_eq!(slice_type(0), Some(Interp::Name("B")));
        assert_eq!(slice_type(1), Some(Interp::Name("P")));
        assert_eq!(slice_type(2), Some(Interp::Name("I")));
        assert_eq!(slice_type(3), None);
        assert_eq!(sei_payload_type(136), Some("time_code"));
        assert_eq!(
            sei_payload_type(137),
            Some("mastering_display_colour_volume")
        );
        assert_eq!(sei_payload_type(132), Some("decoded_picture_hash"));
        assert_eq!(sei_payload_type(7), None);
        let named = (0..=255).filter(|&t| sei_payload_type(t).is_some()).count();
        assert_eq!(named, 39);
    }
}
