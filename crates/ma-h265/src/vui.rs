//! VUI (§E.2.1), HRD (§E.2.2) et `sub_layer_hrd_parameters` (§E.2.3).
//!
//! Interprétation de `vui_time_scale` (et `vps_time_scale`) : fréquence d'images
//! `time_scale / num_units_in_tick` (`syn-rate`, fraction non réduite : « 50/1 »). En HEVC, un
//! tic d'horloge est la durée d'une image (§E.3.1), d'un champ quand `field_seq_flag` vaut 1 ; il
//! n'y a pas le facteur 2 de H.264. Une image peut durer plusieurs tics
//! (`elemental_duration_in_tc_minus1`, lu plus loin) : [`crate::facts`] en tient compte, pas cette
//! interprétation.

use crate::{Hrd, Timing, Vui, labels, rules, sat8, sat16, sat32};
use ma_bits::labels::{
    bit_rate, chroma_sample_loc, colour_primaries, cpb_size, matrix_coefficients,
    transfer_characteristics, video_format,
};
use ma_bits::rules::RATE;
use ma_bits::{BitError, Recorder, Rule, Syntax};
use ma_core::facts::HrdRate;
use ma_core::{Interp, Label};

/// Lit `vui_parameters` dans `out`, gardé même si la lecture échoue en route.
pub(crate) fn read<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    max_sub_minus1: u8,
    out: &mut Option<Vui>,
) -> Result<(), BitError> {
    let v = out.insert(Vui::default());
    s.group("vui_parameters", |s| body(s, max_sub_minus1, v))
}

/// `num_units_in_tick` et `time_scale` (noms donnés) ; `zero` : règle d'une valeur nulle.
pub(crate) fn timing<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    ticks_name: &'static str,
    scale_name: &'static str,
    zero: Option<&'static Rule>,
) -> Result<Timing, BitError> {
    let ticks = sat32(s.u(ticks_name, 32)?);
    if let (0, Some(rule)) = (ticks, zero) {
        s.fault(rule, 0);
    }
    let scale = sat32(s.u(scale_name, 32)?);
    if let (0, Some(rule)) = (scale, zero) {
        s.fault(rule, 0);
    }
    if ticks != 0 && scale != 0 {
        s.interp(Interp::Msg(Label {
            id: RATE.id,
            args: [i64::from(scale), i64::from(ticks), 0, 0],
        }));
    }
    Ok(Timing {
        num_units_in_tick: ticks,
        time_scale: scale,
    })
}

fn body<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    max_sub_minus1: u8,
    v: &mut Vui,
) -> Result<(), BitError> {
    if s.flag("aspect_ratio_info_present_flag")? {
        let idc = sat8(s.u("aspect_ratio_idc", 8)?);
        s.interp(labels::aspect_ratio(idc));
        v.sar = if idc == 255 {
            let width = sat32(s.u("sar_width", 16)?);
            let height = sat32(s.u("sar_height", 16)?);
            Some((width, height))
        } else {
            labels::sar_of(idc)
        };
    }
    if s.flag("overscan_info_present_flag")? {
        s.flag("overscan_appropriate_flag")?;
    }
    if s.flag("video_signal_type_present_flag")? {
        let format = sat8(s.u("video_format", 3)?);
        s.interp(video_format(format));
        v.video_format = Some(format);
        v.full_range = Some(s.flag("video_full_range_flag")?);
        if s.flag("colour_description_present_flag")? {
            let code = sat8(s.u("colour_primaries", 8)?);
            s.interp(colour_primaries(code));
            v.colour_primaries = Some(code);
            let code = sat8(s.u("transfer_characteristics", 8)?);
            s.interp(transfer_characteristics(code));
            v.transfer_characteristics = Some(code);
            let code = sat8(s.u("matrix_coeffs", 8)?);
            s.interp(matrix_coefficients(code));
            v.matrix_coefficients = Some(code);
        }
    }
    if s.flag("chroma_loc_info_present_flag")? {
        let top = s.ue("chroma_sample_loc_type_top_field")?;
        s.interp(chroma_sample_loc(top));
        let bottom = s.ue("chroma_sample_loc_type_bottom_field")?;
        s.interp(chroma_sample_loc(bottom));
        v.chroma_loc = Some((sat8(top), sat8(bottom)));
    }
    s.flag("neutral_chroma_indication_flag")?;
    v.field_seq = s.flag("field_seq_flag")?;
    v.frame_field_info_present = s.flag("frame_field_info_present_flag")?;
    if s.flag("default_display_window_flag")? {
        for name in [
            "def_disp_win_left_offset",
            "def_disp_win_right_offset",
            "def_disp_win_top_offset",
            "def_disp_win_bottom_offset",
        ] {
            s.ue(name)?;
        }
    }
    if s.flag("vui_timing_info_present_flag")? {
        v.timing = Some(timing(
            s,
            "vui_num_units_in_tick",
            "vui_time_scale",
            Some(&rules::VUI_TIMING),
        )?);
        if s.flag("vui_poc_proportional_to_timing_flag")? {
            s.ue("vui_num_ticks_poc_diff_one_minus1")?;
        }
        if s.flag("vui_hrd_parameters_present_flag")? {
            hrd(s, true, max_sub_minus1, v.hrd.insert(Hrd::default()))?;
        }
    }
    v.hrd_known = true;
    if s.flag("bitstream_restriction_flag")? {
        s.flag("tiles_fixed_structure_flag")?;
        s.flag("motion_vectors_over_pic_boundaries_flag")?;
        s.flag("restricted_ref_pic_lists_flag")?;
        for name in [
            "min_spatial_segmentation_idc",
            "max_bytes_per_pic_denom",
            "max_bits_per_min_cu_denom",
            "log2_max_mv_length_horizontal",
            "log2_max_mv_length_vertical",
        ] {
            s.ue(name)?;
        }
    }
    Ok(())
}

/// `hrd_parameters( common, max_sub_minus1 )`. Sans les paramètres communs (`common` faux,
/// `cprms_present_flag` = 0 dans un VPS), `h` garde ceux du précédent (§E.3.2).
pub(crate) fn hrd<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    common: bool,
    max_sub_minus1: u8,
    h: &mut Hrd,
) -> Result<(), BitError> {
    h.complete = false;
    s.group("hrd_parameters", |s| {
        if common {
            common_info(s, h)?;
        }
        for i in 0..=u32::from(max_sub_minus1) {
            // Seuls la durée et les débits de la dernière sous-couche restent.
            h.picture_ticks = None;
            h.nal_rates.clear();
            h.vcl_rates.clear();
            let general = s.at(&[i]).flag("fixed_pic_rate_general_flag")?;
            h.fixed_across = general;
            // fixed_pic_rate_within_cvs_flag vaut 1 quand fixed_pic_rate_general_flag vaut 1.
            let cvs = general || s.at(&[i]).flag("fixed_pic_rate_within_cvs_flag")?;
            let low_delay = if cvs {
                let ticks = s.at(&[i]).ue("elemental_duration_in_tc_minus1")?;
                // 0 à 2 047 (§E.3.2).
                h.picture_ticks = u16::try_from(ticks).ok().filter(|t| *t < 2_048);
                h.picture_ticks = h.picture_ticks.map(|t| t + 1);
                false
            } else {
                s.at(&[i]).flag("low_delay_hrd_flag")?
            };
            h.low_delay = low_delay;
            let cpb = if low_delay {
                0
            } else {
                let c = s.at(&[i]).ue("cpb_cnt_minus1")?;
                if c > 31 {
                    return s.stop(&rules::HRD_CPB_CNT, i64::from(c));
                }
                c
            };
            h.cpb_cnt = sat8(cpb + 1);
            let sub_pic = h.sub_pic_params;
            let scales = (h.bit_rate_scale, h.cpb_size_scale);
            for (present, rates) in [(h.nal, &mut h.nal_rates), (h.vcl, &mut h.vcl_rates)] {
                if present {
                    s.at(&[i]).group("sub_layer_hrd_parameters", |s| {
                        sub_layer(s, cpb, sub_pic, scales, rates)
                    })?;
                }
            }
        }
        h.complete = true;
        Ok(())
    })
}

/// Paramètres communs ; longueurs implicites de 24 bits sans HRD NAL ni VCL (§E.3.2).
fn common_info<R: Recorder>(s: &mut Syntax<'_, '_, R>, h: &mut Hrd) -> Result<(), BitError> {
    *h = Hrd {
        initial_cpb_removal_delay_length: 24,
        au_cpb_removal_delay_length: 24,
        dpb_output_delay_length: 24,
        ..Hrd::default()
    };
    h.nal = s.flag("nal_hrd_parameters_present_flag")?;
    h.vcl = s.flag("vcl_hrd_parameters_present_flag")?;
    if !(h.nal || h.vcl) {
        return Ok(());
    }
    h.sub_pic_params = s.flag("sub_pic_hrd_params_present_flag")?;
    if h.sub_pic_params {
        h.tick_divisor = sat16(s.u("tick_divisor_minus2", 8)? + 2);
        h.du_cpb_removal_delay_increment_length =
            sat8(s.u("du_cpb_removal_delay_increment_length_minus1", 5)? + 1);
        h.sub_pic_cpb_params_in_pic_timing_sei =
            s.flag("sub_pic_cpb_params_in_pic_timing_sei_flag")?;
        h.dpb_output_delay_du_length = sat8(s.u("dpb_output_delay_du_length_minus1", 5)? + 1);
    }
    h.bit_rate_scale = sat8(s.u("bit_rate_scale", 4)?);
    h.cpb_size_scale = sat8(s.u("cpb_size_scale", 4)?);
    if h.sub_pic_params {
        s.u("cpb_size_du_scale", 4)?;
    }
    h.initial_cpb_removal_delay_length =
        sat8(s.u("initial_cpb_removal_delay_length_minus1", 5)? + 1);
    h.au_cpb_removal_delay_length = sat8(s.u("au_cpb_removal_delay_length_minus1", 5)? + 1);
    h.dpb_output_delay_length = sat8(s.u("dpb_output_delay_length_minus1", 5)? + 1);
    Ok(())
}

/// `sub_layer_hrd_parameters` : `cpb + 1` entrées, rangées dans `rates` ; `scales` :
/// `bit_rate_scale`, `cpb_size_scale`.
fn sub_layer<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    cpb: u32,
    sub_pic: bool,
    scales: (u8, u8),
    rates: &mut Vec<HrdRate>,
) -> Result<(), BitError> {
    for k in 0..=cpb {
        let rate = s.at(&[k]).ue("bit_rate_value_minus1")?;
        let declared = HrdRate::from_syntax((rate, scales.0), (0, 0), false).bit_rate;
        s.interp(bit_rate(declared));
        let size = s.at(&[k]).ue("cpb_size_value_minus1")?;
        let bits = HrdRate::from_syntax((0, 0), (size, scales.1), false).cpb_size;
        s.interp(cpb_size(bits, declared));
        if sub_pic {
            s.at(&[k]).ue("cpb_size_du_value_minus1")?;
            s.at(&[k]).ue("bit_rate_du_value_minus1")?;
        }
        let cbr = s.at(&[k]).flag("cbr_flag")?;
        rates.push(HrdRate::from_syntax(
            (rate, scales.0),
            (size, scales.1),
            cbr,
        ));
    }
    Ok(())
}
