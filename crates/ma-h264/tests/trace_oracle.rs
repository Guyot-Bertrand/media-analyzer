//! Égalité des arbres avec `trace_headers` de `FFmpeg` sur le corpus : SPS, PPS, AUD, en-têtes
//! de tranche et SEI.
//!
//! `trace_headers` ouvre une unité par message SEI, titrée d'après sa charge (« User Data
//! Unregistered », « Picture Timing »…) ; l'unité NAL porte l'en-tête de NAL et celui du 1er
//! message, chaque sous-unité sa charge puis l'en-tête du message suivant (ou les bits de fin).
//! Nos arbres SEI sont découpés de même aux groupes de charge avant la comparaison.

use std::path::Path;

use ma_bits::{BitWriter, TreeRecorder, UnitTree, escape, rbsp};
use ma_h264::{Context, Unit};
use ma_testkit::{TraceGap, annexb_units, compare_trace, corpus_file, ffmpeg_es, trace_headers};

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres (ou de nos
/// morceaux d'arbre SEI).
const TITLES: &[(&str, &str)] = &[
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
    ("Slice Header", "nal_unit"),
    ("Supplemental Enhancement Information", "nal_unit"),
    ("Buffering Period", "buffering_period"),
    ("Picture Timing", "pic_timing"),
    ("Registered User Data", "user_data_registered_itu_t_t35"),
    ("User Data Unregistered", "user_data_unregistered"),
    ("Recovery Point", "recovery_point"),
];

/// Groupes de charge SEI où commence une sous-unité de `trace_headers`.
const PAYLOADS: [&str; 5] = [
    "buffering_period",
    "pic_timing",
    "user_data_registered_itu_t_t35",
    "user_data_unregistered",
    "recovery_point",
];

/// Écarts admis, chacun avec sa raison.
const GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "Sequence Parameter Set",
        name: "gaps_in_frame_num_*",
        reason: "FFmpeg nomme le champ gaps_in_frame_num_allowed_flag ; la norme (§7.3.2.1.1) dit \
                 gaps_in_frame_num_value_allowed_flag, nom gardé chez nous",
    },
    TraceGap {
        unit: "User Data Unregistered",
        name: "user_data_payload_byte*",
        reason: "FFmpeg détaille chaque octet de user_data_payload_byte ; chez nous, une feuille \
                 opaque (charge libre de l'encodeur)",
    },
];

const STREAMS: [&str; 4] = [
    "es_h264",
    "h264_720p_high10",
    "h264_1080i_mbaff",
    "h264_1080p_crop_top",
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

/// Compare toutes les unités 1, 5 à 9 de `es` (flux Annex B de `path`) à `trace_headers` ;
/// rend les indices des écarts admis inutilisés.
fn check_stream(name: &str, path: &Path, es: &[u8]) -> Vec<usize> {
    let mut ctx = Context::new();
    let mut ours = Vec::new();
    let (mut slices, mut seis) = (0, 0);
    for (_, unit) in annexb_units(es, true) {
        let ty = unit.first().map_or(0, |b| b & 0x1F);
        if !matches!(ty, 1 | 5..=9) {
            continue;
        }
        let r = rbsp(unit);
        let mut t = TreeRecorder::default();
        let p = ctx.parse(&r.data, true, &mut t);
        assert!(p.faults.is_empty(), "{name} : {:?}", p.faults);
        let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), unit.len());
        assert_eq!(tree.leaf_bits(), 8 * r.data.len() as u64, "{name}");
        match p.unit {
            // D10 : les SEI qui dépendent du SPS sont lues avec celui de la tranche.
            Unit::Sps { id } => ctx.set_sei_sps(Some(id)),
            Unit::Slice(_) => slices += 1,
            Unit::Sei(_) => seis += 1,
            _ => {}
        }
        if ty == 6 {
            ours.extend(split_sei(&tree));
        } else {
            ours.push(tree);
        }
    }
    assert!(slices > 0, "{name} : aucune tranche lue");
    let theirs: Vec<_> = trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
        .collect();
    let report = compare_trace(&ours, &theirs, TITLES, GAPS);
    assert!(
        report.mismatches.is_empty(),
        "{name} ({slices} tranches, {seis} SEI) : {} écarts, dont {:#?}",
        report.mismatches.len(),
        &report.mismatches[..report.mismatches.len().min(20)]
    );
    report.unused_gaps
}

#[test]
fn slices_match_trace_headers_on_corpus() {
    let mut used = vec![false; GAPS.len()];
    for name in STREAMS {
        let path = corpus_file(name);
        let unused = check_stream(name, &path, &ffmpeg_es(&path));
        for (i, u) in used.iter_mut().enumerate() {
            *u |= !unused.contains(&i);
        }
    }
    assert!(used.iter().all(|u| *u), "écart admis inutile : {used:?}");
}

/// NAL `header` puis `w` (avec `rbsp_trailing_bits`), échappée, derrière `00 00 00 01`.
fn nal(out: &mut Vec<u8>, header: u8, w: BitWriter) {
    out.extend([0, 0, 0, 1, header]);
    out.extend(escape(&w.finish()));
}

/// Flux synthétique : SPS Baseline 16×16 avec VUI sans HRD et `pic_struct_present_flag`, PPS,
/// SEI `pic_timing` (`pic_struct` 0, un horodatage complet, `time_offset` sur 24 bits déduits,
/// §E.2.2), tranche IDR.
fn pic_timing_without_hrd() -> Vec<u8> {
    let mut es = Vec::new();
    let mut w = BitWriter::new();
    w.u(8, 66);
    w.u(8, 0);
    w.u(8, 30);
    for v in [0, 0, 2, 1] {
        w.ue(v);
    }
    w.u(1, 0);
    w.ue(0);
    w.ue(0);
    // frame_mbs_only, direct_8x8, frame_cropping, vui_parameters_present.
    for b in [1, 1, 0, 1] {
        w.u(1, b);
    }
    // VUI : sept drapeaux à 0, pic_struct_present_flag, bitstream_restriction_flag.
    for b in [0, 0, 0, 0, 0, 0, 0, 1, 0] {
        w.u(1, b);
    }
    nal(&mut es, 0x67, w);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(1, 0);
    w.u(1, 0);
    for _ in 0..3 {
        w.ue(0);
    }
    w.u(1, 0);
    w.u(2, 0);
    for _ in 0..3 {
        w.se(0);
    }
    w.u(3, 0);
    nal(&mut es, 0x68, w);
    let mut p = BitWriter::new();
    p.u(4, 0);
    p.u(1, 1);
    p.u(2, 0);
    p.u(1, 0);
    p.u(5, 0);
    p.u(1, 1);
    p.u(1, 0);
    p.u(1, 0);
    p.u(8, 12);
    p.u(6, 30);
    p.u(6, 20);
    p.u(5, 10);
    p.u(24, 0x12_3456);
    let payload = p.finish();
    es.extend([0, 0, 0, 1, 0x06, 1, u8::try_from(payload.len()).unwrap()]);
    es.extend(escape(&payload));
    es.push(0x80);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(7);
    w.ue(0);
    w.u(4, 0);
    w.ue(0);
    w.ue(0);
    w.u(1, 0);
    w.u(1, 0);
    w.se(0);
    w.u(16, 0xA5A5);
    nal(&mut es, 0x65, w);
    es
}

#[test]
fn pic_timing_without_hrd_matches_trace_headers() {
    let es = pic_timing_without_hrd();
    let path = std::env::temp_dir().join(format!("ma-h264-pic-timing-{}.h264", std::process::id()));
    std::fs::write(&path, &es).unwrap();
    check_stream("pic_timing sans HRD", &path, &es);
    let _ = std::fs::remove_file(&path);
}
