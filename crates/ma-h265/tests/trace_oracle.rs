//! Égalité des arbres avec `trace_headers` de `FFmpeg` : toutes les unités du corpus (VPS, SPS,
//! PPS, AUD, en-têtes de segment de tranche, SEI), puis des flux synthétiques qui exercent ce
//! que le corpus (x265) n'a pas : VUI et HRD, listes de mise à l'échelle, PCM, ensembles de
//! références prédits, images à long terme, tiles, extensions de plage, sous-couches, tranches
//! P et B (listes modifiées, pondération, segments dépendants), SEI détaillées.
//!
//! `trace_headers` ouvre une unité par message SEI, titrée d'après sa charge (« User Data
//! Unregistered », « Time Code »…) ; l'unité NAL porte l'en-tête de NAL et celui du 1er message,
//! chaque sous-unité sa charge puis l'en-tête du message suivant (ou les bits de fin). Nos
//! arbres SEI sont découpés de même aux groupes de charge avant la comparaison.

use std::io::Read;
use std::path::Path;

use ma_bits::{BitWriter, TreeRecorder, UnitTree, escape, rbsp};
use ma_h265::{Context, Unit};
use ma_testkit::{
    TraceGap, annexb_units, compare_trace, corpus_file, corpus_file_if_present, ffmpeg_es,
    trace_headers,
};

#[allow(clippy::wildcard_imports)]
#[path = "../src/tests/build.rs"]
mod build;
use build::*;

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres (ou de nos
/// morceaux d'arbre SEI).
const TITLES: &[(&str, &str)] = &[
    ("Video Parameter Set", "nal_unit"),
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
    ("Slice Segment Header", "nal_unit"),
    ("Prefix Supplemental Enhancement Information", "nal_unit"),
    ("Suffix Supplemental Enhancement Information", "nal_unit"),
    ("Buffering Period", "buffering_period"),
    ("Picture Timing", "pic_timing"),
    ("Registered User Data", "user_data_registered_itu_t_t35"),
    ("User Data Unregistered", "user_data_unregistered"),
    ("Recovery Point", "recovery_point"),
    ("Time Code", "time_code"),
];

/// Groupes de charge SEI où commence une sous-unité de `trace_headers`.
const PAYLOADS: [&str; 6] = [
    "buffering_period",
    "pic_timing",
    "user_data_registered_itu_t_t35",
    "user_data_unregistered",
    "recovery_point",
    "time_code",
];

/// Écarts admis sur le corpus, chacun avec sa raison.
const GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "*",
        name: "general_reserved_zero_35bits",
        reason: "FFmpeg lit le champ en deux morceaux de 24 et 11 bits du même nom ; la norme \
                 (§7.3.3) en fait un seul élément u(35), gardé tel quel chez nous",
    },
    TraceGap {
        unit: "User Data Unregistered",
        name: "user_data_payload_byte*",
        reason: "FFmpeg détaille chaque octet de user_data_payload_byte ; chez nous, une feuille \
                 opaque (charge libre de l'encodeur)",
    },
];

/// Écarts admis sur le flux synthétique (en plus de `GAPS`).
const SYNTHETIC_GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "*",
        name: "sub_layer_reserved_zero_*",
        reason: "FFmpeg découpe les champs réservés de plus de 32 bits en deux morceaux",
    },
    TraceGap {
        unit: "*",
        name: "scaling_list_delta_coe*",
        reason: "FFmpeg nomme le champ scaling_list_delta_coeff ; la norme (§7.3.4) dit \
                 scaling_list_delta_coef, nom gardé chez nous",
    },
    TraceGap {
        unit: "Sequence Parameter Set",
        name: "matrix_coe*",
        reason: "FFmpeg nomme le champ matrix_coefficients ; la norme (§E.2.1) dit \
                 matrix_coeffs, nom gardé chez nous",
    },
];

/// Découpe l'arbre d'une SEI aux groupes de charge (voir l'en-tête du fichier).
fn split_sei(tree: &UnitTree) -> Vec<UnitTree> {
    let cuts: Vec<usize> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.value.is_none() && PAYLOADS.contains(&n.name))
        .map(|(i, _)| i)
        .collect();
    let mut bounds = vec![0];
    bounds.extend(&cuts);
    bounds.push(tree.nodes.len());
    bounds
        .windows(2)
        .map(|w| {
            let mut part = tree.clone();
            part.nodes = tree.nodes[w[0]..w[1]].to_vec();
            part
        })
        .collect()
}

/// Compare toutes les unités lues de `es` (flux Annex B de `path`) à `trace_headers` : jeux de
/// paramètres, AUD, segments de tranche, SEI ; rend les indices des écarts admis inutilisés.
fn check_stream(name: &str, path: &Path, es: &[u8], gaps: &[TraceGap<'_>]) -> Vec<usize> {
    let mut ctx = Context::new();
    let mut ours = Vec::new();
    let (mut sets, mut slices, mut sei_units) = (0, 0, 0);
    for (_, unit) in annexb_units(es, true) {
        let ty = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
        if !matches!(ty, 0..=9 | 16..=21 | 32..=35 | 39 | 40) {
            continue;
        }
        let r = rbsp(unit);
        let mut t = TreeRecorder::default();
        let p = ctx.parse(&r.data, true, &mut t);
        assert!(p.faults.is_empty(), "{name} : {:?}", p.faults);
        let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), unit.len());
        assert_eq!(tree.leaf_bits(), 8 * r.data.len() as u64, "{name}");
        match p.unit {
            // D10 : les SEI qui dépendent du SPS sont lues avec celui des tranches.
            Unit::Sps { id } => {
                ctx.set_sei_sps(Some(id));
                sets += 1;
            }
            Unit::Slice(h) => {
                assert_eq!(h.stage, ma_h265::Stage::Full, "{name}");
                slices += 1;
            }
            Unit::Sei(_) => sei_units += 1,
            Unit::Other | Unit::Unreadable => panic!("{name} : {:?}", p.unit),
            _ => {}
        }
        if matches!(ty, 39 | 40) {
            ours.extend(split_sei(&tree));
        } else {
            ours.push(tree);
        }
    }
    assert!(sets > 0, "{name} : aucun SPS lu");
    assert!(slices > 0, "{name} : aucune tranche lue");
    let theirs: Vec<_> = trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
        .collect();
    let report = compare_trace(&ours, &theirs, TITLES, gaps);
    assert!(
        report.mismatches.is_empty(),
        "{name} ({slices} tranches, {sei_units} SEI) : {} écarts, dont {:#?}",
        report.mismatches.len(),
        &report.mismatches[..report.mismatches.len().min(20)]
    );
    report.unused_gaps
}

/// Fichier temporaire propre au test, effacé à la fin.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new(tag: &str, ext: &str, bytes: &[u8]) -> Temp {
        let path = std::env::temp_dir().join(format!("ma-h265-{tag}-{}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn slices_match_trace_headers_on_corpus() {
    let mut used = vec![false; GAPS.len()];
    let mut mark = |unused: Vec<usize>| {
        for (i, u) in used.iter_mut().enumerate() {
            *u |= !unused.contains(&i);
        }
    };
    for name in ["es_hevc", "hevc_720p_open_gop"] {
        let path = corpus_file(name);
        mark(check_stream(name, &path, &ffmpeg_es(&path), GAPS));
    }
    // uhd_big : ES de ses 4 premiers Mio.
    match corpus_file_if_present("uhd_big") {
        Some(path) => {
            let mut head = Vec::new();
            std::fs::File::open(&path)
                .unwrap()
                .take(4 << 20)
                .read_to_end(&mut head)
                .unwrap();
            let tmp = Temp::new("uhd-big-head", "ts", &head);
            mark(check_stream("uhd_big", &tmp.0, &ffmpeg_es(&tmp.0), GAPS));
        }
        None => eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)"),
    }
    assert!(used.iter().all(|u| *u), "écart admis inutile : {used:?}");
}

/// NAL non échappée `bytes` derrière `00 00 00 01`.
fn push(es: &mut Vec<u8>, bytes: &[u8]) {
    es.extend([0, 0, 0, 1]);
    es.extend(escape(bytes));
}

/// Flux synthétique : VPS à deux sous-couches (temps, HRD, ensembles de couches), SPS
/// (sous-couches, fenêtre de conformité, listes de mise à l'échelle, PCM, ensemble de
/// références prédit, images à long terme, VUI complet avec HRD, extension de plage), PPS
/// (tiles explicites, déblocage, listes, extension de plage), AUD, puis une tranche IDR
/// minimale pour que `FFmpeg` sorte un paquet.
#[allow(clippy::too_many_lines)]
fn synthetic() -> Vec<u8> {
    let mut es = Vec::new();
    push(&mut es, &raw_unit(35, 0, 1, &[(3, 0)]));
    let mut v = VpsB::basic();
    v.max_sub_minus1 = 1;
    v.ptl.sub = vec![SubB {
        profile: Some((2, 1 << 29)),
        level: Some(120),
    }];
    v.ordering = vec![[3, 1, 0], [4, 2, 5]];
    v.max_layer_id = 1;
    v.layer_sets = vec![vec![true, false], vec![true, true]];
    v.timing = Some(VpsTimingB {
        ticks: 1001,
        scale: 60000,
        poc: Some(0),
        hrds: vec![
            (
                0,
                true,
                HrdB {
                    nal: true,
                    vcl: true,
                    lengths_minus1: [23, 23, 23],
                    layers: vec![LayerB {
                        fixed_general: true,
                        cpb_cnt_minus1: 1,
                        ..LayerB::default()
                    }],
                    ..HrdB::default()
                },
            ),
            // cprms_present_flag = 1 : FFmpeg 6.1 n'hérite pas des paramètres communs du
            // précédent quand il vaut 0 (§E.3.2), ce que vérifient les tests unitaires.
            (
                1,
                true,
                HrdB {
                    vcl: true,
                    lengths_minus1: [15, 15, 15],
                    ..HrdB::default()
                },
            ),
        ],
    });
    push(&mut es, &vps_bytes(&v));
    let mut s = SpsB::uhd();
    s.max_sub_minus1 = 1;
    s.ptl.sub.clone_from(&v.ptl.sub);
    s.ordering = vec![[3, 1, 0], [4, 2, 5]];
    s.conf_win = Some([0, 0, 0, 4]);
    s.scaling = Some(Some(scaling_lists()));
    s.pcm = Some(([7, 7], [0, 1], true));
    s.st_rps.push(RpsB::Predicted {
        delta_idx_minus1: 0,
        sign: true,
        abs_minus1: 0,
        flags: vec![(true, true), (false, true), (false, false), (true, true)],
    });
    s.lt = Some(vec![(5, true), (200, false)]);
    s.vui = Some(VuiB {
        aspect: Some((255, (4, 3))),
        overscan: Some(true),
        signal: Some((5, false, Some([1, 1, 1]))),
        chroma_loc: Some((1, 1)),
        neutral: false,
        field_seq: false,
        frame_field: true,
        display: Some([0, 0, 0, 2]),
        timing: Some(TimingB {
            ticks: 1001,
            scale: 60000,
            poc: Some(1),
            hrd: Some(HrdB {
                nal: true,
                vcl: false,
                sub_pic: Some((10, 3, true, 4)),
                scales: [1, 2, 3],
                lengths_minus1: [23, 15, 9],
                layers: vec![
                    LayerB {
                        low_delay: true,
                        ..LayerB::default()
                    },
                    LayerB {
                        fixed_cvs: true,
                        elemental: 2,
                        cpb_cnt_minus1: 2,
                        ..LayerB::default()
                    },
                ],
            }),
        }),
        restriction: Some([0, 2, 1, 15, 15]),
    });
    s.ext = Some(ExtB {
        range: Some([true, false, true, false, false, false, true, false, false]),
        ..ExtB::default()
    });
    push(&mut es, &sps_bytes(&s));
    let mut p = PpsB::basic();
    p.transform_skip = true;
    p.tiles = Some(TilesB {
        cols_minus1: 2,
        rows_minus1: 1,
        explicit: Some((vec![9, 4], vec![7])),
        lf_across: true,
    });
    p.lf_slices = false;
    p.deblock = Some((false, Some((-2, 3))));
    p.scaling = Some(scaling_lists());
    p.lists_mod = true;
    p.pml = 2;
    p.ext = Some(PpsExtB {
        range: Some(PpsRangeB {
            log2_ts_minus2: 1,
            ccp: false,
            chroma_list: None,
            sao: [0, 0],
        }),
        ..PpsExtB::default()
    });
    push(&mut es, &pps_bytes(&p));
    // Tranche IDR_W_RADL : premier segment, I, SAO, entrée de tiles, alignement, données.
    let mut w = BitWriter::new();
    header(&mut w, 19, 0, 1);
    w.u(1, 1); // first_slice_segment_in_pic_flag
    w.u(1, 0); // no_output_of_prior_pics_flag
    w.ue(0); // slice_pic_parameter_set_id
    w.ue(2); // slice_type
    w.u(1, 1); // slice_sao_luma_flag
    w.u(1, 1); // slice_sao_chroma_flag
    w.se(0); // slice_qp_delta
    w.ue(0); // num_entry_point_offsets
    w.u(1, 1); // alignment_bit_equal_to_one
    while !w.bits().is_multiple_of(8) {
        w.u(1, 0);
    }
    w.u(32, 0xA5A5_A5A5);
    push(&mut es, &w.finish());
    es
}

#[test]
fn synthetic_parameter_sets_match_trace_headers() {
    let es = synthetic();
    let tmp = Temp::new("synthetic", "hevc", &es);
    let gaps: Vec<_> = GAPS.iter().chain(SYNTHETIC_GAPS).copied().collect();
    let unused = check_stream("flux synthétique", &tmp.0, &es, &gaps);
    // Les écarts du corpus (données utilisateur…) n'ont pas à servir ici.
    let unused: Vec<_> = unused.into_iter().filter(|&i| i >= GAPS.len()).collect();
    assert!(unused.is_empty(), "écarts admis inutiles : {unused:?}");
}

/// Écarts admis sur le flux synthétique de tranches (en plus de `GAPS`).
const SLICE_GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "*",
        name: "bit_equal_to_*",
        reason: "FFmpeg nomme bit_equal_to_one et bit_equal_to_zero les bits de fin de charge \
                 SEI ; la norme (§7.3.5) dit payload_bit_equal_to_one et \
                 payload_bit_equal_to_zero, noms gardés chez nous",
    },
    TraceGap {
        unit: "*",
        name: "payload_bit_equal_to_*",
        reason: "voir bit_equal_to_* : nos noms, ceux de la norme",
    },
    TraceGap {
        unit: "Slice Segment Header",
        name: "chroma_offset_l*",
        reason: "FFmpeg nomme chroma_offset_l0 et chroma_offset_l1 ; la norme (§7.3.6.3) dit \
                 delta_chroma_offset_l0 et delta_chroma_offset_l1, noms gardés chez nous",
    },
    TraceGap {
        unit: "Slice Segment Header",
        name: "delta_chroma_offset_l*",
        reason: "voir chroma_offset_l* : nos noms, ceux de la norme",
    },
];

/// SEI préfixe ou suffixe faite des messages (type, charge).
fn sei(ty: u8, msgs: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut m = Vec::new();
    for (t, p) in msgs {
        sei_message(&mut m, *t, p);
    }
    sei_unit(ty, &m)
}

/// Charges SEI détaillées : `buffering_period` et `pic_timing` (HRD NAL de 24, 16 et 10 bits,
/// un CPB, `frame_field_info_present_flag`), `recovery_point`, `time_code` à deux horloges.
fn sei_payloads() -> Vec<(u32, Vec<u8>)> {
    let mut bp = BitWriter::new();
    bp.ue(0);
    bp.u(1, 1);
    bp.u(16, 3);
    bp.u(10, 4);
    bp.u(1, 0);
    bp.u(16, 5);
    for v in [9000, 100, 9001, 101] {
        bp.u(24, v);
    }
    let mut pt = BitWriter::new();
    pt.u(4, 0);
    pt.u(2, 1);
    pt.u(1, 0);
    pt.u(16, 1);
    pt.u(10, 2);
    let mut rp = BitWriter::new();
    rp.se(-2);
    rp.u(1, 1);
    rp.u(1, 0);
    let mut tc = BitWriter::new();
    tc.u(2, 2);
    for (i, full) in [true, false].into_iter().enumerate() {
        tc.u(1, 1);
        tc.u(1, 0);
        tc.u(5, 4);
        tc.u(1, u64::from(full));
        tc.u(1, 0);
        tc.u(1, 1);
        tc.u(9, 4 + i as u64);
        if full {
            tc.u(6, 3);
            tc.u(6, 2);
            tc.u(5, 1);
        } else {
            tc.u(1, 1);
            tc.u(6, 30);
            tc.u(1, 0);
        }
        tc.u(5, 8 * i as u64);
        if i == 1 {
            tc.u(8, 0xFB);
        }
    }
    let mut udu: Vec<u8> = (0..16).collect();
    udu.extend(b"synthetique");
    vec![
        (0, bp.finish()),
        (1, pt.finish()),
        (6, rp.finish()),
        (136, tc.finish()),
        (5, udu),
    ]
}

/// Flux synthétique de tranches : SPS 3840×2160 (trois ensembles de références, images à long
/// terme, VUI avec HRD), PPS (segments dépendants, `pic_output_flag`, bit supplémentaire,
/// pondération, listes modifiées, décalages de chrominance, déblocage, extension d'en-tête,
/// WPP), SEI préfixe détaillées, IDR en deux segments, SEI suffixe, puis tranches P et B.
#[allow(clippy::too_many_lines)]
fn synthetic_slices() -> Vec<u8> {
    let mut es = Vec::new();
    push(&mut es, &vps_bytes(&VpsB::basic()));
    let mut s = SpsB::uhd();
    s.st_rps = vec![
        RpsB::Explicit {
            neg: vec![(0, true), (1, true)],
            pos: vec![(0, true)],
        },
        RpsB::Explicit {
            neg: vec![(0, true)],
            pos: vec![],
        },
        RpsB::Explicit {
            neg: vec![(1, true)],
            pos: vec![(0, false)],
        },
    ];
    s.lt = Some(vec![(5, true), (9, false)]);
    s.ordering = vec![[6, 2, 5]];
    s.vui = Some(VuiB {
        frame_field: true,
        timing: Some(TimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrd: Some(HrdB {
                nal: true,
                lengths_minus1: [23, 15, 9],
                layers: vec![LayerB::default()],
                ..HrdB::default()
            }),
        }),
        ..VuiB::default()
    });
    push(&mut es, &sps_bytes(&s));
    let p = PpsB {
        dep: true,
        output: true,
        extra_bits: 1,
        ref_idx: [1, 1],
        wp: true,
        wbp: true,
        lists_mod: true,
        slice_chroma: true,
        deblock: Some((true, Some((0, 0)))),
        sshe: true,
        ecs: true,
        ..PpsB::basic()
    };
    push(&mut es, &pps_bytes(&p));
    push(&mut es, &sei(39, &sei_payloads()));
    // IDR : premier segment, puis segment dépendant.
    let mut idr = SliceB::idr();
    idr.reserved = vec![true];
    idr.cb_cr = [1, -1];
    idr.deblock = Some(Some((1, -1)));
    idr.entry_points = (7, vec![10, 20, 30]);
    idr.ext = vec![0x12];
    push(&mut es, &slice_bytes(&s, &p, &idr));
    let dep = SliceB {
        first: false,
        dependent: true,
        address: 600,
        entry_points: (4, vec![7]),
        ..SliceB::idr()
    };
    push(&mut es, &slice_bytes(&s, &p, &dep));
    let mut udu: Vec<u8> = (0..16).collect();
    udu.push(0x42);
    push(&mut es, &sei(40, &[(5, udu)]));
    // P : ensemble 1 du SPS, deux images à long terme, liste L0 modifiée, pondération.
    let mut pb = SliceB::trail(1);
    pb.rps_idx = 1;
    pb.lt = vec![
        LtB::Sps {
            idx: 0,
            msb: Some(1),
        },
        LtB::Pic {
            lsb: 3,
            used: true,
            msb: None,
        },
    ];
    pb.refs = Some([2, 0]);
    pb.list_entries = [Some(vec![2, 0, 1]), None];
    pb.collocated_ref_idx = 1;
    pb.weights = WeightsB {
        luma_denom: 6,
        chroma_delta: -1,
        lists: [
            vec![
                (Some((1, -2)), None),
                (None, Some([(1, 2), (-3, 4)])),
                (None, None),
            ],
            vec![],
        ],
    };
    pb.merge = 2;
    pb.cb_cr = [0, 1];
    push(&mut es, &slice_bytes(&s, &p, &pb));
    // B : ensemble propre à la tranche, liste L1 modifiée, pondération des deux listes.
    let mut bb = SliceB::trail(0);
    bb.poc_lsb = 2;
    bb.rps = Some(RpsB::Explicit {
        neg: vec![(1, true)],
        pos: vec![(1, true)],
    });
    bb.lt_counts = Some((0, 0));
    bb.refs = Some([1, 1]);
    bb.list_entries = [None, Some(vec![1, 0])];
    bb.mvd_l1_zero = true;
    bb.cabac_init = true;
    bb.collocated_l0 = false;
    bb.weights = WeightsB {
        luma_denom: 3,
        chroma_delta: 1,
        lists: [
            vec![(Some((0, 1)), None), (None, None)],
            vec![(None, Some([(2, -2), (0, 0)])), (Some((-1, 0)), None)],
        ],
    };
    bb.deblock = Some(None);
    push(&mut es, &slice_bytes(&s, &p, &bb));
    // P : ensemble prédit dans la tranche (delta_idx_minus1).
    let mut pp = SliceB::trail(1);
    pp.poc_lsb = 6;
    pp.rps = Some(RpsB::Predicted {
        delta_idx_minus1: 0,
        sign: false,
        abs_minus1: 0,
        flags: vec![(true, true), (false, true), (true, true)],
    });
    pp.pic_total = Some(2);
    pp.lt_counts = Some((0, 0));
    pp.list_entries = [Some(vec![1, 0]), None];
    push(&mut es, &slice_bytes(&s, &p, &pp));
    es
}

#[test]
fn synthetic_slices_and_sei_match_trace_headers() {
    let es = synthetic_slices();
    let tmp = Temp::new("synthetic-slices", "hevc", &es);
    let gaps: Vec<_> = GAPS.iter().chain(SLICE_GAPS).copied().collect();
    let unused = check_stream("tranches synthétiques", &tmp.0, &es, &gaps);
    // user_data_payload_byte sert ici aussi ; general_reserved_zero_35bits aussi (VPS, SPS).
    assert!(unused.is_empty(), "écarts admis inutiles : {unused:?}");
}
