//! Segments de tranche fabriqués : champs, étapes de lecture (F3), règles, lecture bornée.

use super::*;
use crate::{SliceHeader, Stage, is_irap, picture_type};
use ma_bits::rules::NOT_INTERPRETABLE;
use ma_core::PictureType;

/// Contexte VPS 0, `sps`, `pps`.
fn ctx_of(sps: &SpsB, pps: &PpsB) -> Context {
    with(&[vps_bytes(&VpsB::basic()), sps_bytes(sps), pps_bytes(pps)])
}

fn header_of(p: &Parsed) -> SliceHeader {
    match &p.unit {
        Unit::Slice(h) => *h,
        u => panic!("pas une tranche : {u:?}"),
    }
}

/// Lit `b` avec `sps` et `pps` dans les deux modes ; vérifie la lecture entière, sans faute,
/// et la somme des feuilles.
fn read_clean(sps: &SpsB, pps: &PpsB, b: &SliceB) -> (SliceHeader, Vec<SyntaxNode>) {
    let nal = slice_bytes(sps, pps, b);
    let (p, nodes, _) = both(&ctx_of(sps, pps), &nal, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    let leaves: u64 = nodes
        .iter()
        .filter(|n| n.value.is_some())
        .map(|n| n.bit_len)
        .sum();
    assert_eq!(leaves, 8 * nal.len() as u64);
    (header_of(&p), nodes)
}

fn value(nodes: &[SyntaxNode], name: &str) -> Option<Value> {
    leaf(nodes, name).value
}

fn at_of(nodes: &[SyntaxNode], name: &str, idx: &[u32]) -> Option<Value> {
    nodes
        .iter()
        .find(|n| n.name == name && n.idx.as_slice() == idx)
        .and_then(|n| n.value)
}

/// PPS à segments dépendants, bit de PPS supplémentaire, `pic_output_flag`, WPP.
fn rich_pps() -> PpsB {
    PpsB {
        dep: true,
        output: true,
        extra_bits: 2,
        ecs: true,
        ..PpsB::basic()
    }
}

#[test]
fn picture_types_and_irap() {
    assert_eq!(picture_type(0), Some(PictureType::B));
    assert_eq!(picture_type(1), Some(PictureType::P));
    assert_eq!(picture_type(2), Some(PictureType::I));
    assert_eq!(picture_type(3), None);
    assert!((16..=23).all(is_irap));
    assert!(!is_irap(9) && !is_irap(24) && !is_irap(15));
}

#[test]
#[allow(clippy::too_many_lines)]
fn slice_segment_header_of_each_kind() {
    let sps = hd();
    let pps = rich_pps();
    // IDR : pas de POC ni d'ensemble de références.
    let mut b = SliceB::idr();
    b.reserved = vec![true, false];
    b.pic_output = false;
    b.entry_points = (3, vec![5, 9]);
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!(
        h,
        SliceHeader {
            first_slice_segment_in_pic: true,
            pps_id: 0,
            dependent: false,
            segment_address: 0,
            slice_type: Some(2),
            pic_output: false,
            poc_lsb: 0,
            num_entry_points: 2,
            stage: Stage::Full,
        }
    );
    assert_eq!(
        groups(&nodes),
        [
            "nal_unit",
            "nal_unit_header",
            "slice_segment_layer_rbsp",
            "slice_segment_header",
            "byte_alignment"
        ]
    );
    assert_eq!(
        leaf(&nodes, "nal_unit_type").interp,
        Some(Interp::Name("IDR_W_RADL"))
    );
    let st = leaf(&nodes, "slice_type");
    assert_eq!(st.value, Some(Value::U(2)));
    assert_eq!(st.interp, Some(Interp::Name("I")));
    assert_eq!(names(&nodes, "slice_reserved_flag"), 2);
    assert_eq!(
        at_of(&nodes, "slice_reserved_flag", &[0]),
        Some(Value::Flag(true))
    );
    assert_eq!(
        value(&nodes, "no_output_of_prior_pics_flag"),
        Some(Value::Flag(false))
    );
    assert_eq!(names(&nodes, "slice_pic_order_cnt_lsb"), 0);
    assert_eq!(
        at_of(&nodes, "entry_point_offset_minus1", &[1]),
        Some(Value::U(9))
    );
    let data = nodes.last().unwrap();
    assert_eq!(
        (data.name, data.value),
        ("slice_segment_data", Some(Value::Opaque))
    );
    assert_eq!(data.bit_offset % 8, 0);

    // CRA : POC, ensemble de références du SPS, pas de sortie différente.
    let b = SliceB {
        nal_type: 21,
        poc_lsb: 9,
        ..SliceB::trail(2)
    };
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!(
        (h.slice_type, h.poc_lsb, h.pic_output, h.stage),
        (Some(2), 9, true, Stage::Full)
    );
    assert_eq!(
        value(&nodes, "short_term_ref_pic_set_sps_flag"),
        Some(Value::Flag(true))
    );
    assert_eq!(names(&nodes, "short_term_ref_pic_set_idx"), 0);
    assert_eq!(names(&nodes, "num_ref_idx_active_override_flag"), 0);
    // TRAIL_R P : ensemble de références propre à la tranche.
    let mut b = SliceB::trail(1);
    b.rps = Some(RpsB::Explicit {
        neg: vec![(0, true)],
        pos: vec![],
    });
    b.refs = Some([0, 0]);
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!(
        (h.slice_type, h.poc_lsb, h.stage),
        (Some(1), 4, Stage::Full)
    );
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("P")));
    assert_eq!(names(&nodes, "st_ref_pic_set"), 1);
    assert_eq!(
        at_of(&nodes, "delta_poc_s0_minus1", &[0]),
        Some(Value::U(0))
    );
    assert_eq!(
        value(&nodes, "num_ref_idx_l0_active_minus1"),
        Some(Value::U(0))
    );
    assert_eq!(names(&nodes, "collocated_ref_idx"), 0);
    assert_eq!(names(&nodes, "mvd_l1_zero_flag"), 0);
    // TRAIL_R B : deux listes, image colocalisée dans L1 à l'indice 1.
    let mut b = SliceB::trail(0);
    b.refs = Some([1, 1]);
    b.collocated_l0 = false;
    b.collocated_ref_idx = 1;
    b.mvd_l1_zero = true;
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!((h.slice_type, h.stage), (Some(0), Stage::Full));
    assert_eq!(leaf(&nodes, "slice_type").interp, Some(Interp::Name("B")));
    assert_eq!(
        value(&nodes, "num_ref_idx_l1_active_minus1"),
        Some(Value::U(1))
    );
    assert_eq!(value(&nodes, "mvd_l1_zero_flag"), Some(Value::Flag(true)));
    assert_eq!(
        value(&nodes, "collocated_from_l0_flag"),
        Some(Value::Flag(false))
    );
    assert_eq!(value(&nodes, "collocated_ref_idx"), Some(Value::U(1)));
    assert_eq!(
        value(&nodes, "five_minus_max_num_merge_cand"),
        Some(Value::U(3))
    );
    assert_eq!(value(&nodes, "slice_qp_delta"), Some(Value::S(2)));
    // Segment dépendant : adresse, points d'entrée, rien d'autre.
    let b = SliceB {
        first: false,
        dependent: true,
        address: 300,
        entry_points: (0, vec![1]),
        ..SliceB::trail(1)
    };
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!(
        h,
        SliceHeader {
            first_slice_segment_in_pic: false,
            pps_id: 0,
            dependent: true,
            segment_address: 300,
            slice_type: None,
            pic_output: true,
            poc_lsb: 0,
            num_entry_points: 1,
            stage: Stage::Full,
        }
    );
    assert_eq!(names(&nodes, "slice_type"), 0);
    assert_eq!(names(&nodes, "slice_qp_delta"), 0);
    assert_eq!(
        value(&nodes, "dependent_slice_segment_flag"),
        Some(Value::Flag(true))
    );
    // Segment indépendant qui n'est pas le premier.
    let b = SliceB {
        first: false,
        address: 30,
        ..SliceB::trail(2)
    };
    let (h, _) = read_clean(&sps, &pps, &b);
    assert_eq!(
        (h.dependent, h.segment_address, h.slice_type, h.stage),
        (false, 30, Some(2), Stage::Full)
    );
}

#[test]
fn slice_address_width_follows_the_picture_size() {
    // 1920×1080, CTB 64 : 30 × 17 = 510 CTB ⇒ 9 bits.
    let b = SliceB {
        first: false,
        address: 509,
        ..SliceB::trail(2)
    };
    let (h, nodes) = read_clean(&hd(), &PpsB::basic(), &b);
    let a = leaf(&nodes, "slice_segment_address");
    assert_eq!((a.bit_len, a.value), (9, Some(Value::U(509))));
    assert_eq!(h.segment_address, 509);
    // 3840×2160, CTB 64 : 60 × 34 = 2 040 CTB ⇒ 11 bits.
    let (_, nodes) = read_clean(&SpsB::uhd(), &PpsB::basic(), &b);
    assert_eq!(leaf(&nodes, "slice_segment_address").bit_len, 11);
}

/// 64×6 416, CTB 16 : 4 × 401 CTB ; avec WPP, jusqu'à 400 points d'entrée (F27).
fn tall() -> SpsB {
    SpsB {
        width: 64,
        height: 6416,
        diff_cb: 1,
        tb: [0, 2, 1, 1],
        ..hd()
    }
}

#[test]
fn long_entry_point_list_is_cut_not_truncated() {
    let sps = tall();
    let pps = PpsB {
        ecs: true,
        ..PpsB::basic()
    };
    let b = SliceB {
        entry_points: (31, (0..400).map(|i| 0x0100_0000 + i * 7).collect()),
        ..SliceB::trail(1)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    assert!(nal.len() > 1600, "{}", nal.len());
    let ctx = ctx_of(&sps, &pps);
    // Début de 1 024 octets (borne de l'indexeur, D2) : coupé, sans faute.
    let (p, _, _) = both(&ctx, &nal[..1024], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let h = header_of(&p);
    assert!(h.stage >= Stage::Picture, "{:?}", h.stage);
    assert_eq!(h.num_entry_points, 400);
    // Unité entière : l'en-tête complet est dans l'arbre.
    let (p, nodes, _) = both(&ctx, &nal, true);
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(header_of(&p).stage, Stage::Full);
    assert_eq!(names(&nodes, "entry_point_offset_minus1"), 400);
    let last = nodes
        .iter()
        .rfind(|n| n.name == "entry_point_offset_minus1")
        .unwrap();
    assert_eq!(
        (last.idx.as_slice(), last.bit_len, last.value),
        (&[399][..], 32, Some(Value::U(0x0100_0000 + 399 * 7)))
    );
}

#[test]
fn slice_without_pps_stops_at_start() {
    let sps = hd();
    let pps = PpsB::basic();
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(1));
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps)]);
    let (p, nodes, _) = check_rule(&ctx, &nal, &rules::SLICE_PPS_MISSING, 0, "rbsp_data", false);
    assert_eq!(p.faults.as_slice().len(), 1);
    let h = header_of(&p);
    assert_eq!((h.stage, h.pps_id, h.slice_type), (Stage::Start, 0, None));
    assert_eq!(names(&nodes, "slice_type"), 0);
    let rest = leaf(&nodes, "rbsp_data");
    assert_eq!(rest.bit_offset + rest.bit_len, 8 * nal.len() as u64);
    // PPS 5 cité, absent : value = 5.
    let b = SliceB {
        pps_id: 5,
        ..SliceB::trail(1)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_PPS_MISSING,
        5,
        "rbsp_data",
        false,
    );
}

#[test]
fn slice_stages_follow_the_sets_read_so_far() {
    let sps = hd();
    let pps = PpsB {
        extra_bits: 1,
        ..PpsB::basic()
    };
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(0));
    // PPS sans SPS : premier segment lu jusqu'à slice_type, puis le SPS manque (value = SPS).
    let ctx = with(&[pps_bytes(&pps)]);
    let (p, nodes, _) = check_rule(&ctx, &nal, &rules::PPS_SPS_MISSING, 0, "rbsp_data", false);
    assert_eq!(p.faults.as_slice().len(), 1);
    let h = header_of(&p);
    assert_eq!((h.stage, h.slice_type), (Stage::Start, Some(0)));
    assert_eq!(names(&nodes, "slice_reserved_flag"), 1);
    assert_eq!(names(&nodes, "slice_pic_order_cnt_lsb"), 0);
    // Segment qui n'est pas le premier : l'adresse exige le SPS.
    let b = SliceB {
        first: false,
        address: 3,
        ..SliceB::trail(0)
    };
    let (p, nodes, _) = both(&ctx, &slice_bytes(&sps, &pps, &b), true);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &rules::PPS_SPS_MISSING);
    assert_eq!(header_of(&p).slice_type, None);
    assert_eq!(names(&nodes, "slice_segment_address"), 0);
    // PPS coupé après num_extra_slice_header_bits : `start_ok` seul.
    let full = pps_bytes(&pps);
    let mut cut_ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps)]);
    cut_ctx.parse(&full[..5], true, &mut Fast);
    let stored = cut_ctx.pps(0).unwrap();
    assert!(stored.start_ok && !stored.core_ok);
    let (p, nodes, _) = check_rule(&cut_ctx, &nal, &NOT_INTERPRETABLE, 0, "rbsp_data", false);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(header_of(&p).stage, Stage::Start);
    assert_eq!(header_of(&p).slice_type, Some(0));
    assert_eq!(names(&nodes, "slice_type"), 1);
    // PPS 7 coupé avant num_extra_slice_header_bits (ue(7) et ue(0) remplissent l'octet 2) :
    // rien après l'identifiant.
    let pps7 = PpsB {
        id: 7,
        ..pps.clone()
    };
    let mut early = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps)]);
    early.parse(&pps_bytes(&pps7)[..3], true, &mut Fast);
    assert!(!early.pps(7).unwrap().start_ok);
    let b7 = SliceB {
        pps_id: 7,
        ..SliceB::trail(0)
    };
    let nal7 = slice_bytes(&sps, &pps, &b7);
    let (p, nodes, _) = check_rule(&early, &nal7, &NOT_INTERPRETABLE, 7, "rbsp_data", false);
    assert_eq!(header_of(&p).slice_type, None);
    assert_eq!(names(&nodes, "slice_type"), 0);
    // SPS coupé après son identifiant, avant son cœur : not-interpretable, value = identifiant
    // du SPS.
    let sps_full = sps_bytes(&sps);
    let mut partial = (1..sps_full.len())
        .rev()
        .map(|n| {
            let mut c = with(&[vps_bytes(&VpsB::basic())]);
            c.parse(&sps_full[..n], true, &mut Fast);
            c
        })
        .find(|c| c.sps(0).is_some_and(|s| !s.core_ok))
        .unwrap();
    partial.parse(&pps_bytes(&pps), true, &mut Fast);
    let (p, _, _) = check_rule(&partial, &nal, &NOT_INTERPRETABLE, 0, "rbsp_data", false);
    assert_eq!(header_of(&p).stage, Stage::Start);
}

#[test]
fn scc_sps_slice_stops_at_start() {
    // F3 et Tâche 5 : une extension SCC ôte `core_ok` ; la tranche s'arrête après slice_type,
    // une seule faute.
    let mut sps = hd();
    sps.ext = Some(ExtB {
        scc: true,
        data: vec![true, false, true],
        ..ExtB::default()
    });
    let pps = PpsB::basic();
    let ctx = ctx_of(&sps, &pps);
    assert!(!ctx.sps(0).unwrap().core_ok);
    let nal = slice_bytes(&sps, &pps, &SliceB::idr());
    let (p, _, _) = check_rule(&ctx, &nal, &NOT_INTERPRETABLE, 0, "rbsp_data", false);
    assert_eq!(p.faults.as_slice().len(), 1);
    let h = header_of(&p);
    assert_eq!((h.stage, h.slice_type), (Stage::Start, Some(2)));
    // PPS SCC, SPS sans extension : même arrêt, value = identifiant du PPS.
    let mut pps = PpsB::basic();
    pps.id = 3;
    pps.ext = Some(PpsExtB {
        scc: true,
        data: vec![true],
        ..PpsExtB::default()
    });
    let ctx = ctx_of(&hd(), &pps);
    let b = SliceB {
        pps_id: 3,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&hd(), &PpsB::basic(), &b);
    let (p, _, _) = check_rule(&ctx, &nal, &NOT_INTERPRETABLE, 3, "rbsp_data", false);
    assert_eq!(header_of(&p).slice_type, Some(2));
}

#[test]
#[allow(clippy::too_many_lines)]
fn slice_with_long_terms_lists_weights_and_extension() {
    let mut sps = hd();
    sps.st_rps.push(RpsB::Explicit {
        neg: vec![(0, true)],
        pos: vec![(1, false)],
    });
    sps.st_rps.push(RpsB::Explicit {
        neg: vec![],
        pos: vec![],
    });
    sps.lt = Some(vec![(3, true), (7, false), (9, true)]);
    sps.ordering = vec![[6, 2, 5]];
    let pps = PpsB {
        wp: true,
        wbp: true,
        lists_mod: true,
        slice_chroma: true,
        deblock: Some((true, Some((0, 0)))),
        sshe: true,
        tiles: Some(TilesB {
            cols_minus1: 1,
            rows_minus1: 1,
            explicit: None,
            lf_across: true,
        }),
        ext: Some(PpsExtB {
            range: Some(PpsRangeB {
                chroma_list: Some((0, vec![(1, -1)])),
                ..PpsRangeB::default()
            }),
            ..PpsExtB::default()
        }),
        ..PpsB::basic()
    };
    let mut b = SliceB::trail(0);
    b.rps_idx = 1;
    b.lt = vec![
        LtB::Sps {
            idx: 2,
            msb: Some(1),
        },
        LtB::Pic {
            lsb: 17,
            used: true,
            msb: None,
        },
    ];
    b.refs = Some([2, 1]);
    b.list_entries = [Some(vec![3, 2, 1]), Some(vec![0, 1])];
    b.weights = WeightsB {
        luma_denom: 6,
        chroma_delta: -1,
        lists: [
            vec![
                (Some((1, -2)), None),
                (None, Some([(1, 2), (-3, 4)])),
                (None, None),
            ],
            vec![(Some((0, 0)), Some([(0, 0), (0, 0)])), (None, None)],
        ],
    };
    b.cb_cr = [3, -2];
    b.cu_chroma_qp_offset = true;
    b.deblock = Some(Some((2, -3)));
    b.entry_points = (7, vec![10, 20, 30]);
    b.ext = vec![0xAB, 0xCD];
    let (h, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!((h.stage, h.num_entry_points), (Stage::Full, 3));
    // Deux ensembles de plus dans le SPS (3) : indice sur 2 bits.
    let idx = leaf(&nodes, "short_term_ref_pic_set_idx");
    assert_eq!((idx.bit_len, idx.value), (2, Some(Value::U(1))));
    assert_eq!(value(&nodes, "num_long_term_sps"), Some(Value::U(1)));
    assert_eq!(value(&nodes, "num_long_term_pics"), Some(Value::U(1)));
    let lt = leaf(&nodes, "lt_idx_sps");
    assert_eq!(
        (lt.idx.as_slice(), lt.bit_len, lt.value),
        (&[0][..], 2, Some(Value::U(2)))
    );
    assert_eq!(at_of(&nodes, "poc_lsb_lt", &[1]), Some(Value::U(17)));
    assert_eq!(
        at_of(&nodes, "used_by_curr_pic_lt_flag", &[1]),
        Some(Value::Flag(true))
    );
    assert_eq!(
        at_of(&nodes, "delta_poc_msb_cycle_lt", &[0]),
        Some(Value::U(1))
    );
    // NumPicTotalCurr = 1 (ensemble 1) + 1 (lt_idx_sps 2) + 1 = 3 : entrées sur 2 bits.
    assert!(groups(&nodes).contains(&"ref_pic_lists_modification"));
    let e = nodes
        .iter()
        .find(|n| n.name == "list_entry_l0" && n.idx.as_slice() == [2])
        .unwrap();
    assert_eq!((e.bit_len, e.value), (2, Some(Value::U(1))));
    assert_eq!(names(&nodes, "list_entry_l1"), 2);
    assert!(groups(&nodes).contains(&"pred_weight_table"));
    assert_eq!(value(&nodes, "luma_log2_weight_denom"), Some(Value::U(6)));
    assert_eq!(
        value(&nodes, "delta_chroma_log2_weight_denom"),
        Some(Value::S(-1))
    );
    assert_eq!(names(&nodes, "luma_weight_l0_flag"), 3);
    assert_eq!(names(&nodes, "chroma_weight_l1_flag"), 2);
    assert_eq!(at_of(&nodes, "luma_offset_l0", &[0]), Some(Value::S(-2)));
    assert_eq!(
        at_of(&nodes, "delta_chroma_offset_l0", &[1, 1]),
        Some(Value::S(4))
    );
    assert_eq!(names(&nodes, "delta_chroma_weight_l1"), 2);
    assert_eq!(value(&nodes, "slice_cb_qp_offset"), Some(Value::S(3)));
    assert_eq!(value(&nodes, "slice_cr_qp_offset"), Some(Value::S(-2)));
    assert_eq!(
        value(&nodes, "cu_chroma_qp_offset_enabled_flag"),
        Some(Value::Flag(true))
    );
    assert_eq!(value(&nodes, "slice_tc_offset_div2"), Some(Value::S(-3)));
    assert_eq!(value(&nodes, "offset_len_minus1"), Some(Value::U(7)));
    assert_eq!(
        at_of(&nodes, "slice_segment_header_extension_data_byte", &[1]),
        Some(Value::U(0xCD))
    );
    // Filtre désactivé par la tranche, sans SAO : pas de slice_loop_filter_across….
    let mut b2 = SliceB::idr();
    b2.sao = [false, false];
    b2.deblock = Some(None);
    b2.entry_points = (0, vec![]);
    let (_, nodes) = read_clean(&sps, &pps, &b2);
    assert_eq!(
        value(&nodes, "slice_deblocking_filter_disabled_flag"),
        Some(Value::Flag(true))
    );
    assert_eq!(
        names(&nodes, "slice_loop_filter_across_slices_enabled_flag"),
        0
    );
    assert_eq!(names(&nodes, "offset_len_minus1"), 0);
    // Ensemble prédit propre à la tranche (delta_idx_minus1).
    let mut b3 = SliceB::trail(1);
    b3.rps = Some(RpsB::Predicted {
        delta_idx_minus1: 2,
        sign: true,
        abs_minus1: 0,
        flags: vec![(true, true), (true, true), (false, false), (false, false)],
    });
    b3.pic_total = Some(2);
    b3.lt = vec![];
    b3.lt_counts = Some((0, 0));
    let (_, nodes) = read_clean(&sps, &pps, &b3);
    assert_eq!(value(&nodes, "delta_idx_minus1"), Some(Value::U(2)));
    assert_eq!(leaf(&nodes, "st_ref_pic_set").idx.as_slice(), [3]);
}

#[test]
fn monochrome_and_separate_planes_change_the_syntax() {
    // 4:4:4 à plans séparés : colour_plane_id, ChromaArrayType 0 (pas de SAO chroma ni de
    // poids chroma).
    let sps = SpsB {
        chroma: 3,
        separate: true,
        ..hd()
    };
    let pps = PpsB {
        wp: true,
        ..PpsB::basic()
    };
    let mut b = SliceB::trail(1);
    b.colour_plane = 2;
    b.refs = Some([0, 0]);
    b.weights.lists[0] = vec![(Some((1, 1)), None)];
    let (_, nodes) = read_clean(&sps, &pps, &b);
    assert_eq!(value(&nodes, "colour_plane_id"), Some(Value::U(2)));
    assert_eq!(names(&nodes, "slice_sao_chroma_flag"), 0);
    assert_eq!(names(&nodes, "delta_chroma_log2_weight_denom"), 0);
    assert_eq!(names(&nodes, "chroma_weight_l0_flag"), 0);
}

#[test]
fn slice_partial_read_is_cut() {
    let sps = hd();
    let pps = PpsB::basic();
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(0));
    let ctx = ctx_of(&sps, &pps);
    for n in [2, 3, 5] {
        let (p, _, _) = both(&ctx, &nal[..n], false);
        assert_eq!(p.end, End::Cut, "{n}");
        assert!(p.faults.is_empty(), "{n} : {:?}", p.faults);
    }
    // Unité entière mais coupée : tronquée, une faute.
    let (p, _, _) = both(&ctx, &nal[..5], true);
    assert_eq!(p.end, End::Truncated);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
}

#[test]
fn reserved_vcl_types_are_listed_only() {
    for ty in [10, 22, 23] {
        let nal = raw_unit(ty, 0, 1, &[(8, 0xAA)]);
        let (p, nodes, _) = both(&uhd_ctx(), &nal, true);
        assert_eq!(p.unit, Unit::Other, "{ty}");
        assert_eq!(nodes.last().unwrap().name, "rbsp_data");
    }
}

// --- Règles ------------------------------------------------------------------------------

#[test]
fn rule_slice_pps_missing() {
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    let b = SliceB {
        pps_id: 63,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&hd(), &PpsB::basic(), &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_PPS_MISSING,
        63,
        "rbsp_data",
        false,
    );
    // Identifiant au-delà de 63 : absent aussi.
    let b = SliceB {
        pps_id: 300,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&hd(), &PpsB::basic(), &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_PPS_MISSING,
        300,
        "rbsp_data",
        false,
    );
}

/// B (ruling) : jeux reçus avant ceux qu'ils citent (PPS, puis SPS, puis VPS), puis un segment :
/// aucune faute, en-tête entier (H.265 §7.4.2.4.2 : la présence n'est exigée qu'à
/// l'activation).
#[test]
fn sets_received_before_their_dependencies_are_conformant() {
    let (sps, pps) = (hd(), PpsB::basic());
    let mut ctx = Context::new();
    for unit in [pps_bytes(&pps), sps_bytes(&sps), vps_bytes(&VpsB::basic())] {
        let (p, _, c) = both(&ctx, &unit, true);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        ctx = c;
    }
    let (p, ..) = both(&ctx, &slice_bytes(&sps, &pps, &SliceB::idr()), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(header_of(&p).stage, Stage::Full);
}

/// B (ruling) : le segment qui active un PPS dont le SPS est absent (ou d'identifiant hors
/// plage) porte `PPS_SPS_MISSING`, de valeur l'identifiant du SPS, et s'arrête.
#[test]
fn rule_pps_sps_missing_at_activation() {
    for sps_id in [5u32, 16] {
        let pps = PpsB {
            sps_id,
            ..PpsB::basic()
        };
        let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd()), pps_bytes(&pps)]);
        let nal = slice_bytes(&hd(), &PpsB::basic(), &SliceB::idr());
        let (p, ..) = check_rule(
            &ctx,
            &nal,
            &rules::PPS_SPS_MISSING,
            i64::from(sps_id),
            "rbsp_data",
            false,
        );
        assert_eq!(p.faults.as_slice().len(), 1, "{:?}", p.faults);
    }
}

/// B (ruling) : le premier segment d'une image qui active un SPS dont le VPS est absent porte
/// l'avertissement `SPS_VPS_MISSING` (valeur : identifiant du VPS), sur
/// `slice_pic_parameter_set_id` ; la lecture continue. Les autres segments de l'image n'en
/// portent pas (une faute par activation).
#[test]
fn rule_sps_vps_missing_at_activation() {
    let sps = SpsB { vps_id: 3, ..hd() };
    let pps = PpsB::basic();
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps), pps_bytes(&pps)]);
    let (p, ..) = check_rule(
        &ctx,
        &slice_bytes(&sps, &pps, &SliceB::idr()),
        &rules::SPS_VPS_MISSING,
        3,
        "slice_pic_parameter_set_id",
        true,
    );
    assert_eq!(p.faults.as_slice().len(), 1, "{:?}", p.faults);
    assert_eq!(header_of(&p).stage, Stage::Full);
    let b = SliceB {
        first: false,
        address: 3,
        ..SliceB::idr()
    };
    let (p, ..) = both(&ctx, &slice_bytes(&sps, &pps, &b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(header_of(&p).stage, Stage::Full);
}

#[test]
fn rule_slice_address() {
    let b = SliceB {
        first: false,
        address: 510,
        ..SliceB::trail(2)
    };
    let sps = hd();
    let pps = PpsB::basic();
    let nal = slice_bytes(&sps, &pps, &b);
    let (p, _, _) = check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_ADDRESS,
        510,
        "slice_segment_address",
        true,
    );
    assert_eq!(header_of(&p).stage, Stage::Full);
}

#[test]
fn rule_slice_type() {
    let sps = hd();
    let pps = PpsB::basic();
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(3));
    let (p, _, _) = check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_TYPE,
        3,
        "slice_type",
        false,
    );
    assert_eq!(header_of(&p).slice_type, None);
}

#[test]
fn irap_with_p_slice_is_reported() {
    let sps = hd();
    let pps = PpsB::basic();
    for ty in [19, 21] {
        let b = SliceB {
            nal_type: ty,
            refs: Some([0, 0]),
            ..SliceB::trail(1)
        };
        let nal = slice_bytes(&sps, &pps, &b);
        let (p, nodes, _) = check_rule(
            &ctx_of(&sps, &pps),
            &nal,
            &rules::SLICE_IRAP_TYPE,
            1,
            "slice_type",
            true,
        );
        assert_eq!(header_of(&p).slice_type, Some(1));
        assert_eq!(names(&nodes, "num_ref_idx_active_override_flag"), 1);
    }
}

#[test]
fn rule_slice_irap_type() {
    let sps = hd();
    let pps = PpsB::basic();
    let b = SliceB {
        nal_type: 16,
        ..SliceB::trail(0)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_IRAP_TYPE,
        0,
        "slice_type",
        true,
    );
}

#[test]
fn rule_slice_ref_idx() {
    let sps = hd();
    let pps = PpsB::basic();
    for (refs, at, v) in [
        ([15, 0], "num_ref_idx_l0_active_minus1", 15),
        ([1, 20], "num_ref_idx_l1_active_minus1", 20),
    ] {
        let b = SliceB {
            refs: Some(refs),
            ..SliceB::trail(0)
        };
        let nal = slice_bytes(&sps, &pps, &b);
        check_rule(
            &ctx_of(&sps, &pps),
            &nal,
            &rules::SLICE_REF_IDX,
            v,
            at,
            false,
        );
    }
}

#[test]
fn rule_slice_ref_idx_from_hostile_pps_defaults() {
    // PPS fautif (syn-hevc-pps-ref-idx) gardé `core_ok` : 41 images actives par défaut. Une
    // tranche P pondérée sans surcharge s'arrête avant pred_weight_table, sans panique.
    let sps = hd();
    let pps = PpsB {
        ref_idx: [40, 0],
        wp: true,
        ..PpsB::basic()
    };
    let ctx = ctx_of(&sps, &pps);
    assert!(ctx.pps(0).unwrap().core_ok);
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(1));
    let (_, nodes, _) = check_rule(
        &ctx,
        &nal,
        &rules::SLICE_REF_IDX,
        40,
        "num_ref_idx_active_override_flag",
        false,
    );
    assert!(!groups(&nodes).contains(&"pred_weight_table"));
    // B : la liste L1 par défaut fautive compte aussi ; une tranche P ne regarde que L0.
    let pps = PpsB {
        ref_idx: [0, 20],
        wbp: true,
        ..PpsB::basic()
    };
    let ctx = ctx_of(&sps, &pps);
    let nal = slice_bytes(&sps, &pps, &SliceB::trail(0));
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_REF_IDX,
        20,
        "num_ref_idx_active_override_flag",
        false,
    );
    read_clean(&sps, &pps, &SliceB::trail(1));
}

#[test]
fn rule_slice_lt_count() {
    let mut sps = hd();
    sps.lt = Some(vec![(3, true), (7, false)]);
    // sps_max_dec_pic_buffering_minus1 = 6, ensemble 0 du SPS : 3 images.
    sps.ordering = vec![[6, 2, 5]];
    let pps = PpsB::basic();
    let ctx = ctx_of(&sps, &pps);
    assert_eq!(ctx.sps(0).unwrap().max_dec_pic_buffering, 7);
    // Au-delà de MaxDpbSize − 1 = 15 : gardé, faute du niveau.
    let big = SpsB {
        ordering: vec![[40, 2, 5]],
        ..hd()
    };
    assert_eq!(ctx_of(&big, &pps).sps(0).unwrap().max_dec_pic_buffering, 41);
    // num_long_term_pics = 13 > 16 − 1 − 3 = 12 : la borne reste celle d'un DPB de 16 images.
    let big = SpsB {
        lt: Some(vec![]),
        ..big
    };
    let b = SliceB {
        lt_counts: Some((0, 13)),
        ..SliceB::trail(1)
    };
    check_rule(
        &ctx_of(&big, &pps),
        &slice_bytes(&big, &pps, &b),
        &rules::SLICE_LT_COUNT,
        13,
        "num_long_term_pics",
        false,
    );
    // num_long_term_sps = 3 > num_long_term_ref_pics_sps = 2.
    let b = SliceB {
        lt_counts: Some((3, 0)),
        ..SliceB::trail(1)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_LT_COUNT,
        3,
        "num_long_term_sps",
        false,
    );
    // num_long_term_pics = 3 > 6 − 3 − 1 = 2.
    let b = SliceB {
        lt_counts: Some((1, 3)),
        ..SliceB::trail(1)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_LT_COUNT,
        3,
        "num_long_term_pics",
        false,
    );
    // 2 : admis.
    let b = SliceB {
        lt: vec![
            LtB::Sps { idx: 1, msb: None },
            LtB::Pic {
                lsb: 1,
                used: false,
                msb: None,
            },
            LtB::Pic {
                lsb: 2,
                used: false,
                msb: Some(0),
            },
        ],
        ..SliceB::trail(1)
    };
    read_clean(&sps, &pps, &b);
}

#[test]
fn rule_slice_weight_denom() {
    let sps = hd();
    let pps = PpsB {
        wp: true,
        ..PpsB::basic()
    };
    let ctx = ctx_of(&sps, &pps);
    let mut b = SliceB::trail(1);
    b.weights.luma_denom = 8;
    b.weights.chroma_delta = -1;
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_WEIGHT_DENOM,
        8,
        "luma_log2_weight_denom",
        true,
    );
    // ChromaLog2WeightDenom = 5 + 3 = 8.
    b.weights.luma_denom = 5;
    b.weights.chroma_delta = 3;
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_WEIGHT_DENOM,
        8,
        "delta_chroma_log2_weight_denom",
        true,
    );
    // 2 − 3 = −1.
    b.weights.luma_denom = 2;
    b.weights.chroma_delta = -3;
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx,
        &nal,
        &rules::SLICE_WEIGHT_DENOM,
        -1,
        "delta_chroma_log2_weight_denom",
        true,
    );
}

#[test]
fn rule_slice_merge_cand() {
    let sps = hd();
    let pps = PpsB::basic();
    let b = SliceB {
        merge: 5,
        ..SliceB::trail(1)
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_MERGE_CAND,
        5,
        "five_minus_max_num_merge_cand",
        true,
    );
}

#[test]
fn rule_slice_qp() {
    // 8 bits : QpBdOffsetY = 0 ; 26 + 0 + 26 = 52.
    let sps = hd();
    let pps = PpsB::basic();
    let b = SliceB {
        qp_delta: 26,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_QP,
        52,
        "slice_qp_delta",
        true,
    );
    let b = SliceB {
        qp_delta: -27,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&sps, &pps, &b);
    check_rule(
        &ctx_of(&sps, &pps),
        &nal,
        &rules::SLICE_QP,
        -1,
        "slice_qp_delta",
        true,
    );
    // 10 bits : QpBdOffsetY = 12, −1 admis, −13 non.
    let uhd = SpsB::uhd();
    read_clean(
        &uhd,
        &pps,
        &SliceB {
            qp_delta: -27,
            ..SliceB::idr()
        },
    );
    let b = SliceB {
        qp_delta: -39,
        ..SliceB::idr()
    };
    let nal = slice_bytes(&uhd, &pps, &b);
    check_rule(
        &ctx_of(&uhd, &pps),
        &nal,
        &rules::SLICE_QP,
        -13,
        "slice_qp_delta",
        true,
    );
}

#[test]
fn rule_slice_entry_points() {
    let sps = hd(); // 30 × 17 CTB
    let wpp = PpsB {
        ecs: true,
        ..PpsB::basic()
    };
    let tiles = PpsB {
        tiles: Some(TilesB {
            cols_minus1: 3,
            rows_minus1: 1,
            explicit: None,
            lf_across: false,
        }),
        ..PpsB::basic()
    };
    let both_pps = PpsB {
        ecs: true,
        ..tiles.clone()
    };
    // WPP : au plus 16 ; tiles 4 × 2 : au plus 7 ; les deux : 4 × 17 − 1 = 67.
    for (pps, max) in [(&wpp, 16u32), (&tiles, 7), (&both_pps, 67)] {
        let ctx = ctx_of(&sps, pps);
        let ok = SliceB {
            entry_points: (3, vec![1; max as usize]),
            ..SliceB::idr()
        };
        read_clean(&sps, pps, &ok);
        let bad = SliceB {
            entry_count: Some(max + 1),
            ..SliceB::idr()
        };
        let nal = slice_bytes(&sps, pps, &bad);
        check_rule(
            &ctx,
            &nal,
            &rules::SLICE_ENTRY_POINTS,
            i64::from(max + 1),
            "num_entry_point_offsets",
            false,
        );
    }
    // offset_len_minus1 = 32.
    let b = SliceB {
        entry_points: (32, vec![]),
        entry_count: Some(1),
        ..SliceB::idr()
    };
    let nal = slice_bytes(&sps, &wpp, &b);
    check_rule(
        &ctx_of(&sps, &wpp),
        &nal,
        &rules::SLICE_ENTRY_POINTS,
        32,
        "offset_len_minus1",
        false,
    );
}

/// Ensemble de références d'un segment : images à court terme, à long terme, tirées du SPS ou non.
#[test]
fn slice_refs_keeps_the_reference_set() {
    use crate::LongRef;
    let mut sps = hd();
    sps.st_rps = vec![RpsB::Explicit {
        neg: vec![(0, true)],
        pos: vec![(1, false)],
    }];
    sps.lt = Some(vec![(3, true), (7, false), (9, true)]);
    sps.ordering = vec![[8, 2, 5]];
    let pps = PpsB::basic();
    let ctx = ctx_of(&sps, &pps);
    let mut b = SliceB::trail(2);
    b.lt = vec![
        LtB::Sps {
            idx: 2,
            msb: Some(1),
        },
        LtB::Sps {
            idx: 1,
            msb: Some(2),
        },
        LtB::Pic {
            lsb: 17,
            used: true,
            msb: None,
        },
        LtB::Pic {
            lsb: 5,
            used: false,
            msb: Some(4),
        },
    ];
    let nal = slice_bytes(&sps, &pps, &b);
    let r = ctx.slice_refs(&nal).unwrap();
    let (p, _, _) = both(&ctx, &nal, true);
    assert_eq!(
        (p.unit, r.header.stage),
        (Unit::Slice(r.header), Stage::Full)
    );
    assert_eq!((r.nal_unit_type, r.temporal_id), (1, 0));
    let short = &r.refs.short;
    assert_eq!((short.num_negative, short.num_positive), (1, 1));
    assert_eq!(short.delta_poc[..2], [-1, 2]);
    // Équation 7-52 : 1, puis 1 + 2 ; la seconde suite repart de 0.
    let long = [(9, Some(1)), (7, Some(3)), (17, None), (5, Some(4))];
    let long = long.map(|(lsb, msb_cycle)| LongRef { lsb, msb_cycle });
    assert_eq!(r.refs.long, long);
    assert!(!r.refs.no_output_of_prior_pics);

    let mut idr = SliceB::idr();
    idr.no_output = true;
    let r = ctx.slice_refs(&slice_bytes(&sps, &pps, &idr)).unwrap();
    assert!(r.refs.no_output_of_prior_pics && r.refs.long.is_empty());
    assert_eq!(r.refs.short.num_delta_pocs(), 0);
    // Autre couche, autre unité, unité coupée.
    let mut layer = nal.clone();
    layer[1] |= 1 << 3;
    assert_eq!(ctx.slice_refs(&layer), None);
    assert_eq!(ctx.slice_refs(&sps_bytes(&sps)), None);
    assert_eq!(ctx.slice_refs(&nal[..1]), None);
}
