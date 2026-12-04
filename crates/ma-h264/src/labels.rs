//! Interprétations des valeurs lues : noms normatifs (`Interp::Name`) et messages communs.

use ma_bits::rules::{LEVEL, RATIO, RESERVED, UNSPECIFIED};
use ma_core::{Interp, Label, MsgDef};

fn msg(def: MsgDef, args: [i64; 2]) -> Interp {
    Interp::Msg(Label { id: def.id, args })
}

/// `nal_unit_type` (table 7-1).
#[must_use]
pub fn nal_unit_type(t: u8) -> Interp {
    let name = match t {
        1 => "non-IDR slice",
        2 => "slice data partition A",
        3 => "slice data partition B",
        4 => "slice data partition C",
        5 => "IDR slice",
        6 => "SEI",
        7 => "SPS",
        8 => "PPS",
        9 => "AUD",
        10 => "end of sequence",
        11 => "end of stream",
        12 => "filler data",
        13 => "SPS extension",
        14 => "prefix NAL unit",
        15 => "subset SPS",
        16 => "DPS",
        19 => "auxiliary slice",
        20 => "slice extension",
        21 => "3D-AVC slice extension",
        17 | 18 | 22 | 23 => return msg(RESERVED, [0, 0]),
        _ => return msg(UNSPECIFIED, [0, 0]),
    };
    Interp::Name(name)
}

/// Profil (annexe A) d'après `profile_idc` et `constraint_set*_flag` (`flags` : octet lu après
/// `profile_idc`, `constraint_set0_flag` en bit de poids fort). `None` : profil hors annexe A
/// (SVC, MVC, 3D) ou inconnu.
#[must_use]
pub fn profile(profile_idc: u8, flags: u8) -> Option<Interp> {
    let cs = |n: u8| flags & (0x80 >> n) != 0;
    let name = match profile_idc {
        66 if cs(1) => "Constrained Baseline",
        66 => "Baseline",
        77 => "Main",
        88 => "Extended",
        100 if cs(4) && cs(5) => "Constrained High",
        100 if cs(4) => "Progressive High",
        100 => "High",
        110 if cs(3) => "High 10 Intra",
        110 => "High 10",
        122 if cs(3) => "High 4:2:2 Intra",
        122 => "High 4:2:2",
        244 if cs(3) => "High 4:4:4 Intra",
        244 => "High 4:4:4 Predictive",
        44 => "CAVLC 4:4:4 Intra",
        _ => return None,
    };
    Some(Interp::Name(name))
}

/// Niveau : « 1b » pour 9, ou pour 11 avec `constraint_set3_flag` dans les profils Baseline,
/// Main et Extended (§A.3.1, §A.3.2) ; sinon « major.minor ».
#[must_use]
pub fn level(level_idc: u8, profile_idc: u8, flags: u8) -> Interp {
    let cs3 = flags & 0x10 != 0;
    if level_idc == 9 || (level_idc == 11 && cs3 && matches!(profile_idc, 66 | 77 | 88)) {
        return Interp::Name("1b");
    }
    msg(
        LEVEL,
        [i64::from(level_idc / 10), i64::from(level_idc % 10)],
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
        (255, None) => Interp::Name("Extended_SAR"),
        _ => msg(RESERVED, [0, 0]),
    }
}

/// `slice_type` (table 7-6) ; 5 à 9 : même nom que `slice_type` − 5.
#[must_use]
pub fn slice_type(t: u32) -> Interp {
    const NAMES: [&str; 5] = ["P", "B", "I", "SP", "SI"];
    Interp::Name(NAMES[(t % 5) as usize])
}

/// Nom du message SEI de type `t` (annexe D, table D-1, et annexes F à J pour les types listés) ;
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
        7 => "dec_ref_pic_marking_repetition",
        8 => "spare_pic",
        9 => "scene_info",
        10 => "sub_seq_info",
        11 => "sub_seq_layer_characteristics",
        12 => "sub_seq_characteristics",
        13 => "full_frame_freeze",
        14 => "full_frame_freeze_release",
        15 => "full_frame_snapshot",
        16 => "progressive_refinement_segment_start",
        17 => "progressive_refinement_segment_end",
        18 => "motion_constrained_slice_group_set",
        19 => "film_grain_characteristics",
        20 => "deblocking_filter_display_preference",
        21 => "stereo_video_info",
        22 => "post_filter_hint",
        23 => "tone_mapping_info",
        45 => "frame_packing_arrangement",
        47 => "display_orientation",
        137 => "mastering_display_colour_volume",
        144 => "content_light_level_info",
        147 => "alternative_transfer_characteristics",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(i: Interp) -> (&'static str, [i64; 2]) {
        match i {
            Interp::Msg(l) => (l.id, l.args),
            Interp::Name(n) => (n, [0, 0]),
        }
    }

    #[test]
    fn profiles_follow_constraint_flags() {
        let p = |idc, flags| profile(idc, flags).map(label).map(|l| l.0);
        assert_eq!(p(66, 0x40), Some("Constrained Baseline"));
        assert_eq!(p(66, 0), Some("Baseline"));
        assert_eq!(p(77, 0), Some("Main"));
        assert_eq!(p(88, 0), Some("Extended"));
        assert_eq!(p(100, 0x0C), Some("Constrained High"));
        assert_eq!(p(100, 0x08), Some("Progressive High"));
        assert_eq!(p(100, 0), Some("High"));
        assert_eq!(p(110, 0x10), Some("High 10 Intra"));
        assert_eq!(p(110, 0), Some("High 10"));
        assert_eq!(p(122, 0x10), Some("High 4:2:2 Intra"));
        assert_eq!(p(122, 0), Some("High 4:2:2"));
        assert_eq!(p(244, 0x10), Some("High 4:4:4 Intra"));
        assert_eq!(p(244, 0), Some("High 4:4:4 Predictive"));
        assert_eq!(p(44, 0), Some("CAVLC 4:4:4 Intra"));
        assert_eq!(p(118, 0), None);
    }

    #[test]
    fn levels_and_1b() {
        assert_eq!(label(level(40, 100, 0)), ("syn-level", [4, 0]));
        assert_eq!(label(level(31, 100, 0)), ("syn-level", [3, 1]));
        assert_eq!(level(9, 100, 0), Interp::Name("1b"));
        assert_eq!(level(11, 66, 0x10), Interp::Name("1b"));
        assert_eq!(label(level(11, 100, 0x10)), ("syn-level", [1, 1]));
        assert_eq!(label(level(11, 66, 0)), ("syn-level", [1, 1]));
    }

    #[test]
    fn nal_types_chroma_and_aspect() {
        assert_eq!(nal_unit_type(5), Interp::Name("IDR slice"));
        assert_eq!(nal_unit_type(7), Interp::Name("SPS"));
        assert_eq!(label(nal_unit_type(17)).0, "syn-reserved");
        assert_eq!(label(nal_unit_type(0)).0, "syn-unspecified");
        assert_eq!(label(nal_unit_type(30)).0, "syn-unspecified");
        for t in 1..=21 {
            assert_ne!(
                matches!(nal_unit_type(t), Interp::Name(_)),
                matches!(t, 17 | 18)
            );
        }
        assert_eq!(chroma_format(0), Some(Interp::Name("4:0:0")));
        assert_eq!(chroma_format(3), Some(Interp::Name("4:4:4")));
        assert_eq!(chroma_format(4), None);
        assert_eq!(label(aspect_ratio(0)).0, "syn-unspecified");
        assert_eq!(label(aspect_ratio(1)), ("syn-ratio", [1, 1]));
        assert_eq!(label(aspect_ratio(13)), ("syn-ratio", [160, 99]));
        assert_eq!(label(aspect_ratio(16)), ("syn-ratio", [2, 1]));
        assert_eq!(label(aspect_ratio(17)).0, "syn-reserved");
        assert_eq!(label(aspect_ratio(254)).0, "syn-reserved");
        assert_eq!(aspect_ratio(255), Interp::Name("Extended_SAR"));
        assert_eq!(sar_of(0), None);
        assert_eq!(sar_of(17), None);
    }

    #[test]
    fn slice_and_sei_names() {
        assert_eq!(slice_type(0), Interp::Name("P"));
        assert_eq!(slice_type(6), Interp::Name("B"));
        assert_eq!(slice_type(9), Interp::Name("SI"));
        assert_eq!(sei_payload_type(6), Some("recovery_point"));
        assert_eq!(sei_payload_type(144), Some("content_light_level_info"));
        assert_eq!(sei_payload_type(24), None);
        let named = (0..=255).filter(|&t| sei_payload_type(t).is_some()).count();
        assert_eq!(named, 29);
    }
}
