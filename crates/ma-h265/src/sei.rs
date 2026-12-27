//! SEI préfixe et suffixe (§7.3.2.4, §7.3.5, annexe D) : chaque message est un groupe
//! `sei_message` (cadre commun de `ma_bits::sei`), sa charge est lue bornée à `payloadSize`.
//!
//! Charges détaillées : `user_data_registered_itu_t_t35` (§D.2.6, `ma_bits::userdata`) et
//! `user_data_unregistered` (§D.2.7) dans les deux sortes de SEI ; dans une SEI préfixe,
//! `recovery_point` (§D.2.8), `active_parameter_sets` (§D.2.21 ; `layer_sps_idx` avec le VPS
//! désigné, la suite de la charge opaque s'il est inconnu), `time_code` (§D.2.27), les SEI HDR
//! (`mastering_display_colour_volume`, `content_light_level_info`,
//! `alternative_transfer_characteristics`) et, si
//! `Context::set_sei_sps` désigne un SPS avec VUI (D10), `buffering_period` (§D.2.2, HRD requis)
//! et `pic_timing` (§D.2.3) ; dans une SEI suffixe, `decoded_picture_hash` (§D.2.20) si
//! `Context::set_sei_sps` désigne un SPS (le nombre de composantes suit `chroma_format_idc`,
//! D10). Les autres charges sont un champ opaque `sei_payload`.
//!
//! Fin de charge (§7.3.5, `sei_payload`) : après une charge détaillée qui ne finit pas sur un
//! octet, et s'il ne reste que de quoi s'aligner, `payload_bit_equal_to_one` et les
//! `payload_bit_equal_to_zero` ; sinon (données d'extension, `reserved_payload_extension_data`)
//! le reste de la charge est une feuille opaque `sei_payload`.
//!
//! Une charge plus courte que sa syntaxe est une unité tronquée marquée sur son groupe ; la
//! lecture reprend au message suivant, que `payloadSize` situe.

use crate::{Context, Hrd, SeiInfo, Unit, Vui, labels, nal, rules, sat8};
use ma_bits::labels::{counting_type, delay, msg, pic_struct_h265, source_scan_type};
use ma_bits::rules::RESERVED;
use ma_bits::sei::{
    alternative_transfer, content_light, mastering_display, payload, sei_message_header,
    user_data_unregistered,
};
use ma_bits::userdata::{UserData, t35};
use ma_bits::{BitError, Recorder, Syntax};
use ma_core::{Interp, Timecode};

/// Lit une unité SEI (type 39 préfixe, 40 suffixe) ; `Unit::Sei` même si la lecture échoue en
/// route.
pub(crate) fn read<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let sps = ctx.sei_sps.and_then(|id| ctx.sps(id));
    let mut st = State {
        ctx,
        prefix: ty == 39,
        vui: sps.and_then(|sps| sps.vui.as_ref()),
        chroma_format_idc: sps.map(|sps| sps.chroma_format_idc),
        info: SeiInfo::default(),
        recovery_seen: false,
    };
    let r = s
        .group("sei_rbsp", |s| {
            loop {
                message(s, &mut st)?;
                if !s.bits.more_rbsp_data() {
                    return Ok(());
                }
            }
        })
        .and_then(|()| nal::trailing(s));
    *unit = Unit::Sei(st.info);
    r
}

struct State<'v> {
    ctx: &'v Context,
    prefix: bool,
    /// VUI du SPS désigné par `Context::set_sei_sps` (D10).
    vui: Option<&'v Vui>,
    /// `chroma_format_idc` du SPS désigné par `Context::set_sei_sps` (D10).
    chroma_format_idc: Option<u8>,
    info: SeiInfo,
    /// Un message `recovery_point` a déjà été vu (lisible ou non) : il décide de
    /// `recovery_poc_cnt`.
    recovery_seen: bool,
}

fn message<R: Recorder>(s: &mut Syntax<'_, '_, R>, st: &mut State<'_>) -> Result<(), BitError> {
    s.group("sei_message", |s| {
        let (ty, size) = sei_message_header(s, labels::sei_payload_type)?;
        st.info.messages = st.info.messages.saturating_add(1);
        payload(s, size, &rules::SEI_SIZE, |s| {
            let r = body(s, ty, size, st);
            // Différent de ma-h264 à dessein : en HEVC, une charge peut porter des données
            // d'extension (`reserved_payload_extension_data`) avant les bits d'alignement ;
            // s'il reste plus qu'un alignement, tout le reste est opaque. H.264 n'a pas
            // d'extension de charge (§D.1.1) : les bits d'alignement suivent toujours la charge.
            let tail = s.bits.bits_left();
            if r.is_ok() && !s.bits.is_byte_aligned() && tail < 8 {
                s.flag("payload_bit_equal_to_one")?;
                while !s.bits.is_byte_aligned() {
                    s.flag("payload_bit_equal_to_zero")?;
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
    st: &mut State<'_>,
) -> Result<(), BitError> {
    let info = &mut st.info;
    match (ty, st.prefix) {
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
        (0, true) => match st.vui.and_then(|v| v.hrd.as_ref()) {
            Some(hrd) => s.group("buffering_period", |s| buffering_period(s, hrd)),
            None => Ok(()),
        },
        (1, true) => match st.vui {
            Some(vui) => {
                let pic_struct = s.group("pic_timing", |s| pic_timing(s, vui))?;
                info.pic_struct = info.pic_struct.or(pic_struct);
                Ok(())
            }
            None => Ok(()),
        },
        (6, true) => {
            let first = !st.recovery_seen;
            st.recovery_seen = true;
            let cnt = s.group("recovery_point", recovery_point);
            if first {
                info.recovery_poc_cnt = cnt.as_ref().ok().map(|r| r.0);
                info.recovery_exact_match = cnt.as_ref().is_ok_and(|r| r.2);
                info.recovery_broken_link = cnt.as_ref().is_ok_and(|r| r.1);
            }
            cnt.map(drop)
        }
        (129, true) => s.group("active_parameter_sets", |s| {
            active_parameter_sets(s, st.ctx)
        }),
        (132, false) => match st.chroma_format_idc {
            Some(chroma) => s.group("decoded_picture_hash", |s| decoded_picture_hash(s, chroma)),
            None => Ok(()),
        },
        (136, true) => {
            let tc = s.group("time_code", time_code)?;
            if info.timecode.is_none() {
                info.timecode = tc;
            }
            Ok(())
        }
        (137, true) => {
            let m = s.group("mastering_display_colour_volume", mastering_display)?;
            info.mastering = info.mastering.or(Some(m));
            Ok(())
        }
        (144, true) => {
            let l = s.group("content_light_level_info", content_light)?;
            info.content_light = info.content_light.or(Some(l));
            Ok(())
        }
        (147, true) => {
            let t = s.group("alternative_transfer_characteristics", alternative_transfer)?;
            info.alternative_transfer = info.alternative_transfer.or(Some(t));
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `active_parameter_sets` (§D.2.21). `layer_sps_idx` court de `vps_base_layer_internal_flag`
/// à `MaxLayersMinus1` = Min(62, `vps_max_layers_minus1`) du VPS désigné ; s'il est inconnu, la
/// suite de la charge est opaque.
fn active_parameter_sets<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    ctx: &Context,
) -> Result<(), BitError> {
    let vps_id = sat8(s.u("active_video_parameter_set_id", 4)?);
    s.flag("self_contained_cvs_flag")?;
    s.flag("no_parameter_set_update_flag")?;
    let n = s.ue("num_sps_ids_minus1")?;
    for i in 0..=n {
        s.at(&[i]).ue("active_seq_parameter_set_id")?;
    }
    if let Some(v) = ctx.vps(vps_id) {
        for i in u32::from(v.base_layer_internal)..=u32::from(v.max_layers_minus1.min(62)) {
            s.at(&[i]).ue("layer_sps_idx")?;
        }
    } else {
        let rest = s.bits.bits_left();
        if rest > 0 {
            s.opaque("sei_payload", rest)?;
        }
    }
    Ok(())
}

/// `decoded_picture_hash` (§D.2.20) : une empreinte par composante (une seule en monochrome) ;
/// `hash_type` réservé (> 2) : rien de plus n'est lu.
fn decoded_picture_hash<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    chroma_format_idc: u8,
) -> Result<(), BitError> {
    let hash_type = s.u("hash_type", 8)?;
    s.interp(match hash_type {
        0 => Interp::Name("MD5"),
        1 => Interp::Name("CRC"),
        2 => Interp::Name("checksum"),
        _ => msg(RESERVED, []),
    });
    let comps = if chroma_format_idc == 0 { 1 } else { 3 };
    for c in 0..comps {
        match hash_type {
            0 => {
                for i in 0..16 {
                    s.at(&[c, i]).u("picture_md5", 8)?;
                }
            }
            1 => {
                s.at(&[c]).u("picture_crc", 16)?;
            }
            2 => {
                s.at(&[c]).u("picture_checksum", 32)?;
            }
            _ => break,
        }
    }
    Ok(())
}

/// `(recovery_poc_cnt, broken_link_flag, exact_match_flag)`.
fn recovery_point<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(i32, bool, bool), BitError> {
    let cnt = s.se("recovery_poc_cnt")?;
    let exact = s.flag("exact_match_flag")?;
    let broken_link = s.flag("broken_link_flag")?;
    Ok((cnt, broken_link, exact))
}

/// `time_code` ; rend la première horloge présente. `drop_frame` = `cnt_dropped_flag`.
fn time_code<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<Option<Timecode>, BitError> {
    let n = s.u("num_clock_ts", 2)?;
    let mut first = None;
    for i in 0..u32::try_from(n).unwrap_or(0) {
        if !s.at(&[i]).flag("clock_timestamp_flag")? {
            continue;
        }
        s.at(&[i]).flag("units_field_based_flag")?;
        let counting = s.at(&[i]).u("counting_type", 5)?;
        s.interp(counting_type(counting));
        let full = s.at(&[i]).flag("full_timestamp_flag")?;
        s.at(&[i]).flag("discontinuity_flag")?;
        let drop_frame = s.at(&[i]).flag("cnt_dropped_flag")?;
        let frames = u16::try_from(s.at(&[i]).u("n_frames", 9)?).unwrap_or(0);
        let mut tc = Timecode {
            frames,
            drop_frame,
            ..Timecode::default()
        };
        if full {
            tc.seconds = sat8(s.at(&[i]).u("seconds_value", 6)?);
            tc.minutes = sat8(s.at(&[i]).u("minutes_value", 6)?);
            tc.hours = sat8(s.at(&[i]).u("hours_value", 5)?);
        } else if s.at(&[i]).flag("seconds_flag")? {
            tc.seconds = sat8(s.at(&[i]).u("seconds_value", 6)?);
            if s.at(&[i]).flag("minutes_flag")? {
                tc.minutes = sat8(s.at(&[i]).u("minutes_value", 6)?);
                if s.at(&[i]).flag("hours_flag")? {
                    tc.hours = sat8(s.at(&[i]).u("hours_value", 5)?);
                }
            }
        }
        let len = u32::try_from(s.at(&[i]).u("time_offset_length", 5)?).unwrap_or(0);
        if len > 0 {
            s.at(&[i]).i("time_offset_value", len)?;
        }
        first = first.or(Some(tc));
    }
    Ok(first)
}

/// Lu avec le HRD du SPS désigné par `Context::set_sei_sps` (D10 : celui de la 1re tranche de
/// l'image), et non avec le SPS de son propre `bp_seq_parameter_set_id`.
fn buffering_period<R: Recorder>(s: &mut Syntax<'_, '_, R>, h: &Hrd) -> Result<(), BitError> {
    s.ue("bp_seq_parameter_set_id")?;
    // Inféré à 0 quand il est absent.
    let irap = !h.sub_pic_params && s.flag("irap_cpb_params_present_flag")?;
    if irap {
        s.u("cpb_delay_offset", u32::from(h.au_cpb_removal_delay_length))?;
        s.u("dpb_delay_offset", u32::from(h.dpb_output_delay_length))?;
    }
    s.flag("concatenation_flag")?;
    s.u(
        "au_cpb_removal_delay_delta_minus1",
        u32::from(h.au_cpb_removal_delay_length),
    )?;
    let len = u32::from(h.initial_cpb_removal_delay_length);
    let alt = h.sub_pic_params || irap;
    for (present, names) in [
        (
            h.nal,
            [
                "nal_initial_cpb_removal_delay",
                "nal_initial_cpb_removal_offset",
                "nal_initial_alt_cpb_removal_delay",
                "nal_initial_alt_cpb_removal_offset",
            ],
        ),
        (
            h.vcl,
            [
                "vcl_initial_cpb_removal_delay",
                "vcl_initial_cpb_removal_offset",
                "vcl_initial_alt_cpb_removal_delay",
                "vcl_initial_alt_cpb_removal_offset",
            ],
        ),
    ] {
        if !present {
            continue;
        }
        for i in 0..u32::from(h.cpb_cnt) {
            let n = if alt { 4 } else { 2 };
            for name in &names[..n] {
                let v = s.at(&[i]).u(name, len)?;
                if let Some(d) = delay(v, 1, 90_000) {
                    s.interp(d);
                }
            }
        }
    }
    Ok(())
}

/// `pic_timing` ; rend `pic_struct` s'il est présent. `CpbDpbDelaysPresentFlag` : HRD NAL ou VCL présent.
fn pic_timing<R: Recorder>(s: &mut Syntax<'_, '_, R>, vui: &Vui) -> Result<Option<u8>, BitError> {
    let mut pic_struct = None;
    if vui.frame_field_info_present {
        let ps = sat8(s.u("pic_struct", 4)?);
        s.interp(pic_struct_h265(ps));
        pic_struct = Some(ps);
        let scan = s.u("source_scan_type", 2)?;
        s.interp(source_scan_type(scan));
        s.flag("duplicate_flag")?;
    }
    let Some(h) = vui.hrd.as_ref().filter(|h| h.nal || h.vcl) else {
        return Ok(pic_struct);
    };
    // Périodes d'horloge : `au_cpb_removal_delay_minus1` + 1, `pic_dpb_output_delay`.
    for (name, len, plus) in [
        (
            "au_cpb_removal_delay_minus1",
            h.au_cpb_removal_delay_length,
            1,
        ),
        ("pic_dpb_output_delay", h.dpb_output_delay_length, 0),
    ] {
        let v = s.u(name, u32::from(len))?.saturating_add(plus);
        let tick = vui.timing.as_ref();
        if let Some(i) = tick.and_then(|t| delay(v, t.num_units_in_tick, t.time_scale)) {
            s.interp(i);
        }
    }
    if !h.sub_pic_params {
        return Ok(pic_struct);
    }
    s.u(
        "pic_dpb_output_du_delay",
        u32::from(h.dpb_output_delay_du_length),
    )?;
    if !h.sub_pic_cpb_params_in_pic_timing_sei {
        return Ok(pic_struct);
    }
    let units = s.ue("num_decoding_units_minus1")?;
    let incr = u32::from(h.du_cpb_removal_delay_increment_length);
    let common = s.flag("du_common_cpb_removal_delay_flag")?;
    if common {
        s.u("du_common_cpb_removal_delay_increment_minus1", incr)?;
    }
    // Chaque tour lit au moins un bit : la boucle est bornée par la charge.
    for i in 0..=units {
        s.at(&[i]).ue("num_nalus_in_du_minus1")?;
        if !common && i < units {
            s.at(&[i])
                .u("du_cpb_removal_delay_increment_minus1", incr)?;
        }
    }
    Ok(pic_struct)
}
