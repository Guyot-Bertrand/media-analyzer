//! Code commun aux normes (D13) : conversions bornées et interprétations communes à H.264 et
//! HEVC (tables 6-1 et E-1, identiques dans les deux normes).

use ma_core::{Interp, Label, MsgDef};

use crate::rules::{
    AFD, CHROMA_LOC, CHROMATICITY, COUNTING_TYPE, CPB, CPB_FRAC, CROPPED_SIZE, INTERLACED,
    LUMINANCE, LUMINANCE_FRAC, MBIT, MBIT_FRAC, MBPS, MBPS_FRAC, MS, MS_FRAC, PIC_STRUCT,
    PROGRESSIVE, RATIO, RESERVED, SCAN_UNKNOWN, UNSPECIFIED,
};

/// Conversion bornée à `u8::MAX` (valeurs déjà contrôlées, ou fautives et signalées).
pub fn sat8<T: TryInto<u8>>(v: T) -> u8 {
    v.try_into().unwrap_or(u8::MAX)
}

/// Conversion bornée à `u16::MAX`.
pub fn sat16<T: TryInto<u16>>(v: T) -> u16 {
    v.try_into().unwrap_or(u16::MAX)
}

/// Conversion bornée à `u32::MAX`.
pub fn sat32<T: TryInto<u32>>(v: T) -> u32 {
    v.try_into().unwrap_or(u32::MAX)
}

/// Interprétation par message `def`, au plus quatre paramètres, dans l'ordre de `def.params`.
#[must_use]
pub fn msg<const N: usize>(def: MsgDef, args: [i64; N]) -> Interp {
    let mut all = [0; 4];
    for (out, v) in all.iter_mut().zip(args) {
        *out = v;
    }
    Interp::Msg(Label {
        id: def.id,
        args: all,
    })
}

fn reserved() -> Interp {
    msg(RESERVED, [])
}

fn unspecified() -> Interp {
    msg(UNSPECIFIED, [])
}

fn int(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// `v` en unités de `1 / per` : message entier si la partie décimale est nulle.
fn decimal(v: u64, per: u64, whole: MsgDef, fraction: MsgDef) -> Interp {
    match (v / per, v % per) {
        (w, 0) => msg(whole, [int(w)]),
        (w, f) => msg(fraction, [int(w), int(f)]),
    }
}

/// `colour_primaries` (ITU-T H.273 table 2).
#[must_use]
pub fn colour_primaries(v: u8) -> Interp {
    Interp::Name(match v {
        1 => "BT.709",
        2 => return unspecified(),
        4 => "BT.470 System M",
        5 => "BT.470 System B, G",
        6 => "SMPTE 170M",
        7 => "SMPTE 240M",
        8 => "Generic film",
        9 => "BT.2020",
        10 => "SMPTE ST 428-1",
        11 => "SMPTE RP 431-2 (DCI-P3)",
        12 => "SMPTE EG 432-1 (P3-D65)",
        22 => "EBU Tech. 3213-E",
        _ => return reserved(),
    })
}

/// `transfer_characteristics` (ITU-T H.273 table 3).
#[must_use]
pub fn transfer_characteristics(v: u8) -> Interp {
    Interp::Name(match v {
        1 => "BT.709",
        2 => return unspecified(),
        4 => "BT.470 System M (gamma 2.2)",
        5 => "BT.470 System B, G (gamma 2.8)",
        6 => "SMPTE 170M",
        7 => "SMPTE 240M",
        8 => "Linear",
        9 => "Log 100:1",
        10 => "Log 100·√10:1",
        11 => "IEC 61966-2-4",
        12 => "BT.1361",
        13 => "IEC 61966-2-1 (sRGB)",
        14 => "BT.2020 (10 bit)",
        15 => "BT.2020 (12 bit)",
        16 => "PQ (SMPTE ST 2084)",
        17 => "SMPTE ST 428-1",
        18 => "HLG",
        _ => return reserved(),
    })
}

/// `matrix_coefficients` (ITU-T H.273 table 4).
#[must_use]
pub fn matrix_coefficients(v: u8) -> Interp {
    Interp::Name(match v {
        0 => "Identity",
        1 => "BT.709",
        2 => return unspecified(),
        4 => "FCC",
        5 => "BT.470 System B, G",
        6 => "SMPTE 170M",
        7 => "SMPTE 240M",
        8 => "YCgCo",
        9 => "BT.2020 NCL",
        10 => "BT.2020 CL",
        11 => "SMPTE ST 2085",
        12 => "Chroma-derived NCL",
        13 => "Chroma-derived CL",
        14 => "ICtCp",
        15 => "IPT-C2",
        16 => "YCgCo-Re",
        17 => "YCgCo-Ro",
        _ => return reserved(),
    })
}

/// `video_format` (H.264 et H.265 table E-2, H.262 table 6-6).
#[must_use]
pub fn video_format(v: u8) -> Interp {
    Interp::Name(match v {
        0 => "Component",
        1 => "PAL",
        2 => "NTSC",
        3 => "SECAM",
        4 => "MAC",
        5 => return unspecified(),
        _ => return reserved(),
    })
}

/// `active_format` (ETSI TS 101 154 annexe B).
#[must_use]
pub fn afd(v: u8) -> Interp {
    AFD.iter()
        .find(|a| a.0 == v)
        .map_or_else(reserved, |a| msg(a.1, []))
}

/// `chroma_sample_loc_type_*`.
#[must_use]
pub fn chroma_sample_loc(v: u32) -> Interp {
    CHROMA_LOC
        .get(v as usize)
        .map_or_else(reserved, |&d| msg(d, []))
}

/// `pic_struct` H.264 (table D-1, 0 à 8).
#[must_use]
pub fn pic_struct_h264(v: u8) -> Interp {
    PIC_STRUCT[..9]
        .get(usize::from(v))
        .map_or_else(reserved, |&d| msg(d, []))
}

/// `pic_struct` H.265 (table D.2, 0 à 12).
#[must_use]
pub fn pic_struct_h265(v: u8) -> Interp {
    PIC_STRUCT
        .get(usize::from(v))
        .map_or_else(reserved, |&d| msg(d, []))
}

/// `ct_type` d'un horodatage H.264.
#[must_use]
pub fn ct_type(v: u64) -> Interp {
    match v {
        0 => msg(PROGRESSIVE, []),
        1 => msg(INTERLACED, []),
        2 => msg(SCAN_UNKNOWN, []),
        _ => reserved(),
    }
}

/// `source_scan_type` H.265 : 0 entrelacé, 1 progressif (l'inverse de `ct_type`).
#[must_use]
pub fn source_scan_type(v: u64) -> Interp {
    match v {
        0 => msg(INTERLACED, []),
        1 => msg(PROGRESSIVE, []),
        2 => unspecified(),
        _ => reserved(),
    }
}

/// `counting_type` d'un horodatage.
#[must_use]
pub fn counting_type(v: u64) -> Interp {
    usize::try_from(v)
        .ok()
        .and_then(|i| COUNTING_TYPE.get(i))
        .map_or_else(reserved, |&d| msg(d, []))
}

/// Luminance en pas de 0,0001 cd/m².
#[must_use]
pub fn luminance(v: u32) -> Interp {
    decimal(u64::from(v), 10_000, LUMINANCE, LUMINANCE_FRAC)
}

/// Coordonnée chromatique en pas de 0,00002.
#[must_use]
pub fn chromaticity(v: u16) -> Interp {
    let v = u64::from(v) * 2;
    msg(CHROMATICITY, [int(v / 100_000), int(v % 100_000)])
}

/// Débit en bits/s, affiché en Mb/s arrondi au kbit/s.
#[must_use]
pub fn bit_rate(v: u64) -> Interp {
    decimal(v.saturating_add(500) / 1000, 1000, MBPS, MBPS_FRAC)
}

/// Taille en bits, affichée en Mbit arrondie au kbit.
#[must_use]
pub fn bit_size(v: u64) -> Interp {
    decimal(v.saturating_add(500) / 1000, 1000, MBIT, MBIT_FRAC)
}

/// Taille de CPB `size` bits, avec sa durée au débit `rate` bits/s ; débit nul : taille seule.
#[must_use]
pub fn cpb_size(size: u64, rate: u64) -> Interp {
    if rate == 0 {
        return bit_size(size);
    }
    let kbit = size.saturating_add(500) / 1000;
    let ms = size.saturating_mul(1000).saturating_add(rate / 2) / rate;
    let (s, ms) = (int(ms / 1000), int(ms % 1000));
    match (int(kbit / 1000), int(kbit % 1000)) {
        (w, 0) => msg(CPB, [w, s, ms]),
        (w, f) => msg(CPB_FRAC, [w, f, s, ms]),
    }
}

/// Délai de `ticks` périodes de `num / den` secondes, en ms arrondies à la µs ; `None` si la
/// période n'est pas définie.
#[must_use]
pub fn delay(ticks: u64, num: u32, den: u64) -> Option<Interp> {
    if num == 0 || den == 0 {
        return None;
    }
    let den = u128::from(den);
    let us = (u128::from(ticks) * u128::from(num) * 1_000_000 + den / 2) / den;
    let us = u64::try_from(us).unwrap_or(u64::MAX);
    Some(decimal(us, 1000, MS, MS_FRAC))
}

/// Taille d'image après recadrage.
#[must_use]
pub fn cropped_size(width: u64, height: u64) -> Interp {
    msg(CROPPED_SIZE, [int(width), int(height)])
}

/// `chroma_format_idc` (H.264 et HEVC, table 6-1) ; `None` au-delà de 3.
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

/// Rapport d'aspect d'échantillon de la table E-1 (H.264 et HEVC ; 1 à 16).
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

/// `aspect_ratio_idc` (table E-1) ; `extended` : nom normatif de la valeur 255, écrit
/// différemment par les deux normes (H.264 `Extended_SAR`, HEVC `EXTENDED_SAR`).
#[must_use]
pub fn aspect_ratio(idc: u8, extended: &'static str) -> Interp {
    match (idc, sar_of(idc)) {
        (0, _) => msg(UNSPECIFIED, [0, 0]),
        (_, Some((n, d))) => msg(RATIO, [i64::from(n), i64::from(d)]),
        (255, None) => Interp::Name(extended),
        _ => msg(RESERVED, [0, 0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saturating_conversions() {
        assert_eq!((sat8(300u32), sat8(7u64)), (u8::MAX, 7));
        assert_eq!((sat16(70_000u32), sat16(-1i32)), (u16::MAX, u16::MAX));
        assert_eq!((sat32(u64::MAX), sat32(5u8)), (u32::MAX, 5));
    }

    fn id(i: Interp) -> (&'static str, [i64; 4]) {
        match i {
            Interp::Msg(l) => (l.id, l.args),
            Interp::Name(n) => (n, [0; 4]),
        }
    }

    #[ma_trace::covers("SYN.INTERP.01")]
    #[test]
    fn h273_tables() {
        for (got, want) in [
            (colour_primaries(1), "BT.709"),
            (colour_primaries(9), "BT.2020"),
            (colour_primaries(2), "syn-unspecified"),
            (transfer_characteristics(16), "PQ (SMPTE ST 2084)"),
            (transfer_characteristics(18), "HLG"),
            (matrix_coefficients(9), "BT.2020 NCL"),
            (matrix_coefficients(0), "Identity"),
            (matrix_coefficients(15), "IPT-C2"),
            (matrix_coefficients(16), "YCgCo-Re"),
            (matrix_coefficients(17), "YCgCo-Ro"),
        ] {
            assert_eq!(id(got).0, want);
        }
        for got in [
            colour_primaries(0),
            colour_primaries(3),
            colour_primaries(23),
            transfer_characteristics(19),
            matrix_coefficients(18),
            matrix_coefficients(255),
            video_format(6),
            afd(1),
            chroma_sample_loc(6),
            pic_struct_h264(9),
            pic_struct_h265(13),
            counting_type(7),
            ct_type(3),
        ] {
            assert_eq!(id(got).0, "syn-reserved");
        }
        assert_eq!(id(pic_struct_h265(9)).0, "syn-pic-struct-top-prev-bottom");
        assert_eq!(id(afd(8)).0, "syn-afd-as-coded");
        assert_eq!(id(afd(0)).0, "syn-afd-unknown");
        assert_eq!(id(source_scan_type(1)).0, "syn-scan-progressive");
    }

    #[ma_trace::covers("SYN.INTERP.01")]
    #[test]
    fn derived_values_with_units() {
        // bit_rate_value_minus1 = 390624, bit_rate_scale = 0 : 25 Mb/s.
        assert_eq!(id(bit_rate(390_625 << 6)), ("syn-mbps", [25, 0, 0, 0]));
        assert_eq!(id(bit_rate(9_800_000)), ("syn-mbps-frac", [9, 800, 0, 0]));
        assert_eq!(id(bit_size(1_835_008)), ("syn-mbit-frac", [1, 835, 0, 0]));
        assert_eq!(
            id(cpb_size(30_000_000, 25_000_000)),
            ("syn-cpb", [30, 1, 200, 0])
        );
        assert_eq!(
            id(cpb_size(1_500_000, 1_000_000)),
            ("syn-cpb-frac", [1, 500, 1, 500])
        );
        assert_eq!(id(cpb_size(1_000_000, 0)).0, "syn-mbit");
        assert_eq!(
            id(luminance(10_000_000)),
            ("syn-luminance", [1000, 0, 0, 0])
        );
        assert_eq!(id(luminance(50)), ("syn-luminance-frac", [0, 50, 0, 0]));
        assert_eq!(
            id(chromaticity(15_635)),
            ("syn-chromaticity", [0, 31_270, 0, 0])
        );
        // 90 000 périodes de 1/90 000 s ; une période non définie ne donne rien.
        assert_eq!(
            delay(90_000, 1, 90_000).map(id),
            Some(("syn-ms", [1000, 0, 0, 0]))
        );
        assert_eq!(
            delay(1, 1001, 60_000).map(id),
            Some(("syn-ms-frac", [16, 683, 0, 0]))
        );
        assert_eq!(delay(1, 0, 1), None);
        assert_eq!(delay(1, 1, 0), None);
        assert!(delay(u64::MAX, u32::MAX, 1).is_some());
        assert!(matches!(cpb_size(u64::MAX, 1), Interp::Msg(_)));
        assert_eq!(
            id(cropped_size(1920, 1080)),
            ("syn-cropped-size", [1920, 1080, 0, 0])
        );
    }

    #[test]
    fn table_6_1_and_e_1() {
        assert_eq!(chroma_format(1), Some(Interp::Name("4:2:0")));
        assert_eq!(chroma_format(4), None);
        assert_eq!(
            (sar_of(0), sar_of(1), sar_of(16), sar_of(17)),
            (None, Some((1, 1)), Some((2, 1)), None)
        );
        assert_eq!(aspect_ratio(0, "X"), msg(UNSPECIFIED, [0, 0]));
        assert_eq!(aspect_ratio(13, "X"), msg(RATIO, [160, 99]));
        assert_eq!(
            aspect_ratio(255, "Extended_SAR"),
            Interp::Name("Extended_SAR")
        );
        assert_eq!(aspect_ratio(17, "X"), msg(RESERVED, [0, 0]));
    }
}
