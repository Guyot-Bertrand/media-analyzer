//! VUI (§E.1.1) et HRD (§E.1.2).
//!
//! Interprétation de `time_scale` : fréquence d'images `time_scale / (2 × num_units_in_tick)`
//! (`syn-rate`, fraction non réduite : « 50/2 » pour 25 images/s). C'est la convention usuelle
//! de H.264 (§E.2.1 : un tic est la plus petite durée, celle d'un champ ; une image en dure
//! deux) ; un flux qui compte un tic par image (rare) est affiché à la moitié de sa fréquence.

use crate::{Hrd, Restriction, Timing, Vui, labels, rules, sat8};
use ma_bits::labels::{
    bit_rate, chroma_sample_loc, colour_primaries, cpb_size, matrix_coefficients,
    transfer_characteristics, video_format,
};
use ma_bits::rules::RATE;
use ma_bits::{BitError, Recorder, Syntax, sat32};
use ma_core::facts::HrdRate;
use ma_core::{Interp, Label};

/// Lit `vui_parameters` dans `out`, gardé même si la lecture échoue en route.
pub(crate) fn read<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    out: &mut Option<Vui>,
) -> Result<(), BitError> {
    let v = out.insert(Vui::default());
    s.group("vui_parameters", |s| body(s, v))
}

fn body<R: Recorder>(s: &mut Syntax<'_, '_, R>, v: &mut Vui) -> Result<(), BitError> {
    if s.flag("aspect_ratio_info_present_flag")? {
        let idc = sat8(s.u("aspect_ratio_idc", 8)?);
        s.interp(labels::aspect_ratio(idc));
        if (17..=254).contains(&idc) {
            s.fault(&rules::VUI_ASPECT_RATIO, i64::from(idc));
        }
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
            let code = sat8(s.u("matrix_coefficients", 8)?);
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
    if s.flag("timing_info_present_flag")? {
        let ticks = sat32(s.u("num_units_in_tick", 32)?);
        if ticks == 0 {
            s.fault(&rules::VUI_TIMING, 0);
        }
        let scale = sat32(s.u("time_scale", 32)?);
        if scale == 0 {
            s.fault(&rules::VUI_TIMING, 0);
        } else if ticks != 0 {
            // Fréquence d'images, convention usuelle : une image = deux tics.
            s.interp(Interp::Msg(Label {
                id: RATE.id,
                args: [i64::from(scale), 2 * i64::from(ticks), 0, 0],
            }));
        }
        let fixed = s.flag("fixed_frame_rate_flag")?;
        v.timing = Some(Timing {
            num_units_in_tick: ticks,
            time_scale: scale,
            fixed_frame_rate: fixed,
        });
    }
    let nal = s.flag("nal_hrd_parameters_present_flag")?;
    if nal {
        hrd(s, v.nal_hrd.insert(Hrd::default()))?;
    }
    let vcl = s.flag("vcl_hrd_parameters_present_flag")?;
    if vcl {
        hrd(s, v.vcl_hrd.insert(Hrd::default()))?;
    }
    if nal || vcl {
        v.low_delay_hrd = Some(s.flag("low_delay_hrd_flag")?);
    }
    v.hrd_known = true;
    v.pic_struct_present = s.flag("pic_struct_present_flag")?;
    if s.flag("bitstream_restriction_flag")? {
        s.flag("motion_vectors_over_pic_boundaries_flag")?;
        for name in [
            "max_bytes_per_pic_denom",
            "max_bits_per_mb_denom",
            "log2_max_mv_length_horizontal",
        ] {
            s.ue(name)?;
        }
        v.restriction = Some(Restriction {
            log2_max_mv_length_vertical: s.ue("log2_max_mv_length_vertical")?,
            max_num_reorder_frames: s.ue("max_num_reorder_frames")?,
            max_dec_frame_buffering: s.ue("max_dec_frame_buffering")?,
        });
    }
    Ok(())
}

fn hrd<R: Recorder>(s: &mut Syntax<'_, '_, R>, h: &mut Hrd) -> Result<(), BitError> {
    s.group("hrd_parameters", |s| {
        let cpb = s.ue("cpb_cnt_minus1")?;
        if cpb > 31 {
            return s.stop(&rules::HRD_CPB_CNT, i64::from(cpb));
        }
        h.cpb_cnt = sat8(cpb + 1);
        let rate_scale = sat8(s.u("bit_rate_scale", 4)?);
        let size_scale = sat8(s.u("cpb_size_scale", 4)?);
        for i in 0..=cpb {
            let rate = s.at(&[i]).ue("bit_rate_value_minus1")?;
            let declared = HrdRate::from_syntax((rate, rate_scale), (0, 0), false).bit_rate;
            s.interp(bit_rate(declared));
            let size = s.at(&[i]).ue("cpb_size_value_minus1")?;
            let bits = HrdRate::from_syntax((0, 0), (size, size_scale), false).cpb_size;
            s.interp(cpb_size(bits, declared));
            let cbr = s.at(&[i]).flag("cbr_flag")?;
            h.rates.push(HrdRate::from_syntax(
                (rate, rate_scale),
                (size, size_scale),
                cbr,
            ));
        }
        h.initial_cpb_removal_delay_length =
            sat8(s.u("initial_cpb_removal_delay_length_minus1", 5)? + 1);
        h.cpb_removal_delay_length = sat8(s.u("cpb_removal_delay_length_minus1", 5)? + 1);
        h.dpb_output_delay_length = sat8(s.u("dpb_output_delay_length_minus1", 5)? + 1);
        h.time_offset_length = sat8(s.u("time_offset_length", 5)?);
        Ok(())
    })
}
