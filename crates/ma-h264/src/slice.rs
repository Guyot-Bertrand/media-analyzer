//! Tranche (H.264 §7.3.2.8) : en-tête complet (§7.3.3) avec `ref_pic_list_modification`
//! (§7.3.3.1), `pred_weight_table` (§7.3.3.2) et `dec_ref_pic_marking` (§7.3.3.3), puis
//! `slice_data` opaque jusqu'à la fin de l'unité (précédé, en CABAC, des
//! `cabac_alignment_one_bit` de §7.3.4).
//!
//! Dépendance aux jeux de paramètres, jugée par étape (F3) : `Stage::Start` n'exige rien ;
//! `Stage::Picture` exige un SPS `core_ok` et un PPS `picture_ok` ; `Stage::Full` exige en plus
//! un PPS `core_ok`. La lecture va jusqu'à l'étape que permettent les jeux reçus ; au premier
//! champ qu'on ne peut pas lire, le reste de l'unité devient une feuille opaque `rbsp_data`
//! qui porte une faute unique (`syn-h264-slice-pps-missing`, `syn-h264-pps-sps-missing` ou
//! `syn-not-interpretable`), et la lecture s'arrête. Chaque tranche qui ne peut pas être lue
//! porte sa faute ; un seul message par image et par règle est l'affaire de l'indexeur (D4 b).

use crate::{Context, PocParams, Pps, SliceHeader, Sps, Stage, Unit, labels, rules, sat8};
use ma_bits::rules::NOT_INTERPRETABLE;
use ma_bits::{BitError, Fast, Recorder, Syntax, sat32};
use ma_core::{Marking, Mmco};

/// Début d'une tranche lu sans jeu de paramètres ([`slice_start`]) ; un élément illisible
/// (unité coupée, Exp-Golomb trop long) vaut `None`, et ceux qui le suivent aussi.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SliceStart {
    pub first_mb: Option<u32>,
    pub slice_type: Option<u32>,
}

/// `first_mb_in_slice` et `slice_type` d'une tranche (RBSP, en-tête de NAL compris), sans
/// contexte : règle du découpeur (1re tranche d'une image, §7.4.1.2.4) et type d'image d'une
/// tranche coupée avant `pic_parameter_set_id`, que [`Context::parse`] ne range pas en
/// `Unit::Slice`. Même code de lecture que l'en-tête (`start`, privé).
#[must_use]
pub fn slice_start(rbsp: &[u8]) -> SliceStart {
    let mut out = SliceStart::default();
    let mut fast = Fast;
    let mut s = Syntax::partial(rbsp.get(1..).unwrap_or_default(), &mut fast);
    let _ = start(&mut s, &mut out);
    out
}

/// `first_mb_in_slice` puis `slice_type` (§7.3.3), rangés dans `out` à mesure qu'ils sont lus :
/// seul code de lecture de ces deux éléments.
fn start<R: Recorder>(s: &mut Syntax<'_, '_, R>, out: &mut SliceStart) -> Result<(), BitError> {
    out.first_mb = Some(s.ue("first_mb_in_slice")?);
    out.slice_type = Some(s.ue("slice_type")?);
    Ok(())
}

/// Noms des éléments par liste de référence (L0, L1).
struct ListNames {
    override_count: &'static str,
    modification_flag: &'static str,
    luma_flag: &'static str,
    luma_weight: &'static str,
    luma_offset: &'static str,
    chroma_flag: &'static str,
    chroma_weight: &'static str,
    chroma_offset: &'static str,
}

const LISTS: [ListNames; 2] = [
    ListNames {
        override_count: "num_ref_idx_l0_active_minus1",
        modification_flag: "ref_pic_list_modification_flag_l0",
        luma_flag: "luma_weight_l0_flag",
        luma_weight: "luma_weight_l0",
        luma_offset: "luma_offset_l0",
        chroma_flag: "chroma_weight_l0_flag",
        chroma_weight: "chroma_weight_l0",
        chroma_offset: "chroma_offset_l0",
    },
    ListNames {
        override_count: "num_ref_idx_l1_active_minus1",
        modification_flag: "ref_pic_list_modification_flag_l1",
        luma_flag: "luma_weight_l1_flag",
        luma_weight: "luma_weight_l1",
        luma_offset: "luma_offset_l1",
        chroma_flag: "chroma_weight_l1_flag",
        chroma_weight: "chroma_weight_l1",
        chroma_offset: "chroma_offset_l1",
    },
];

/// Lit une tranche (NAL 1 ou 5). `Unit::Slice` dès que `pic_parameter_set_id` est lu.
pub(crate) fn read<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    nal_type: u8,
    ref_idc: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut h = SliceHeader::default();
    let mut started = false;
    let r = s.group("slice_layer_without_partitioning_rbsp", |s| {
        let cabac = s.group("slice_header", |s| {
            header(ctx, s, (nal_type, ref_idc), &mut h, &mut started, None)
        })?;
        if cabac {
            while !s.bits.is_byte_aligned() {
                s.flag("cabac_alignment_one_bit")?;
            }
        }
        // `slice_data` et `rbsp_slice_trailing_bits` : non lus.
        let rest = s.bits.bits_left();
        s.opaque("slice_data", rest)
    });
    if started {
        *unit = Unit::Slice(h);
    }
    r
}

/// En-tête d'une tranche, avec ce qu'il fait des références ([`Context::slice_refs`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceRefs {
    pub nal_unit_type: u8,
    pub nal_ref_idc: u8,
    pub header: SliceHeader,
    /// Sûr à l'étape [`Stage::Full`] seulement.
    pub marking: Marking,
}

/// En-tête de la tranche `rbsp` (en-tête de NAL compris), entière ou non.
pub(crate) fn refs(ctx: &Context, rbsp: &[u8]) -> Option<SliceRefs> {
    let (&first, rest) = rbsp.split_first()?;
    let (nal_ref_idc, nal_unit_type) = (first >> 5 & 3, first & 31);
    if !matches!(nal_unit_type, 1 | 5) {
        return None;
    }
    let mut fast = Fast;
    let mut s = Syntax::partial(rest, &mut fast);
    let (mut h, mut started, mut marking) = (SliceHeader::default(), false, Marking::Unchanged);
    let _ = header(
        ctx,
        &mut s,
        (nal_unit_type, nal_ref_idc),
        &mut h,
        &mut started,
        Some(&mut marking),
    );
    started.then_some(SliceRefs {
        nal_unit_type,
        nal_ref_idc,
        header: h,
        marking,
    })
}

/// Arrêt faute de jeu de paramètres : le reste de l'unité est une feuille opaque, marquée.
fn give_up<R: Recorder, T>(
    s: &mut Syntax<'_, '_, R>,
    rule: &'static ma_bits::Rule,
    value: u32,
) -> Result<T, BitError> {
    let rest = s.bits.bits_left();
    s.opaque("rbsp_data", rest)?;
    s.stop(rule, i64::from(value))
}

/// `slice_header`, sa gestion des références dans `keep` ; rend `entropy_coding_mode_flag` du PPS.
fn header<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    (nal_type, ref_idc): (u8, u8),
    h: &mut SliceHeader,
    started: &mut bool,
    keep: Option<&mut Marking>,
) -> Result<bool, BitError> {
    let first_mb_bit = s.bits.bit_pos();
    let mut st = SliceStart::default();
    start(s, &mut st)?;
    // Lus tous deux quand `start` réussit.
    h.first_mb = st.first_mb.unwrap_or_default();
    let slice_type = st.slice_type.unwrap_or_default();
    if slice_type > 9 {
        return s.stop(&rules::SLICE_TYPE, i64::from(slice_type));
    }
    s.interp(labels::slice_type(slice_type));
    h.slice_type = sat8(slice_type);
    h.pps_id = s.ue("pic_parameter_set_id")?;
    *started = true;
    // La tranche active le PPS, et avec lui le SPS qu'il cite (§7.4.1.2.1) : c'est ici, et non
    // à la réception du PPS, qu'un SPS absent est une faute (PPS_SPS_MISSING, de valeur
    // l'identifiant du SPS : son réarmement, D4 c, suit l'arrivée de ce SPS).
    let Some(pps) = u8::try_from(h.pps_id).ok().and_then(|id| ctx.pps(id)) else {
        return give_up(s, &rules::SLICE_PPS_MISSING, h.pps_id);
    };
    let Some(sps) = ctx.sps(pps.sps_id) else {
        return give_up(s, &rules::PPS_SPS_MISSING, u32::from(pps.sps_id));
    };
    if !sps.core_ok {
        return give_up(s, &NOT_INTERPRETABLE, u32::from(sps.id));
    }
    if !pps.picture_ok {
        return give_up(s, &NOT_INTERPRETABLE, u32::from(pps.id));
    }
    picture(s, sps, pps, nal_type, h, first_mb_bit)?;
    h.stage = Stage::Picture;
    if !pps.core_ok {
        return give_up(s, &NOT_INTERPRETABLE, u32::from(pps.id));
    }
    rest(s, (sps, pps), (nal_type, ref_idc), h, keep)?;
    h.stage = Stage::Full;
    Ok(pps.cabac)
}

/// Étape `Picture` : de `colour_plane_id` aux champs de POC compris.
fn picture<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &Sps,
    pps: &Pps,
    nal_type: u8,
    h: &mut SliceHeader,
    first_mb_bit: u64,
) -> Result<(), BitError> {
    if sps.separate_colour_plane {
        h.colour_plane_id = sat8(s.u("colour_plane_id", 2)?);
    }
    h.frame_num = sat32(s.u("frame_num", u32::from(sps.log2_max_frame_num))?);
    if !sps.frame_mbs_only {
        h.field_pic = s.flag("field_pic_flag")?;
        if h.field_pic {
            h.bottom_field = s.flag("bottom_field_flag")?;
        }
    }
    // PicSizeInMbs (équations 7-13 à 7-18) ; adresse du 1er macrobloc =
    // first_mb_in_slice × (1 + MbaffFrameFlag).
    let frame_height = u64::from(sps.height_map_units) * (2 - u64::from(sps.frame_mbs_only));
    let size = u64::from(sps.width_mbs) * frame_height / (1 + u64::from(h.field_pic));
    let mbaff_frame = sps.mbaff && !h.field_pic;
    if u64::from(h.first_mb) * (1 + u64::from(mbaff_frame)) >= size {
        s.fault_at(&rules::SLICE_FIRST_MB, i64::from(h.first_mb), first_mb_bit);
    }
    if nal_type == 5 {
        let id = s.ue("idr_pic_id")?;
        if id > 65_535 {
            s.fault(&rules::SLICE_IDR_PIC_ID, i64::from(id));
        }
        h.idr_pic_id = Some(id);
    }
    let bottom_present = pps.bottom_field_pic_order_in_frame_present && !h.field_pic;
    match &sps.poc {
        PocParams::Type0 { log2_max_lsb } => {
            h.poc_lsb = sat32(s.u("pic_order_cnt_lsb", u32::from(*log2_max_lsb))?);
            if bottom_present {
                h.delta_poc_bottom = s.se("delta_pic_order_cnt_bottom")?;
            }
        }
        PocParams::Type1 {
            delta_always_zero: false,
            ..
        } => {
            h.delta_poc[0] = s.at(&[0]).se("delta_pic_order_cnt")?;
            if bottom_present {
                h.delta_poc[1] = s.at(&[1]).se("delta_pic_order_cnt")?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `ChromaArrayType` (§7.4.2.1.1).
fn chroma_array_type(sps: &Sps) -> u8 {
    if sps.separate_colour_plane {
        0
    } else {
        sps.chroma_format_idc
    }
}

/// Étape `Full` : de `redundant_pic_cnt` à `slice_group_change_cycle`.
fn rest<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    (sps, pps): (&Sps, &Pps),
    (nal_type, ref_idc): (u8, u8),
    h: &mut SliceHeader,
    keep: Option<&mut Marking>,
) -> Result<(), BitError> {
    if pps.redundant_pic_cnt_present {
        h.redundant_pic_cnt = s.ue("redundant_pic_cnt")?;
    }
    // slice_type % 5 : 0 P, 1 B, 2 I, 3 SP, 4 SI.
    let kind = h.slice_type % 5;
    let lists = if kind == 1 { 2 } else { 1 };
    if kind == 1 {
        s.flag("direct_spatial_mv_pred_flag")?;
    }
    let mut active = pps.num_ref_idx_default.map(u32::from);
    if matches!(kind, 0 | 1 | 3) && s.flag("num_ref_idx_active_override_flag")? {
        for (names, count) in LISTS.iter().zip(active.iter_mut()).take(lists) {
            let n = s.ue(names.override_count)?;
            if n > 31 {
                return s.stop(&rules::SLICE_REF_IDX, i64::from(n));
            }
            *count = n + 1;
        }
    }
    let inter = !matches!(kind, 2 | 4);
    s.group("ref_pic_list_modification", |s| {
        if inter {
            for (names, &count) in LISTS.iter().zip(&active).take(lists) {
                modification(s, names, count)?;
            }
        }
        Ok(())
    })?;
    if (pps.weighted_pred && matches!(kind, 0 | 3)) || (pps.weighted_bipred_idc == 1 && kind == 1) {
        s.group("pred_weight_table", |s| {
            weights(s, chroma_array_type(sps), &active[..lists])
        })?;
    }
    if ref_idc != 0 {
        h.has_mmco5 = s.group("dec_ref_pic_marking", |s| marking(s, nal_type == 5, keep))?;
    }
    if pps.cabac && inter {
        let idc = s.ue("cabac_init_idc")?;
        if idc > 2 {
            s.fault(&rules::SLICE_CABAC_INIT, i64::from(idc));
        }
    }
    let delta = s.se("slice_qp_delta")?;
    let qp = i64::from(pps.pic_init_qp) + i64::from(delta);
    let qp_bd_offset = 6 * (i64::from(sps.bit_depth_luma) - 8);
    if !(-qp_bd_offset..=51).contains(&qp) {
        s.fault(&rules::SLICE_QP, qp);
    }
    if matches!(kind, 3 | 4) {
        if kind == 3 {
            s.flag("sp_for_switch_flag")?;
        }
        s.se("slice_qs_delta")?;
    }
    if pps.deblocking_filter_control_present {
        let idc = s.ue("disable_deblocking_filter_idc")?;
        if idc > 2 {
            s.fault(&rules::SLICE_DEBLOCKING, i64::from(idc));
        }
        if idc != 1 {
            for name in ["slice_alpha_c0_offset_div2", "slice_beta_offset_div2"] {
                let v = s.se(name)?;
                if !(-6..=6).contains(&v) {
                    s.fault(&rules::SLICE_DEBLOCKING, i64::from(v));
                }
            }
        }
    }
    if pps.slice_groups > 1 && (3..=5).contains(&pps.slice_group_map_type) {
        // Ceil(Log2(PicSizeInMapUnits ÷ SliceGroupChangeRate + 1)) bits (équation 7-35).
        let size = u64::from(sps.width_mbs) * u64::from(sps.height_map_units);
        let rate = u64::from(pps.slice_group_change_rate.max(1));
        let mut bits = 0u32;
        while bits < 32 && (rate << bits) < size + rate {
            bits += 1;
        }
        h.slice_group_change_cycle = sat32(s.u("slice_group_change_cycle", bits)?);
    }
    Ok(())
}

/// Modifications d'une liste (§7.3.3.1) : au plus `active` opérations
/// (`num_ref_idx_lX_active_minus1` + 1) avant la fin (3) ; au-delà, arrêt.
///
/// Les feuilles répétées ne sont pas indicées, comme chez `trace_headers`.
fn modification<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    names: &ListNames,
    active: u32,
) -> Result<(), BitError> {
    if !s.flag(names.modification_flag)? {
        return Ok(());
    }
    for i in 0..=active {
        let idc = s.ue("modification_of_pic_nums_idc")?;
        match idc {
            3 => return Ok(()),
            _ if i == active || idc > 3 => {
                return s.stop(&rules::SLICE_RPLM, i64::from(idc));
            }
            0 | 1 => {
                s.ue("abs_diff_pic_num_minus1")?;
            }
            _ => {
                s.ue("long_term_pic_num")?;
            }
        }
    }
    Ok(())
}

/// `pred_weight_table` (§7.3.3.2) ; `active` : nombre d'images de référence par liste lue.
fn weights<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    chroma_array_type: u8,
    active: &[u32],
) -> Result<(), BitError> {
    let denom = |s: &mut Syntax<'_, '_, R>, name| -> Result<(), BitError> {
        let d = s.ue(name)?;
        if d > 7 {
            s.fault(&rules::SLICE_WEIGHT_DENOM, i64::from(d));
        }
        Ok(())
    };
    denom(s, "luma_log2_weight_denom")?;
    if chroma_array_type != 0 {
        denom(s, "chroma_log2_weight_denom")?;
    }
    for (names, &count) in LISTS.iter().zip(active) {
        for i in 0..count {
            if s.at(&[i]).flag(names.luma_flag)? {
                s.at(&[i]).se(names.luma_weight)?;
                s.at(&[i]).se(names.luma_offset)?;
            }
            if chroma_array_type != 0 && s.at(&[i]).flag(names.chroma_flag)? {
                for j in 0..2 {
                    s.at(&[i, j]).se(names.chroma_weight)?;
                    s.at(&[i, j]).se(names.chroma_offset)?;
                }
            }
        }
    }
    Ok(())
}

/// Lectures de `memory_management_control_operation` au plus, fin (0) comprise, comme
/// `H264_MAX_MMCO_COUNT` de `FFmpeg` : au-delà, arrêt.
const MAX_MMCO: u32 = 66;

/// `dec_ref_pic_marking` (§7.3.3.3), rangé dans `keep` ; rend vrai si une opération MMCO 5 est lue. Les
/// feuilles répétées ne sont pas indicées, comme chez `trace_headers`.
fn marking<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    idr: bool,
    keep: Option<&mut Marking>,
) -> Result<bool, BitError> {
    if idr {
        let no_output_of_prior = s.flag("no_output_of_prior_pics_flag")?;
        let long_term = s.flag("long_term_reference_flag")?;
        if let Some(keep) = keep {
            *keep = Marking::Idr {
                no_output_of_prior,
                long_term,
            };
        }
        return Ok(false);
    }
    let mut mmco5 = false;
    if !s.flag("adaptive_ref_pic_marking_mode_flag")? {
        if let Some(keep) = keep {
            *keep = Marking::Sliding;
        }
        return Ok(false);
    }
    // À l'indexation, rien n'est gardé.
    let mut ops = keep.is_some().then(Vec::new);
    let mut note = |op| {
        if let Some(ops) = &mut ops {
            ops.push(op);
        }
    };
    for i in 0..MAX_MMCO {
        let op = s.ue("memory_management_control_operation")?;
        if i + 1 == MAX_MMCO && op != 0 {
            return s.stop(&rules::SLICE_MMCO, i64::from(op));
        }
        match op {
            0 => break,
            1 => note(Mmco::DropShort(s.ue("difference_of_pic_nums_minus1")?)),
            2 => note(Mmco::DropLong(s.ue("long_term_pic_num")?)),
            3 => {
                let short = s.ue("difference_of_pic_nums_minus1")?;
                note(Mmco::ToLong(short, s.ue("long_term_frame_idx")?));
            }
            4 => note(Mmco::MaxLong(s.ue("max_long_term_frame_idx_plus1")?)),
            5 => {
                mmco5 = true;
                note(Mmco::DropAll);
            }
            6 => note(Mmco::KeepLong(s.ue("long_term_frame_idx")?)),
            _ => return s.stop(&rules::SLICE_MMCO, i64::from(op)),
        }
    }
    if let (Some(keep), Some(ops)) = (keep, ops) {
        *keep = Marking::Adaptive(ops);
    }
    Ok(mmco5)
}
