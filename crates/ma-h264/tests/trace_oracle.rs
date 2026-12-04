//! Égalité des arbres SPS, PPS et AUD avec `trace_headers` de `FFmpeg` sur le corpus.

use ma_bits::{TreeRecorder, UnitTree, rbsp};
use ma_h264::Context;
use ma_testkit::{TraceGap, annexb_units, compare_trace, corpus_file, ffmpeg_es, trace_headers};

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres.
const TITLES: &[(&str, &str)] = &[
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
];

/// Écarts admis, chacun avec sa raison.
const GAPS: &[TraceGap<'static>] = &[TraceGap {
    unit: "Sequence Parameter Set",
    name: "gaps_in_frame_num_*",
    reason: "FFmpeg nomme le champ gaps_in_frame_num_allowed_flag ; la norme (§7.3.2.1.1) dit \
             gaps_in_frame_num_value_allowed_flag, nom gardé chez nous",
}];

const STREAMS: [&str; 4] = [
    "es_h264",
    "h264_720p_high10",
    "h264_1080i_mbaff",
    "h264_1080p_crop_top",
];

#[test]
fn sps_pps_match_trace_headers_on_corpus() {
    let mut used = vec![false; GAPS.len()];
    for name in STREAMS {
        let path = corpus_file(name);
        let es = ffmpeg_es(&path);
        let mut ctx = Context::new();
        let mut ours = Vec::new();
        for (_, unit) in annexb_units(&es, true) {
            let ty = unit.first().map_or(0, |b| b & 0x1F);
            if !matches!(ty, 7..=9) {
                continue;
            }
            let r = rbsp(unit);
            let mut t = TreeRecorder::default();
            let p = ctx.parse(&r.data, true, &mut t);
            assert!(p.faults.is_empty(), "{name} : {:?}", p.faults);
            ours.push(UnitTree::from_parts(
                t,
                &p.faults,
                p.end,
                Some(&r),
                unit.len(),
            ));
        }
        let theirs: Vec<_> = trace_headers(&path)
            .into_iter()
            .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
            .collect();
        assert!(!ours.is_empty(), "{name} : aucune unité lue");
        let report = compare_trace(&ours, &theirs, TITLES, GAPS);
        assert!(
            report.mismatches.is_empty(),
            "{name} : {} écarts, dont {:#?}",
            report.mismatches.len(),
            &report.mismatches[..report.mismatches.len().min(20)]
        );
        for (i, u) in used.iter_mut().enumerate() {
            *u |= !report.unused_gaps.contains(&i);
        }
    }
    assert!(used.iter().all(|u| *u), "écart admis inutile : {used:?}");
}
