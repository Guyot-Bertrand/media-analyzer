//! Égalité des arbres avec `trace_headers` de `FFmpeg` sur le corpus : SPS, PPS, AUD, en-têtes
//! de tranche et SEI.
//!
//! `trace_headers` ouvre une unité par message SEI, titrée d'après sa charge (« User Data
//! Unregistered », « Picture Timing »…) ; l'unité NAL porte l'en-tête de NAL et celui du 1er
//! message, chaque sous-unité sa charge puis l'en-tête du message suivant (ou les bits de fin).
//! Nos arbres SEI sont découpés de même aux groupes de charge avant la comparaison.

use ma_bits::{TreeRecorder, UnitTree, rbsp};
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

#[test]
fn slices_match_trace_headers_on_corpus() {
    let mut used = vec![false; GAPS.len()];
    for name in STREAMS {
        let path = corpus_file(name);
        let es = ffmpeg_es(&path);
        let mut ctx = Context::new();
        let mut ours = Vec::new();
        let (mut slices, mut seis) = (0, 0);
        for (_, unit) in annexb_units(&es, true) {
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
        let theirs: Vec<_> = trace_headers(&path)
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
        for (i, u) in used.iter_mut().enumerate() {
            *u |= !report.unused_gaps.contains(&i);
        }
    }
    assert!(used.iter().all(|u| *u), "écart admis inutile : {used:?}");
}
