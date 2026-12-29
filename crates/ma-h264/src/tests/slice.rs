//! En-têtes de tranche fabriqués : champs, étapes de lecture (F3), règles, lecture bornée.

use super::*;
use crate::{SliceHeader, SliceStart, Stage, picture_type, slice_start};
use ma_bits::rules::NOT_INTERPRETABLE;
use ma_core::PictureType;

/// Entrée d'une table de pondération : (`luma_weight`, `luma_offset`), puis les deux paires
/// (`chroma_weight`, `chroma_offset`).
pub(super) type WeightB = (Option<(i32, i32)>, Option<[(i32, i32); 2]>);

#[derive(Debug, Clone, Default)]
pub(super) struct WeightsB {
    pub luma_denom: u32,
    pub chroma_denom: u32,
    pub lists: [Vec<WeightB>; 2],
}

/// Tranche à écrire ; les champs absents de la syntaxe (d'après le SPS et le PPS) sont ignorés.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub(super) struct SliceB {
    pub nal_type: u8,
    pub ref_idc: u8,
    pub first_mb: u32,
    pub slice_type: u32,
    pub pps_id: u32,
    pub colour_plane: u64,
    pub frame_num: u64,
    /// `None` : image (`field_pic_flag` = 0 si le SPS l'a) ; `Some(bottom)` : champ.
    pub field: Option<bool>,
    pub idr_pic_id: u32,
    pub poc_lsb: u64,
    pub delta_bottom: i32,
    pub delta_poc: [i32; 2],
    pub redundant: u32,
    pub direct_spatial: bool,
    /// `num_ref_idx_l0/l1_active_minus1` écrits (`num_ref_idx_active_override_flag` = 1).
    pub refs: Option<[u32; 2]>,
    /// Opérations de modification par liste : (`modification_of_pic_nums_idc`, valeur) ; le 3
    /// final est ajouté.
    pub rplm: [Option<Vec<(u32, u32)>>; 2],
    pub weights: WeightsB,
    /// Opérations MMCO (code, arguments) ; le 0 final est ajouté.
    pub mmco: Option<Vec<(u32, Vec<u32>)>>,
    pub no_output: bool,
    pub long_term: bool,
    pub cabac_init: u32,
    pub qp_delta: i32,
    pub sp_switch: bool,
    pub qs_delta: i32,
    pub deblock: (u32, i32, i32),
    pub change_cycle: u64,
    pub data: Vec<u8>,
}

pub(super) fn slice(slice_type: u32) -> SliceB {
    SliceB {
        nal_type: 1,
        ref_idc: 2,
        first_mb: 0,
        slice_type,
        pps_id: 0,
        colour_plane: 0,
        frame_num: 1,
        field: None,
        idr_pic_id: 0,
        poc_lsb: 4,
        delta_bottom: 0,
        delta_poc: [0, 0],
        redundant: 0,
        direct_spatial: true,
        refs: None,
        rplm: [None, None],
        weights: WeightsB::default(),
        mmco: None,
        no_output: false,
        long_term: false,
        cabac_init: 0,
        qp_delta: 0,
        sp_switch: false,
        qs_delta: 0,
        deblock: (0, 0, 0),
        change_cycle: 0,
        data: vec![0xA5, 0x5A, 0xC3],
    }
}

/// Tranche qui cite `pps`, listes modifiées bornées au nombre d'images actives.
pub(super) fn fit(mut b: SliceB, pps: &PpsB) -> SliceB {
    b.pps_id = pps.id;
    for (l, ops) in b.rplm.iter_mut().enumerate() {
        let active = b.refs.map_or(pps.ref_idx[l], |r| r[l]) + 1;
        if let Some(ops) = ops {
            ops.truncate(active as usize);
        }
    }
    b
}

fn idr() -> SliceB {
    SliceB {
        nal_type: 5,
        ref_idc: 3,
        frame_num: 0,
        idr_pic_id: 3,
        ..slice(7)
    }
}

fn chroma_array_type(s: &SpsB) -> u32 {
    if !HIGH_PROFILES.contains(&s.profile_idc) {
        1
    } else if s.chroma == 3 && s.separate {
        0
    } else {
        s.chroma
    }
}

/// Tranche non échappée, en-tête de NAL compris.
#[allow(clippy::too_many_lines)]
pub(super) fn slice_bytes(sps: &SpsB, pps: &PpsB, b: &SliceB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(b.ref_idc) << 5 | u64::from(b.nal_type));
    w.ue(b.first_mb);
    w.ue(b.slice_type);
    w.ue(b.pps_id);
    if HIGH_PROFILES.contains(&sps.profile_idc) && sps.chroma == 3 && sps.separate {
        w.u(2, b.colour_plane);
    }
    w.u(sps.log2_fn_minus4 + 4, b.frame_num);
    let field = b.field.is_some() && !sps.frame_mbs_only;
    if !sps.frame_mbs_only {
        w.u(1, u64::from(field));
        if let Some(bottom) = b.field {
            w.u(1, u64::from(bottom));
        }
    }
    if b.nal_type == 5 {
        w.ue(b.idr_pic_id);
    }
    match sps.poc_type {
        0 => {
            w.u(sps.lsb_minus4 + 4, b.poc_lsb);
            if pps.bottom && !field {
                w.se(b.delta_bottom);
            }
        }
        1 if !sps.t1.0 => {
            w.se(b.delta_poc[0]);
            if pps.bottom && !field {
                w.se(b.delta_poc[1]);
            }
        }
        _ => {}
    }
    if pps.redundant {
        w.ue(b.redundant);
    }
    let st = b.slice_type % 5;
    let lists = if st == 1 { 2 } else { 1 };
    if st == 1 {
        w.u(1, u64::from(b.direct_spatial));
    }
    let mut active = [pps.ref_idx[0] + 1, pps.ref_idx[1] + 1];
    if matches!(st, 0 | 1 | 3) {
        w.u(1, u64::from(b.refs.is_some()));
        if let Some(r) = b.refs {
            w.ue(r[0]);
            active[0] = r[0] + 1;
            if st == 1 {
                w.ue(r[1]);
                active[1] = r[1] + 1;
            }
        }
    }
    if !matches!(st, 2 | 4) {
        for l in 0..lists {
            w.u(1, u64::from(b.rplm[l].is_some()));
            if let Some(ops) = &b.rplm[l] {
                for &(idc, v) in ops {
                    w.ue(idc);
                    if idc != 3 {
                        w.ue(v);
                    }
                }
                w.ue(3);
            }
        }
    }
    if (pps.wp && matches!(st, 0 | 3)) || (pps.wbi == 1 && st == 1) {
        let cat = chroma_array_type(sps);
        w.ue(b.weights.luma_denom);
        if cat != 0 {
            w.ue(b.weights.chroma_denom);
        }
        for (l, &count) in active.iter().enumerate().take(lists) {
            for i in 0..count as usize {
                let (luma, chroma) = b.weights.lists[l].get(i).copied().unwrap_or_default();
                w.u(1, u64::from(luma.is_some()));
                if let Some((wt, off)) = luma {
                    w.se(wt);
                    w.se(off);
                }
                if cat != 0 {
                    w.u(1, u64::from(chroma.is_some()));
                    for (wt, off) in chroma
                        .unwrap_or_default()
                        .iter()
                        .take(2 * usize::from(chroma.is_some()))
                    {
                        w.se(*wt);
                        w.se(*off);
                    }
                }
            }
        }
    }
    if b.ref_idc != 0 {
        if b.nal_type == 5 {
            w.u(1, u64::from(b.no_output));
            w.u(1, u64::from(b.long_term));
        } else {
            w.u(1, u64::from(b.mmco.is_some()));
            if let Some(ops) = &b.mmco {
                for (op, args) in ops {
                    w.ue(*op);
                    for a in args {
                        w.ue(*a);
                    }
                }
                w.ue(0);
            }
        }
    }
    if pps.cabac && !matches!(st, 2 | 4) {
        w.ue(b.cabac_init);
    }
    w.se(b.qp_delta);
    if matches!(st, 3 | 4) {
        if st == 3 {
            w.u(1, u64::from(b.sp_switch));
        }
        w.se(b.qs_delta);
    }
    if pps.deblock {
        w.ue(b.deblock.0);
        if b.deblock.0 != 1 {
            w.se(b.deblock.1);
            w.se(b.deblock.2);
        }
    }
    if pps.groups_minus1 > 0 && (3..=5).contains(&pps.map_type) {
        // slice_group_change_rate_minus1 = 5 (pps_bytes).
        let size = u64::from(sps.w_minus1 + 1) * u64::from(sps.h_minus1 + 1);
        let rate = 6u64;
        let mut bits = 0;
        while (rate << bits) < size + rate {
            bits += 1;
        }
        w.u(bits, b.change_cycle);
    }
    if pps.cabac {
        while !w.bits().is_multiple_of(8) {
            w.u(1, 1);
        }
    }
    for &d in &b.data {
        w.u(8, u64::from(d));
    }
    w.finish()
}

fn header(p: &Parsed) -> SliceHeader {
    match &p.unit {
        Unit::Slice(h) => *h,
        u => panic!("pas une tranche : {u:?}"),
    }
}

/// SPS entrelacé (champs et MBAFF possibles).
fn interlaced() -> SpsB {
    SpsB {
        frame_mbs_only: false,
        mbaff: true,
        ..high()
    }
}

fn cavlc() -> PpsB {
    PpsB {
        cabac: false,
        ..pps()
    }
}

/// Lit `nal` après `sps` et `pps`, dans les deux modes.
fn read(sps: &SpsB, pps: &PpsB, nal: &[u8]) -> (Parsed, Vec<SyntaxNode>) {
    let ctx = with(&[sps_bytes(sps), pps_bytes(pps)]);
    let (p, nodes, _) = both(&ctx, nal, true);
    (p, nodes)
}

/// Tranche lue entière, sans faute ; vérifie la dernière feuille et la somme des feuilles.
fn read_clean(sps: &SpsB, pps: &PpsB, b: &SliceB) -> (SliceHeader, Vec<SyntaxNode>) {
    let bytes = slice_bytes(sps, pps, b);
    let (p, nodes) = read(sps, pps, &bytes);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    let h = header(&p);
    assert_eq!(h.stage, Stage::Full);
    let last = nodes.iter().rev().find(|n| n.value.is_some()).unwrap();
    assert_eq!((last.name, last.value), ("slice_data", Some(Value::Opaque)));
    let bits: u64 = nodes
        .iter()
        .filter(|n| n.value.is_some())
        .map(|n| n.bit_len)
        .sum();
    assert_eq!(bits, 8 * bytes.len() as u64);
    let stream = escape(&bytes);
    let r = rbsp(&stream);
    let mut t = TreeRecorder::default();
    let mut ctx = with(&[sps_bytes(sps), pps_bytes(pps)]);
    let p = ctx.parse(&r.data, true, &mut t);
    let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), stream.len());
    assert_eq!(tree.leaf_bits(), 8 * bytes.len() as u64);
    (h, nodes)
}

#[test]
fn picture_types_follow_table_7_6() {
    let want = [
        Some(PictureType::P),
        Some(PictureType::B),
        Some(PictureType::I),
        Some(PictureType::P),
        Some(PictureType::I),
    ];
    for t in 0..10u8 {
        assert_eq!(picture_type(t), want[usize::from(t % 5)], "{t}");
    }
    assert_eq!(picture_type(10), None);
    assert_eq!(picture_type(255), None);
}

#[test]
fn slice_start_reads_without_parameter_sets() {
    // Règle du découpeur et tranche coupée avant `pic_parameter_set_id` (revue finale de M4 :
    // lus auparavant dans `ma-es` avec un `BitReader` nu).
    let start = |first_mb: Option<u32>, slice_type: Option<u32>| SliceStart {
        first_mb,
        slice_type,
    };
    // ue(0) ue(7) : « 1 », « 0001000 ».
    assert_eq!(slice_start(&[0x65, 0x88]), start(Some(0), Some(7)));
    // ue(3) = « 00100 », puis ue(1) = « 010 ».
    assert_eq!(slice_start(&[0x41, 0x22]), start(Some(3), Some(1)));
    // `slice_type` coupé : `first_mb_in_slice` seul.
    assert_eq!(slice_start(&[0x41, 0x80]), start(Some(0), None));
    assert_eq!(slice_start(&[0x41, 0x00]), start(None, None));
    assert_eq!(slice_start(&[0x41]), start(None, None));
    assert_eq!(slice_start(&[]), start(None, None));
    // Les mêmes valeurs que l'en-tête lu en entier.
    let b = SliceB {
        first_mb: 5,
        ..slice(1)
    };
    let nal = slice_bytes(&high(), &cavlc(), &fit(b, &cavlc()));
    let (h, _) = read_clean(
        &high(),
        &cavlc(),
        &SliceB {
            first_mb: 5,
            ..slice(1)
        },
    );
    let r = rbsp(&nal);
    assert_eq!(
        slice_start(&r.data),
        start(Some(h.first_mb), Some(u32::from(h.slice_type)))
    );
}

#[ma_trace::covers("SYN.TREE.02")]
#[test]
fn slice_header_of_each_kind() {
    // I d'IDR, CAVLC, image.
    let (h, nodes) = read_clean(&high(), &cavlc(), &idr());
    assert_eq!(
        h,
        SliceHeader {
            first_mb: 0,
            slice_type: 7,
            pps_id: 0,
            colour_plane_id: 0,
            frame_num: 0,
            field_pic: false,
            bottom_field: false,
            idr_pic_id: Some(3),
            poc_lsb: 4,
            delta_poc_bottom: 0,
            delta_poc: [0, 0],
            redundant_pic_cnt: 0,
            has_mmco5: false,
            slice_group_change_cycle: 0,
            stage: Stage::Full,
        }
    );
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("I")));
    assert_eq!(names(&nodes, "cabac_alignment_one_bit"), 0);
    assert_eq!(names(&nodes, "no_output_of_prior_pics_flag"), 1);
    assert_eq!(names(&nodes, "cabac_init_idc"), 0);
    // P, CABAC, image : alignement CABAC avant les données.
    let p = SliceB {
        first_mb: 17,
        frame_num: 3,
        poc_lsb: 10,
        cabac_init: 1,
        qp_delta: -2,
        ..slice(5)
    };
    let (h, nodes) = read_clean(&high(), &pps(), &p);
    assert_eq!(
        (
            h.first_mb,
            h.slice_type,
            h.frame_num,
            h.poc_lsb,
            h.idr_pic_id
        ),
        (17, 5, 3, 10, None)
    );
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("P")));
    assert_eq!(leaf(&nodes, "cabac_init_idc").value, Some(Value::U(1)));
    assert_eq!(leaf(&nodes, "slice_qp_delta").value, Some(Value::S(-2)));
    assert!(names(&nodes, "cabac_alignment_one_bit") > 0);
    assert_eq!(names(&nodes, "luma_log2_weight_denom"), 1);
    // B, CABAC, champ haut, deux images de référence en L0.
    let mut ppsb = pps();
    ppsb.bottom = true;
    let b = SliceB {
        field: Some(false),
        refs: Some([1, 0]),
        ..slice(6)
    };
    let (h, nodes) = read_clean(&interlaced(), &ppsb, &b);
    assert!(h.field_pic && !h.bottom_field);
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("B")));
    assert_eq!(names(&nodes, "direct_spatial_mv_pred_flag"), 1);
    assert_eq!(names(&nodes, "ref_pic_list_modification_flag_l1"), 1);
    // Champ : pas de delta_pic_order_cnt_bottom.
    assert_eq!(names(&nodes, "delta_pic_order_cnt_bottom"), 0);
    // B, CAVLC, champ bas ; pondération implicite (weighted_bipred_idc = 2) : pas de table.
    let b = SliceB {
        field: Some(true),
        ..slice(1)
    };
    let (h, nodes) = read_clean(&interlaced(), &cavlc(), &b);
    assert!(h.field_pic && h.bottom_field);
    assert_eq!(names(&nodes, "pred_weight_table"), 0);
    // Image d'un SPS entrelacé avec delta_pic_order_cnt_bottom.
    let p = SliceB {
        delta_bottom: -3,
        ..slice(0)
    };
    let (h, _) = read_clean(&interlaced(), &ppsb, &p);
    assert!(!h.field_pic);
    assert_eq!(h.delta_poc_bottom, -3);
}

#[test]
fn slice_header_optional_fields() {
    // POC de type 1, plans de couleur séparés, redundant_pic_cnt, SP, groupes de tranches.
    let sps = SpsB {
        chroma: 3,
        separate: true,
        poc_type: 1,
        t1: (false, 1, 2),
        cycle: vec![3],
        ..high()
    };
    let p = PpsB {
        bottom: true,
        redundant: true,
        groups_minus1: 1,
        map_type: 4,
        ..cavlc()
    };
    let b = SliceB {
        colour_plane: 2,
        delta_poc: [5, -6],
        redundant: 7,
        sp_switch: true,
        qs_delta: 1,
        change_cycle: 9,
        ..slice(3)
    };
    let (h, nodes) = read_clean(&sps, &p, &b);
    assert_eq!(h.colour_plane_id, 2);
    assert_eq!(h.delta_poc, [5, -6]);
    assert_eq!(h.redundant_pic_cnt, 7);
    assert_eq!(h.slice_group_change_cycle, 9);
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("SP")));
    assert_eq!(
        leaf(&nodes, "sp_for_switch_flag").value,
        Some(Value::Flag(true))
    );
    assert_eq!(leaf(&nodes, "slice_qs_delta").value, Some(Value::S(1)));
    // 80 × 45 = 3 600 unités, taux 6 : Ceil(Log2(600 + 1)) = 10 bits.
    assert_eq!(leaf(&nodes, "slice_group_change_cycle").bit_len, 10);
    // Plans séparés : ChromaArrayType = 0, pas de chroma_log2_weight_denom.
    assert_eq!(names(&nodes, "chroma_log2_weight_denom"), 0);
    assert_eq!(names(&nodes, "luma_log2_weight_denom"), 1);
    // SI : ni listes, ni drapeau de bascule.
    let (_, nodes) = read_clean(&sps, &p, &SliceB { ..slice(9) });
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("SI")));
    assert_eq!(names(&nodes, "sp_for_switch_flag"), 0);
    assert_eq!(names(&nodes, "slice_qs_delta"), 1);
    assert_eq!(names(&nodes, "ref_pic_list_modification_flag_l0"), 0);
    // POC de type 2, delta_pic_order_always_zero_flag, tranche non de référence.
    for sps in [
        SpsB {
            poc_type: 2,
            ..high()
        },
        SpsB {
            poc_type: 1,
            t1: (true, 0, 0),
            ..high()
        },
    ] {
        let b = SliceB {
            ref_idc: 0,
            ..slice(0)
        };
        let (_, nodes) = read_clean(&sps, &cavlc(), &b);
        assert_eq!(names(&nodes, "pic_order_cnt_lsb"), 0);
        assert_eq!(names(&nodes, "delta_pic_order_cnt"), 0);
        assert_eq!(names(&nodes, "dec_ref_pic_marking"), 0);
    }
    // disable_deblocking_filter_idc = 1 : pas de décalages.
    let b = SliceB {
        deblock: (1, 0, 0),
        ..slice(2)
    };
    let (_, nodes) = read_clean(&high(), &cavlc(), &b);
    assert_eq!(names(&nodes, "slice_alpha_c0_offset_div2"), 0);
}

#[test]
fn slice_with_reordering_weights_and_marking() {
    let mut weights = WeightsB {
        luma_denom: 6,
        chroma_denom: 5,
        ..WeightsB::default()
    };
    weights.lists[0] = vec![
        (None, None),
        (Some((1, 2)), None),
        (Some((3, -4)), Some([(5, 6), (7, -8)])),
    ];
    let p = SliceB {
        refs: Some([2, 0]),
        rplm: [Some(vec![(0, 1), (1, 4), (2, 5)]), None],
        weights,
        mmco: Some(vec![
            (1, vec![4]),
            (2, vec![1]),
            (3, vec![2, 3]),
            (6, vec![1]),
            (4, vec![2]),
            (5, vec![]),
        ]),
        ..slice(0)
    };
    let (h, nodes) = read_clean(&high(), &pps(), &p);
    assert!(h.has_mmco5);
    assert_eq!(names(&nodes, "modification_of_pic_nums_idc"), 4);
    assert_eq!(names(&nodes, "abs_diff_pic_num_minus1"), 2);
    assert_eq!(names(&nodes, "long_term_pic_num"), 2);
    assert_eq!(names(&nodes, "memory_management_control_operation"), 7);
    assert_eq!(names(&nodes, "difference_of_pic_nums_minus1"), 2);
    assert_eq!(names(&nodes, "long_term_frame_idx"), 2);
    assert_eq!(names(&nodes, "max_long_term_frame_idx_plus1"), 1);
    assert_eq!(names(&nodes, "luma_weight_l0_flag"), 3);
    let at = |name: &str, idx: &[u32]| {
        nodes
            .iter()
            .find(|n| n.name == name && n.idx.as_slice() == idx)
            .unwrap_or_else(|| panic!("{name}{idx:?}"))
            .value
    };
    assert_eq!(at("luma_weight_l0", &[2]), Some(Value::S(3)));
    assert_eq!(at("luma_offset_l0", &[2]), Some(Value::S(-4)));
    assert_eq!(at("luma_weight_l0", &[1]), Some(Value::S(1)));
    assert_eq!(at("chroma_weight_l0", &[2, 1]), Some(Value::S(7)));
    assert_eq!(at("chroma_offset_l0", &[2, 1]), Some(Value::S(-8)));
    assert_eq!(at("chroma_weight_l0_flag", &[0]), Some(Value::Flag(false)));
    for g in [
        "ref_pic_list_modification",
        "pred_weight_table",
        "dec_ref_pic_marking",
    ] {
        assert_eq!(names(&nodes, g), 1, "{g}");
        assert_eq!(leaf_or_group(&nodes, g).value, None, "{g}");
    }
    // B : listes L1, pondération explicite (weighted_bipred_idc = 1), sans MMCO 5.
    let mut weights = WeightsB::default();
    weights.lists[1] = vec![(Some((2, 0)), None)];
    let b = SliceB {
        rplm: [None, Some(vec![(1, 0)])],
        weights,
        mmco: Some(vec![(1, vec![0])]),
        ..slice(1)
    };
    let ppsb = PpsB { wbi: 1, ..pps() };
    let (h, nodes) = read_clean(&high(), &ppsb, &b);
    assert!(!h.has_mmco5);
    assert_eq!(at_of(&nodes, "luma_weight_l1", &[0]), Some(Value::S(2)));
    assert_eq!(names(&nodes, "luma_weight_l1_flag"), 1);
    assert_eq!(names(&nodes, "modification_of_pic_nums_idc"), 2);
}

fn leaf_or_group<'a>(nodes: &'a [SyntaxNode], name: &str) -> &'a SyntaxNode {
    nodes.iter().find(|n| n.name == name).unwrap()
}

fn at_of(nodes: &[SyntaxNode], name: &str, idx: &[u32]) -> Option<Value> {
    nodes
        .iter()
        .find(|n| n.name == name && n.idx.as_slice() == idx)
        .and_then(|n| n.value)
}

#[test]
fn slice_without_pps_stops_at_start() {
    let b = SliceB {
        pps_id: 5,
        ..slice(5)
    };
    let bytes = slice_bytes(&high(), &pps(), &b);
    // Aucun jeu ; puis le PPS 5 sans son SPS (identifiant 3).
    let pps5 = PpsB {
        id: 5,
        sps_id: 3,
        ..pps()
    };
    for (ctx, rule, value) in [
        (Context::new(), &rules::SLICE_PPS_MISSING, 5),
        (
            with(&[sps_bytes(&high()), pps_bytes(&pps5)]),
            &rules::PPS_SPS_MISSING,
            3,
        ),
    ] {
        let (p, nodes, _) = both(&ctx, &bytes, true);
        let h = header(&p);
        assert_eq!(h.stage, Stage::Start);
        assert_eq!((h.first_mb, h.slice_type, h.pps_id), (0, 5, 5));
        assert_eq!(picture_type(h.slice_type), Some(PictureType::P));
        let f = p.faults.as_slice();
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!((f[0].rule, f[0].value), (rule, value));
        assert_eq!(p.end, End::Unreadable);
        // Le reste de l'unité est une feuille opaque, marquée.
        let last = nodes.last().unwrap();
        assert_eq!((last.name, last.value), ("rbsp_data", Some(Value::Opaque)));
        assert_eq!(last.error, Some(rule));
        let bits: u64 = nodes
            .iter()
            .filter(|n| n.value.is_some())
            .map(|n| n.bit_len)
            .sum();
        assert_eq!(bits, 8 * bytes.len() as u64);
    }
}

#[test]
fn slice_with_partial_sps_is_not_interpretable() {
    let bytes = slice_bytes(&high(), &pps(), &slice(5));
    // SPS coupé avant frame_mbs_only_flag : rangé sans core_ok.
    let mut sps = sps_bytes(&high());
    sps.truncate(8);
    let ctx = with(&[sps, pps_bytes(&pps())]);
    assert!(!ctx.sps(0).unwrap().core_ok);
    let (p, nodes, _) = both(&ctx, &bytes, true);
    let h = header(&p);
    assert_eq!(h.stage, Stage::Start);
    let f = p.faults.as_slice();
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].rule, f[0].value), (&NOT_INTERPRETABLE, 0));
    // Placée au premier champ illisible (frame_num), juste après pic_parameter_set_id.
    let id = leaf(&nodes, "pic_parameter_set_id");
    assert_eq!(f[0].bit, id.bit_offset + id.bit_len);
    assert_eq!(nodes.last().unwrap().error, Some(&NOT_INTERPRETABLE));
    assert_eq!(p.end, End::Unreadable);
}

#[test]
fn slice_stages_follow_the_pps_read_so_far() {
    let b = SliceB {
        pps_id: 4,
        frame_num: 9,
        ..slice(5)
    };
    let bytes4 = slice_bytes(&high(), &pps(), &b);
    // PPS coupé juste après les identifiants (7 et 0, sur un octet) : sans picture_ok.
    let b7 = SliceB {
        pps_id: 7,
        ..b.clone()
    };
    let ctx = with(&[sps_bytes(&high()), vec![0x68, 0b0001_0001]]);
    assert!(!ctx.pps(7).unwrap().picture_ok);
    let (p, ..) = both(&ctx, &slice_bytes(&high(), &pps(), &b7), true);
    assert_eq!(header(&p).stage, Stage::Start);
    let f = p.faults.as_slice();
    assert_eq!((f.len(), f[0].rule, f[0].value), (1, &NOT_INTERPRETABLE, 7));
    // PPS coupé après num_slice_groups_minus1 (comme dans ma-es) : frame_num et POC lus.
    let mut w = BitWriter::new();
    w.u(8, 0x68);
    w.ue(4);
    w.ue(0);
    w.u(1, 1);
    w.u(1, 0);
    w.ue(0);
    let cut = w.finish();
    let ctx = with(&[sps_bytes(&high()), cut]);
    let pp = ctx.pps(4).unwrap();
    assert!(pp.picture_ok && !pp.core_ok);
    let (p, nodes, _) = both(&ctx, &bytes4, true);
    let h = header(&p);
    assert_eq!(h.stage, Stage::Picture);
    assert_eq!((h.frame_num, h.poc_lsb), (9, 4));
    let f = p.faults.as_slice();
    assert_eq!((f.len(), f[0].rule, f[0].value), (1, &NOT_INTERPRETABLE, 4));
    assert_eq!(f[0].bit, leaf(&nodes, "rbsp_data").bit_offset);
    assert_eq!(names(&nodes, "pic_order_cnt_lsb"), 1);
    // Rien après le POC.
    assert_eq!(names(&nodes, "num_ref_idx_active_override_flag"), 0);
}

#[test]
fn slice_partial_read_is_cut() {
    let mut weights = WeightsB {
        luma_denom: 2,
        chroma_denom: 2,
        ..WeightsB::default()
    };
    weights.lists[0] = vec![(Some((1, 1)), Some([(1, 1), (1, 1)])); 32];
    let b = SliceB {
        refs: Some([31, 0]),
        weights,
        ..slice(0)
    };
    let bytes = slice_bytes(&high(), &pps(), &b);
    assert!(bytes.len() > 64);
    let ctx = with(&[sps_bytes(&high()), pps_bytes(&pps())]);
    let (p, ..) = both(&ctx, &bytes[..16], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert!(header(&p).stage >= Stage::Picture);
    // Entière mais coupée : tronquée.
    let (p, ..) = both(&ctx, &bytes[..16], true);
    assert_eq!(p.end, End::Truncated);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
    // En-tête de tranche coupé avant pic_parameter_set_id : illisible.
    let (p, ..) = both(&ctx, &bytes[..1], false);
    assert_eq!((p.unit.clone(), p.end), (Unit::Unreadable, End::Cut));
}

#[test]
fn partitions_and_extensions_are_listed_only() {
    let ctx = with(&[sps_bytes(&high()), pps_bytes(&pps())]);
    for ty in [2u8, 3, 4, 20] {
        let (p, nodes, _) = both(&ctx, &[0x40 | ty, 0x88, 0x80], true);
        assert_eq!(p.unit, Unit::Other, "{ty}");
        assert_eq!(nodes.last().unwrap().name, "rbsp_data");
    }
}

// --- Règles -------------------------------------------------------------------------------

fn ctx_of(sps: &SpsB, pps: &PpsB) -> Context {
    with(&[sps_bytes(sps), pps_bytes(pps)])
}

#[test]
fn rule_slice_pps_missing() {
    let b = SliceB {
        pps_id: 5,
        ..slice(5)
    };
    let bytes = slice_bytes(&high(), &pps(), &b);
    check_rule(
        &Context::new(),
        &bytes,
        &rules::SLICE_PPS_MISSING,
        5,
        "rbsp_data",
        false,
    );
}

/// B (ruling) : PPS reçu avant son SPS, puis le SPS, puis la tranche : aucune faute, en-tête
/// entier ; y compris un PPS dont les listes (avec `transform_8x8_mode_flag`) n'ont pas pu être
/// comptées à la réception (H.264 §7.4.1.2.1).
#[test]
fn pps_before_its_sps_is_conformant() {
    let mut lists = pps();
    lists.ext = Some((true, Some(vec![None; 8]), 0));
    for p in [pps(), lists] {
        let ctx = with(&[pps_bytes(&p)]);
        let (r, ..) = both(&Context::new(), &pps_bytes(&p), true);
        assert!(r.faults.is_empty(), "{:?}", r.faults);
        let mut ctx = ctx;
        ctx.parse(&sps_bytes(&high()), true, &mut Fast);
        let bytes = slice_bytes(&high(), &p, &slice(5));
        let (s, ..) = both(&ctx, &bytes, true);
        assert!(s.faults.is_empty(), "{:?}", s.faults);
        assert_eq!(header(&s).stage, Stage::Full);
        assert_eq!(s.end, End::Complete);
    }
}

/// B (ruling) : la tranche qui active un PPS dont le SPS est absent (ou d'identifiant hors
/// plage) porte une faute `PPS_SPS_MISSING`, de valeur l'identifiant du SPS ; le PPS n'en a eu
/// aucune.
#[test]
fn slice_activating_a_pps_without_its_sps_faults_once() {
    for sps_id in [3u32, 40] {
        let p = PpsB { sps_id, ..pps() };
        let ctx = with(&[pps_bytes(&p)]);
        let bytes = slice_bytes(&high(), &pps(), &slice(5));
        let (s, ..) = check_rule(
            &ctx,
            &bytes,
            &rules::PPS_SPS_MISSING,
            i64::from(sps_id),
            "rbsp_data",
            false,
        );
        assert_eq!(s.faults.as_slice().len(), 1, "{:?}", s.faults);
        assert_eq!(header(&s).stage, Stage::Start);
    }
}

#[test]
fn rule_slice_type() {
    let bytes = slice_bytes(&high(), &pps(), &slice(10));
    let (p, ..) = check_rule(
        &ctx_of(&high(), &pps()),
        &bytes,
        &rules::SLICE_TYPE,
        10,
        "slice_type",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
}

#[test]
fn rule_slice_first_mb() {
    // 80 × 45 = 3 600 macroblocs.
    let ctx = ctx_of(&high(), &pps());
    let ok = slice_bytes(
        &high(),
        &pps(),
        &SliceB {
            first_mb: 3599,
            ..slice(5)
        },
    );
    assert!(both(&ctx, &ok, true).0.faults.is_empty());
    let bad = slice_bytes(
        &high(),
        &pps(),
        &SliceB {
            first_mb: 3600,
            ..slice(5)
        },
    );
    check_rule(
        &ctx,
        &bad,
        &rules::SLICE_FIRST_MB,
        3600,
        "first_mb_in_slice",
        true,
    );
    // MBAFF : 7 200 macroblocs, adresse = 2 × first_mb_in_slice.
    let ctx = ctx_of(&interlaced(), &pps());
    let mbaff = |first_mb, field| {
        slice_bytes(
            &interlaced(),
            &pps(),
            &SliceB {
                first_mb,
                field,
                ..slice(5)
            },
        )
    };
    assert!(both(&ctx, &mbaff(3599, None), true).0.faults.is_empty());
    check_rule(
        &ctx,
        &mbaff(3600, None),
        &rules::SLICE_FIRST_MB,
        3600,
        "first_mb_in_slice",
        true,
    );
    // Champ : pas de MBAFF, 3 600 macroblocs.
    assert!(
        both(&ctx, &mbaff(3599, Some(true)), true)
            .0
            .faults
            .is_empty()
    );
    check_rule(
        &ctx,
        &mbaff(3600, Some(true)),
        &rules::SLICE_FIRST_MB,
        3600,
        "first_mb_in_slice",
        true,
    );
}

#[test]
fn rule_slice_idr_pic_id() {
    let bytes = slice_bytes(
        &high(),
        &pps(),
        &SliceB {
            idr_pic_id: 65_536,
            ..idr()
        },
    );
    let (p, ..) = check_rule(
        &ctx_of(&high(), &pps()),
        &bytes,
        &rules::SLICE_IDR_PIC_ID,
        65_536,
        "idr_pic_id",
        true,
    );
    assert_eq!(header(&p).idr_pic_id, Some(65_536));
}

#[test]
fn rule_slice_ref_idx() {
    let ctx = ctx_of(&high(), &cavlc());
    let p = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            refs: Some([32, 0]),
            ..slice(0)
        },
    );
    let (p, ..) = check_rule(
        &ctx,
        &p,
        &rules::SLICE_REF_IDX,
        32,
        "num_ref_idx_l0_active_minus1",
        false,
    );
    assert_eq!(header(&p).stage, Stage::Picture);
    let b = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            refs: Some([0, 40]),
            ..slice(1)
        },
    );
    check_rule(
        &ctx,
        &b,
        &rules::SLICE_REF_IDX,
        40,
        "num_ref_idx_l1_active_minus1",
        false,
    );
}

#[test]
fn rule_slice_cabac_init() {
    let bytes = slice_bytes(
        &high(),
        &pps(),
        &SliceB {
            cabac_init: 3,
            ..slice(0)
        },
    );
    check_rule(
        &ctx_of(&high(), &pps()),
        &bytes,
        &rules::SLICE_CABAC_INIT,
        3,
        "cabac_init_idc",
        true,
    );
}

#[test]
fn rule_slice_qp() {
    let ctx = ctx_of(&high(), &cavlc());
    let qp = |sps: &SpsB, d| {
        slice_bytes(
            sps,
            &cavlc(),
            &SliceB {
                qp_delta: d,
                ..slice(2)
            },
        )
    };
    assert!(both(&ctx, &qp(&high(), 25), true).0.faults.is_empty());
    assert!(both(&ctx, &qp(&high(), -26), true).0.faults.is_empty());
    check_rule(
        &ctx,
        &qp(&high(), 26),
        &rules::SLICE_QP,
        52,
        "slice_qp_delta",
        true,
    );
    check_rule(
        &ctx,
        &qp(&high(), -27),
        &rules::SLICE_QP,
        -1,
        "slice_qp_delta",
        true,
    );
    // 10 bits : QpBdOffsetY = 12, borne basse −12.
    let deep = SpsB {
        depth_minus8: (2, 2),
        ..high()
    };
    let ctx = ctx_of(&deep, &cavlc());
    assert!(both(&ctx, &qp(&deep, -38), true).0.faults.is_empty());
    check_rule(
        &ctx,
        &qp(&deep, -39),
        &rules::SLICE_QP,
        -13,
        "slice_qp_delta",
        true,
    );
    // pic_init_qp_minus26 du PPS compte.
    let p = PpsB {
        qp: [10, 0, 0],
        ..cavlc()
    };
    let ctx = ctx_of(&high(), &p);
    let b = slice_bytes(
        &high(),
        &p,
        &SliceB {
            qp_delta: 16,
            ..slice(2)
        },
    );
    check_rule(&ctx, &b, &rules::SLICE_QP, 52, "slice_qp_delta", true);
}

#[test]
fn rule_slice_rplm() {
    let bytes = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            rplm: [Some(vec![(0, 1), (4, 0)]), None],
            ..slice(0)
        },
    );
    check_rule(
        &ctx_of(&high(), &cavlc()),
        &bytes,
        &rules::SLICE_RPLM,
        4,
        "modification_of_pic_nums_idc",
        false,
    );
}

#[test]
fn rplm_is_capped_at_the_active_reference_count() {
    // Une image de référence active : au plus une opération, puis 3.
    let ctx = ctx_of(&high(), &cavlc());
    let ok = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            rplm: [Some(vec![(0, 1)]), None],
            ..slice(0)
        },
    );
    assert!(both(&ctx, &ok, true).0.faults.is_empty());
    let bad = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            rplm: [Some(vec![(0, 1), (1, 2)]), None],
            ..slice(0)
        },
    );
    let (_, nodes, _) = check_rule(
        &ctx,
        &bad,
        &rules::SLICE_RPLM,
        1,
        "modification_of_pic_nums_idc",
        false,
    );
    assert_eq!(names(&nodes, "modification_of_pic_nums_idc"), 2);
}

#[test]
fn mmco_is_capped_at_66_operations() {
    let ctx = ctx_of(&high(), &cavlc());
    let ops = |n| {
        slice_bytes(
            &high(),
            &cavlc(),
            &SliceB {
                mmco: Some(vec![(1, vec![0]); n]),
                ..slice(0)
            },
        )
    };
    assert!(both(&ctx, &ops(65), true).0.faults.is_empty());
    let (_, nodes, _) = check_rule(
        &ctx,
        &ops(66),
        &rules::SLICE_MMCO,
        1,
        "memory_management_control_operation",
        false,
    );
    assert_eq!(names(&nodes, "memory_management_control_operation"), 66);
}

#[test]
fn rule_slice_mmco() {
    let bytes = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            mmco: Some(vec![(1, vec![0]), (7, vec![])]),
            ..slice(0)
        },
    );
    check_rule(
        &ctx_of(&high(), &cavlc()),
        &bytes,
        &rules::SLICE_MMCO,
        7,
        "memory_management_control_operation",
        false,
    );
}

#[test]
fn rule_slice_weight_denom() {
    let ctx = ctx_of(&high(), &cavlc());
    for (luma, chroma, at, value) in [
        (8, 0, "luma_log2_weight_denom", 8),
        (0, 9, "chroma_log2_weight_denom", 9),
    ] {
        let b = SliceB {
            weights: WeightsB {
                luma_denom: luma,
                chroma_denom: chroma,
                ..WeightsB::default()
            },
            ..slice(0)
        };
        let bytes = slice_bytes(&high(), &cavlc(), &b);
        check_rule(&ctx, &bytes, &rules::SLICE_WEIGHT_DENOM, value, at, true);
    }
}

#[test]
fn rule_slice_deblocking() {
    let ctx = ctx_of(&high(), &cavlc());
    for (d, at, value) in [
        ((3, 0, 0), "disable_deblocking_filter_idc", 3),
        ((0, 7, 0), "slice_alpha_c0_offset_div2", 7),
        ((2, 0, -7), "slice_beta_offset_div2", -7),
    ] {
        let bytes = slice_bytes(
            &high(),
            &cavlc(),
            &SliceB {
                deblock: d,
                ..slice(2)
            },
        );
        check_rule(&ctx, &bytes, &rules::SLICE_DEBLOCKING, value, at, true);
    }
    let ok = slice_bytes(
        &high(),
        &cavlc(),
        &SliceB {
            deblock: (2, -6, 6),
            ..slice(2)
        },
    );
    assert!(both(&ctx, &ok, true).0.faults.is_empty());
}

/// Ce qu'une tranche fait des références, dans l'ordre de ses opérations, sans changer sa lecture.
#[test]
fn slice_refs_keeps_every_marking() {
    use ma_core::{Marking, Mmco};
    let ctx = with(&[sps_bytes(&high()), pps_bytes(&pps())]);
    let of = |b: &SliceB| {
        let nal = slice_bytes(&high(), &pps(), b);
        let r = ctx.slice_refs(&nal).unwrap();
        let (p, _, _) = both(&ctx, &nal, true);
        assert_eq!(p.unit, Unit::Slice(r.header));
        assert_eq!((r.nal_unit_type, r.nal_ref_idc), (b.nal_type, b.ref_idc));
        r.marking
    };
    let adaptive = SliceB {
        mmco: Some(vec![
            (1, vec![4]),
            (2, vec![1]),
            (3, vec![2, 3]),
            (4, vec![7]),
            (5, vec![]),
            (6, vec![8]),
        ]),
        ..slice(7)
    };
    assert_eq!(
        of(&adaptive),
        Marking::Adaptive(vec![
            Mmco::DropShort(4),
            Mmco::DropLong(1),
            Mmco::ToLong(2, 3),
            Mmco::MaxLong(7),
            Mmco::DropAll,
            Mmco::KeepLong(8),
        ])
    );
    assert_eq!(of(&slice(7)), Marking::Sliding);
    let unused = SliceB {
        ref_idc: 0,
        ..slice(7)
    };
    assert_eq!(of(&unused), Marking::Unchanged);
    for (no_output, long_term) in [(true, false), (false, true)] {
        let b = SliceB {
            no_output,
            long_term,
            ..idr()
        };
        assert_eq!(
            of(&b),
            Marking::Idr {
                no_output_of_prior: no_output,
                long_term
            }
        );
    }
    // Coupée au milieu des opérations : l'étape le dit. Rien d'autre qu'une tranche.
    let nal = slice_bytes(&high(), &pps(), &adaptive);
    let cut = ctx.slice_refs(&nal[..5]).unwrap();
    assert_eq!(cut.header.stage, Stage::Picture);
    assert_eq!(ctx.slice_refs(&sps_bytes(&high())), None);
    assert_eq!(ctx.slice_refs(&[]), None);
}
