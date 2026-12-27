//! VPS (§7.3.2.1) et `sub_layer_ordering_info`, commun au VPS et au SPS.

use crate::{Context, Hrd, Ptl, Unit, Vps, nal, ptl, rules, sat8, vui};
use ma_bits::{BitError, Recorder, Syntax};

/// Lit le VPS et le range, même en erreur, dès que son identifiant est lu.
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut v = Vps::default();
    let mut id = None;
    let r = s
        .group("video_parameter_set_rbsp", |s| body(s, &mut v, &mut id))
        .and_then(|()| nal::trailing(s));
    v.complete = r.is_ok();
    if let Some(id) = id {
        v.id = id;
        ctx.vps[usize::from(id)] = Some(Box::new(v));
        *unit = Unit::Vps { id };
    }
    r
}

fn body<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    v: &mut Vps,
    id: &mut Option<u8>,
) -> Result<(), BitError> {
    *id = Some(sat8(s.u("vps_video_parameter_set_id", 4)?));
    v.base_layer_internal = s.flag("vps_base_layer_internal_flag")?;
    s.flag("vps_base_layer_available_flag")?;
    v.max_layers_minus1 = sat8(s.u("vps_max_layers_minus1", 6)?);
    let msl = s.u("vps_max_sub_layers_minus1", 3)?;
    if msl > 6 {
        return s.stop(&rules::MAX_SUB_LAYERS, i64::try_from(msl).unwrap_or(0));
    }
    let msl = sat8(msl);
    v.max_sub_layers = msl + 1;
    s.flag("vps_temporal_id_nesting_flag")?;
    let reserved = s.u("vps_reserved_0xffff_16bits", 16)?;
    if reserved != 0xFFFF {
        s.fault(&rules::VPS_RESERVED, i64::try_from(reserved).unwrap_or(0));
    }
    ptl::read(s, msl, &mut Ptl::default())?;
    sub_layer_ordering(s, &VPS_ORDERING, msl)?;
    let max_layer_id = sat8(s.u("vps_max_layer_id", 6)?);
    let sets = s.ue("vps_num_layer_sets_minus1")?;
    if sets > 1023 {
        s.fault(&rules::VPS_LAYER_SETS, i64::from(sets));
    }
    // Chaque tour lit au moins un bit : la boucle est bornée par les données.
    for i in 1..=sets {
        for j in 0..=u32::from(max_layer_id) {
            s.at(&[i, j]).flag("layer_id_included_flag")?;
        }
    }
    if s.flag("vps_timing_info_present_flag")? {
        v.timing = Some(vui::timing(
            s,
            "vps_num_units_in_tick",
            "vps_time_scale",
            None,
        )?);
        if s.flag("vps_poc_proportional_to_timing_flag")? {
            s.ue("vps_num_ticks_poc_diff_one_minus1")?;
        }
        let n = s.ue("vps_num_hrd_parameters")?;
        if u64::from(n) > u64::from(sets) + 1 {
            s.fault(&rules::VPS_HRD_COUNT, i64::from(n));
        }
        // Avec cprms_present_flag = 0, les paramètres communs sont ceux du précédent.
        let mut common = Hrd::default();
        for i in 0..n {
            let layer_set = s.at(&[i]).ue("hrd_layer_set_idx")?;
            let cprms = i == 0 || s.at(&[i]).flag("cprms_present_flag")?;
            vui::hrd(s, cprms, msl, &mut common)?;
            if layer_set == 0 && v.hrd.is_none() {
                v.hrd = Some(common.clone());
            }
        }
    }
    if s.flag("vps_extension_flag")? {
        nal::extension_data(s, "vps_extension_data_flag")?;
    }
    Ok(())
}

/// Noms de `sub_layer_ordering_info` : drapeau de présence, puis les trois champs.
pub(crate) type OrderingNames = [&'static str; 4];

const VPS_ORDERING: OrderingNames = [
    "vps_sub_layer_ordering_info_present_flag",
    "vps_max_dec_pic_buffering_minus1",
    "vps_max_num_reorder_pics",
    "vps_max_latency_increase_plus1",
];

/// `*_sub_layer_ordering_info_present_flag`, puis le groupe `sub_layer_ordering_info` des
/// sous-couches décrites (toutes, ou la dernière seule). Rend les trois
/// champs de la dernière sous-couche (`HighestTid`), toujours lue.
pub(crate) fn sub_layer_ordering<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    names: &OrderingNames,
    max_sub_minus1: u8,
) -> Result<[u32; 3], BitError> {
    let all = s.flag(names[0])?;
    s.group("sub_layer_ordering_info", |s| {
        let first = if all { 0 } else { max_sub_minus1 };
        let mut last = [0; 3];
        for i in first..=max_sub_minus1 {
            for (out, name) in last.iter_mut().zip(&names[1..]) {
                *out = s.at(&[u32::from(i)]).ue(name)?;
            }
        }
        Ok(last)
    })
}
