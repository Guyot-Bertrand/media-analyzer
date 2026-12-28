//! Valeurs de timing et tailles d'une access unit (SYN.SEI.04), pour le modèle de buffer :
//! délais des SEI `buffering_period` et `pic_timing`, `vbv_delay`, octets du CPB.
//!
//! Lecture à la demande en mode rapide, sous les jeux de paramètres en vigueur, comme
//! [`crate::au_syntax`] : l'indexation n'en dépend pas.

use ma_bits::Fast;
use ma_core::{BufferingPeriod, Codec, Mpeg2Cadence, SeiTiming};

use crate::startcode::{is_slice, unit_type};
use crate::syntax::{
    Ctx, Parsed, Prepared, StoredParam, SyntaxContext, param_kind, prepare, units,
};
use crate::{INDEX_ONLY_SLICE_BYTES, MAX_HEADER_BYTES};

/// Valeurs de timing d'une access unit ; délais tels que codés (voir [`SeiTiming`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuTiming {
    pub buffering: Option<BufferingPeriod>,
    /// H.264 et HEVC, en ticks.
    pub cpb_removal_delay: Option<u32>,
    pub dpb_output_delay: Option<u32>,
    /// MPEG-2, en 90 kHz ; 0xFFFF : aucun délai donné.
    pub vbv_delay: Option<u16>,
    /// MPEG-2 : octets jusqu'à la fin du code de début d'image, que `vbv_delay` date (H.262 §C.3.1) ; 0
    /// ailleurs.
    pub header_bytes: u32,
    /// MPEG-2 ; `None` si l'en-tête, ses extensions ou la séquence manquent (toujours en MPEG-1).
    pub cadence: Option<Mpeg2Cadence>,
    /// Unités VCL et de remplissage, sans code de début : flux de type I, que mesure le HRD VCL
    /// (H.264 et H.265 §C.1). H.264 : types 1 à 5 et 12 ; HEVC : 0 à 31 et 38, couche de base ;
    /// MPEG-2 : tranches.
    pub vcl_bytes: u32,
    /// Tous les octets de l'access unit, codes de début et zéros compris : flux de type II, que
    /// mesurent le HRD NAL et le VBV.
    pub nal_bytes: u32,
    /// Un message de timing ou l'en-tête d'image n'a pas pu être lu : une valeur absente ne prouve
    /// pas que le flux ne la donne pas.
    pub unreadable: bool,
}

/// Valeurs de timing de l'access unit `au` sous les jeux `params`, en vigueur avant sa 1re unité.
///
/// `None` si l'image n'est pas interprétable ([`crate::AuSyntax::interpretable`]), ou si `au`
/// porte deux images codées (paire de champs) : voir [`au_timings`].
#[must_use]
pub fn au_timing(codec: Codec, params: &[StoredParam<'_>], au: &[u8]) -> Option<AuTiming> {
    let mut all = au_timings(codec, params, au)?;
    if all.len() > 1 {
        return None;
    }
    all.pop()
}

/// Valeurs de timing de chaque access unit de l'entrée d'index `entry` : une, ou deux pour une
/// paire de champs H.264 ou MPEG-2. Leurs `nal_bytes` couvrent l'entrée.
#[must_use]
pub fn au_timings(codec: Codec, params: &[StoredParam<'_>], entry: &[u8]) -> Option<Vec<AuTiming>> {
    let Prepared {
        mut cx,
        interpretable,
        ..
    } = prepare(codec, entry, params);
    let sliced = |(_, u): (usize, &[u8])| is_slice(codec, unit_type(codec, u[0]));
    if !interpretable || !units(codec, entry).any(sliced) {
        return None;
    }
    let parts = match second_picture(&cx, entry).and_then(|at| entry.split_at_checked(at)) {
        Some((first, second)) => vec![first, second],
        None => vec![entry],
    };
    Some(parts.into_iter().map(|au| read(&mut cx, au)).collect())
}

/// Début de la 2de image codée de l'entrée : la 1re unité qui ouvre une access unit après les
/// tranches de la 1re (H.264 §7.4.1.2.3 ; MPEG-2 : en-tête de séquence, de GOP ou d'image), si une
/// image commence bien après elle ; sinon, sa 1re tranche.
pub(crate) fn second_picture(cx: &SyntaxContext, entry: &[u8]) -> Option<usize> {
    let codec = cx.codec();
    if codec == Codec::Hevc {
        return None;
    }
    let mut cx = cx.clone();
    // Parité de la 1re image (H.264), et 1re unité ouvrante depuis la dernière tranche.
    let mut first = None;
    let mut opener = None;
    let mut sliced = false;
    for (at, u) in units(codec, entry) {
        let t = unit_type(codec, u[0]);
        if is_slice(codec, t) {
            sliced = true;
            if codec == Codec::H264 {
                if let Some(parity) = field_parity(&mut cx, u)
                    && *first.get_or_insert(parity) != parity
                {
                    return Some(opener.unwrap_or_else(|| unit_start(codec, entry, at)));
                }
                opener = None;
            }
            continue;
        }
        if codec == Codec::H264 && param_kind(codec, t).is_some() {
            cx.parse(u, true, &mut Fast);
        }
        let opens = match codec {
            Codec::Mpeg2 => matches!(t, 0x00 | 0xB3 | 0xB8),
            _ => matches!(t, 6..=9 | 14..=18),
        };
        if sliced && opens {
            let start = *opener.get_or_insert_with(|| unit_start(codec, entry, at));
            if codec == Codec::Mpeg2 && t == 0x00 {
                return Some(start);
            }
        }
    }
    None
}

/// Parité du champ que code la tranche H.264 `u` (vrai : bas) ; `None` pour une trame, ou une
/// tranche illisible.
fn field_parity(cx: &mut SyntaxContext, u: &[u8]) -> Option<bool> {
    let head = &u[..u.len().min(INDEX_ONLY_SLICE_BYTES)];
    match cx.parse(head, head.len() == u.len(), &mut Fast) {
        Parsed::H264(ma_h264::Parsed {
            unit: ma_h264::Unit::Slice(h),
            ..
        }) => h.field_pic.then_some(h.bottom_field),
        _ => None,
    }
}

/// 1er octet du code de début de l'unité `at` : `zero_byte` compris en H.264 et HEVC (annexe B),
/// où les zéros qui le précèdent finissent l'unité d'avant.
fn unit_start(codec: Codec, data: &[u8], at: usize) -> usize {
    let start = at.saturating_sub(3);
    let zero_byte = codec != Codec::Mpeg2 && start > 0 && data[start - 1] == 0;
    start - usize::from(zero_byte)
}

/// Valeurs d'une access unit ; ses jeux de paramètres sont lus au passage.
pub(crate) fn read(cx: &mut SyntaxContext, au: &[u8]) -> AuTiming {
    let codec = cx.codec();
    let size = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut sei = SeiTiming::default();
    let mut out = AuTiming {
        nal_bytes: size(au.len()),
        ..AuTiming::default()
    };
    let (mut gop, mut coding) = (false, None);
    for (at, u) in units(codec, au) {
        let t = unit_type(codec, u[0]);
        if in_vcl(codec, t, u) {
            out.vcl_bytes = out.vcl_bytes.saturating_add(size(u.len()));
        } else if codec == Codec::Mpeg2 {
            gop |= t == 0xB8;
            if t == 0x00 && out.header_bytes == 0 {
                out.header_bytes = size(at + 1);
                read_mpeg2(cx, u, &mut out, &mut coding);
                out.unreadable |= out.vbv_delay.is_none();
            } else if matches!(t, 0xB3 | 0xB5) {
                read_mpeg2(cx, u, &mut out, &mut coding);
            }
        } else if param_kind(codec, t).is_some() {
            cx.parse(u, true, &mut Fast);
        } else if t == (if codec == Codec::H264 { 6 } else { 39 }) {
            sei.merge(cx.sei_timing(u));
        }
    }
    if let Some(c) = &mut out.cadence {
        c.gop = gop;
    }
    out.buffering = sei.buffering;
    out.cpb_removal_delay = sei.cpb_removal_delay;
    out.dpb_output_delay = sei.dpb_output_delay;
    out.unreadable |= sei.unreadable;
    out
}

/// En-tête de séquence ou d'image MPEG-2, ou extension.
/// `coding` : `temporal_reference` et `picture_coding_type` de l'image en cours.
fn read_mpeg2(
    cx: &mut SyntaxContext,
    u: &[u8],
    out: &mut AuTiming,
    coding: &mut Option<(u16, u8)>,
) {
    use ma_mpeg2v::Unit;
    let head = &u[..u.len().min(MAX_HEADER_BYTES)];
    let Parsed::Mpeg2(p) = cx.parse(head, head.len() == u.len(), &mut Fast) else {
        return;
    };
    match p.unit {
        Unit::Picture {
            temporal_reference,
            picture_coding_type,
            vbv_delay,
        } => {
            out.vbv_delay = vbv_delay;
            *coding = Some((temporal_reference, picture_coding_type));
        }
        Unit::PictureCodingExtension {
            picture_structure,
            top_field_first,
            repeat_first_field,
            ..
        } => {
            let Ctx::Mpeg2(c) = &cx.ctx else { return };
            let Some((seq, (temporal_reference, coding))) = c.sequence().zip(*coding) else {
                return;
            };
            let Some((progressive, low_delay)) = seq.progressive_sequence.zip(seq.low_delay) else {
                return;
            };
            out.cadence = Some(Mpeg2Cadence {
                progressive,
                low_delay,
                field: picture_structure != 3,
                b_picture: coding == 3,
                repeat_first_field,
                top_field_first,
                temporal_reference,
                gop: false,
            });
        }
        _ => {}
    }
}

/// L'unité compte dans le flux de type I ([`AuTiming::vcl_bytes`]).
fn in_vcl(codec: Codec, t: u8, u: &[u8]) -> bool {
    match codec {
        Codec::H264 => matches!(t, 1..=5 | 12),
        Codec::Hevc => {
            let base = matches!(u, [a, b, ..] if a & 1 == 0 && b >> 3 == 0);
            base && matches!(t, 0..=31 | 38)
        }
        Codec::Mpeg2 => is_slice(codec, t),
    }
}
