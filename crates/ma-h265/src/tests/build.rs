//! Fabrique d'unités HEVC pour les tests : VPS, SPS, PPS écrits champ à champ avec `BitWriter`
//! (non échappés, `rbsp_trailing_bits` compris). Partagée avec `tests/trace_oracle.rs`.

#![allow(dead_code)] // chaque utilisateur n'en prend qu'une partie
#![allow(clippy::struct_excessive_bools)] // un drapeau par élément de syntaxe
#![allow(clippy::option_option)] // drapeau de présence, puis drapeau de données

use ma_bits::BitWriter;

fn b(v: bool) -> u64 {
    u64::from(v)
}

/// En-tête de NAL (§7.3.1.2).
pub fn header(w: &mut BitWriter, ty: u8, layer: u8, tid_plus1: u8) {
    w.u(1, 0);
    w.u(6, u64::from(ty));
    w.u(6, u64::from(layer));
    w.u(3, u64::from(tid_plus1));
}

/// Profil d'une sous-couche : `sub_layer_profile_idc`, drapeaux de compatibilité.
#[derive(Debug, Clone, Default)]
pub struct SubB {
    pub profile: Option<(u8, u32)>,
    pub level: Option<u8>,
}

/// `profile_tier_level` ; `constraint` : les 43 bits qui suivent
/// `general_frame_only_constraint_flag`, écrits tels quels.
#[derive(Debug, Clone)]
pub struct PtlB {
    pub tier: bool,
    pub idc: u8,
    pub compat: u32,
    /// Progressive, entrelacé, non empaqueté, images seules.
    pub flags: [bool; 4],
    pub constraint: u64,
    pub inbld: bool,
    pub level: u8,
    pub sub: Vec<SubB>,
}

impl PtlB {
    /// Main 10 (compatible Main 10), progressif, images seules.
    pub fn main10(level: u8) -> Self {
        Self {
            tier: false,
            idc: 2,
            compat: 1 << (31 - 2),
            flags: [true, false, false, true],
            constraint: 0,
            inbld: false,
            level,
            sub: Vec::new(),
        }
    }
}

pub fn write_ptl(w: &mut BitWriter, p: &PtlB, max_sub_minus1: usize) {
    w.u(2, 0);
    w.u(1, b(p.tier));
    w.u(5, u64::from(p.idc));
    w.u(32, u64::from(p.compat));
    for f in p.flags {
        w.u(1, b(f));
    }
    w.u(43, p.constraint);
    w.u(1, b(p.inbld));
    w.u(8, u64::from(p.level));
    let sub = |i: usize| p.sub.get(i).cloned().unwrap_or_default();
    for i in 0..max_sub_minus1 {
        w.u(1, b(sub(i).profile.is_some()));
        w.u(1, b(sub(i).level.is_some()));
    }
    if max_sub_minus1 > 0 {
        for _ in max_sub_minus1..8 {
            w.u(2, 0);
        }
    }
    for i in 0..max_sub_minus1 {
        let s = sub(i);
        if let Some((idc, compat)) = s.profile {
            w.u(2, 0);
            w.u(1, 0);
            w.u(5, u64::from(idc));
            w.u(32, u64::from(compat));
            w.u(4, 0b1001);
            w.u(43, 0);
            w.u(1, 0);
        }
        if let Some(l) = s.level {
            w.u(8, u64::from(l));
        }
    }
}

/// `*_sub_layer_ordering_info_present_flag` et ses entrées (écrites dans l'ordre ; défaut
/// `[4, 2, 5]`).
fn write_ordering(w: &mut BitWriter, all: bool, entries: &[[u32; 3]], max_sub_minus1: u8) {
    w.u(1, b(all));
    let start = if all { 0 } else { max_sub_minus1 };
    for k in 0..=(max_sub_minus1 - start) {
        let e = entries.get(usize::from(k)).copied().unwrap_or([4, 2, 5]);
        for v in e {
            w.ue(v);
        }
    }
}

/// Une sous-couche de `hrd_parameters`.
#[derive(Debug, Clone, Default)]
pub struct LayerB {
    pub fixed_general: bool,
    pub fixed_cvs: bool,
    pub elemental: u32,
    pub low_delay: bool,
    pub cpb_cnt_minus1: u32,
    /// `bit_rate_value_minus1`, `cpb_size_value_minus1`, `cbr_flag` ; au-delà : k, k + 1,
    /// k impair.
    pub rates: Vec<(u32, u32, bool)>,
}

/// `hrd_parameters` ; `sub_pic` : `tick_divisor_minus2`,
/// `du_cpb_removal_delay_increment_length_minus1`, `sub_pic_cpb_params_in_pic_timing_sei_flag`,
/// `dpb_output_delay_du_length_minus1`.
#[derive(Debug, Clone, Default)]
pub struct HrdB {
    pub nal: bool,
    pub vcl: bool,
    pub sub_pic: Option<(u8, u8, bool, u8)>,
    pub scales: [u8; 3],
    pub lengths_minus1: [u8; 3],
    pub layers: Vec<LayerB>,
}

pub fn write_hrd(w: &mut BitWriter, h: &HrdB, common: bool, max_sub_minus1: u8) {
    if common {
        w.u(1, b(h.nal));
        w.u(1, b(h.vcl));
        if h.nal || h.vcl {
            w.u(1, b(h.sub_pic.is_some()));
            if let Some((tick, du, in_pt, dpb_du)) = h.sub_pic {
                w.u(8, u64::from(tick));
                w.u(5, u64::from(du));
                w.u(1, b(in_pt));
                w.u(5, u64::from(dpb_du));
            }
            w.u(4, u64::from(h.scales[0]));
            w.u(4, u64::from(h.scales[1]));
            if h.sub_pic.is_some() {
                w.u(4, u64::from(h.scales[2]));
            }
            for l in h.lengths_minus1 {
                w.u(5, u64::from(l));
            }
        }
    }
    for i in 0..=usize::from(max_sub_minus1) {
        let l = h.layers.get(i).cloned().unwrap_or_default();
        w.u(1, b(l.fixed_general));
        if !l.fixed_general {
            w.u(1, b(l.fixed_cvs));
        }
        let cvs = l.fixed_general || l.fixed_cvs;
        if cvs {
            w.ue(l.elemental);
        } else {
            w.u(1, b(l.low_delay));
        }
        let low = !cvs && l.low_delay;
        if !low {
            w.ue(l.cpb_cnt_minus1);
        }
        let cnt = if low { 0 } else { l.cpb_cnt_minus1 };
        for present in [h.nal, h.vcl] {
            if present {
                for k in 0..=cnt {
                    let (rate, size, cbr) =
                        l.rates
                            .get(k as usize)
                            .copied()
                            .unwrap_or((k, k + 1, k % 2 == 1));
                    w.ue(rate);
                    w.ue(size);
                    if h.sub_pic.is_some() {
                        w.ue(k + 2);
                        w.ue(k + 3);
                    }
                    w.u(1, b(cbr));
                }
            }
        }
    }
}

/// Informations de temps du VUI.
#[derive(Debug, Clone)]
pub struct TimingB {
    pub ticks: u32,
    pub scale: u32,
    pub poc: Option<u32>,
    pub hrd: Option<HrdB>,
}

/// `vui_parameters`.
#[derive(Debug, Clone, Default)]
pub struct VuiB {
    pub aspect: Option<(u8, (u16, u16))>,
    pub overscan: Option<bool>,
    pub signal: Option<(u8, bool, Option<[u8; 3]>)>,
    pub chroma_loc: Option<(u32, u32)>,
    pub neutral: bool,
    pub field_seq: bool,
    pub frame_field: bool,
    pub display: Option<[u32; 4]>,
    pub timing: Option<TimingB>,
    pub restriction: Option<[u32; 5]>,
}

pub fn write_vui(w: &mut BitWriter, v: &VuiB, max_sub_minus1: u8) {
    w.u(1, b(v.aspect.is_some()));
    if let Some((idc, (sw, sh))) = v.aspect {
        w.u(8, u64::from(idc));
        if idc == 255 {
            w.u(16, u64::from(sw));
            w.u(16, u64::from(sh));
        }
    }
    w.u(1, b(v.overscan.is_some()));
    if let Some(o) = v.overscan {
        w.u(1, b(o));
    }
    w.u(1, b(v.signal.is_some()));
    if let Some((fmt, full, colour)) = v.signal {
        w.u(3, u64::from(fmt));
        w.u(1, b(full));
        w.u(1, b(colour.is_some()));
        for c in colour
            .unwrap_or_default()
            .into_iter()
            .take(3 * usize::from(colour.is_some()))
        {
            w.u(8, u64::from(c));
        }
    }
    w.u(1, b(v.chroma_loc.is_some()));
    if let Some((t, bt)) = v.chroma_loc {
        w.ue(t);
        w.ue(bt);
    }
    w.u(1, b(v.neutral));
    w.u(1, b(v.field_seq));
    w.u(1, b(v.frame_field));
    w.u(1, b(v.display.is_some()));
    for o in v
        .display
        .unwrap_or_default()
        .into_iter()
        .take(4 * usize::from(v.display.is_some()))
    {
        w.ue(o);
    }
    w.u(1, b(v.timing.is_some()));
    if let Some(t) = &v.timing {
        w.u(32, u64::from(t.ticks));
        w.u(32, u64::from(t.scale));
        w.u(1, b(t.poc.is_some()));
        if let Some(p) = t.poc {
            w.ue(p);
        }
        w.u(1, b(t.hrd.is_some()));
        if let Some(h) = &t.hrd {
            write_hrd(w, h, true, max_sub_minus1);
        }
    }
    w.u(1, b(v.restriction.is_some()));
    if let Some(r) = v.restriction {
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 1);
        for x in r {
            w.ue(x);
        }
    }
}

/// Une liste de `scaling_list_data` : prédite (`scaling_list_pred_matrix_id_delta`) ou
/// explicite (`scaling_list_dc_coef_minus8` pour les tailles 16 et 32, deltas complétés de 0 ou
/// coupés à `coefNum`).
#[derive(Debug, Clone)]
pub enum ListB {
    Pred(u32),
    Coefs { dc: i32, deltas: Vec<i32> },
}

/// 20 listes (tailles 0 à 2 : 6 matrices ; taille 3 : 2) mêlant les deux formes.
pub fn scaling_lists() -> Vec<ListB> {
    (0..20)
        .map(|k| {
            if k % 3 == 0 {
                // scaling_list_pred_matrix_id_delta ≤ matrixId (≤ matrixId / 3 en taille 3).
                ListB::Pred(u32::from(k % 6 == 3))
            } else {
                ListB::Coefs {
                    dc: k - 10,
                    deltas: vec![3, -2, 1, 0, 5],
                }
            }
        })
        .collect()
}

pub fn write_scaling(w: &mut BitWriter, lists: &[ListB]) {
    let mut k = 0;
    for size in 0..4u32 {
        let step = if size == 3 { 3 } else { 1 };
        for _ in (0..6).step_by(step) {
            let l = lists.get(k).cloned().unwrap_or(ListB::Pred(0));
            k += 1;
            match l {
                ListB::Pred(d) => {
                    w.u(1, 0);
                    w.ue(d);
                }
                ListB::Coefs { dc, deltas } => {
                    w.u(1, 1);
                    if size > 1 {
                        w.se(dc);
                    }
                    let n = 64.min(1 << (4 + (size << 1)));
                    for i in 0..n {
                        w.se(deltas.get(i).copied().unwrap_or(0));
                    }
                }
            }
        }
    }
}

/// `st_ref_pic_set` : explicite (`delta_poc_s0_minus1`, `used_by_curr_pic_s0_flag`…) ou prédit
/// (`flags` : `used_by_curr_pic_flag[ j ]`, `use_delta_flag[ j ]`).
#[derive(Debug, Clone)]
pub enum RpsB {
    Explicit {
        neg: Vec<(u32, bool)>,
        pos: Vec<(u32, bool)>,
    },
    Predicted {
        delta_idx_minus1: u32,
        sign: bool,
        abs_minus1: u32,
        flags: Vec<(bool, bool)>,
    },
}

pub fn write_rps(w: &mut BitWriter, r: &RpsB, idx: usize, num: usize) {
    if idx != 0 {
        w.u(1, b(matches!(r, RpsB::Predicted { .. })));
    }
    match r {
        RpsB::Predicted {
            delta_idx_minus1,
            sign,
            abs_minus1,
            flags,
        } => {
            if idx == num {
                w.ue(*delta_idx_minus1);
            }
            w.u(1, b(*sign));
            w.ue(*abs_minus1);
            for &(used, use_delta) in flags {
                w.u(1, b(used));
                if !used {
                    w.u(1, b(use_delta));
                }
            }
        }
        RpsB::Explicit { neg, pos } => {
            w.ue(u32::try_from(neg.len()).unwrap());
            w.ue(u32::try_from(pos.len()).unwrap());
            for &(d, used) in neg.iter().chain(pos) {
                w.ue(d);
                w.u(1, b(used));
            }
        }
    }
}

/// Drapeaux d'extension (`*_extension_present_flag` et la suite).
#[derive(Debug, Clone, Default)]
pub struct ExtB {
    /// Les 9 drapeaux de `sps_range_extension`.
    pub range: Option<[bool; 9]>,
    pub multilayer: bool,
    /// Extension SCC (non lue) : drapeau seulement, ses données sont dans `data`.
    pub scc: bool,
    pub four_bits: u8,
    /// Bits écrits après les extensions lues.
    pub data: Vec<bool>,
}

fn write_ext_flags(w: &mut BitWriter, range: bool, multilayer: bool, scc: bool, four_bits: u8) {
    w.u(1, b(range));
    w.u(1, b(multilayer));
    w.u(1, 0);
    w.u(1, b(scc));
    w.u(4, u64::from(four_bits));
}

/// SPS : valeurs de la syntaxe, écrites telles quelles.
#[derive(Debug, Clone)]
pub struct SpsB {
    pub tid_plus1: u8,
    pub vps_id: u8,
    pub max_sub_minus1: u8,
    pub ptl: PtlB,
    pub id: u32,
    pub chroma: u32,
    pub separate: bool,
    pub width: u32,
    pub height: u32,
    pub conf_win: Option<[u32; 4]>,
    pub depth_minus8: [u32; 2],
    pub lsb_minus4: u32,
    pub ordering_all: bool,
    pub ordering: Vec<[u32; 3]>,
    pub min_cb_minus3: u32,
    pub diff_cb: u32,
    pub tb: [u32; 4],
    /// `scaling_list_enabled_flag`, puis `sps_scaling_list_data_present_flag` et ses listes.
    pub scaling: Option<Option<Vec<ListB>>>,
    pub amp: bool,
    pub sao: bool,
    pub pcm: Option<([u8; 2], [u32; 2], bool)>,
    pub st_rps: Vec<RpsB>,
    /// `num_short_term_ref_pic_sets` écrit à la place de `st_rps.len()`.
    pub st_rps_count: Option<u32>,
    /// `lt_ref_pic_poc_lsb_sps[ i ]`, `used_by_curr_pic_lt_sps_flag[ i ]`.
    pub lt: Option<Vec<(u64, bool)>>,
    pub lt_count: Option<u32>,
    pub tmvp: bool,
    pub strong: bool,
    pub vui: Option<VuiB>,
    pub ext: Option<ExtB>,
}

impl SpsB {
    /// 3840×2160 Main 10 niveau 5.1, CTB 64, CB 8, un ensemble de références explicite.
    pub fn uhd() -> Self {
        Self {
            tid_plus1: 1,
            vps_id: 0,
            max_sub_minus1: 0,
            ptl: PtlB::main10(153),
            id: 0,
            chroma: 1,
            separate: false,
            width: 3840,
            height: 2160,
            conf_win: None,
            depth_minus8: [2, 2],
            lsb_minus4: 4,
            ordering_all: true,
            ordering: vec![[4, 2, 5]],
            min_cb_minus3: 0,
            diff_cb: 3,
            tb: [0, 3, 1, 1],
            scaling: None,
            amp: true,
            sao: true,
            pcm: None,
            st_rps: vec![RpsB::Explicit {
                neg: vec![(0, true), (1, true)],
                pos: vec![(0, true)],
            }],
            st_rps_count: None,
            lt: None,
            lt_count: None,
            tmvp: true,
            strong: true,
            vui: None,
            ext: None,
        }
    }
}

pub fn sps_bytes(s: &SpsB) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, 33, 0, s.tid_plus1);
    w.u(4, u64::from(s.vps_id));
    w.u(3, u64::from(s.max_sub_minus1));
    w.u(1, 1);
    write_ptl(&mut w, &s.ptl, usize::from(s.max_sub_minus1.min(7)));
    w.ue(s.id);
    w.ue(s.chroma);
    if s.chroma == 3 {
        w.u(1, b(s.separate));
    }
    w.ue(s.width);
    w.ue(s.height);
    w.u(1, b(s.conf_win.is_some()));
    if let Some(c) = s.conf_win {
        for v in c {
            w.ue(v);
        }
    }
    w.ue(s.depth_minus8[0]);
    w.ue(s.depth_minus8[1]);
    w.ue(s.lsb_minus4);
    write_ordering(&mut w, s.ordering_all, &s.ordering, s.max_sub_minus1);
    w.ue(s.min_cb_minus3);
    w.ue(s.diff_cb);
    for v in s.tb {
        w.ue(v);
    }
    w.u(1, b(s.scaling.is_some()));
    if let Some(data) = &s.scaling {
        w.u(1, b(data.is_some()));
        if let Some(lists) = data {
            write_scaling(&mut w, lists);
        }
    }
    w.u(1, b(s.amp));
    w.u(1, b(s.sao));
    w.u(1, b(s.pcm.is_some()));
    if let Some((depth, sizes, lf)) = s.pcm {
        w.u(4, u64::from(depth[0]));
        w.u(4, u64::from(depth[1]));
        w.ue(sizes[0]);
        w.ue(sizes[1]);
        w.u(1, b(lf));
    }
    let n = s.st_rps.len();
    w.ue(s.st_rps_count.unwrap_or(u32::try_from(n).unwrap()));
    for (i, r) in s.st_rps.iter().enumerate() {
        write_rps(&mut w, r, i, n);
    }
    w.u(1, b(s.lt.is_some()));
    if let Some(lt) = &s.lt {
        w.ue(s.lt_count.unwrap_or(u32::try_from(lt.len()).unwrap()));
        for &(lsb, used) in lt {
            w.u(s.lsb_minus4 + 4, lsb);
            w.u(1, b(used));
        }
    }
    w.u(1, b(s.tmvp));
    w.u(1, b(s.strong));
    w.u(1, b(s.vui.is_some()));
    if let Some(v) = &s.vui {
        write_vui(&mut w, v, s.max_sub_minus1);
    }
    w.u(1, b(s.ext.is_some()));
    if let Some(e) = &s.ext {
        write_ext_flags(&mut w, e.range.is_some(), e.multilayer, e.scc, e.four_bits);
        for f in e
            .range
            .unwrap_or_default()
            .into_iter()
            .take(9 * usize::from(e.range.is_some()))
        {
            w.u(1, b(f));
        }
        for &d in &e.data {
            w.u(1, b(d));
        }
    }
    w.finish()
}

/// Tiles : `num_tile_columns_minus1`, `num_tile_rows_minus1`, largeurs et hauteurs
/// explicites (`None` : `uniform_spacing_flag` = 1).
#[derive(Debug, Clone)]
pub struct TilesB {
    pub cols_minus1: u32,
    pub rows_minus1: u32,
    pub explicit: Option<(Vec<u32>, Vec<u32>)>,
    pub lf_across: bool,
}

/// `pps_range_extension`.
#[derive(Debug, Clone, Default)]
pub struct PpsRangeB {
    pub log2_ts_minus2: u32,
    pub ccp: bool,
    /// `diff_cu_chroma_qp_offset_depth`, puis les couples `cb_qp_offset_list[ i ]`,
    /// `cr_qp_offset_list[ i ]`.
    pub chroma_list: Option<(u32, Vec<(i32, i32)>)>,
    pub sao: [u32; 2],
}

/// Extensions du PPS.
#[derive(Debug, Clone, Default)]
pub struct PpsExtB {
    pub range: Option<PpsRangeB>,
    pub multilayer: bool,
    /// Extension SCC (non lue) : drapeau seulement, ses données sont dans `data`.
    pub scc: bool,
    pub four_bits: u8,
    pub data: Vec<bool>,
}

/// PPS : valeurs de la syntaxe, écrites telles quelles.
#[derive(Debug, Clone)]
pub struct PpsB {
    pub id: u32,
    pub sps_id: u32,
    pub dep: bool,
    pub output: bool,
    pub extra_bits: u8,
    pub sdh: bool,
    pub cabac_init: bool,
    pub ref_idx: [u32; 2],
    pub init_qp: i32,
    pub cip: bool,
    pub transform_skip: bool,
    pub cu_qp: Option<u32>,
    pub cb_cr: [i32; 2],
    pub slice_chroma: bool,
    pub wp: bool,
    pub wbp: bool,
    pub tqb: bool,
    pub tiles: Option<TilesB>,
    pub ecs: bool,
    pub lf_slices: bool,
    /// `deblocking_filter_override_enabled_flag`, puis `pps_beta_offset_div2` et
    /// `pps_tc_offset_div2` (`None` : `pps_deblocking_filter_disabled_flag` = 1).
    pub deblock: Option<(bool, Option<(i32, i32)>)>,
    pub scaling: Option<Vec<ListB>>,
    pub lists_mod: bool,
    pub pml: u32,
    pub sshe: bool,
    pub ext: Option<PpsExtB>,
}

impl PpsB {
    pub fn basic() -> Self {
        Self {
            id: 0,
            sps_id: 0,
            dep: false,
            output: false,
            extra_bits: 0,
            sdh: true,
            cabac_init: true,
            ref_idx: [2, 0],
            init_qp: 0,
            cip: false,
            transform_skip: false,
            cu_qp: Some(1),
            cb_cr: [0, 0],
            slice_chroma: false,
            wp: false,
            wbp: false,
            tqb: false,
            tiles: None,
            ecs: false,
            lf_slices: true,
            deblock: None,
            scaling: None,
            lists_mod: false,
            pml: 0,
            sshe: false,
            ext: None,
        }
    }
}

pub fn pps_bytes(p: &PpsB) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, 34, 0, 1);
    w.ue(p.id);
    w.ue(p.sps_id);
    w.u(1, b(p.dep));
    w.u(1, b(p.output));
    w.u(3, u64::from(p.extra_bits));
    w.u(1, b(p.sdh));
    w.u(1, b(p.cabac_init));
    w.ue(p.ref_idx[0]);
    w.ue(p.ref_idx[1]);
    w.se(p.init_qp);
    w.u(1, b(p.cip));
    w.u(1, b(p.transform_skip));
    w.u(1, b(p.cu_qp.is_some()));
    if let Some(d) = p.cu_qp {
        w.ue(d);
    }
    w.se(p.cb_cr[0]);
    w.se(p.cb_cr[1]);
    w.u(1, b(p.slice_chroma));
    w.u(1, b(p.wp));
    w.u(1, b(p.wbp));
    w.u(1, b(p.tqb));
    w.u(1, b(p.tiles.is_some()));
    w.u(1, b(p.ecs));
    if let Some(t) = &p.tiles {
        w.ue(t.cols_minus1);
        w.ue(t.rows_minus1);
        w.u(1, b(t.explicit.is_none()));
        if let Some((cols, rows)) = &t.explicit {
            for &c in cols {
                w.ue(c);
            }
            for &r in rows {
                w.ue(r);
            }
        }
        w.u(1, b(t.lf_across));
    }
    w.u(1, b(p.lf_slices));
    w.u(1, b(p.deblock.is_some()));
    if let Some((over, offsets)) = p.deblock {
        w.u(1, b(over));
        w.u(1, b(offsets.is_none()));
        if let Some((beta, tc)) = offsets {
            w.se(beta);
            w.se(tc);
        }
    }
    w.u(1, b(p.scaling.is_some()));
    if let Some(l) = &p.scaling {
        write_scaling(&mut w, l);
    }
    w.u(1, b(p.lists_mod));
    w.ue(p.pml);
    w.u(1, b(p.sshe));
    w.u(1, b(p.ext.is_some()));
    if let Some(e) = &p.ext {
        write_ext_flags(&mut w, e.range.is_some(), e.multilayer, e.scc, e.four_bits);
        if let Some(r) = &e.range {
            if p.transform_skip {
                w.ue(r.log2_ts_minus2);
            }
            w.u(1, b(r.ccp));
            w.u(1, b(r.chroma_list.is_some()));
            if let Some((depth, list)) = &r.chroma_list {
                w.ue(*depth);
                w.ue(u32::try_from(list.len()).unwrap().saturating_sub(1));
                for &(cb, cr) in list {
                    w.se(cb);
                    w.se(cr);
                }
            }
            w.ue(r.sao[0]);
            w.ue(r.sao[1]);
        }
        for &d in &e.data {
            w.u(1, b(d));
        }
    }
    w.finish()
}

/// Temps et HRD du VPS : `hrd_layer_set_idx[ i ]`, `cprms_present_flag[ i ]` (écrit pour
/// `i` > 0), paramètres.
#[derive(Debug, Clone)]
pub struct VpsTimingB {
    pub ticks: u32,
    pub scale: u32,
    pub poc: Option<u32>,
    pub hrds: Vec<(u32, bool, HrdB)>,
}

/// VPS : valeurs de la syntaxe, écrites telles quelles.
#[derive(Debug, Clone)]
pub struct VpsB {
    pub tid_plus1: u8,
    pub id: u8,
    pub max_layers_minus1: u8,
    pub max_sub_minus1: u8,
    pub reserved: u16,
    pub ptl: PtlB,
    pub ordering_all: bool,
    pub ordering: Vec<[u32; 3]>,
    pub max_layer_id: u8,
    /// `layer_id_included_flag[ i ][ j ]` pour `i` ≥ 1.
    pub layer_sets: Vec<Vec<bool>>,
    pub timing: Option<VpsTimingB>,
    pub ext: Option<Vec<bool>>,
}

impl VpsB {
    pub fn basic() -> Self {
        Self {
            tid_plus1: 1,
            id: 0,
            max_layers_minus1: 0,
            max_sub_minus1: 0,
            reserved: 0xFFFF,
            ptl: PtlB::main10(153),
            ordering_all: true,
            ordering: vec![[4, 2, 5]],
            max_layer_id: 0,
            layer_sets: Vec::new(),
            timing: None,
            ext: None,
        }
    }
}

pub fn vps_bytes(v: &VpsB) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, 32, 0, v.tid_plus1);
    w.u(4, u64::from(v.id));
    w.u(1, 1);
    w.u(1, 1);
    w.u(6, u64::from(v.max_layers_minus1));
    w.u(3, u64::from(v.max_sub_minus1));
    w.u(1, 1);
    w.u(16, u64::from(v.reserved));
    write_ptl(&mut w, &v.ptl, usize::from(v.max_sub_minus1.min(7)));
    write_ordering(&mut w, v.ordering_all, &v.ordering, v.max_sub_minus1);
    w.u(6, u64::from(v.max_layer_id));
    w.ue(u32::try_from(v.layer_sets.len()).unwrap());
    for set in &v.layer_sets {
        for &f in set {
            w.u(1, b(f));
        }
    }
    w.u(1, b(v.timing.is_some()));
    if let Some(t) = &v.timing {
        w.u(32, u64::from(t.ticks));
        w.u(32, u64::from(t.scale));
        w.u(1, b(t.poc.is_some()));
        if let Some(p) = t.poc {
            w.ue(p);
        }
        w.ue(u32::try_from(t.hrds.len()).unwrap());
        for (i, (idx, cprms, h)) in t.hrds.iter().enumerate() {
            w.ue(*idx);
            if i > 0 {
                w.u(1, b(*cprms));
            }
            write_hrd(&mut w, h, i == 0 || *cprms, v.max_sub_minus1);
        }
    }
    w.u(1, b(v.ext.is_some()));
    for &d in v.ext.iter().flatten() {
        w.u(1, b(d));
    }
    w.finish()
}

/// Unité de type `ty` faite de l'en-tête et de `bits` bits de charge (écrits tels quels),
/// sans bits de fin.
pub fn raw_unit(ty: u8, layer: u8, tid_plus1: u8, payload: &[(u32, u64)]) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, ty, layer, tid_plus1);
    for &(n, v) in payload {
        w.u(n, v);
    }
    let mut out = w.finish();
    // `finish` a ajouté un bit d'arrêt : l'unité brute n'en veut pas s'il est seul.
    if payload.is_empty() {
        out.pop();
    }
    out
}

/// Image à long terme d'un en-tête de tranche : du SPS (`lt_idx_sps[ i ]`) ou explicite
/// (`poc_lsb_lt[ i ]`, `used_by_curr_pic_lt_flag[ i ]`) ; `msb` : `delta_poc_msb_cycle_lt[ i ]`.
#[derive(Debug, Clone)]
pub enum LtB {
    Sps {
        idx: u64,
        msb: Option<u32>,
    },
    Pic {
        lsb: u64,
        used: bool,
        msb: Option<u32>,
    },
}

/// Entrée d'une table de pondération : (`delta_luma_weight`, `luma_offset`), puis les deux
/// paires (`delta_chroma_weight`, `delta_chroma_offset`).
pub type WeightB = (Option<(i32, i32)>, Option<[(i32, i32); 2]>);

/// `pred_weight_table` : `luma_log2_weight_denom`, `delta_chroma_log2_weight_denom`, une entrée
/// par image de référence active de chaque liste.
#[derive(Debug, Clone, Default)]
pub struct WeightsB {
    pub luma_denom: u32,
    pub chroma_delta: i32,
    pub lists: [Vec<WeightB>; 2],
}

/// Segment de tranche à écrire ; les champs absents de la syntaxe (d'après le SPS et le PPS)
/// sont ignorés.
#[derive(Debug, Clone)]
pub struct SliceB {
    pub nal_type: u8,
    pub tid_plus1: u8,
    pub first: bool,
    pub no_output: bool,
    pub pps_id: u32,
    pub dependent: bool,
    pub address: u64,
    pub reserved: Vec<bool>,
    pub slice_type: u32,
    pub pic_output: bool,
    pub colour_plane: u64,
    pub poc_lsb: u64,
    /// `None` : `short_term_ref_pic_set_sps_flag` = 1 et `short_term_ref_pic_set_idx`.
    pub rps: Option<RpsB>,
    pub rps_idx: u64,
    /// `num_long_term_sps` et `num_long_term_pics` d'après `lt` (sauf `lt_counts`).
    pub lt: Vec<LtB>,
    pub lt_counts: Option<(u32, u32)>,
    pub tmvp: bool,
    pub sao: [bool; 2],
    /// `num_ref_idx_l0/l1_active_minus1` écrits (`num_ref_idx_active_override_flag` = 1).
    pub refs: Option<[u32; 2]>,
    /// `list_entry_lX[ i ]` (`ref_pic_list_modification_flag_lX` = 1 si présent).
    pub list_entries: [Option<Vec<u64>>; 2],
    /// `NumPicTotalCurr`, calculé d'après les ensembles explicites et `lt` si absent.
    pub pic_total: Option<u32>,
    pub mvd_l1_zero: bool,
    pub cabac_init: bool,
    pub collocated_l0: bool,
    pub collocated_ref_idx: u32,
    pub weights: WeightsB,
    pub merge: u32,
    pub qp_delta: i32,
    pub cb_cr: [i32; 2],
    pub cu_chroma_qp_offset: bool,
    /// `deblocking_filter_override_flag` = 1 : `None` désactive le filtre, sinon les décalages.
    pub deblock: Option<Option<(i32, i32)>>,
    pub lf_across: bool,
    /// `offset_len_minus1` et `entry_point_offset_minus1[ i ]`.
    pub entry_points: (u32, Vec<u64>),
    /// `num_entry_point_offsets` écrit à la place de la longueur de la liste.
    pub entry_count: Option<u32>,
    pub ext: Vec<u8>,
    pub data: Vec<u8>,
}

impl SliceB {
    /// Premier segment d'une image `TRAIL_R` de type `slice_type`, ensemble de références 0 du
    /// SPS, POC 4.
    pub fn trail(slice_type: u32) -> Self {
        Self {
            nal_type: 1,
            tid_plus1: 1,
            first: true,
            no_output: false,
            pps_id: 0,
            dependent: false,
            address: 0,
            reserved: Vec::new(),
            slice_type,
            pic_output: true,
            colour_plane: 0,
            poc_lsb: 4,
            rps: None,
            rps_idx: 0,
            lt: Vec::new(),
            lt_counts: None,
            tmvp: true,
            sao: [true, true],
            refs: None,
            list_entries: [None, None],
            pic_total: None,
            mvd_l1_zero: false,
            cabac_init: false,
            collocated_l0: true,
            collocated_ref_idx: 0,
            weights: WeightsB::default(),
            merge: 3,
            qp_delta: 2,
            cb_cr: [0, 0],
            cu_chroma_qp_offset: false,
            deblock: None,
            lf_across: true,
            entry_points: (0, Vec::new()),
            entry_count: None,
            ext: Vec::new(),
            data: vec![0xA5, 0x5A, 0xC3],
        }
    }

    /// Premier segment d'une `IDR_W_RADL` (type I).
    pub fn idr() -> Self {
        Self {
            nal_type: 19,
            ..Self::trail(2)
        }
    }
}

fn ceil_log2(n: u64) -> u32 {
    if n <= 1 {
        0
    } else {
        64 - (n - 1).leading_zeros()
    }
}

/// Images de l'ensemble explicite `r` utilisées par l'image courante.
fn used_count(r: &RpsB) -> u32 {
    match r {
        RpsB::Explicit { neg, pos } => {
            u32::try_from(neg.iter().chain(pos).filter(|(_, u)| *u).count()).unwrap()
        }
        RpsB::Predicted { .. } => panic!("NumPicTotalCurr d'un ensemble prédit : donner pic_total"),
    }
}

/// Segment de tranche non échappé, en-tête de NAL compris, puis `slice_segment_data` (`data`)
/// et le bit d'arrêt.
#[allow(clippy::too_many_lines, clippy::needless_range_loop)]
pub fn slice_bytes(sps: &SpsB, pps: &PpsB, b: &SliceB) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, b.nal_type, 0, b.tid_plus1);
    w.u(1, u64::from(b.first));
    if (16..=23).contains(&b.nal_type) {
        w.u(1, u64::from(b.no_output));
    }
    w.ue(b.pps_id);
    let min_cb = 8u64 << sps.min_cb_minus3;
    let ctb = min_cb << sps.diff_cb;
    let (wc, hc) = (
        u64::from(sps.width).div_ceil(ctb),
        u64::from(sps.height).div_ceil(ctb),
    );
    if !b.first {
        if pps.dep {
            w.u(1, u64::from(b.dependent));
        }
        w.u(ceil_log2(wc * hc), b.address);
    }
    let chroma_array_type = if sps.separate { 0 } else { sps.chroma };
    if !b.dependent {
        for i in 0..usize::from(pps.extra_bits) {
            w.u(1, u64::from(b.reserved.get(i).copied().unwrap_or(false)));
        }
        w.ue(b.slice_type);
        if pps.output {
            w.u(1, u64::from(b.pic_output));
        }
        if sps.separate {
            w.u(2, b.colour_plane);
        }
        let mut total = 0;
        let mut tmvp = false;
        if !matches!(b.nal_type, 19 | 20) {
            w.u(sps.lsb_minus4 + 4, b.poc_lsb);
            w.u(1, u64::from(b.rps.is_none()));
            let n = sps.st_rps.len();
            if let Some(r) = &b.rps {
                write_rps(&mut w, r, n, n);
                if b.pic_total.is_none() {
                    total += used_count(r);
                }
            } else {
                if n > 1 {
                    w.u(ceil_log2(n as u64), b.rps_idx);
                }
                if b.pic_total.is_none() {
                    total += used_count(&sps.st_rps[usize::try_from(b.rps_idx).unwrap()]);
                }
            }
            if let Some(lt_sps) = &sps.lt {
                let n_sps = b.lt.iter().filter(|l| matches!(l, LtB::Sps { .. })).count();
                let (cs, cp) = b.lt_counts.unwrap_or((
                    u32::try_from(n_sps).unwrap(),
                    u32::try_from(b.lt.len() - n_sps).unwrap(),
                ));
                if !lt_sps.is_empty() {
                    w.ue(cs);
                }
                w.ue(cp);
                for l in &b.lt {
                    let msb = match *l {
                        LtB::Sps { idx, msb } => {
                            if lt_sps.len() > 1 {
                                w.u(ceil_log2(lt_sps.len() as u64), idx);
                            }
                            total += u32::from(lt_sps[usize::try_from(idx).unwrap()].1);
                            msb
                        }
                        LtB::Pic { lsb, used, msb } => {
                            w.u(sps.lsb_minus4 + 4, lsb);
                            w.u(1, u64::from(used));
                            total += u32::from(used);
                            msb
                        }
                    };
                    w.u(1, u64::from(msb.is_some()));
                    if let Some(m) = msb {
                        w.ue(m);
                    }
                }
            }
            if sps.tmvp {
                w.u(1, u64::from(b.tmvp));
                tmvp = b.tmvp;
            }
        }
        let total = b.pic_total.unwrap_or(total);
        if sps.sao {
            w.u(1, u64::from(b.sao[0]));
            if chroma_array_type != 0 {
                w.u(1, u64::from(b.sao[1]));
            }
        }
        let sao = sps.sao && (b.sao[0] || (chroma_array_type != 0 && b.sao[1]));
        if b.slice_type < 2 {
            let lists = if b.slice_type == 0 { 2 } else { 1 };
            w.u(1, u64::from(b.refs.is_some()));
            let mut active = [pps.ref_idx[0] + 1, pps.ref_idx[1] + 1];
            if let Some(r) = b.refs {
                for l in 0..lists {
                    w.ue(r[l]);
                    active[l] = r[l] + 1;
                }
            }
            if pps.lists_mod && total > 1 {
                for l in 0..lists {
                    w.u(1, u64::from(b.list_entries[l].is_some()));
                    if let Some(e) = &b.list_entries[l] {
                        for i in 0..active[l] as usize {
                            w.u(ceil_log2(u64::from(total)), e.get(i).copied().unwrap_or(0));
                        }
                    }
                }
            }
            if b.slice_type == 0 {
                w.u(1, u64::from(b.mvd_l1_zero));
            }
            if pps.cabac_init {
                w.u(1, u64::from(b.cabac_init));
            }
            if tmvp {
                let mut l0 = true;
                if b.slice_type == 0 {
                    w.u(1, u64::from(b.collocated_l0));
                    l0 = b.collocated_l0;
                }
                if (l0 && active[0] > 1) || (!l0 && active[1] > 1) {
                    w.ue(b.collocated_ref_idx);
                }
            }
            if (pps.wp && b.slice_type == 1) || (pps.wbp && b.slice_type == 0) {
                let wt = &b.weights;
                w.ue(wt.luma_denom);
                if chroma_array_type != 0 {
                    w.se(wt.chroma_delta);
                }
                for l in 0..lists {
                    let entry = |i: usize| wt.lists[l].get(i).copied().unwrap_or((None, None));
                    let n = active[l] as usize;
                    for i in 0..n {
                        w.u(1, u64::from(entry(i).0.is_some()));
                    }
                    if chroma_array_type != 0 {
                        for i in 0..n {
                            w.u(1, u64::from(entry(i).1.is_some()));
                        }
                    }
                    for i in 0..n {
                        let (luma, chroma) = entry(i);
                        if let Some((d, o)) = luma {
                            w.se(d);
                            w.se(o);
                        }
                        for (d, o) in chroma.into_iter().flatten() {
                            w.se(d);
                            w.se(o);
                        }
                    }
                }
            }
            w.ue(b.merge);
        }
        w.se(b.qp_delta);
        if pps.slice_chroma {
            w.se(b.cb_cr[0]);
            w.se(b.cb_cr[1]);
        }
        if pps
            .ext
            .as_ref()
            .is_some_and(|e| e.range.as_ref().is_some_and(|r| r.chroma_list.is_some()))
        {
            w.u(1, u64::from(b.cu_chroma_qp_offset));
        }
        let (over_enabled, pps_disabled) = match pps.deblock {
            Some((over, offsets)) => (over, offsets.is_none()),
            None => (false, false),
        };
        let mut disabled = pps_disabled;
        if over_enabled {
            w.u(1, u64::from(b.deblock.is_some()));
            if let Some(d) = b.deblock {
                w.u(1, u64::from(d.is_none()));
                disabled = d.is_none();
                if let Some((beta, tc)) = d {
                    w.se(beta);
                    w.se(tc);
                }
            }
        }
        if pps.lf_slices && (sao || !disabled) {
            w.u(1, u64::from(b.lf_across));
        }
    }
    if pps.tiles.is_some() || pps.ecs {
        let (len, offsets) = &b.entry_points;
        w.ue(b
            .entry_count
            .unwrap_or(u32::try_from(offsets.len()).unwrap()));
        if !offsets.is_empty() || b.entry_count.is_some_and(|c| c > 0) {
            w.ue(*len);
            for &o in offsets {
                w.u(len + 1, o);
            }
        }
    }
    if pps.sshe {
        w.ue(u32::try_from(b.ext.len()).unwrap());
        for &e in &b.ext {
            w.u(8, u64::from(e));
        }
    }
    // byte_alignment( )
    w.u(1, 1);
    while !w.bits().is_multiple_of(8) {
        w.u(1, 0);
    }
    for &d in &b.data {
        w.u(8, u64::from(d));
    }
    w.finish()
}

/// Message SEI : `payloadType`, `payloadSize` (octets 0xFF cumulés), charge.
pub fn sei_message(out: &mut Vec<u8>, ty: u32, payload: &[u8]) {
    for v in [ty, u32::try_from(payload.len()).unwrap()] {
        let mut v = v;
        while v >= 255 {
            out.push(0xFF);
            v -= 255;
        }
        out.push(u8::try_from(v).unwrap());
    }
    out.extend(payload);
}

/// Unité SEI (39 préfixe, 40 suffixe) faite de `messages` (déjà codés), puis les bits de fin.
pub fn sei_unit(ty: u8, messages: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::new();
    header(&mut w, ty, 0, 1);
    for &m in messages {
        w.u(8, u64::from(m));
    }
    w.finish()
}
