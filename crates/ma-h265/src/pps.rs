//! PPS (§7.3.2.3.1), tiles compris, et extension de plage (§7.3.2.3.2).
//!
//! La syntaxe du PPS ne dépend pas du SPS : sans lui, le PPS est lu en entier, sans les
//! contrôles qui en ont besoin (borne basse de `init_qp_minus26`, tiles, niveau de fusion).
//! Un PPS peut précéder le SPS qu'il cite (§7.4.2.4.2 : ce SPS n'est exigé qu'à l'activation
//! du PPS, par le segment de tranche qui pose alors `syn-hevc-pps-sps-missing`). Le PPS n'est
//! pas relu à l'activation : tout ce qu'en tire l'en-tête de tranche est déjà rangé, seuls ces
//! contrôles manquent.

use crate::{Context, MAX_PPS, Pps, Tiles, Unit, nal, rules, sat8, sat16, sps};
use ma_bits::{BitError, Recorder, Syntax};

/// Ce que le PPS tire de son SPS (lu jusqu'à `core_ok`).
#[derive(Clone, Copy)]
struct FromSps {
    /// `QpBdOffsetY` (§7.4.3.2.1).
    qp_bd_offset: i64,
    /// `PicWidthInCtbsY`, `PicHeightInCtbsY` ; `None` si `CtbLog2SizeY` est hors plage.
    ctbs: Option<(u32, u32)>,
    log2_ctb: u8,
}

/// Lit le PPS et le range dès que ses deux identifiants sont lus. Coupé entre les deux,
/// l'ancien PPS de même identifiant est retiré : rien n'est inventé.
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut p = Pps::default();
    let mut ids = (None, None);
    let known = &*ctx;
    let r = s
        .group("pic_parameter_set_rbsp", |s| {
            body(known, s, &mut p, &mut ids)
        })
        .and_then(|()| nal::trailing(s));
    match ids {
        (Some(id), Some(sps_id)) => {
            p.id = id;
            p.sps_id = sps_id;
            p.complete = r.is_ok();
            ctx.pps[usize::from(id)] = Some(Box::new(p));
            *unit = Unit::Pps { id, sps_id };
        }
        (Some(id), None) => ctx.pps[usize::from(id)] = None,
        _ => {}
    }
    r
}

#[allow(clippy::too_many_lines)] // une fonction par structure de syntaxe, comme la norme
fn body<R: Recorder>(
    ctx: &Context,
    s: &mut Syntax<'_, '_, R>,
    p: &mut Pps,
    ids: &mut (Option<u8>, Option<u8>),
) -> Result<(), BitError> {
    let id = s.ue("pps_pic_parameter_set_id")?;
    if id as usize >= MAX_PPS {
        return s.stop(&rules::PPS_ID, i64::from(id));
    }
    ids.0 = Some(sat8(id));
    let sps_id = s.ue("pps_seq_parameter_set_id")?;
    ids.1 = Some(sat8(sps_id));
    let sps = u8::try_from(sps_id).ok().and_then(|i| ctx.sps(i));
    // Un SPS rangé sans son cœur est présent, mais ne sert pas aux contrôles.
    let from = sps.filter(|s| s.core_ok).map(|s| FromSps {
        qp_bd_offset: 6 * (i64::from(s.bit_depth_luma) - 8),
        ctbs: s.pic_size_in_ctbs(),
        log2_ctb: s.log2_ctb,
    });
    p.dependent_slice_segments_enabled = s.flag("dependent_slice_segments_enabled_flag")?;
    p.output_flag_present = s.flag("output_flag_present_flag")?;
    p.num_extra_slice_header_bits = sat8(s.u("num_extra_slice_header_bits", 3)?);
    p.start_ok = true;
    s.flag("sign_data_hiding_enabled_flag")?;
    p.cabac_init_present = s.flag("cabac_init_present_flag")?;
    for (k, name) in [
        "num_ref_idx_l0_default_active_minus1",
        "num_ref_idx_l1_default_active_minus1",
    ]
    .into_iter()
    .enumerate()
    {
        let n = s.ue(name)?;
        if n > 14 {
            s.fault(&rules::PPS_REF_IDX, i64::from(n));
        }
        p.num_ref_idx_default[k] = sat8(n.saturating_add(1));
    }
    // Sans SPS, QpBdOffsetY est inconnu : pas de borne basse pour init_qp_minus26.
    let qp_low = from.map(|f| -(26 + f.qp_bd_offset));
    p.init_qp = qp(s, "init_qp_minus26", qp_low, 25)?.saturating_add(26);
    s.flag("constrained_intra_pred_flag")?;
    let transform_skip = s.flag("transform_skip_enabled_flag")?;
    if s.flag("cu_qp_delta_enabled_flag")? {
        s.ue("diff_cu_qp_delta_depth")?;
    }
    qp(s, "pps_cb_qp_offset", Some(-12), 12)?;
    qp(s, "pps_cr_qp_offset", Some(-12), 12)?;
    p.slice_chroma_qp_offsets_present = s.flag("pps_slice_chroma_qp_offsets_present_flag")?;
    p.weighted_pred = s.flag("weighted_pred_flag")?;
    p.weighted_bipred = s.flag("weighted_bipred_flag")?;
    s.flag("transquant_bypass_enabled_flag")?;
    let tiles = s.flag("tiles_enabled_flag")?;
    p.entropy_coding_sync = s.flag("entropy_coding_sync_enabled_flag")?;
    if tiles {
        read_tiles(
            s,
            from.and_then(|f| f.ctbs),
            p.tiles.insert(Tiles::default()),
        )?;
    }
    p.loop_filter_across_slices = s.flag("pps_loop_filter_across_slices_enabled_flag")?;
    if s.flag("deblocking_filter_control_present_flag")? {
        p.deblocking_filter_override_enabled = s.flag("deblocking_filter_override_enabled_flag")?;
        p.deblocking_filter_disabled = s.flag("pps_deblocking_filter_disabled_flag")?;
        if !p.deblocking_filter_disabled {
            s.se("pps_beta_offset_div2")?;
            s.se("pps_tc_offset_div2")?;
        }
    }
    if s.flag("pps_scaling_list_data_present_flag")? {
        sps::scaling_list_data(s)?;
    }
    p.lists_modification_present = s.flag("lists_modification_present_flag")?;
    let pml = s.ue("log2_parallel_merge_level_minus2")?;
    // Log2ParMrgLevel = pml + 2 ≤ CtbLog2SizeY.
    if from.is_some_and(|f| u64::from(pml) + 2 > u64::from(f.log2_ctb)) {
        s.fault(&rules::PPS_PARALLEL_MERGE, i64::from(pml));
    }
    p.slice_segment_header_extension_present =
        s.flag("slice_segment_header_extension_present_flag")?;
    if !s.flag("pps_extension_present_flag")? {
        p.core_ok = true;
        return Ok(());
    }
    let range = s.flag("pps_range_extension_flag")?;
    let multilayer = s.flag("pps_multilayer_extension_flag")?;
    let three_d = s.flag("pps_3d_extension_flag")?;
    let scc = s.flag("pps_scc_extension_flag")?;
    let four = s.u("pps_extension_4bits", 4)?;
    if range {
        s.group("pps_range_extension", |s| {
            range_extension(s, transform_skip, p)
        })?;
    }
    // Extension SCC non lue : l'en-tête de tranche dépend de
    // pps_slice_act_qp_offsets_present_flag et de pps_curr_pic_ref_enabled_flag, inconnus.
    p.core_ok = !scc;
    let unread = [
        (multilayer, "pps_multilayer_extension"),
        (three_d, "pps_3d_extension"),
        (scc, "pps_scc_extension"),
        (four != 0, "pps_extension_data_flag"),
    ];
    match unread.into_iter().find(|(on, _)| *on) {
        Some((_, name)) => nal::extension_data(s, name),
        None => Ok(()),
    }
}

/// Champ `se(v)` de QP, faute `PPS_QP` hors de `[lo, hi]` ; `lo = None` : borne basse
/// inconnue, non contrôlée.
fn qp<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
    lo: Option<i64>,
    hi: i64,
) -> Result<i32, BitError> {
    let raw = s.se(name)?;
    let v = i64::from(raw);
    if lo.is_some_and(|lo| v < lo) || v > hi {
        s.fault(&rules::PPS_QP, v);
    }
    Ok(raw)
}

/// Tiles ; `ctbs` : taille de l'image en CTB, connue avec le SPS seulement (contrôles
/// `PPS_TILES`, qui arrêtent la lecture). Les listes croissent avec les données lues.
fn read_tiles<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    ctbs: Option<(u32, u32)>,
    t: &mut Tiles,
) -> Result<(), BitError> {
    let cols = s.ue("num_tile_columns_minus1")?;
    if ctbs.is_some_and(|(w, _)| cols >= w) {
        return s.stop(&rules::PPS_TILES, i64::from(cols));
    }
    t.columns = sat16(cols.saturating_add(1));
    let rows = s.ue("num_tile_rows_minus1")?;
    if ctbs.is_some_and(|(_, h)| rows >= h) {
        return s.stop(&rules::PPS_TILES, i64::from(rows));
    }
    t.rows = sat16(rows.saturating_add(1));
    t.uniform = s.flag("uniform_spacing_flag")?;
    if !t.uniform {
        for (count, name, limit, out) in [
            (
                cols,
                "column_width_minus1",
                ctbs.map(|c| c.0),
                &mut t.column_width_minus1,
            ),
            (
                rows,
                "row_height_minus1",
                ctbs.map(|c| c.1),
                &mut t.row_height_minus1,
            ),
        ] {
            // Somme des largeurs explicites, en CTB : la dernière colonne en garde au moins un.
            let mut sum = 0u64;
            for i in 0..count {
                let v = s.at(&[i]).ue(name)?;
                sum += u64::from(v) + 1;
                if limit.is_some_and(|l| sum >= u64::from(l)) {
                    return s.stop(&rules::PPS_TILES, i64::try_from(sum).unwrap_or(0));
                }
                out.push(sat16(v));
            }
        }
    }
    s.flag("loop_filter_across_tiles_enabled_flag")?;
    Ok(())
}

fn range_extension<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    transform_skip: bool,
    p: &mut Pps,
) -> Result<(), BitError> {
    if transform_skip {
        s.ue("log2_max_transform_skip_block_size_minus2")?;
    }
    s.flag("cross_component_prediction_enabled_flag")?;
    p.chroma_qp_offset_list_enabled = s.flag("chroma_qp_offset_list_enabled_flag")?;
    if p.chroma_qp_offset_list_enabled {
        s.ue("diff_cu_chroma_qp_offset_depth")?;
        let n = s.ue("chroma_qp_offset_list_len_minus1")?;
        if n > 5 {
            s.fault(&rules::PPS_CHROMA_QP_LIST, i64::from(n));
        }
        // Chaque tour lit au moins deux bits : la boucle est bornée par les données.
        for i in 0..=n {
            s.at(&[i]).se("cb_qp_offset_list")?;
            s.at(&[i]).se("cr_qp_offset_list")?;
        }
    }
    s.ue("log2_sao_offset_scale_luma")?;
    s.ue("log2_sao_offset_scale_chroma")?;
    Ok(())
}
