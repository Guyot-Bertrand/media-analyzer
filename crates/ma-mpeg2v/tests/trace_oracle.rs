//! Égalité des arbres avec `trace_headers` de `FFmpeg` : toutes les unités du corpus MPEG-2
//! (en-têtes de séquence et extensions, GOP, images et extensions de codage, tranches), puis un
//! flux synthétique qui exerce ce que le corpus n'a pas : matrices de quantification,
//! extension d'affichage, extension de matrices, signal composite, informations
//! supplémentaires d'image et de tranche, extension de tranche, données utilisateur, fin de
//! séquence, zéros de fin de flux.
//!
//! `trace_headers` ouvre une extension par le titre `Extension Data` (code et identifiant),
//! puis un sous-titre (`Sequence Extension`…) dont les positions continuent : `parse_trace`
//! rattache le sous-titre à l'unité (F15). La tranche commence par `slice_vertical_position`
//! sur l'octet de code, en position 0.

use std::path::Path;

use ma_bits::{TreeRecorder, UnitTree};
use ma_mpeg2v::{Context, Unit};
use ma_testkit::{TraceGap, annexb_units, compare_trace, corpus_file, ffmpeg_es, trace_headers};

#[allow(clippy::wildcard_imports)]
#[path = "../src/tests/build.rs"]
mod build;
use build::*;

/// Titres `trace_headers` → groupe racine de nos arbres.
const TITLES: &[(&str, &str)] = &[
    ("Sequence Header", "sequence_header"),
    ("Sequence Extension", "sequence_extension"),
    ("Sequence Display Extension", "sequence_display_extension"),
    ("Quant Matrix Extension", "quant_matrix_extension"),
    ("Picture Coding Extension", "picture_coding_extension"),
    ("Group of Pictures Header", "group_of_pictures_header"),
    ("Picture Header", "picture_header"),
    ("User Data", "user_data"),
    ("Slice Header", "slice"),
    ("Sequence End", "sequence_end"),
];

/// Écarts admis sur le corpus, chacun avec sa raison.
const GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "Group of Pictures Header",
        name: "time_code*",
        reason: "FFmpeg lit time_code d'un bloc de 25 bits (élément de la syntaxe, §6.2.2.6) ; \
                 nous le détaillons en groupe time_code (time_code_hours, _minutes, _seconds, \
                 _pictures, table 6-11) pour l'affichage et les contrôles",
    },
    TraceGap {
        unit: "Group of Pictures Header",
        name: "drop_frame_flag",
        reason: "champ du time_code détaillé (table 6-11), absent chez FFmpeg",
    },
    TraceGap {
        unit: "Group of Pictures Header",
        name: "marker_bit",
        reason: "marker_bit du time_code détaillé (table 6-11), absent chez FFmpeg",
    },
];

/// Écarts admis sur le flux synthétique (en plus de `GAPS`).
const SYNTHETIC_GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "Quant Matrix Extension",
        name: "intra_quantiser_matrix*",
        reason: "FFmpeg 6.1 nomme la matrice chroma_intra_quantiser_matrix (§6.2.3.2) \
                 intra_quantiser_matrix[i], comme la matrice intra : les deux sont sautées dans \
                 cette extension (la matrice intra est comparée dans l'en-tête de séquence)",
    },
    TraceGap {
        unit: "Quant Matrix Extension",
        name: "chroma_intra_quantiser_matrix*",
        reason: "nom de la norme (§6.2.3.2), que FFmpeg 6.1 écrit intra_quantiser_matrix",
    },
    TraceGap {
        unit: "User Data",
        name: "user_data*",
        reason: "FFmpeg détaille chaque octet user_data[i] ; chez nous, les structures \
                 reconnues (« DTG1 », « GA94 ») puis une feuille opaque",
    },
    TraceGap {
        unit: "User Data",
        name: "user_identifier",
        reason: "structure ATSC/DVB détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "user_data_type_code",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "process_*",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "additional_data_flag",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "cc_count",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "em_data",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "marker_bits*",
        reason: "structure ATSC A/53 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "cc_valid*",
        reason: "structure CTA-708 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "cc_type*",
        reason: "structure CTA-708 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "cc_data_*",
        reason: "structure CTA-708 détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "zero_bit",
        reason: "structure AFD (ETSI TS 101 154) détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "active_format*",
        reason: "structure AFD (ETSI TS 101 154) détaillée chez nous seulement",
    },
    TraceGap {
        unit: "User Data",
        name: "reserved",
        reason: "structure AFD (ETSI TS 101 154) détaillée chez nous seulement",
    },
];

/// Compare toutes les unités de `es` (flux MPEG-2 de `path`) à `trace_headers` ; rend les
/// indices des écarts admis inutilisés et les groupes racines lus.
fn check_stream(
    name: &str,
    path: &Path,
    es: &[u8],
    gaps: &[TraceGap<'_>],
) -> (Vec<usize>, Vec<&'static str>) {
    let mut ctx = Context::new();
    let mut ours = Vec::new();
    let mut roots = Vec::new();
    for (_, unit) in annexb_units(es, false) {
        let mut t = TreeRecorder::default();
        let p = ctx.parse(unit, true, &mut t);
        assert!(
            p.faults.is_empty(),
            "{name} : {:x?} : {:?}",
            &unit[..unit.len().min(16)],
            p.faults
        );
        assert!(
            !matches!(p.unit, Unit::Other | Unit::OtherExtension { .. }),
            "{name} : {:?}",
            p.unit
        );
        let tree = UnitTree::from_parts(t, &p.faults, p.end, None, unit.len());
        assert_eq!(tree.leaf_bits(), 8 * unit.len() as u64, "{name}");
        let root = tree.nodes[0].name;
        if !roots.contains(&root) {
            roots.push(root);
        }
        ours.push(tree);
    }
    let theirs: Vec<_> = trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
        .collect();
    let report = compare_trace(&ours, &theirs, TITLES, gaps);
    assert!(
        report.mismatches.is_empty(),
        "{name} ({} unités) : {} écarts, dont {:#?}",
        ours.len(),
        report.mismatches.len(),
        &report.mismatches[..report.mismatches.len().min(20)]
    );
    (report.unused_gaps, roots)
}

#[ma_trace::covers("SYN.TREE.04")]
#[test]
fn headers_match_trace_headers_on_corpus() {
    let mut used = vec![false; GAPS.len()];
    for name in ["es_mpeg2", "mpeg2_576i_closed"] {
        let path = corpus_file(name);
        let (unused, roots) = check_stream(name, &path, &ffmpeg_es(&path), GAPS);
        for (i, u) in used.iter_mut().enumerate() {
            *u |= !unused.contains(&i);
        }
        for root in [
            "sequence_header",
            "sequence_extension",
            "group_of_pictures_header",
            "picture_header",
            "picture_coding_extension",
            "slice",
        ] {
            assert!(roots.contains(&root), "{name} : {root} absent");
        }
    }
    assert!(used.iter().all(|u| *u), "écart admis inutile : {used:?}");
}

/// Fichier temporaire propre au test, effacé à la fin.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new(tag: &str, bytes: &[u8]) -> Temp {
        let path = std::env::temp_dir().join(format!("ma-mpeg2v-{tag}-{}.m2v", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Flux synthétique : séquence 352×288 4:2:0 à matrices, extensions, deux images (I, B) aux
/// extensions variées, données utilisateur, fin de séquence, zéros de fin de flux.
fn synthetic() -> Vec<u8> {
    let mut es = Vec::new();
    push(
        &mut es,
        &seq_bytes(&SeqB {
            h: 352,
            v: 288,
            bit_rate: 2500,
            intra: Some(matrix(8)),
            non_intra: Some(matrix(16)),
            ..SeqB::sd()
        }),
    );
    push(&mut es, &seq_ext_bytes(&SeqExtB::mp_ml()));
    push(
        &mut es,
        &display_bytes(&DisplayB {
            format: 1,
            colour: Some([5, 5, 6]),
            w: 352,
            h: 288,
            marker: true,
        }),
    );
    push(
        &mut es,
        &user_data_bytes(b"GA94\x03\x42\xFF\xFC\x80\x80\xFF"),
    );
    push(
        &mut es,
        &gop_bytes(&GopB {
            drop: true,
            ..GopB::ten()
        }),
    );
    push(
        &mut es,
        &pic_bytes(&PicB {
            extra: vec![0x12, 0x34],
            ..PicB::of(1, 1)
        }),
    );
    push(
        &mut es,
        &pce_bytes(&PceB {
            composite: Some((true, 3, true, 64, 128)),
            ..PceB::frame()
        }),
    );
    push(
        &mut es,
        &quant_bytes(&[Some(matrix(10)), None, Some(matrix(40)), Some(matrix(50))]),
    );
    push(&mut es, &user_data_bytes(b"DTG1\x41\xFA"));
    for row in 1..=18 {
        let s = SliceB {
            slice_ext: (row == 2 || row == 3).then_some((row == 2, true, 5)),
            extra: if row == 3 {
                vec![0xEE, 0x01]
            } else {
                Vec::new()
            },
            ..SliceB::row(row)
        };
        push(&mut es, &slice_bytes(&s));
    }
    push(
        &mut es,
        &pic_bytes(&PicB {
            fwd: (true, 2),
            bwd: (false, 3),
            ..PicB::of(0, 3)
        }),
    );
    push(
        &mut es,
        &pce_bytes(&PceB {
            f: [[2, 3], [4, 5]],
            ..PceB::frame()
        }),
    );
    for row in 1..=18 {
        push(&mut es, &slice_bytes(&SliceB::row(row)));
    }
    push(&mut es, &[0xB7]);
    // Zéros de fin de flux, après la dernière unité : ils lui appartiennent.
    es.extend([0, 0, 0]);
    es
}

#[ma_trace::covers("SYN.TREE.04")]
#[test]
fn synthetic_headers_match_trace_headers() {
    let es = synthetic();
    let tmp = Temp::new("synthetic", &es);
    let gaps: Vec<_> = GAPS.iter().chain(SYNTHETIC_GAPS).copied().collect();
    let (unused, roots) = check_stream("synthétique", &tmp.0, &es, &gaps);
    for root in [
        "sequence_display_extension",
        "quant_matrix_extension",
        "user_data",
        "sequence_end",
    ] {
        assert!(roots.contains(&root), "{root} absent");
    }
    assert!(unused.is_empty(), "écarts admis inutiles : {unused:?}");
    // La dernière unité va jusqu'à la fin des données, zéros compris (comme trace_headers).
    let units = annexb_units(&es, false);
    assert_eq!(units.last().unwrap().1, [0xB7, 0, 0, 0]);
}
