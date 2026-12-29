//! En-tête de GOP (§6.2.2.6), en-tête d'image (§6.2.3), extension de codage d'image
//! (§6.2.3.1), données utilisateur (§6.2.2.2.2).

use crate::sequence::marker;
use crate::{Context, Place, Unit, labels, rules, sat8, sat16, sat32, tail};
use ma_bits::{BitError, Recorder, Syntax, UserData, userdata};
use ma_core::Timecode;

/// `group_of_pictures_header` ; `time_code` est détaillé d'après la table 6-11.
pub(crate) fn gop<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    ctx.place = Place::Gop;
    let mut timecode = Timecode::default();
    *out = Unit::Gop {
        timecode,
        closed_gop: false,
        broken_link: false,
    };
    s.group("group_of_pictures_header", |s| {
        s.u("group_start_code", 8)?;
        s.group("time_code", |s| {
            timecode.drop_frame = s.flag("drop_frame_flag")?;
            timecode.hours = sat8(s.u("time_code_hours", 5)?);
            if timecode.hours > 23 {
                s.fault(&rules::TIME_CODE, i64::from(timecode.hours));
            }
            timecode.minutes = sat8(s.u("time_code_minutes", 6)?);
            if timecode.minutes > 59 {
                s.fault(&rules::TIME_CODE, i64::from(timecode.minutes));
            }
            marker(s, &rules::MARKER_BIT_TIME_CODE)?;
            timecode.seconds = sat8(s.u("time_code_seconds", 6)?);
            if timecode.seconds > 59 {
                s.fault(&rules::TIME_CODE, i64::from(timecode.seconds));
            }
            timecode.frames = sat16(s.u("time_code_pictures", 6)?);
            Ok(())
        })?;
        let closed_gop = s.flag("closed_gop")?;
        let broken_link = s.flag("broken_link")?;
        *out = Unit::Gop {
            timecode,
            closed_gop,
            broken_link,
        };
        tail(s)
    })
}

/// `extra_bit_*` et `extra_information_*[k]` tant que le bit vaut 1, puis le bit à 0.
pub(crate) fn extra_information<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    bit: &'static str,
    info: &'static str,
) -> Result<(), BitError> {
    let mut k = 0u32;
    while s.flag(bit)? {
        s.at(&[k]).u(info, 8)?;
        k = k.saturating_add(1);
    }
    Ok(())
}

/// `picture_header`.
pub(crate) fn picture_header<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    ctx.place = Place::AfterPicHeader;
    // Sans extension de codage d'image (MPEG-1), l'image est entière.
    ctx.field_picture = false;
    *out = Unit::Picture {
        temporal_reference: 0,
        picture_coding_type: 0,
        vbv_delay: None,
    };
    let mpeg2 = ctx.seq.is_some_and(|q| !q.mpeg1);
    s.group("picture_header", |s| {
        s.u("picture_start_code", 8)?;
        let tr = sat16(s.u("temporal_reference", 10)?);
        let ty = sat8(s.u("picture_coding_type", 3)?);
        s.interp(labels::picture_coding_type(ty));
        if ty == 0 || ty >= 5 || (ty == 4 && mpeg2) {
            s.fault(&rules::PICTURE_TYPE, i64::from(ty));
        }
        let picture = |vbv_delay| Unit::Picture {
            temporal_reference: tr,
            picture_coding_type: ty,
            vbv_delay,
        };
        *out = picture(None);
        let vbv_delay = sat16(s.u("vbv_delay", 16)?);
        if let Some(i) = labels::vbv_delay(vbv_delay) {
            s.interp(i);
        }
        *out = picture(Some(vbv_delay));
        if ty == 2 || ty == 3 {
            s.flag("full_pel_forward_vector")?;
            s.u("forward_f_code", 3)?;
        }
        if ty == 3 {
            s.flag("full_pel_backward_vector")?;
            s.u("backward_f_code", 3)?;
        }
        extra_information(s, "extra_bit_picture", "extra_information_picture")?;
        tail(s)
    })
}

/// `picture_coding_extension` après l'identifiant (dans le groupe de l'extension).
pub(crate) fn coding_extension<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    for (i, j) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let f = s.at(&[i, j]).u("f_code", 4)?;
        if f == 0 || (10..=14).contains(&f) {
            s.fault(&rules::F_CODE, i64::try_from(f).unwrap_or(0));
        }
    }
    s.u("intra_dc_precision", 2)?;
    let structure = sat8(s.u("picture_structure", 2)?);
    s.interp(labels::picture_structure(structure));
    if structure == 0 {
        s.fault(&rules::PICTURE_STRUCTURE, 0);
    }
    ctx.field_picture = structure == 1 || structure == 2;
    *out = Unit::PictureCodingExtension {
        picture_structure: structure,
        top_field_first: false,
        repeat_first_field: false,
        progressive_frame: false,
    };
    let top_field_first = s.flag("top_field_first")?;
    for name in [
        "frame_pred_frame_dct",
        "concealment_motion_vectors",
        "q_scale_type",
        "intra_vlc_format",
        "alternate_scan",
    ] {
        s.flag(name)?;
    }
    let repeat_first_field = s.flag("repeat_first_field")?;
    s.flag("chroma_420_type")?;
    let progressive_frame = s.flag("progressive_frame")?;
    *out = Unit::PictureCodingExtension {
        picture_structure: structure,
        top_field_first,
        repeat_first_field,
        progressive_frame,
    };
    if s.flag("composite_display_flag")? {
        s.flag("v_axis")?;
        s.u("field_sequence", 3)?;
        s.flag("sub_carrier")?;
        s.u("burst_amplitude", 7)?;
        s.u("sub_carrier_phase", 8)?;
    }
    tail(s)
}

/// `user_data` : tout le reste de l'unité, zéros de fin compris (comme `trace_headers`).
pub(crate) fn user_data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    *out = Unit::UserData {
        afd: None,
        captions: false,
    };
    s.group("user_data", |s| {
        s.u("user_data_start_code", 8)?;
        let size = sat32(s.bits.bits_left() / 8);
        let found = userdata::mpeg2_user_data(s, size)?;
        *out = Unit::UserData {
            afd: match found {
                UserData::Afd { active_format } => active_format,
                _ => None,
            },
            captions: matches!(found, UserData::Captions(_)),
        };
        Ok(())
    })
}
