//! PPS (§7.3.2.2), groupes de tranches compris.
//!
//! Un PPS peut précéder le SPS qu'il cite (§7.4.1.2.1 : ce SPS n'est exigé qu'à l'activation du
//! PPS par une tranche, qui pose alors `syn-h264-pps-sps-missing`). Sans ce SPS, le PPS est lu
//! sans les contrôles qui en dépendent (borne basse de `pic_init_qp_minus26`) ; si ses listes de
//! mise à l'échelle dépendent du SPS (`transform_8x8_mode_flag` = 1 : leur nombre suit
//! `chroma_format_idc`), la fin de l'unité reste une feuille opaque `rbsp_data`, sans faute, et
//! le PPS est rangé sans `complete`. Tout ce dont dépend l'en-tête de tranche est lu avant
//! (`core_ok`) : le PPS n'a pas à être relu à l'activation, et le contexte n'en garde pas les
//! octets (mémoire bornée).

use crate::{Context, Pps, Unit, nal, rules, sat8, sps};
use ma_bits::{BitError, Recorder, Syntax};

/// Ce que le PPS tire de son SPS.
#[derive(Clone, Copy)]
struct FromSps {
    chroma_format_idc: u8,
    /// `QpBdOffsetY` (§7.4.2.1.1).
    qp_bd_offset: i64,
}

/// Lit le PPS et le range dès que ses deux identifiants sont lus. Coupé entre les deux,
/// l'ancien PPS de même identifiant est retiré : rien n'est inventé.
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut p = Pps::default();
    let mut ids = (None, None);
    let known = &*ctx;
    let mut opaque_end = false;
    let r = s
        .group("pic_parameter_set_rbsp", |s| {
            opaque_end = body(known, s, &mut p, &mut ids)?;
            Ok(())
        })
        .and_then(|()| if opaque_end { Ok(()) } else { nal::trailing(s) });
    match ids {
        (Some(id), Some(sps_id)) => {
            p.id = id;
            p.sps_id = sps_id;
            p.complete = r.is_ok() && !opaque_end;
            ctx.pps[usize::from(id)] = Some(Box::new(p));
            *unit = Unit::Pps { id, sps_id };
        }
        (Some(id), None) => ctx.pps[usize::from(id)] = None,
        _ => {}
    }
    r
}

/// Corps du PPS ; rend `true` si sa fin est restée opaque (listes à compter sans le SPS).
fn body<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    p: &mut Pps,
    ids: &mut (Option<u8>, Option<u8>),
) -> Result<bool, BitError> {
    let id = s.ue("pic_parameter_set_id")?;
    if id > 255 {
        return s.stop(&rules::PPS_ID, i64::from(id));
    }
    ids.0 = Some(sat8(id));
    let sps_id = s.ue("seq_parameter_set_id")?;
    ids.1 = Some(sat8(sps_id));
    let from_sps = u8::try_from(sps_id)
        .ok()
        .and_then(|i| ctx.sps(i))
        // Un SPS rangé sans son format de chrominance ni ses profondeurs ne sert à rien ici :
        // il compte comme absent (même conduite que F21).
        .filter(|s| s.chroma_ok)
        .map(|s| FromSps {
            chroma_format_idc: s.chroma_format_idc,
            qp_bd_offset: 6 * (i64::from(s.bit_depth_luma) - 8),
        });
    p.cabac = s.flag("entropy_coding_mode_flag")?;
    p.bottom_field_pic_order_in_frame_present =
        s.flag("bottom_field_pic_order_in_frame_present_flag")?;
    p.picture_ok = true;
    slice_groups(s, p)?;
    for (k, name) in [
        "num_ref_idx_l0_default_active_minus1",
        "num_ref_idx_l1_default_active_minus1",
    ]
    .into_iter()
    .enumerate()
    {
        let n = s.ue(name)?;
        if n > 31 {
            s.fault(&rules::PPS_REF_IDX, i64::from(n));
        }
        p.num_ref_idx_default[k] = sat8(n.saturating_add(1));
    }
    p.weighted_pred = s.flag("weighted_pred_flag")?;
    p.weighted_bipred_idc = sat8(s.u("weighted_bipred_idc", 2)?);
    // Sans SPS, QpBdOffsetY est inconnu : pas de borne basse pour pic_init_qp_minus26. Celle de
    // pic_init_qs_minus26 (−26) ne dépend pas du SPS (§7.4.2.2).
    let qp_low = from_sps.map(|f| -(26 + f.qp_bd_offset));
    p.pic_init_qp = qp(s, "pic_init_qp_minus26", qp_low, 25)?.saturating_add(26);
    qp(s, "pic_init_qs_minus26", Some(-26), 25)?;
    qp(s, "chroma_qp_index_offset", Some(-12), 12)?;
    p.deblocking_filter_control_present = s.flag("deblocking_filter_control_present_flag")?;
    s.flag("constrained_intra_pred_flag")?;
    p.redundant_pic_cnt_present = s.flag("redundant_pic_cnt_present_flag")?;
    p.core_ok = true;
    if s.bits.more_rbsp_data() {
        let t8 = s.flag("transform_8x8_mode_flag")?;
        p.transform_8x8_mode = Some(t8);
        if s.flag("pic_scaling_matrix_present_flag")? {
            // F21 : avec transform_8x8_mode_flag, le nombre de listes suit chroma_format_idc ;
            // sans SPS, il est inconnu : la fin de l'unité reste opaque (voir l'en-tête).
            let extra = match (t8, from_sps.map(|f| f.chroma_format_idc)) {
                (false, _) => 0,
                (true, None) => {
                    let rest = s.bits.bits_left();
                    s.opaque("rbsp_data", rest)?;
                    return Ok(true);
                }
                (true, Some(3)) => 6,
                (true, Some(_)) => 2,
            };
            sps::scaling_lists(s, "pic_scaling_list_present_flag", 6 + extra)?;
        }
        qp(s, "second_chroma_qp_index_offset", Some(-12), 12)?;
    }
    Ok(false)
}

/// Champ `se(v)` de QP, faute `PPS_QP` hors de `[lo, hi]` ; `lo = None` : borne basse
/// inconnue, non contrôlée.
fn qp<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
    lo: Option<i64>,
    hi: i64,
) -> Result<i32, BitError> {
    let raw = s.se(name)?;
    let v = i64::from(raw);
    if lo.is_some_and(|lo| v < lo) || v > hi {
        s.fault(&rules::PPS_QP, v);
    }
    Ok(raw)
}

fn slice_groups<R: Recorder>(s: &mut Syntax<'_, '_, R>, p: &mut Pps) -> Result<(), BitError> {
    let n = s.ue("num_slice_groups_minus1")?;
    if n > 7 {
        return s.stop(&rules::PPS_SLICE_GROUPS, i64::from(n));
    }
    p.slice_groups = sat8(n + 1);
    if n == 0 {
        return Ok(());
    }
    let map = s.ue("slice_group_map_type")?;
    if map > 6 {
        return s.stop(&rules::PPS_SLICE_GROUPS, i64::from(map));
    }
    p.slice_group_map_type = sat8(map);
    match map {
        0 => {
            for i in 0..=n {
                s.at(&[i]).ue("run_length_minus1")?;
            }
        }
        2 => {
            for i in 0..n {
                s.at(&[i]).ue("top_left")?;
                s.at(&[i]).ue("bottom_right")?;
            }
        }
        3..=5 => {
            s.flag("slice_group_change_direction_flag")?;
            p.slice_group_change_rate = s.ue("slice_group_change_rate_minus1")?.saturating_add(1);
        }
        6 => {
            let size = s.ue("pic_size_in_map_units_minus1")?;
            p.pic_size_in_map_units = size.saturating_add(1);
            // Ceil(Log2(num_slice_groups_minus1 + 1)) bits.
            let bits = 32 - n.leading_zeros();
            for i in 0..=size {
                s.at(&[i]).u("slice_group_id", bits)?;
            }
        }
        _ => {}
    }
    Ok(())
}
