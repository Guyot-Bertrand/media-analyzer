//! Flux de conformité ITU-T (`corpus/public.toml`, `cargo xtask corpus fetch`) : toutes les
//! unités lues (VPS, SPS, PPS, AUD, en-têtes de segment de tranche, SEI) égalent `trace_headers`, et aucun flux
//! ne produit de faute hors celles que le manifeste attend, justifiées par la norme.

mod oracle;

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ma_core::Codec;
use ma_testkit::{PublicStream, TraceGap, public_file, public_streams};
use ma_trace::covers;
use oracle::{GAPS, compare, read_stream};

/// Applique `f` à chaque flux HEVC du manifeste, en parallèle ; rend les échecs, dans l'ordre
/// du manifeste.
fn each_stream(f: impl Fn(&PublicStream) -> Vec<String> + Sync) -> Vec<String> {
    let streams = public_streams(Codec::Hevc);
    assert!(
        !streams.is_empty(),
        "aucun flux HEVC dans corpus/public.toml"
    );
    // Chemins d'abord : un flux absent fait échouer le test avec la consigne de téléchargement.
    for s in &streams {
        let _ = public_file(&s.name);
    }
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, Vec<String>)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::thread::scope(|sc| {
        for _ in 0..workers.min(streams.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(s) = streams.get(i) else { break };
                    let r = f(s);
                    out.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().flat_map(|(_, r)| r).collect()
}

#[covers("SYN.TREE.03")]
#[test]
fn conformance_streams_match_trace_headers() {
    let failures = each_stream(|s| {
        let path = public_file(&s.name);
        let es = std::fs::read(&path).unwrap();
        let read = read_stream(&s.name, &es);
        let gaps: Vec<TraceGap<'_>> = GAPS
            .iter()
            .copied()
            .chain(
                s.trace_gaps
                    .iter()
                    .map(|(unit, name, reason)| TraceGap { unit, name, reason }),
            )
            .collect();
        let report = compare(&path, &read.trees, &gaps);
        let mut out = Vec::new();
        if !report.mismatches.is_empty() {
            out.push(format!(
                "{} ({} tranches, {} unités SEI) : {} écarts, dont {:#?}",
                s.name,
                read.slices,
                read.sei_units,
                report.mismatches.len(),
                &report.mismatches[..report.mismatches.len().min(10)]
            ));
        }
        // Les écarts de la crate sont vérifiés par `trace_oracle` ; ceux du flux doivent servir.
        for i in report.unused_gaps.into_iter().filter(|&i| i >= GAPS.len()) {
            out.push(format!(
                "{} : trace_gap inutile {:?}",
                s.name,
                s.trace_gaps[i - GAPS.len()]
            ));
        }
        out
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn conformance_streams_have_no_fault() {
    let failures = each_stream(|s| {
        let es = std::fs::read(public_file(&s.name)).unwrap();
        let read = read_stream(&s.name, &es);
        let mut out: Vec<String> = read
            .faults
            .iter()
            .filter(|f| !s.expected_faults.iter().any(|(id, _)| id == f.id))
            .take(10)
            .map(|f| format!("{} : faute {f:?}", s.name))
            .collect();
        for (id, _) in &s.expected_faults {
            if !read.faults.iter().any(|f| f.id == id) {
                out.push(format!("{} : faute attendue {id} absente", s.name));
            }
        }
        out
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
