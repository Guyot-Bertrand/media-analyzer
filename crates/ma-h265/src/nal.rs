//! En-tête de NAL (§7.3.1.2), aiguillage des charges (VPS, SPS, PPS, segments de tranche, SEI),
//! AUD (§7.3.2.5), fins de séquence et de flux (§7.3.2.6, §7.3.2.7) et bourrage (§7.3.2.8). Les
//! types réservés (dont les IRAP réservées 22 et 23) et les unités de `nuh_layer_id` > 0 sont
//! listés sans être lus.

use crate::{Context, Parsed, Unit, labels, pps, rules, sat8, sei, slice, sps, vps};
use ma_bits::{BitError, End, Recorder, Syntax};

/// En-tête lu : type, couche, identifiant temporel.
#[derive(Clone, Copy, Default)]
struct Header {
    ty: u8,
    layer: u8,
    temporal_id: u8,
}

/// IRAP (types 16 à 23), VPS, SPS, fin de séquence, fin de flux : `TemporalId` nul
/// (§7.4.2.2).
fn needs_temporal_id_zero(ty: u8) -> bool {
    matches!(ty, 16..=23 | 32 | 33 | 36 | 37)
}

/// Lit l'unité `nal` (désemballée, en-tête compris).
pub(crate) fn parse<R: Recorder>(
    ctx: &mut Context,
    nal: &[u8],
    whole: bool,
    rec: &mut R,
) -> Parsed {
    let mut s = if whole {
        Syntax::new(nal, rec)
    } else {
        Syntax::partial(nal, rec)
    };
    let mut header = None;
    let mut unit = Unit::Unreadable;
    let r = s.group("nal_unit", |s| {
        let h = s.group("nal_unit_header", nal_unit_header)?;
        header = Some(h);
        if h.layer > 0 {
            // Multicouche (annexe F) : listé.
            unit = Unit::Other;
            return other(s);
        }
        payload(ctx, s, h.ty, &mut unit)
    });
    let end = match r {
        Ok(()) => End::Complete,
        Err(BitError::Truncated { .. }) if whole => End::Truncated,
        Err(BitError::Truncated { .. }) => End::Cut,
        Err(_) => End::Unreadable,
    };
    let h = header.unwrap_or_default();
    Parsed {
        nal_unit_type: h.ty,
        layer_id: h.layer,
        temporal_id: h.temporal_id,
        unit,
        faults: s.faults,
        end,
    }
}

fn nal_unit_header<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<Header, BitError> {
    if s.u("forbidden_zero_bit", 1)? == 1 {
        s.fault(&rules::FORBIDDEN_ZERO_BIT, 1);
    }
    let ty = sat8(s.u("nal_unit_type", 6)?);
    s.interp(labels::nal_unit_type(ty));
    let layer = sat8(s.u("nuh_layer_id", 6)?);
    let tid = sat8(s.u("nuh_temporal_id_plus1", 3)?);
    if tid == 0 || (tid != 1 && needs_temporal_id_zero(ty)) {
        s.fault(&rules::TEMPORAL_ID, i64::from(tid));
    }
    Ok(Header {
        ty,
        layer,
        temporal_id: tid.saturating_sub(1),
    })
}

/// Charge de l'unité de type `ty`, puis `rbsp_trailing_bits` quand la syntaxe en a.
fn payload<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    match ty {
        0..=9 | 16..=21 => slice::read(ctx, s, ty, unit),
        39 | 40 => sei::read(ctx, s, ty, unit),
        32 => vps::read(ctx, s, unit),
        33 => sps::read(ctx, s, unit),
        34 => pps::read(ctx, s, unit),
        35 => {
            let t = s.group("access_unit_delimiter_rbsp", |s| s.u("pic_type", 3))?;
            *unit = Unit::Aud { pic_type: sat8(t) };
            trailing(s)
        }
        36 => {
            *unit = Unit::EndOfSeq;
            rest_after_empty_rbsp(s)
        }
        37 => {
            *unit = Unit::EndOfBitstream;
            rest_after_empty_rbsp(s)
        }
        38 => {
            *unit = Unit::Filler;
            s.group("filler_data_rbsp", |s| {
                let mut r = s.bits.clone();
                let mut count = 0u64;
                while r.bits_left() >= 8 && r.u(8) == Ok(0xFF) {
                    count += 1;
                }
                s.opaque("ff_byte", count * 8)
            })?;
            trailing(s)
        }
        _ => {
            *unit = Unit::Other;
            other(s)
        }
    }
}

/// Unité listée : le reste est un champ opaque `rbsp_data`.
pub(crate) fn other<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    let rest = s.bits.bits_left();
    s.opaque("rbsp_data", rest)
}

/// Octets après un RBSP vide (fin de séquence, de flux) : un champ opaque, sans faute, pour que
/// les feuilles couvrent l'unité.
fn rest_after_empty_rbsp<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    let rest = s.bits.bits_left();
    if rest > 0 {
        s.opaque("rbsp_data", rest)?;
    }
    Ok(())
}

/// `rbsp_trailing_bits` dans son groupe.
pub(crate) fn trailing<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    s.group("rbsp_trailing_bits", Syntax::trailing_bits)
}

/// Données d'extension non lues (`*_extension_data_flag`, extensions multicouche, 3D, SCC) :
/// un champ opaque `name` jusqu'au bit d'arrêt de la RBSP. En lecture partielle, le dernier bit
/// à 1 des données n'est pas forcément le bit d'arrêt : le champ va jusqu'à la fin des données,
/// et la lecture des bits de fin qui suit finit coupée (`End::Cut`).
pub(crate) fn extension_data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
) -> Result<(), BitError> {
    let n = if s.is_whole() {
        s.bits.rbsp_data_left()
    } else {
        s.bits.bits_left()
    };
    s.opaque(name, n)
}
