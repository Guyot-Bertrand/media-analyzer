//! En-tête de NAL (§7.3.1), aiguillage des charges (tranches NAL 1 et 5, SEI, jeux de
//! paramètres), AUD (§7.3.2.4), fins (§7.3.2.5, §7.3.2.6) et bourrage (§7.3.2.7). Les partitions
//! de tranche (NAL 2 à 4) et les extensions (NAL 20…) sont listées sans être lues.

use crate::{Context, Parsed, Unit, labels, pps, rules, sat8, sei, slice, sps};
use ma_bits::{BitError, End, Recorder, Syntax};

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
        if s.u("forbidden_zero_bit", 1)? == 1 {
            s.fault(&rules::FORBIDDEN_ZERO_BIT, 1);
        }
        let ref_idc = sat8(s.u("nal_ref_idc", 2)?);
        let ty = sat8(s.u("nal_unit_type", 5)?);
        s.interp(labels::nal_unit_type(ty));
        header = Some((ty, ref_idc));
        payload(ctx, s, ty, ref_idc, &mut unit)
    });
    let end = match r {
        Ok(()) => End::Complete,
        Err(BitError::Truncated { .. }) if whole => End::Truncated,
        Err(BitError::Truncated { .. }) => End::Cut,
        Err(_) => End::Unreadable,
    };
    let (nal_unit_type, nal_ref_idc) = header.unwrap_or_default();
    Parsed {
        nal_unit_type,
        nal_ref_idc,
        unit,
        faults: s.faults,
        end,
    }
}

/// Charge de l'unité de type `ty`, puis `rbsp_trailing_bits` quand la syntaxe en a.
fn payload<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    ref_idc: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    match ty {
        1 | 5 => slice::read(ctx, s, ty, ref_idc, unit),
        6 => sei::read(ctx, s, unit),
        7 => sps::read(ctx, s, unit),
        8 => pps::read(ctx, s, unit),
        9 => {
            let t = s.group("access_unit_delimiter_rbsp", |s| s.u("primary_pic_type", 3))?;
            *unit = Unit::Aud {
                primary_pic_type: sat8(t),
            };
            trailing(s)
        }
        10 => {
            *unit = Unit::EndOfSeq;
            rest_after_empty_rbsp(s)
        }
        11 => {
            *unit = Unit::EndOfStream;
            rest_after_empty_rbsp(s)
        }
        12 => {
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
            let rest = s.bits.bits_left();
            s.opaque("rbsp_data", rest)
        }
    }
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
