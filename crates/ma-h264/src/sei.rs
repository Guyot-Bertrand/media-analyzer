//! SEI (H.264 §7.3.2.3, annexe D) : chaque message est un groupe `sei_message` (cadre commun
//! de `ma_bits::sei`), sa charge est lue bornée à `payloadSize`.
//!
//! Charges détaillées : `recovery_point` (§D.1.8), `user_data_unregistered` (§D.1.7),
//! `user_data_registered_itu_t_t35` (§D.1.6, `ma_bits::userdata`), les SEI HDR communes à HEVC
//! (`mastering_display_colour_volume`, `content_light_level_info`,
//! `alternative_transfer_characteristics`) et, si
//! `Context::set_sei_sps` désigne un SPS avec VUI (D10), `buffering_period` (§D.1.2) et
//! `pic_timing` (§D.1.3). Les autres charges sont un champ opaque `sei_payload`. Après une
//! charge détaillée non alignée viennent `bit_equal_to_one` et `bit_equal_to_zero` (§D.1.1) ;
//! ce qui reste de la charge est une feuille opaque `sei_payload`.
//!
//! Une charge plus courte que sa syntaxe est une unité tronquée marquée sur son groupe ; la
//! lecture reprend au message suivant, que `payloadSize` situe.

use crate::{Context, Hrd, SeiInfo, Unit, Vui, labels, nal, rules, sat8};
use ma_bits::labels::{counting_type, ct_type, delay, pic_struct_h264};
use ma_bits::sei::{
    alternative_transfer, content_light, mastering_display, payload, sei_message_header,
    user_data_unregistered,
};
use ma_bits::userdata::{UserData, t35};
use ma_bits::{BitError, Recorder, Syntax};
use ma_core::Timecode;

/// Lit une unité SEI ; `Unit::Sei` même si la lecture échoue en route.
pub(crate) fn read<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let vui = ctx
        .sei_sps
        .and_then(|id| ctx.sps(id))
        .and_then(|sps| sps.vui.as_ref());
    let mut st = State {
        info: SeiInfo::default(),
        recovery_seen: false,
    };
    let r = s
        .group("sei_rbsp", |s| {
            loop {
                message(s, vui, &mut st)?;
                if !s.bits.more_rbsp_data() {
                    return Ok(());
                }
            }
        })
        .and_then(|()| nal::trailing(s));
    *unit = Unit::Sei(st.info);
    r
}

struct State {
    info: SeiInfo,
    /// Un message de type 6 a déjà été vu (lisible ou non) : il décide de
    /// `recovery_frame_cnt`.
    recovery_seen: bool,
}

fn message<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    vui: Option<&Vui>,
    st: &mut State,
) -> Result<(), BitError> {
    s.group("sei_message", |s| {
        let (ty, size) = sei_message_header(s, labels::sei_payload_type)?;
        st.info.messages = st.info.messages.saturating_add(1);
        let first_recovery = ty == 6 && !st.recovery_seen;
        st.recovery_seen |= ty == 6;
        payload(s, size, &rules::SEI_SIZE, |s| {
            let r = body(s, ty, size, vui, &mut st.info, first_recovery);
            // H.264 n'a pas de données d'extension de charge (§D.1.1) : les bits d'alignement
            // suivent toujours la charge détaillée. ma-h265 diffère à dessein
            // (`reserved_payload_extension_data`, H.265 §7.3.5).
            if r.is_ok() && !s.bits.is_byte_aligned() {
                s.flag("bit_equal_to_one")?;
                while !s.bits.is_byte_aligned() {
                    s.flag("bit_equal_to_zero")?;
                }
            }
            let rest = s.bits.bits_left();
            if rest > 0 {
                s.opaque("sei_payload", rest)?;
            }
            Ok(())
        })
    })
}

/// Charge détaillée de type `ty` ; une erreur est déjà marquée sur le groupe de la charge.
fn body<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    ty: u32,
    size: u32,
    vui: Option<&Vui>,
    info: &mut SeiInfo,
    first_recovery: bool,
) -> Result<(), BitError> {
    match (ty, vui) {
        (0, Some(vui)) => s.group("buffering_period", |s| buffering_period(s, vui)),
        (1, Some(vui)) => {
            let (pic_struct, tc) = s.group("pic_timing", |s| pic_timing(s, vui))?;
            info.pic_struct = info.pic_struct.or(pic_struct);
            info.timecode = info.timecode.or(tc);
            Ok(())
        }
        (4, _) => {
            match s.group("user_data_registered_itu_t_t35", |s| t35(s, size))? {
                UserData::Captions(_) => info.captions = true,
                UserData::Hdr10Plus { .. } => info.hdr10plus = true,
                UserData::Afd {
                    active_format: Some(af),
                } if info.afd.is_none() => info.afd = Some(af),
                _ => {}
            }
            Ok(())
        }
        (5, _) => s
            .group("user_data_unregistered", |s| {
                user_data_unregistered(s, size)
            })
            .map(drop),
        (6, _) => {
            let cnt = s.group("recovery_point", recovery_point);
            if first_recovery {
                info.recovery_frame_cnt = cnt.as_ref().ok().map(|r| r.0);
                info.recovery_broken_link = cnt.as_ref().is_ok_and(|r| r.1);
            }
            cnt.map(drop)
        }
        (137, _) => {
            let m = s.group("mastering_display_colour_volume", mastering_display)?;
            info.mastering = info.mastering.or(Some(m));
            Ok(())
        }
        (144, _) => {
            let l = s.group("content_light_level_info", content_light)?;
            info.content_light = info.content_light.or(Some(l));
            Ok(())
        }
        (147, _) => {
            let t = s.group("alternative_transfer_characteristics", alternative_transfer)?;
            info.alternative_transfer = info.alternative_transfer.or(Some(t));
            Ok(())
        }
        _ => Ok(()),
    }
}

fn recovery_point<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(u32, bool), BitError> {
    let cnt = s.ue("recovery_frame_cnt")?;
    s.flag("exact_match_flag")?;
    let broken_link = s.flag("broken_link_flag")?;
    s.u("changing_slice_group_idc", 2)?;
    Ok((cnt, broken_link))
}

/// HRD qui donne les longueurs des délais : NAL, sinon VCL (§D.2.3 : mêmes longueurs).
fn hrd(vui: &Vui) -> Option<&Hrd> {
    vui.nal_hrd.as_ref().or(vui.vcl_hrd.as_ref())
}

/// Lu avec le VUI du SPS désigné par `Context::set_sei_sps` (D10 : celui de la 1re tranche de
/// l'image), et non avec le SPS de son propre `seq_parameter_set_id`.
fn buffering_period<R: Recorder>(s: &mut Syntax<'_, '_, R>, vui: &Vui) -> Result<(), BitError> {
    s.ue("seq_parameter_set_id")?;
    for h in [&vui.nal_hrd, &vui.vcl_hrd].into_iter().flatten() {
        let len = u32::from(h.initial_cpb_removal_delay_length);
        for i in 0..u32::from(h.cpb_cnt) {
            for name in [
                "initial_cpb_removal_delay",
                "initial_cpb_removal_delay_offset",
            ] {
                let v = s.at(&[i]).u(name, len)?;
                clock_90k(s, v);
            }
        }
    }
    Ok(())
}

/// Délai en périodes de l'horloge à 90 kHz.
fn clock_90k<R: Recorder>(s: &mut Syntax<'_, '_, R>, v: u64) {
    if let Some(i) = delay(v, 1, 90_000) {
        s.interp(i);
    }
}

/// `NumClockTS` d'après `pic_struct` (table D-1) ; 0 pour une valeur réservée.
fn clock_count(pic_struct: u64) -> u32 {
    match pic_struct {
        0..=2 => 1,
        3 | 4 | 7 => 2,
        5 | 6 | 8 => 3,
        _ => 0,
    }
}

/// `pic_timing` ; rend `pic_struct` et le premier horodatage présents.
fn pic_timing<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    vui: &Vui,
) -> Result<(Option<u8>, Option<Timecode>), BitError> {
    let hrd = hrd(vui);
    if let Some(h) = hrd {
        for (name, len) in [
            ("cpb_removal_delay", h.cpb_removal_delay_length),
            ("dpb_output_delay", h.dpb_output_delay_length),
        ] {
            let v = s.u(name, u32::from(len))?;
            let tick = vui.timing.as_ref();
            if let Some(i) = tick.and_then(|t| delay(v, t.num_units_in_tick, t.time_scale)) {
                s.interp(i);
            }
        }
    }
    let mut pic_struct = None;
    let mut first = None;
    if vui.pic_struct_present {
        let ps = s.u("pic_struct", 4)?;
        s.interp(pic_struct_h264(sat8(ps)));
        pic_struct = Some(sat8(ps));
        // Sans HRD, time_offset_length est déduit égal à 24 (§E.2.2, comme FFmpeg).
        let offset_len = hrd.map_or(24, |h| u32::from(h.time_offset_length));
        for i in 0..clock_count(ps) {
            if s.at(&[i]).flag("clock_timestamp_flag")? {
                let tc = clock_timestamp(s, offset_len)?;
                first = first.or(Some(tc));
            }
        }
    }
    Ok((pic_struct, first))
}

/// Horodatage d'horloge ; `drop_frame` = `cnt_dropped_flag` (comme `FFmpeg`).
fn clock_timestamp<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    offset_len: u32,
) -> Result<Timecode, BitError> {
    let ct = s.u("ct_type", 2)?;
    s.interp(ct_type(ct));
    s.flag("nuit_field_based_flag")?;
    let counting = s.u("counting_type", 5)?;
    s.interp(counting_type(counting));
    let full = s.flag("full_timestamp_flag")?;
    s.flag("discontinuity_flag")?;
    let drop_frame = s.flag("cnt_dropped_flag")?;
    let frames = u16::try_from(s.u("n_frames", 8)?).unwrap_or(0);
    let mut tc = Timecode {
        frames,
        drop_frame,
        ..Timecode::default()
    };
    if full {
        tc.seconds = sat8(s.u("seconds_value", 6)?);
        tc.minutes = sat8(s.u("minutes_value", 6)?);
        tc.hours = sat8(s.u("hours_value", 5)?);
    } else if s.flag("seconds_flag")? {
        tc.seconds = sat8(s.u("seconds_value", 6)?);
        if s.flag("minutes_flag")? {
            tc.minutes = sat8(s.u("minutes_value", 6)?);
            if s.flag("hours_flag")? {
                tc.hours = sat8(s.u("hours_value", 5)?);
            }
        }
    }
    if offset_len > 0 {
        s.i("time_offset", offset_len)?;
    }
    Ok(tc)
}
