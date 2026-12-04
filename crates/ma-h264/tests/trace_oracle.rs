//! Égalité des arbres avec `trace_headers` de `FFmpeg` sur le corpus : SPS, PPS, AUD, en-têtes
//! de tranche et SEI.
//!
//! Machinerie commune (titres, écarts admis, découpe des SEI) : `oracle/mod.rs`.

mod oracle;

use ma_bits::{BitWriter, escape};
use ma_testkit::{corpus_file, ffmpeg_es};
use oracle::{GAPS, check_stream};

const STREAMS: [&str; 4] = [
    "es_h264",
    "h264_720p_high10",
    "h264_1080i_mbaff",
    "h264_1080p_crop_top",
];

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
