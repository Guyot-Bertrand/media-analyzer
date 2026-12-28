//! Segment de tranche (§7.3.2.9) : en-tête complet (§7.3.6.1) avec l'ensemble de références
//! propre à la tranche (§7.3.7), les images à long terme, `ref_pic_lists_modification`
//! (§7.3.6.2), `pred_weight_table` (§7.3.6.3), les points d'entrée,
//! `slice_segment_header_extension` et `byte_alignment` (§7.3.2.12) ; puis
//! `slice_segment_data` opaque jusqu'à la fin de l'unité (bits de fin compris).
//!
//! Dépendance aux jeux de paramètres, jugée par étape (F3) : jusqu'à `slice_type` compris, un
//! premier segment n'exige qu'un PPS `start_ok` (seul `num_extra_slice_header_bits` sert) ; la
//! suite, et `slice_segment_address` d'un segment qui n'est pas le premier, exigent un SPS et un
//! PPS `core_ok`. Au premier champ qu'on ne peut pas lire, le reste de l'unité devient une
//! feuille opaque `rbsp_data` qui porte une faute unique (`syn-hevc-slice-pps-missing`,
//! `syn-hevc-pps-sps-missing` ou `syn-not-interpretable`), et la lecture s'arrête. Chaque
//! segment qui ne peut pas être lu porte sa faute ; un seul message par image et par règle est
//! l'affaire de l'indexeur (D4 b).
//!
//! Le segment active le PPS, le SPS et le VPS (§7.4.2.4.2) : un jeu absent n'est une faute
//! qu'ici, jamais à la réception du jeu qui le cite. Un VPS absent n'empêche pas la lecture :
//! avertissement `syn-hevc-sps-vps-missing` sur le premier segment de l'image seulement.

use crate::{
    Context, Pps, SliceHeader, Sps, StRps, Stage, Unit, is_irap, labels, rules, sat8, sat32, sps,
};
use ma_bits::rules::NOT_INTERPRETABLE;
use ma_bits::{BitError, Fast, Recorder, Rule, Syntax};

/// Noms des éléments par liste de référence (L0, L1).
struct ListNames {
    active: &'static str,
    modification_flag: &'static str,
    entry: &'static str,
    luma_flag: &'static str,
    chroma_flag: &'static str,
    luma_weight: &'static str,
    luma_offset: &'static str,
    chroma_weight: &'static str,
    chroma_offset: &'static str,
}

const LISTS: [ListNames; 2] = [
    ListNames {
        active: "num_ref_idx_l0_active_minus1",
        modification_flag: "ref_pic_list_modification_flag_l0",
        entry: "list_entry_l0",
        luma_flag: "luma_weight_l0_flag",
        chroma_flag: "chroma_weight_l0_flag",
        luma_weight: "delta_luma_weight_l0",
        luma_offset: "luma_offset_l0",
        chroma_weight: "delta_chroma_weight_l0",
        chroma_offset: "delta_chroma_offset_l0",
    },
    ListNames {
        active: "num_ref_idx_l1_active_minus1",
        modification_flag: "ref_pic_list_modification_flag_l1",
        entry: "list_entry_l1",
        luma_flag: "luma_weight_l1_flag",
        chroma_flag: "chroma_weight_l1_flag",
        luma_weight: "delta_luma_weight_l1",
        luma_offset: "luma_offset_l1",
        chroma_weight: "delta_chroma_weight_l1",
        chroma_offset: "delta_chroma_offset_l1",
    },
];

/// Lit un segment de tranche (types 0 à 9, 16 à 21). `Unit::Slice` dès que
/// `slice_pic_parameter_set_id` est lu.
pub(crate) fn read<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut h = SliceHeader::default();
    let mut started = false;
    let r = s.group("slice_segment_layer_rbsp", |s| {
        s.group("slice_segment_header", |s| {
            header(ctx, s, ty, &mut h, &mut started, None)
        })?;
        // `slice_segment_data` et `rbsp_slice_segment_trailing_bits` : non lus.
        let rest = s.bits.bits_left();
        s.opaque("slice_segment_data", rest)
    });
    if started {
        *unit = Unit::Slice(h);
    }
    r
}

/// Image à long terme de l'ensemble de références (§7.4.7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LongRef {
    /// `PocLsbLt`.
    pub lsb: u32,
    /// `DeltaPocMsbCycleLt`, si `delta_poc_msb_present_flag` = 1.
    pub msb_cycle: Option<u64>,
}

/// Ce que l'en-tête dit des images déjà décodées.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefSet {
    /// `no_output_of_prior_pics_flag` ; faux hors IRAP.
    pub no_output_of_prior_pics: bool,
    /// Vide pour une IDR.
    pub short: StRps,
    pub long: Vec<LongRef>,
}

/// En-tête d'un segment de tranche, avec son ensemble de références ([`Context::slice_refs`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceRefs {
    pub nal_unit_type: u8,
    pub temporal_id: u8,
    pub header: SliceHeader,
    /// Sûr à l'étape [`Stage::Full`] seulement.
    pub refs: RefSet,
}

/// En-tête du segment `rbsp` (en-tête de NAL compris), entier ou non.
pub(crate) fn refs(ctx: &Context, rbsp: &[u8]) -> Option<SliceRefs> {
    let (&[a, b], rest) = rbsp.split_first_chunk()?;
    let nal_unit_type = a >> 1 & 63;
    let layer = (a & 1) << 5 | b >> 3;
    if layer != 0 || !matches!(nal_unit_type, 0..=9 | 16..=21) {
        return None;
    }
    let mut fast = Fast;
    let mut s = Syntax::partial(rest, &mut fast);
    let (mut h, mut started, mut refs) = (SliceHeader::default(), false, RefSet::default());
    let _ = header(
        ctx,
        &mut s,
        nal_unit_type,
        &mut h,
        &mut started,
        Some(&mut refs),
    );
    started.then_some(SliceRefs {
        nal_unit_type,
        temporal_id: (b & 7).saturating_sub(1),
        header: h,
        refs,
    })
}

/// Arrêt faute de jeu de paramètres : le reste de l'unité est une feuille opaque, marquée.
fn give_up<R: Recorder, T>(
    s: &mut Syntax<'_, '_, R>,
    rule: &'static Rule,
    value: u32,
) -> Result<T, BitError> {
    let rest = s.bits.bits_left();
    s.opaque("rbsp_data", rest)?;
    s.stop(rule, i64::from(value))
}

/// SPS du PPS, si lui et le PPS permettent de lire l'en-tête entier ; sinon la faute à poser.
/// Un SPS dont la taille d'image en CTB est inconnue (taille de CTB hors plage, dimension
/// nulle) n'est pas interprétable.
fn full_sets<'c>(ctx: &'c Context, pps: &Pps) -> Result<&'c Sps, (&'static Rule, u32)> {
    let Some(sps) = ctx.sps(pps.sps_id) else {
        return Err((&rules::PPS_SPS_MISSING, u32::from(pps.sps_id)));
    };
    let sized = sps.pic_size_in_ctbs().is_some_and(|(w, h)| w > 0 && h > 0);
    if !sps.core_ok || !sized {
        return Err((&NOT_INTERPRETABLE, u32::from(sps.id)));
    }
    if !pps.core_ok {
        return Err((&NOT_INTERPRETABLE, u32::from(pps.id)));
    }
    Ok(sps)
}

/// SPS rendu par `full_sets`, ou arrêt avec sa faute.
fn need<'c, R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sets: Result<&'c Sps, (&'static Rule, u32)>,
) -> Result<&'c Sps, BitError> {
    match sets {
        Ok(sps) => Ok(sps),
        Err((rule, value)) => give_up(s, rule, value),
    }
}

/// `Ceil( Log2( n ) )` ; 0 pour `n` ≤ 1.
fn ceil_log2(n: u64) -> u32 {
    if n <= 1 {
        0
    } else {
        64 - (n - 1).leading_zeros()
    }
}

/// `PicWidthInCtbsY`, `PicHeightInCtbsY` d'un SPS admis par `full_sets`.
fn ctbs(sps: &Sps) -> (u64, u64) {
    let (w, h) = sps.pic_size_in_ctbs().unwrap_or((1, 1));
    (u64::from(w), u64::from(h))
}

/// `slice_segment_header`, `byte_alignment` compris ; son ensemble de références dans `keep`.
fn header<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    ty: u8,
    h: &mut SliceHeader,
    started: &mut bool,
    mut keep: Option<&mut RefSet>,
) -> Result<(), BitError> {
    h.first_slice_segment_in_pic = s.flag("first_slice_segment_in_pic_flag")?;
    if is_irap(ty) {
        let flag = s.flag("no_output_of_prior_pics_flag")?;
        if let Some(keep) = &mut keep {
            keep.no_output_of_prior_pics = flag;
        }
    }
    let pps_id_bit = s.bits.bit_pos();
    h.pps_id = s.ue("slice_pic_parameter_set_id")?;
    *started = true;
    // Comme en H.264 : SLICE_PPS_MISSING pour le PPS (valeur : son identifiant), PPS_SPS_MISSING
    // pour son SPS (valeur : identifiant du SPS) ; chaque réarmement (D4 c) suit l'arrivée du
    // jeu absent.
    let Some(pps) = u8::try_from(h.pps_id).ok().and_then(|id| ctx.pps(id)) else {
        return give_up(s, &rules::SLICE_PPS_MISSING, h.pps_id);
    };
    if !pps.start_ok {
        return give_up(s, &NOT_INTERPRETABLE, u32::from(pps.id));
    }
    let sets = full_sets(ctx, pps);
    if !h.first_slice_segment_in_pic {
        if pps.dependent_slice_segments_enabled {
            h.dependent = s.flag("dependent_slice_segment_flag")?;
        }
        let sps = need(s, sets)?;
        let (w, hgt) = ctbs(sps);
        let size = w * hgt;
        let addr = s.u("slice_segment_address", ceil_log2(size))?;
        if addr >= size {
            s.fault(
                &rules::SLICE_ADDRESS,
                i64::try_from(addr).unwrap_or(i64::MAX),
            );
        }
        h.segment_address = sat32(addr);
    }
    if !h.dependent {
        for i in 0..u32::from(pps.num_extra_slice_header_bits) {
            s.at(&[i]).flag("slice_reserved_flag")?;
        }
        let st = s.ue("slice_type")?;
        let Some(name) = labels::slice_type(st) else {
            return s.stop(&rules::SLICE_TYPE, i64::from(st));
        };
        s.interp(name);
        if is_irap(ty) && st != 2 {
            s.fault(&rules::SLICE_IRAP_TYPE, i64::from(st));
        }
        h.slice_type = Some(sat8(st));
    }
    let sps = need(s, sets)?;
    if h.first_slice_segment_in_pic && ctx.vps(sps.vps_id).is_none() {
        s.fault_at(&rules::SPS_VPS_MISSING, i64::from(sps.vps_id), pps_id_bit);
    }
    if !h.dependent {
        picture(s, sps, pps, ty, h)?;
    }
    h.stage = Stage::Picture;
    if !h.dependent {
        rest(s, (sps, pps), ty, h, keep)?;
    }
    entry_points(s, sps, pps, h)?;
    if pps.slice_segment_header_extension_present {
        // La norme borne la longueur à 256 (§7.4.7.1) ; aucune règle ne la contrôle (pas de
        // conséquence sur la suite de la lecture) : chaque tour lit 8 bits, la boucle est
        // bornée par les données.
        let n = s.ue("slice_segment_header_extension_length")?;
        for i in 0..n {
            s.at(&[i])
                .u("slice_segment_header_extension_data_byte", 8)?;
        }
    }
    h.stage = Stage::Full;
    s.group("byte_alignment", |s| {
        s.flag("alignment_bit_equal_to_one")?;
        while !s.bits.is_byte_aligned() {
            s.flag("alignment_bit_equal_to_zero")?;
        }
        Ok(())
    })
}

/// Étape `Picture` : `pic_output_flag`, `colour_plane_id`, `slice_pic_order_cnt_lsb`.
fn picture<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &Sps,
    pps: &Pps,
    ty: u8,
    h: &mut SliceHeader,
) -> Result<(), BitError> {
    if pps.output_flag_present {
        h.pic_output = s.flag("pic_output_flag")?;
    }
    if sps.separate_colour_plane {
        s.u("colour_plane_id", 2)?;
    }
    if !is_idr(ty) {
        h.poc_lsb = sat32(s.u("slice_pic_order_cnt_lsb", u32::from(sps.log2_max_poc_lsb))?);
    }
    Ok(())
}

/// `IDR_W_RADL`, `IDR_N_LP`.
fn is_idr(ty: u8) -> bool {
    matches!(ty, 19 | 20)
}

/// `ChromaArrayType` (§7.4.3.2.1).
fn chroma_array_type(sps: &Sps) -> u8 {
    if sps.separate_colour_plane {
        0
    } else {
        sps.chroma_format_idc
    }
}

/// Étape `Full` d'un segment indépendant : de `short_term_ref_pic_set_sps_flag` à
/// `slice_loop_filter_across_slices_enabled_flag`.
#[allow(clippy::too_many_lines)] // une fonction par structure de syntaxe, comme la norme
fn rest<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    (sps, pps): (&Sps, &Pps),
    ty: u8,
    h: &SliceHeader,
    mut keep: Option<&mut RefSet>,
) -> Result<(), BitError> {
    // slice_type : 0 B, 1 P, 2 I.
    let st = h.slice_type.unwrap_or(2);
    // NumPicTotalCurr (équation 7-55).
    let mut total = 0u32;
    let mut tmvp = false;
    if !is_idr(ty) {
        let n = sps.st_rps.len();
        let rps = if s.flag("short_term_ref_pic_set_sps_flag")? {
            let idx = if n > 1 {
                s.u("short_term_ref_pic_set_idx", ceil_log2(n as u64))?
            } else {
                0
            };
            // Indice au-delà des ensembles du SPS (ou SPS sans ensemble) : arrêt.
            let Some(r) = usize::try_from(idx).ok().and_then(|i| sps.st_rps.get(i)) else {
                return s.stop(&rules::ST_RPS, i64::try_from(idx).unwrap_or(i64::MAX));
            };
            *r
        } else {
            sps::st_ref_pic_set(s, n, n, &sps.st_rps)?
        };
        total += rps.used.count_ones();
        if let Some(keep) = &mut keep {
            keep.short = rps;
        }
        if sps.long_term_ref_pics_present {
            total += long_term(s, sps, &rps, keep.map(|k| &mut k.long))?;
        }
        if sps.temporal_mvp {
            tmvp = s.flag("slice_temporal_mvp_enabled_flag")?;
        }
    }
    let chroma = chroma_array_type(sps);
    let mut sao = false;
    if sps.sao {
        sao = s.flag("slice_sao_luma_flag")?;
        if chroma != 0 {
            sao |= s.flag("slice_sao_chroma_flag")?;
        }
    }
    if st != 2 {
        let lists = if st == 0 { 2 } else { 1 };
        let mut active = pps.num_ref_idx_default.map(u32::from);
        if s.flag("num_ref_idx_active_override_flag")? {
            for (names, count) in LISTS.iter().zip(active.iter_mut()).take(lists) {
                let n = s.ue(names.active)?;
                if n > 14 {
                    return s.stop(&rules::SLICE_REF_IDX, i64::from(n));
                }
                *count = n + 1;
            }
        }
        // Valeurs par défaut d'un PPS fautif (syn-hevc-pps-ref-idx, signalé sans arrêt : le PPS
        // reste `core_ok`) : au-delà de 15 images actives, arrêt ici, comme pour une surcharge.
        if let Some(&n) = active[..lists].iter().find(|&&n| n > 15) {
            return s.stop(&rules::SLICE_REF_IDX, i64::from(n) - 1);
        }
        if pps.lists_modification_present && total > 1 {
            let bits = ceil_log2(u64::from(total));
            s.group("ref_pic_lists_modification", |s| {
                for (names, &count) in LISTS.iter().zip(&active).take(lists) {
                    if s.flag(names.modification_flag)? {
                        for i in 0..count {
                            s.at(&[i]).u(names.entry, bits)?;
                        }
                    }
                }
                Ok(())
            })?;
        }
        if st == 0 {
            s.flag("mvd_l1_zero_flag")?;
        }
        if pps.cabac_init_present {
            s.flag("cabac_init_flag")?;
        }
        if tmvp {
            let l0 = st != 0 || s.flag("collocated_from_l0_flag")?;
            if (l0 && active[0] > 1) || (!l0 && active[1] > 1) {
                s.ue("collocated_ref_idx")?;
            }
        }
        if (pps.weighted_pred && st == 1) || (pps.weighted_bipred && st == 0) {
            s.group("pred_weight_table", |s| {
                weights(s, chroma, &active[..lists])
            })?;
        }
        let m = s.ue("five_minus_max_num_merge_cand")?;
        if m > 4 {
            s.fault(&rules::SLICE_MERGE_CAND, i64::from(m));
        }
    }
    let delta = s.se("slice_qp_delta")?;
    let qp = i64::from(pps.init_qp) + i64::from(delta);
    let qp_bd_offset = 6 * (i64::from(sps.bit_depth_luma) - 8);
    if !(-qp_bd_offset..=51).contains(&qp) {
        s.fault(&rules::SLICE_QP, qp);
    }
    if pps.slice_chroma_qp_offsets_present {
        s.se("slice_cb_qp_offset")?;
        s.se("slice_cr_qp_offset")?;
    }
    if pps.chroma_qp_offset_list_enabled {
        s.flag("cu_chroma_qp_offset_enabled_flag")?;
    }
    let over =
        pps.deblocking_filter_override_enabled && s.flag("deblocking_filter_override_flag")?;
    let mut disabled = pps.deblocking_filter_disabled;
    if over {
        disabled = s.flag("slice_deblocking_filter_disabled_flag")?;
        if !disabled {
            s.se("slice_beta_offset_div2")?;
            s.se("slice_tc_offset_div2")?;
        }
    }
    if pps.loop_filter_across_slices && (sao || !disabled) {
        s.flag("slice_loop_filter_across_slices_enabled_flag")?;
    }
    Ok(())
}

/// Images à long terme, rangées dans `keep` ; rend le nombre de celles qui servent à l'image courante
/// (`UsedByCurrPicLt`).
fn long_term<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &Sps,
    rps: &StRps,
    mut keep: Option<&mut Vec<LongRef>>,
) -> Result<u32, BitError> {
    let in_sps = u32::from(sps.num_long_term_ref_pics_sps);
    let mut from_sps = 0;
    if in_sps > 0 {
        from_sps = s.ue("num_long_term_sps")?;
        if from_sps > in_sps {
            return s.stop(&rules::SLICE_LT_COUNT, i64::from(from_sps));
        }
    }
    let pics = s.ue("num_long_term_pics")?;
    // 0 à sps_max_dec_pic_buffering_minus1 − NumNegativePics − NumPositivePics −
    // num_long_term_sps ; une borne négative (ensemble à court terme déjà trop grand) n'est pas
    // imputée à num_long_term_pics nul. Un DPB déclaré au-delà de 16 images, plus grand
    // MaxDpbSize (§A.4.2), n'élargit pas cette borne.
    let max = i64::from(sps.max_dec_pic_buffering.min(16))
        - 1
        - i64::try_from(rps.num_delta_pocs()).unwrap_or(0)
        - i64::from(from_sps);
    if i64::from(pics) > max.max(0) {
        return s.stop(&rules::SLICE_LT_COUNT, i64::from(pics));
    }
    let idx_bits = ceil_log2(u64::from(in_sps));
    let mut used = 0;
    let mut cycle = 0u64;
    for i in 0..from_sps + pics {
        let lsb = if i < from_sps {
            let idx = if in_sps > 1 {
                s.at(&[i]).u("lt_idx_sps", idx_bits)?
            } else {
                0
            };
            // Un indice au-delà de num_long_term_ref_pics_sps ne désigne aucune image : non
            // comptée.
            if idx < u64::from(in_sps) && sps.used_by_curr_pic_lt_sps >> idx & 1 == 1 {
                used += 1;
            }
            let idx = usize::try_from(idx).unwrap_or(usize::MAX);
            sps.lt_ref_pic_poc_lsb_sps.get(idx).copied()
        } else {
            let lsb = s
                .at(&[i])
                .u("poc_lsb_lt", u32::from(sps.log2_max_poc_lsb))?;
            if s.at(&[i]).flag("used_by_curr_pic_lt_flag")? {
                used += 1;
            }
            Some(sat32(lsb))
        };
        // Équation 7-52 : l'écart s'ajoute à celui de l'image d'avant, dans chacune des deux suites.
        if i == from_sps {
            cycle = 0;
        }
        let present = s.at(&[i]).flag("delta_poc_msb_present_flag")?;
        if present {
            cycle += u64::from(s.at(&[i]).ue("delta_poc_msb_cycle_lt")?);
        }
        if let (Some(keep), Some(lsb)) = (&mut keep, lsb) {
            keep.push(LongRef {
                lsb,
                msb_cycle: present.then_some(cycle),
            });
        }
    }
    Ok(used)
}

/// `pred_weight_table` (§7.3.6.3) ; `active` : nombre d'images de référence par liste lue. Sans
/// image de référence de même POC que l'image courante (extension SCC non lue, monocouche),
/// les drapeaux sont toujours présents.
fn weights<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    chroma_array_type: u8,
    active: &[u32],
) -> Result<(), BitError> {
    let luma = s.ue("luma_log2_weight_denom")?;
    if luma > 7 {
        s.fault(&rules::SLICE_WEIGHT_DENOM, i64::from(luma));
    }
    if chroma_array_type != 0 {
        let d = s.se("delta_chroma_log2_weight_denom")?;
        let c = i64::from(luma) + i64::from(d);
        if !(0..=7).contains(&c) {
            s.fault(&rules::SLICE_WEIGHT_DENOM, c);
        }
    }
    for (names, &count) in LISTS.iter().zip(active) {
        // `rest` borne `count` à 15 (num_ref_idx_lX_active_minus1 ≤ 14) ; les tableaux de 16
        // drapeaux, lus par `get`, ne débordent pas même au-delà.
        let mut luma_on = [false; 16];
        let mut chroma_on = [false; 16];
        for i in 0..count {
            let on = s.at(&[i]).flag(names.luma_flag)?;
            if let Some(f) = luma_on.get_mut(i as usize) {
                *f = on;
            }
        }
        if chroma_array_type != 0 {
            for i in 0..count {
                let on = s.at(&[i]).flag(names.chroma_flag)?;
                if let Some(f) = chroma_on.get_mut(i as usize) {
                    *f = on;
                }
            }
        }
        for i in 0..count {
            if luma_on.get(i as usize) == Some(&true) {
                s.at(&[i]).se(names.luma_weight)?;
                s.at(&[i]).se(names.luma_offset)?;
            }
            if chroma_on.get(i as usize) == Some(&true) {
                for j in 0..2 {
                    s.at(&[i, j]).se(names.chroma_weight)?;
                    s.at(&[i, j]).se(names.chroma_offset)?;
                }
            }
        }
    }
    Ok(())
}

/// Points d'entrée : `num_entry_point_offsets` borné d'après les tiles et le WPP (§7.4.7.1),
/// `offset_len_minus1` ≤ 31, puis `entry_point_offset_minus1[ i ]`.
fn entry_points<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &Sps,
    pps: &Pps,
    h: &mut SliceHeader,
) -> Result<(), BitError> {
    let tiles = pps
        .tiles
        .as_ref()
        .map(|t| (u64::from(t.columns), u64::from(t.rows)));
    if tiles.is_none() && !pps.entropy_coding_sync {
        return Ok(());
    }
    let n = s.ue("num_entry_point_offsets")?;
    let (_, height) = ctbs(sps);
    let count = match tiles {
        None => height,
        Some((cols, rows)) if !pps.entropy_coding_sync => cols * rows,
        Some((cols, _)) => cols * height,
    };
    if u64::from(n) >= count {
        return s.stop(&rules::SLICE_ENTRY_POINTS, i64::from(n));
    }
    h.num_entry_points = n;
    if n > 0 {
        let len = s.ue("offset_len_minus1")?;
        if len > 31 {
            return s.stop(&rules::SLICE_ENTRY_POINTS, i64::from(len));
        }
        for i in 0..n {
            s.at(&[i]).u("entry_point_offset_minus1", len + 1)?;
        }
    }
    Ok(())
}
