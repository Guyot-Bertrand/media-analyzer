//! Égalité des arbres avec `trace_headers` de `FFmpeg` : VPS, SPS, PPS et AUD du corpus, puis
//! un flux synthétique qui exerce ce que le corpus (x265) n'a pas : VUI et HRD, listes de mise
//! à l'échelle, PCM, ensembles de références prédits, images à long terme, tiles, extensions
//! de plage, sous-couches.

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

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres.
const TITLES: &[(&str, &str)] = &[
    ("Video Parameter Set", "nal_unit"),
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
];

/// Écarts admis sur le corpus, chacun avec sa raison.
const GAPS: &[TraceGap<'static>] = &[TraceGap {
    unit: "*",
    name: "general_reserved_zero_35bits",
    reason: "FFmpeg lit le champ en deux morceaux de 24 et 11 bits du même nom ; la norme \
             (§7.3.3) en fait un seul élément u(35), gardé tel quel chez nous",
}];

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

/// Compare les VPS, SPS, PPS et AUD de `es` (flux Annex B de `path`) à `trace_headers` ;
/// rend le rapport.
fn check_stream(name: &str, path: &Path, es: &[u8], gaps: &[TraceGap<'_>]) -> Vec<usize> {
    let mut ctx = Context::new();
    let mut ours = Vec::new();
    let mut sets = 0;
    for (_, unit) in annexb_units(es, true) {
        let ty = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
        if !matches!(ty, 32..=35) {
            continue;
        }
        let r = rbsp(unit);
        let mut t = TreeRecorder::default();
        let p = ctx.parse(&r.data, true, &mut t);
        assert!(p.faults.is_empty(), "{name} : {:?}", p.faults);
        assert!(
            !matches!(p.unit, Unit::Other | Unit::Unreadable),
            "{name} : {:?}",
            p.unit
        );
        if matches!(p.unit, Unit::Sps { .. }) {
            sets += 1;
        }
        let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), unit.len());
        assert_eq!(tree.leaf_bits(), 8 * r.data.len() as u64, "{name}");
        ours.push(tree);
    }
    assert!(sets > 0, "{name} : aucun SPS lu");
    let theirs: Vec<_> = trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
        .collect();
    let report = compare_trace(&ours, &theirs, TITLES, gaps);
    assert!(
        report.mismatches.is_empty(),
        "{name} : {} écarts, dont {:#?}",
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
fn vps_sps_pps_match_trace_headers_on_corpus() {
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
    assert!(unused.is_empty(), "écarts admis inutiles : {unused:?}");
}
