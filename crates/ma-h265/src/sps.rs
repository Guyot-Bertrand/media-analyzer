//! SPS (§7.3.2.2.1), extension de plage (§7.3.2.2.2), listes de mise à l'échelle (§7.3.4) et
//! ensembles de références à court terme (§7.3.7, dérivation de §7.4.8).

use crate::vps::{OrderingNames, sub_layer_ordering};
use crate::{Context, MAX_SPS, Sps, StRps, Unit, labels, nal, ptl, rules, sat8, vui};
use ma_bits::labels::cropped_size;
use ma_bits::{BitError, Recorder, Syntax};

const SPS_ORDERING: OrderingNames = [
    "sps_sub_layer_ordering_info_present_flag",
    "sps_max_dec_pic_buffering_minus1",
    "sps_max_num_reorder_pics",
    "sps_max_latency_increase_plus1",
];

/// Lit le SPS et le range, même en erreur, dès que son identifiant est lu.
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut sps = Sps::default();
    let mut id = None;
    let r = s
        .group("seq_parameter_set_rbsp", |s| body(s, &mut sps, &mut id))
        .and_then(|()| nal::trailing(s));
    sps.complete = r.is_ok();
    if let Some(id) = id {
        sps.id = id;
        ctx.sps[usize::from(id)] = Some(Box::new(sps));
        *unit = Unit::Sps { id };
    }
    r
}

#[allow(clippy::too_many_lines)] // une fonction par structure de syntaxe, comme la norme
fn body<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &mut Sps,
    id: &mut Option<u8>,
) -> Result<(), BitError> {
    // Le VPS cité n'est exigé qu'à l'activation du SPS (§7.4.2.4.2) : contrôlé par le segment
    // de tranche (`SPS_VPS_MISSING`).
    sps.vps_id = sat8(s.u("sps_video_parameter_set_id", 4)?);
    let msl = s.u("sps_max_sub_layers_minus1", 3)?;
    if msl > 6 {
        return s.stop(&rules::MAX_SUB_LAYERS, i64::try_from(msl).unwrap_or(0));
    }
    let msl = sat8(msl);
    sps.max_sub_layers = msl + 1;
    s.flag("sps_temporal_id_nesting_flag")?;
    ptl::read(s, msl, &mut sps.ptl)?;
    let raw_id = s.ue("sps_seq_parameter_set_id")?;
    if raw_id as usize >= MAX_SPS {
        return s.stop(&rules::SPS_ID, i64::from(raw_id));
    }
    *id = Some(sat8(raw_id));
    let chroma = s.ue("chroma_format_idc")?;
    if let Some(i) = labels::chroma_format(chroma) {
        s.interp(i);
    }
    if chroma > 3 {
        return s.stop(&rules::SPS_CHROMA_FORMAT, i64::from(chroma));
    }
    sps.chroma_format_idc = sat8(chroma);
    if chroma == 3 {
        sps.separate_colour_plane = s.flag("separate_colour_plane_flag")?;
    }
    let width_at = s.bits.bit_pos();
    sps.width = dimension(s, "pic_width_in_luma_samples")?;
    let height_at = s.bits.bit_pos();
    sps.height = dimension(s, "pic_height_in_luma_samples")?;
    if s.flag("conformance_window_flag")? {
        for (k, name) in [
            "conf_win_left_offset",
            "conf_win_right_offset",
            "conf_win_top_offset",
            "conf_win_bottom_offset",
        ]
        .into_iter()
        .enumerate()
        {
            sps.conf_win[k] = s.ue(name)?;
        }
        // Dimension nulle : déjà signalée (syn-hevc-sps-size), pas de seconde faute.
        if sps.width != 0 && sps.height != 0 {
            check_conf_win(s, sps);
        }
    }
    if let Some((width, height)) = display_size(sps) {
        s.interp(cropped_size(width, height));
    }
    for (name, out) in [
        ("bit_depth_luma_minus8", &mut sps.bit_depth_luma),
        ("bit_depth_chroma_minus8", &mut sps.bit_depth_chroma),
    ] {
        let d = s.ue(name)?;
        if d > 8 {
            s.fault(&rules::SPS_BIT_DEPTH, i64::from(d));
        }
        *out = sat8(d.saturating_add(8));
    }
    let lsb = s.ue("log2_max_pic_order_cnt_lsb_minus4")?;
    if lsb > 12 {
        return s.stop(&rules::SPS_POC_LSB_BITS, i64::from(lsb));
    }
    sps.log2_max_poc_lsb = sat8(lsb + 4);
    let [dpb, reorder, latency] = sub_layer_ordering(s, &SPS_ORDERING, msl)?;
    // sps_max_dec_pic_buffering_minus1 ≤ MaxDpbSize − 1 ≤ 15 (§7.4.3.2.1, §A.4.2) : une limite du
    // niveau, jugée par `ma-conform` ; la valeur est gardée telle quelle.
    sps.max_dec_pic_buffering = dpb.saturating_add(1);
    sps.max_num_reorder = sat8(reorder);
    sps.max_latency_increase_plus1 = latency;
    coding_blocks(s, sps, [width_at, height_at])?;
    if s.flag("scaling_list_enabled_flag")? && s.flag("sps_scaling_list_data_present_flag")? {
        scaling_list_data(s)?;
    }
    s.flag("amp_enabled_flag")?;
    sps.sao = s.flag("sample_adaptive_offset_enabled_flag")?;
    if s.flag("pcm_enabled_flag")? {
        s.u("pcm_sample_bit_depth_luma_minus1", 4)?;
        s.u("pcm_sample_bit_depth_chroma_minus1", 4)?;
        s.ue("log2_min_pcm_luma_coding_block_size_minus3")?;
        s.ue("log2_diff_max_min_pcm_luma_coding_block_size")?;
        s.flag("pcm_loop_filter_disabled_flag")?;
    }
    let n = s.ue("num_short_term_ref_pic_sets")?;
    if n > 64 {
        return s.stop(&rules::SPS_ST_RPS_COUNT, i64::from(n));
    }
    let n = n as usize;
    sps.st_rps.reserve(n);
    for i in 0..n {
        let set = st_ref_pic_set(s, i, n, &sps.st_rps)?;
        sps.st_rps.push(set);
    }
    sps.long_term_ref_pics_present = s.flag("long_term_ref_pics_present_flag")?;
    if sps.long_term_ref_pics_present {
        let lt = s.ue("num_long_term_ref_pics_sps")?;
        if lt > 32 {
            return s.stop(&rules::SPS_LT_COUNT, i64::from(lt));
        }
        sps.num_long_term_ref_pics_sps = sat8(lt);
        for i in 0..lt {
            let lsb = s
                .at(&[i])
                .u("lt_ref_pic_poc_lsb_sps", u32::from(sps.log2_max_poc_lsb))?;
            sps.lt_ref_pic_poc_lsb_sps.push(ma_bits::sat32(lsb));
            if s.at(&[i]).flag("used_by_curr_pic_lt_sps_flag")? {
                sps.used_by_curr_pic_lt_sps |= 1 << i;
            }
        }
    }
    sps.temporal_mvp = s.flag("sps_temporal_mvp_enabled_flag")?;
    s.flag("strong_intra_smoothing_enabled_flag")?;
    sps.core_ok = true;
    let vui = s.flag("vui_parameters_present_flag")?;
    sps.vui_known = true;
    if vui {
        vui::read(s, msl, &mut sps.vui)?;
    }
    if s.flag("sps_extension_present_flag")? {
        extensions(s, sps)?;
    }
    Ok(())
}

/// Largeur ou hauteur ; nulle : faute `SPS_SIZE` (le multiple de `MinCbSizeY` est contrôlé
/// plus loin, quand il est connu).
fn dimension<R: Recorder>(s: &mut Syntax<'_, '_, R>, name: &'static str) -> Result<u32, BitError> {
    let v = s.ue(name)?;
    if v == 0 {
        s.fault(&rules::SPS_SIZE, 0);
    }
    Ok(v)
}

/// Tailles de blocs de codage et de transformée ; contrôle de `CtbLog2SizeY`, puis des
/// dimensions (champs lus aux bits `at`) contre `MinCbSizeY`.
fn coding_blocks<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &mut Sps,
    at: [u64; 2],
) -> Result<(), BitError> {
    let min_cb = u64::from(s.ue("log2_min_luma_coding_block_size_minus3")?) + 3;
    let ctb = min_cb + u64::from(s.ue("log2_diff_max_min_luma_coding_block_size")?);
    if !(4..=6).contains(&ctb) {
        s.fault(&rules::SPS_CTB_SIZE, i64::try_from(ctb).unwrap_or(i64::MAX));
    }
    sps.log2_min_cb = sat8(min_cb);
    sps.log2_ctb = sat8(ctb);
    if min_cb <= 31 {
        let size = 1u32 << min_cb;
        for (v, bit) in [sps.width, sps.height].into_iter().zip(at) {
            if v != 0 && !v.is_multiple_of(size) {
                s.fault_at(&rules::SPS_SIZE, i64::from(v), bit);
            }
        }
    }
    for name in [
        "log2_min_luma_transform_block_size_minus2",
        "log2_diff_max_min_luma_transform_block_size",
        "max_transform_hierarchy_depth_inter",
        "max_transform_hierarchy_depth_intra",
    ] {
        s.ue(name)?;
    }
    Ok(())
}

/// `SubWidthC` et `SubHeightC` (table 6-1) ; 4:0:0 et plans séparés : 1 et 1.
fn sub_sampling(sps: &Sps) -> (u64, u64) {
    match (sps.chroma_format_idc, sps.separate_colour_plane) {
        (1, _) => (2, 2),
        (2, _) => (2, 1),
        _ => (1, 1),
    }
}

/// Taille après la fenêtre de conformité ; `None` sans recadrage, ou si la fenêtre ne laisse
/// rien de l'image.
fn display_size(sps: &Sps) -> Option<(u64, u64)> {
    if sps.conf_win == [0; 4] {
        return None;
    }
    let (sub_w, sub_h) = sub_sampling(sps);
    let [left, right, top, bottom] = sps.conf_win.map(u64::from);
    let width = u64::from(sps.width).checked_sub(sub_w * (left + right))?;
    let height = u64::from(sps.height).checked_sub(sub_h * (top + bottom))?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Fenêtre de conformité plus grande que l'image (§7.4.3.2.1) : une faute au plus, sur
/// `conf_win_bottom_offset`, `value` = somme des deux décalages fautifs.
fn check_conf_win<R: Recorder>(s: &mut Syntax<'_, '_, R>, sps: &Sps) {
    let (sub_w, sub_h) = sub_sampling(sps);
    let [left, right, top, bottom] = sps.conf_win.map(u64::from);
    let sum = if sub_w * (left + right) >= u64::from(sps.width) {
        left + right
    } else if sub_h * (top + bottom) >= u64::from(sps.height) {
        top + bottom
    } else {
        return;
    };
    s.fault(&rules::SPS_CONF_WIN, i64::try_from(sum).unwrap_or(i64::MAX));
}

/// Drapeaux d'extension, extension de plage, puis les extensions non lues : un champ opaque
/// jusqu'aux bits de fin, au nom de la première (multicouche, 3D, SCC) ou
/// `sps_extension_data_flag`. Avec l'extension SCC, l'en-tête de tranche dépend de champs non
/// lus (`motion_vector_resolution_control_idc`) : `core_ok` repasse à faux.
fn extensions<R: Recorder>(s: &mut Syntax<'_, '_, R>, sps: &mut Sps) -> Result<(), BitError> {
    let range = s.flag("sps_range_extension_flag")?;
    let multilayer = s.flag("sps_multilayer_extension_flag")?;
    let three_d = s.flag("sps_3d_extension_flag")?;
    let scc = s.flag("sps_scc_extension_flag")?;
    if scc {
        sps.core_ok = false;
    }
    let four = s.u("sps_extension_4bits", 4)?;
    if range {
        s.group("sps_range_extension", |s| {
            for name in [
                "transform_skip_rotation_enabled_flag",
                "transform_skip_context_enabled_flag",
                "implicit_rdpcm_enabled_flag",
                "explicit_rdpcm_enabled_flag",
                "extended_precision_processing_flag",
                "intra_smoothing_disabled_flag",
                "high_precision_offsets_enabled_flag",
                "persistent_rice_adaptation_enabled_flag",
                "cabac_bypass_alignment_enabled_flag",
            ] {
                s.flag(name)?;
            }
            Ok(())
        })?;
    }
    let unread = [
        (multilayer, "sps_multilayer_extension"),
        (three_d, "sps_3d_extension"),
        (scc, "sps_scc_extension"),
        (four != 0, "sps_extension_data_flag"),
    ];
    match unread.into_iter().find(|(on, _)| *on) {
        Some((_, name)) => nal::extension_data(s, name),
        None => Ok(()),
    }
}

/// `scaling_list_data` (§7.3.4), commun au SPS et au PPS.
pub(crate) fn scaling_list_data<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    s.group("scaling_list_data", |s| {
        for size in 0..4u32 {
            let step = if size == 3 { 3 } else { 1 };
            for m in (0..6).step_by(step) {
                if !s.at(&[size, m]).flag("scaling_list_pred_mode_flag")? {
                    s.at(&[size, m]).ue("scaling_list_pred_matrix_id_delta")?;
                    continue;
                }
                if size > 1 {
                    s.at(&[size - 2, m]).se("scaling_list_dc_coef_minus8")?;
                }
                let coefs = 64.min(1 << (4 + (size << 1)));
                for i in 0..coefs {
                    s.at(&[size, m, i]).se("scaling_list_delta_coef")?;
                }
            }
        }
        Ok(())
    })
}

/// `DeltaPoc` borné aux `i32`.
fn poc32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// `st_ref_pic_set( idx )` dans son groupe indexé, `num` = `num_short_term_ref_pic_sets` ;
/// `sets` : les ensembles déjà dérivés (ceux du SPS pour l'en-tête de tranche, où
/// `idx == num`). Rend l'ensemble dérivé (§7.4.8).
pub(crate) fn st_ref_pic_set<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    idx: usize,
    num: usize,
    sets: &[StRps],
) -> Result<StRps, BitError> {
    let at = u32::try_from(idx).unwrap_or(u32::MAX);
    s.at(&[at]).group("st_ref_pic_set", |s| {
        if idx != 0 && s.flag("inter_ref_pic_set_prediction_flag")? {
            predicted(s, idx, num, sets)
        } else {
            explicit(s)
        }
    })
}

fn explicit<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<StRps, BitError> {
    let neg = s.ue("num_negative_pics")?;
    if neg > 16 {
        return s.stop(&rules::ST_RPS, i64::from(neg));
    }
    let pos = s.ue("num_positive_pics")?;
    // delta_poc tient 16 images en tout.
    if pos > 16 - neg {
        return s.stop(&rules::ST_RPS, i64::from(pos));
    }
    let mut out = StRps {
        num_negative: sat8(neg),
        num_positive: sat8(pos),
        ..StRps::default()
    };
    // Équations 7-63 à 7-66 : écarts cumulés, négatifs puis positifs.
    let mut k = 0;
    for (count, sign, delta, used) in [
        (
            neg,
            -1i64,
            "delta_poc_s0_minus1",
            "used_by_curr_pic_s0_flag",
        ),
        (pos, 1, "delta_poc_s1_minus1", "used_by_curr_pic_s1_flag"),
    ] {
        let mut poc = 0i64;
        for i in 0..count {
            poc += sign * (i64::from(s.at(&[i]).ue(delta)?) + 1);
            out.delta_poc[k] = poc32(poc);
            if s.at(&[i]).flag(used)? {
                out.used |= 1 << k;
            }
            k += 1;
        }
    }
    Ok(out)
}

/// Ensemble prédit d'un ensemble de référence (équations 7-61 et 7-62).
fn predicted<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    idx: usize,
    num: usize,
    sets: &[StRps],
) -> Result<StRps, BitError> {
    let delta_idx = if idx == num {
        let d = s.ue("delta_idx_minus1")?;
        // RefRpsIdx = stRpsIdx − ( delta_idx_minus1 + 1 ) ≥ 0.
        if d as usize >= idx {
            return s.stop(&rules::ST_RPS, i64::from(d));
        }
        d as usize + 1
    } else {
        1
    };
    let Some(r) = sets.get(idx - delta_idx) else {
        return s.stop(&rules::ST_RPS, i64::try_from(delta_idx - 1).unwrap_or(0));
    };
    let sign = s.flag("delta_rps_sign")?;
    let abs = i64::from(s.ue("abs_delta_rps_minus1")?) + 1;
    let d_rps = if sign { -abs } else { abs };
    let n = r.num_delta_pocs();
    let mut used = [false; 17];
    let mut use_delta = [true; 17];
    for j in 0..=n {
        let at = sat8(j);
        used[j] = s.at(&[u32::from(at)]).flag("used_by_curr_pic_flag")?;
        if !used[j] {
            use_delta[j] = s.at(&[u32::from(at)]).flag("use_delta_flag")?;
        }
    }
    let neg = usize::from(r.num_negative);
    let d = |k: usize| i64::from(r.delta_poc[k]);
    // Candidats dans l'ordre de 7-61 (S0) puis de 7-62 (S1) : (dPoc, j).
    let mut s0 = [(0i64, 0usize); 17];
    let mut s1 = [(0i64, 0usize); 17];
    let (mut n0, mut n1) = (0, 0);
    let order0 = (neg..n)
        .rev()
        .map(|j| (d(j) + d_rps, j))
        .chain(std::iter::once((d_rps, n)))
        .chain((0..neg).map(|j| (d(j) + d_rps, j)));
    for (p, j) in order0 {
        if p < 0 && use_delta[j] {
            s0[n0] = (p, j);
            n0 += 1;
        }
    }
    let order1 = (0..neg)
        .rev()
        .map(|j| (d(j) + d_rps, j))
        .chain(std::iter::once((d_rps, n)))
        .chain((neg..n).map(|j| (d(j) + d_rps, j)));
    for (p, j) in order1 {
        if p > 0 && use_delta[j] {
            s1[n1] = (p, j);
            n1 += 1;
        }
    }
    if n0 + n1 > 16 {
        return s.stop(&rules::ST_RPS, i64::try_from(n0 + n1).unwrap_or(0));
    }
    let mut out = StRps {
        num_negative: sat8(n0),
        num_positive: sat8(n1),
        ..StRps::default()
    };
    for (k, &(p, j)) in s0[..n0].iter().chain(&s1[..n1]).enumerate() {
        out.delta_poc[k] = poc32(p);
        if used[j] {
            out.used |= 1 << k;
        }
    }
    Ok(out)
}
