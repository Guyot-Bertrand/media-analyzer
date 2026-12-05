//! Flux de conformité ITU-T (`corpus/public.toml`, `cargo xtask corpus fetch`) : toutes les
//! unités lues (SPS, PPS, AUD, en-têtes de tranche, SEI) égalent `trace_headers`, et aucun flux
//! ne produit de faute hors celles que le manifeste attend, justifiées par la norme.
//!
//! Parcours et jugement communs : `ma_testkit::{for_each_public_stream, judge}`.

mod oracle;

use ma_core::Codec;
use ma_testkit::{compare_trace_file, for_each_public_stream, judge, public_file, stream_gaps};
use ma_trace::covers;
use oracle::{GAPS, TITLES, read_stream};

#[covers("SYN.TREE.03")]
#[test]
fn conformance_streams_match_trace_headers() {
    let failures = for_each_public_stream(Codec::H264, true, |s| {
        let path = public_file(&s.name);
        let read = read_stream(&s.name, &std::fs::read(&path).unwrap());
        let report = compare_trace_file(&path, &read.trees, TITLES, &stream_gaps(GAPS, s));
        judge(GAPS, s, Some(report), &[]).failures(
            &s.name,
            &format!("{} tranches, {} SEI", read.slices, read.seis),
        )
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn conformance_streams_have_no_fault() {
    let failures = for_each_public_stream(Codec::H264, false, |s| {
        let read = read_stream(&s.name, &std::fs::read(public_file(&s.name)).unwrap());
        judge(GAPS, s, None, &read.faults).failures(&s.name, "")
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
