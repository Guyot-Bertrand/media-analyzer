//! Tranche (§6.2.4) : en-tête, puis données de macroblocs opaques (D11 : seule la ligne de la
//! tranche sert, l'abscisse de début est dans les macroblocs).

use crate::picture::extra_information;
use crate::{Context, Place, Unit, rules, sat8, sat16};
use ma_bits::{BitError, Recorder, Syntax};

/// Feuille opaque `macroblock_data` jusqu'à la fin de l'unité, s'il reste des bits.
fn macroblocks<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    let n = s.bits.bits_left();
    if n > 0 {
        s.opaque("macroblock_data", n)?;
    }
    Ok(())
}

/// Lignes de macroblocs de l'image (§6.3.3) : `mb_height` d'une image entière (le double de
/// ⌈hauteur / 32⌉ pour une séquence entrelacée, ⌈hauteur / 16⌉ sinon), moitié pour un champ.
pub(crate) fn mb_rows(vertical_size: u32, progressive: Option<bool>, field: bool) -> u32 {
    let frame = if progressive == Some(false) {
        2 * vertical_size.div_ceil(32)
    } else {
        vertical_size.div_ceil(16)
    };
    if field { frame / 2 } else { frame }
}

/// `slice` : `slice_vertical_position` est l'octet du code de début (F15).
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    ctx.place = Place::Slices;
    let seq = ctx.seq;
    let field = ctx.field_picture;
    let partitioning = ctx.data_partitioning;
    s.group("slice", |s| {
        let svp = u32::try_from(s.u("slice_vertical_position", 8)?).unwrap_or(0);
        *out = Unit::Slice {
            vertical_position: sat16(svp),
            quantiser_scale_code: 0,
        };
        let Some(q) = seq else {
            // Sans séquence, ni la présence de l'extension de position ni celle de
            // `priority_breakpoint` ne sont connues : rien n'est inventé (D4 c).
            macroblocks(s)?;
            s.fault(&ma_bits::rules::NOT_INTERPRETABLE, 0);
            return Ok(());
        };
        let mut pos = svp;
        // MPEG-2 seulement : 11172-2 n'a pas d'extension de position.
        if !q.mpeg1 && q.vertical_size > 2800 {
            let e = u32::try_from(s.u("slice_vertical_position_extension", 3)?).unwrap_or(0);
            pos = (e << 7) + svp;
        }
        let rows = mb_rows(q.vertical_size, q.progressive_sequence, field);
        if rows > 0 && pos > rows {
            s.fault_at(&rules::SLICE_POSITION, i64::from(pos), 0);
        }
        if partitioning && !q.mpeg1 {
            s.u("priority_breakpoint", 7)?;
        }
        let qs = sat8(s.u("quantiser_scale_code", 5)?);
        if qs == 0 {
            s.fault(&rules::QUANTISER_SCALE, 0);
        }
        *out = Unit::Slice {
            vertical_position: sat16(pos),
            quantiser_scale_code: qs,
        };
        // MPEG-2 : un bit à 1 ouvre l'extension de tranche ; MPEG-1 : il ouvre directement
        // `extra_information_slice`.
        if !q.mpeg1 && s.bits.clone().flag() == Ok(true) {
            s.flag("slice_extension_flag")?;
            s.flag("intra_slice")?;
            s.flag("slice_picture_id_enable")?;
            s.u("slice_picture_id", 6)?;
        }
        extra_information(s, "extra_bit_slice", "extra_information_slice")?;
        macroblocks(s)
    })
}
