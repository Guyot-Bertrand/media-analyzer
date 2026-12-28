//! SEI préfixe et suffixe (§7.3.2.4, §7.3.5, annexe D) : chaque message est un groupe
//! `sei_message` (cadre commun de `ma_bits::sei`), sa charge est lue bornée à `payloadSize`.
//!
//! Charges détaillées : `user_data_registered_itu_t_t35` (§D.2.6, `ma_bits::userdata`) et
//! `user_data_unregistered` (§D.2.7) dans les deux sortes de SEI ; dans une SEI préfixe,
//! `recovery_point` (§D.2.8), `active_parameter_sets` (§D.2.21 ; `layer_sps_idx` avec le VPS
//! désigné, la suite de la charge opaque s'il est inconnu), `time_code` (§D.2.27), les SEI HDR
//! (`mastering_display_colour_volume`, `content_light_level_info`,
//! `alternative_transfer_characteristics`) et, si
//! `Context::set_sei_sps` désigne un SPS avec VUI ou un HRD du VPS (D10), `buffering_period`
//! (§D.2.2, HRD requis) et `pic_timing` (§D.2.3) ; dans une SEI suffixe, `decoded_picture_hash` (§D.2.20) si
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

use crate::info::hrd_of;
use crate::{Context, Hrd, SeiInfo, Sps, Timing, Unit, labels, nal, rules, sat8, sat32};
use ma_bits::labels::{counting_type, delay, msg, pic_struct_h265, source_scan_type};
use ma_bits::rules::RESERVED;
use ma_bits::sei::{
    alternative_transfer, content_light, mastering_display, payload, sei_message_header,
    user_data_unregistered,
};
use ma_bits::userdata::{UserData, t35};
use ma_bits::{BitError, Fast, Recorder, Syntax};
use ma_core::{BufferingPeriod, InitialDelay, Interp, SeiTiming, Timecode};

/// Lit une unité SEI (type 39 préfixe, 40 suffixe) ; `Unit::Sei` même si la lecture échoue en
/// route.
pub(crate) fn read<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut st = State::new(ctx, ty == 39);
    let r = messages(s, &mut st).and_then(|()| nal::trailing(s));
    *unit = Unit::Sei(st.info);
    r
}

/// Voir [`Context::sei_timing`] ; mêmes lectures que [`read`], délais gardés.
pub(crate) fn timing(ctx: &Context, nal: &[u8]) -> SeiTiming {
    let mut st = State::new(ctx, true);
    // En-tête de NAL : type 39, `nuh_layer_id` = 0.
    let prefix = matches!(nal, [a, b, ..] if (a >> 1) & 0x3F == 39 && a & 1 == 0 && b >> 3 == 0);
    if !prefix || st.sps.is_none() {
        return SeiTiming::default();
    }
    st.timing = Some(SeiTiming::default());
    let mut rec = Fast;
    let mut s = Syntax::new(nal, &mut rec);
    // Les bits de fin comptent : sans eux, l'unité est coupée entre deux messages.
    let r = s
        .bits
        .skip(16)
        .and_then(|()| messages(&mut s, &mut st))
        .and_then(|()| nal::trailing(&mut s));
    let mut t = st.timing.unwrap_or_default();
    t.unreadable |= r.is_err();
    t
}

/// Messages de l'unité, jusqu'au bit d'arrêt.
fn messages<R: Recorder>(s: &mut Syntax<'_, '_, R>, st: &mut State<'_>) -> Result<(), BitError> {
    s.group("sei_rbsp", |s| {
        loop {
            message(s, st)?;
            if !s.bits.more_rbsp_data() {
                return Ok(());
            }
        }
    })
}

struct State<'v> {
    ctx: &'v Context,
    prefix: bool,
    /// SPS désigné par `Context::set_sei_sps` (D10).
    sps: Option<&'v Sps>,
    /// Son HRD, sinon celui de son VPS ([`hrd_of`]).
    hrd: Option<&'v Hrd>,
    info: SeiInfo,
    /// Délais, gardés seulement pour [`timing`] : l'indexation ne les demande pas.
    timing: Option<SeiTiming>,
    /// Un message `recovery_point` a déjà été vu (lisible ou non) : il décide de
    /// `recovery_poc_cnt`.
    recovery_seen: bool,
}

impl<'v> State<'v> {
    fn new(ctx: &'v Context, prefix: bool) -> State<'v> {
        let sps = ctx.sei_sps.and_then(|id| ctx.sps(id));
        let vui = sps.and_then(|sps| sps.vui.as_ref());
        State {
            ctx,
            prefix,
            sps,
            hrd: hrd_of(vui, sps.and_then(|sps| ctx.vps(sps.vps_id))),
            info: SeiInfo::default(),
            timing: None,
            recovery_seen: false,
        }
    }

    /// Le HRD est lu en entier, ou absent d'un SPS et d'un VPS lus en entier : les longueurs des
    /// délais sont sûres.
    fn lengths_known(&self) -> bool {
        match self.hrd {
            Some(h) => h.complete,
            None => self.sps.is_some_and(|sps| {
                sps.complete && self.ctx.vps(sps.vps_id).is_some_and(|vps| vps.complete)
            }),
        }
    }
}

fn message<R: Recorder>(s: &mut Syntax<'_, '_, R>, st: &mut State<'_>) -> Result<(), BitError> {
    s.group("sei_message", |s| {
        let (ty, size) = sei_message_header(s, labels::sei_payload_type)?;
        st.info.messages = st.info.messages.saturating_add(1);
        payload(s, size, &rules::SEI_SIZE, |s| {
            let r = body(s, ty, size, st);
            if st.prefix && matches!(ty, 0 | 1) {
                let known = st.lengths_known();
                if let Some(t) = &mut st.timing {
                    t.unreadable |= r.is_err() || !known;
                }
            }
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
    let known = st.timing.is_some() && st.lengths_known();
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
        (0, true) => {
            let (Some(sps), Some(h)) = (st.sps, st.hrd) else {
                return Ok(());
            };
            let mut bp = BufferingPeriod::default();
            let keep = st.timing.is_some().then_some(&mut bp);
            let clock = Clock::of(sps, h);
            let id = s.group("buffering_period", |s| buffering_period(s, h, &clock, keep))?;
            if let Some(t) = &mut st.timing {
                // Un autre SPS a d'autres longueurs : ce qui est lu n'est pas sûr.
                let own = known && u32::from(sps.id) == id;
                t.unreadable |= !own;
                if own && (h.nal || h.vcl) && t.buffering.is_none() {
                    t.buffering = Some(bp);
                }
            }
            Ok(())
        }
        (1, true) => {
            let Some(sps) = st.sps.filter(|sps| sps.vui.is_some() || st.hrd.is_some()) else {
                return Ok(());
            };
            let p = s.group("pic_timing", |s| pic_timing(s, sps, st.hrd))?;
            info.pic_struct = info.pic_struct.or(p.pic_struct);
            if let Some(t) = &mut st.timing
                && let (true, None, Some((minus1, output))) = (known, t.cpb_removal_delay, p.delays)
            {
                // 2^32 ticks ne tiennent pas : aucune valeur plutôt qu'une fausse.
                let removal = minus1.checked_add(1);
                t.unreadable |= removal.is_none();
                t.cpb_removal_delay = removal;
                t.dpb_output_delay = removal.map(|_| output);
            }
            Ok(())
        }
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
        (132, false) => match st.sps.map(|sps| sps.chroma_format_idc) {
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

/// Durée du tick d'horloge du SPS actif et de ses sous-ticks (équations C-1 et C-2). Sans horloge
/// dans le SPS, aucun délai n'est donné en ms (SYN.SEI.04).
struct Clock {
    timing: Option<Timing>,
    /// Sous-ticks par tick.
    divisor: u16,
}

impl Clock {
    fn of(sps: &Sps, h: &Hrd) -> Clock {
        Clock {
            timing: sps.vui.as_ref().and_then(|v| v.timing),
            divisor: h.tick_divisor,
        }
    }

    /// Note la durée de `v` ticks sur le dernier champ lu.
    fn ticks<R: Recorder>(&self, s: &mut Syntax<'_, '_, R>, v: u64) {
        self.note(s, v, 1);
    }

    /// De même pour `v` sous-ticks.
    fn sub_ticks<R: Recorder>(&self, s: &mut Syntax<'_, '_, R>, v: u64) {
        self.note(s, v, self.divisor);
    }

    fn note<R: Recorder>(&self, s: &mut Syntax<'_, '_, R>, v: u64, divisor: u16) {
        let d = self.timing.and_then(|t| {
            let den = u64::from(t.time_scale) * u64::from(divisor);
            delay(v, t.num_units_in_tick, den)
        });
        if let Some(d) = d {
            s.interp(d);
        }
    }
}

/// Couple de délais `names` du CPB `i`, en 90 kHz.
fn initial_delay<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    i: u32,
    names: [&'static str; 2],
    len: u32,
) -> Result<InitialDelay, BitError> {
    let mut read = |name| {
        let v = s.at(&[i]).u(name, len)?;
        if let Some(d) = delay(v, 1, 90_000) {
            s.interp(d);
        }
        Ok(sat32(v))
    };
    Ok(InitialDelay {
        delay: read(names[0])?,
        offset: read(names[1])?,
    })
}

/// Lu avec le HRD du SPS désigné par `Context::set_sei_sps` (D10 : celui de la 1re tranche de
/// l'image), et non avec le SPS de son propre `bp_seq_parameter_set_id`, qui est rendu. Les valeurs
/// vont dans `keep`, s'il est demandé.
fn buffering_period<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    h: &Hrd,
    clock: &Clock,
    keep: Option<&mut BufferingPeriod>,
) -> Result<u32, BitError> {
    let mut unused = BufferingPeriod::default();
    let kept = keep.is_some();
    let out = keep.unwrap_or(&mut unused);
    let id = s.ue("bp_seq_parameter_set_id")?;
    // Inféré à 0 quand il est absent.
    let irap = !h.sub_pic_params && s.flag("irap_cpb_params_present_flag")?;
    if irap {
        let v = s.u("cpb_delay_offset", u32::from(h.au_cpb_removal_delay_length))?;
        clock.ticks(s, v);
        out.cpb_delay_offset = sat32(v);
        let v = s.u("dpb_delay_offset", u32::from(h.dpb_output_delay_length))?;
        clock.ticks(s, v);
        out.dpb_delay_offset = sat32(v);
    }
    out.concatenation = s.flag("concatenation_flag")?;
    let delta = s.u(
        "au_cpb_removal_delay_delta_minus1",
        u32::from(h.au_cpb_removal_delay_length),
    )? + 1;
    clock.ticks(s, delta);
    out.cpb_removal_delay_delta = u32::try_from(delta).ok();
    let len = u32::from(h.initial_cpb_removal_delay_length);
    let alt = h.sub_pic_params || irap;
    for (present, names, alt_names, list, alt_list) in [
        (
            h.nal,
            [
                "nal_initial_cpb_removal_delay",
                "nal_initial_cpb_removal_offset",
            ],
            [
                "nal_initial_alt_cpb_removal_delay",
                "nal_initial_alt_cpb_removal_offset",
            ],
            &mut out.nal,
            &mut out.nal_alt,
        ),
        (
            h.vcl,
            [
                "vcl_initial_cpb_removal_delay",
                "vcl_initial_cpb_removal_offset",
            ],
            [
                "vcl_initial_alt_cpb_removal_delay",
                "vcl_initial_alt_cpb_removal_offset",
            ],
            &mut out.vcl,
            &mut out.vcl_alt,
        ),
    ] {
        if !present {
            continue;
        }
        for i in 0..u32::from(h.cpb_cnt) {
            let d = initial_delay(s, i, names, len)?;
            // L'indexation ne garde rien : aucune allocation.
            if kept {
                list.push(d);
            }
            if alt {
                let d = initial_delay(s, i, alt_names, len)?;
                if kept {
                    alt_list.push(d);
                }
            }
        }
    }
    Ok(id)
}

/// Ce que porte une `pic_timing` ; `None` : absent.
#[derive(Default)]
struct PicTiming {
    pic_struct: Option<u8>,
    /// `au_cpb_removal_delay_minus1` et `pic_dpb_output_delay`, en ticks.
    delays: Option<(u32, u32)>,
}

/// `CpbDpbDelaysPresentFlag` : HRD NAL ou VCL présent.
fn pic_timing<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &Sps,
    hrd: Option<&Hrd>,
) -> Result<PicTiming, BitError> {
    let mut out = PicTiming::default();
    if sps.vui.as_ref().is_some_and(|v| v.frame_field_info_present) {
        let ps = sat8(s.u("pic_struct", 4)?);
        s.interp(pic_struct_h265(ps));
        out.pic_struct = Some(ps);
        let scan = s.u("source_scan_type", 2)?;
        s.interp(source_scan_type(scan));
        s.flag("duplicate_flag")?;
    }
    let Some(h) = hrd.filter(|h| h.nal || h.vcl) else {
        return Ok(out);
    };
    let clock = Clock::of(sps, h);
    let minus1 = s.u(
        "au_cpb_removal_delay_minus1",
        u32::from(h.au_cpb_removal_delay_length),
    )?;
    clock.ticks(s, minus1 + 1);
    let output = s.u("pic_dpb_output_delay", u32::from(h.dpb_output_delay_length))?;
    clock.ticks(s, output);
    out.delays = Some((sat32(minus1), sat32(output)));
    if !h.sub_pic_params {
        return Ok(out);
    }
    let du_output = s.u(
        "pic_dpb_output_du_delay",
        u32::from(h.dpb_output_delay_du_length),
    )?;
    clock.sub_ticks(s, du_output);
    if !h.sub_pic_cpb_params_in_pic_timing_sei {
        return Ok(out);
    }
    let units = s.ue("num_decoding_units_minus1")?;
    let incr = u32::from(h.du_cpb_removal_delay_increment_length);
    let common = s.flag("du_common_cpb_removal_delay_flag")?;
    if common {
        let v = s.u("du_common_cpb_removal_delay_increment_minus1", incr)?;
        clock.sub_ticks(s, v + 1);
    }
    // Chaque tour lit au moins un bit : la boucle est bornée par la charge.
    for i in 0..=units {
        s.at(&[i]).ue("num_nalus_in_du_minus1")?;
        if !common && i < units {
            let v = s
                .at(&[i])
                .u("du_cpb_removal_delay_increment_minus1", incr)?;
            clock.sub_ticks(s, v + 1);
        }
    }
    Ok(out)
}
