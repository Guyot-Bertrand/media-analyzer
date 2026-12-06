//! Code commun aux normes (D13) : conversions bornées et interprétations communes à H.264 et
//! HEVC (tables 6-1 et E-1, identiques dans les deux normes).

use ma_core::{Interp, Label, MsgDef};

use crate::rules::{RATIO, RESERVED, UNSPECIFIED};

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

/// Interprétation par message `def`, deux paramètres.
#[must_use]
pub fn msg(def: MsgDef, args: [i64; 2]) -> Interp {
    Interp::Msg(Label { id: def.id, args })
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
