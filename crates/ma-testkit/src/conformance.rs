//! Tests de conformité sur le corpus public (`corpus/public.toml`), communs à `ma-h264` et
//! `ma-h265` : parcours parallèle des flux, écarts admis d'un flux, jugement des écarts face à
//! `trace_headers` et des fautes relevées. Les crates ne gardent que la lecture propre au codec.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use ma_bits::UnitTree;
use ma_core::Codec;

use crate::{PublicStream, TraceGap, TraceReport, compare_trace, public_file, public_streams};

/// Faute relevée dans une unité d'un flux : rang de l'unité, type de NAL, règle, bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitFault {
    pub unit: usize,
    pub nal_unit_type: u8,
    pub id: &'static str,
    pub bit: u64,
}

/// Applique `f` à chaque flux `codec` du manifeste (seulement à ceux que `trace_headers` sait
/// lire si `traced_only`), en parallèle ; rend les échecs, dans l'ordre du manifeste.
///
/// # Panics
/// Si le manifeste n'a aucun flux de ce codec, ou si un flux est absent du cache (« corpus
/// public absent : lancer cargo xtask corpus fetch ») : tous les chemins sont résolus avant la
/// première lecture.
pub fn for_each_public_stream(
    codec: Codec,
    traced_only: bool,
    f: impl Fn(&PublicStream) -> Vec<String> + Sync,
) -> Vec<String> {
    let streams: Vec<PublicStream> = public_streams(codec)
        .into_iter()
        .filter(|s| s.trace || !traced_only)
        .collect();
    assert!(
        !streams.is_empty(),
        "aucun flux {codec:?} dans corpus/public.toml"
    );
    for s in &streams {
        let _ = public_file(&s.name);
    }
    run_parallel(&streams, f)
}

/// `f` sur chaque élément de `items`, en parallèle ; résultats concaténés dans l'ordre d'`items`.
fn run_parallel<T: Sync>(items: &[T], f: impl Fn(&T) -> Vec<String> + Sync) -> Vec<String> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, Vec<String>)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    std::thread::scope(|sc| {
        for _ in 0..workers.min(items.len()) {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    out.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().flat_map(|(_, r)| r).collect()
}

/// Écarts admis sur le flux `s` : ceux de la crate (`crate_gaps`) puis ses `trace_gap`.
#[must_use]
pub fn stream_gaps<'a>(crate_gaps: &[TraceGap<'a>], s: &'a PublicStream) -> Vec<TraceGap<'a>> {
    crate_gaps
        .iter()
        .copied()
        .chain(
            s.trace_gaps
                .iter()
                .map(|(unit, name, reason)| TraceGap { unit, name, reason }),
        )
        .collect()
}

/// Jugement d'un flux de conformité.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// Écarts face à `trace_headers` hors écarts admis.
    pub mismatches: Vec<String>,
    /// `trace_gap` du flux qui n'ont servi à rien (ceux de la crate sont jugés par
    /// `trace_oracle`, sur tout son corpus).
    pub unused_stream_gaps: Vec<(String, String, String)>,
    /// Fautes hors `expected_fault`.
    pub unexpected_faults: Vec<UnitFault>,
    /// `expected_fault` qu'aucune faute n'a produite.
    pub missing_faults: Vec<String>,
}

impl Verdict {
    /// Échecs en clair, préfixés du nom du flux ; `detail` (comptes d'unités…) accompagne les
    /// écarts. Au plus 10 écarts et 10 fautes détaillés.
    #[must_use]
    pub fn failures(&self, name: &str, detail: &str) -> Vec<String> {
        let mut out = Vec::new();
        if !self.mismatches.is_empty() {
            out.push(format!(
                "{name} ({detail}) : {} écarts, dont {:#?}",
                self.mismatches.len(),
                &self.mismatches[..self.mismatches.len().min(10)]
            ));
        }
        out.extend(
            self.unused_stream_gaps
                .iter()
                .map(|g| format!("{name} : trace_gap inutile {g:?}")),
        );
        out.extend(
            self.unexpected_faults
                .iter()
                .take(10)
                .map(|f| format!("{name} : faute {f:?}")),
        );
        out.extend(
            self.missing_faults
                .iter()
                .map(|id| format!("{name} : faute attendue {id} absente")),
        );
        out
    }
}

/// Juge le flux `s` : `report` (comparaison faite avec [`stream_gaps`]`(crate_gaps, s)`, ou
/// `None` si elle n'a pas été faite) et les fautes relevées `faults`.
#[must_use]
pub fn judge(
    crate_gaps: &[TraceGap<'_>],
    s: &PublicStream,
    report: Option<TraceReport>,
    faults: &[UnitFault],
) -> Verdict {
    let mut v = Verdict::default();
    if let Some(report) = report {
        v.mismatches = report.mismatches;
        v.unused_stream_gaps = report
            .unused_gaps
            .into_iter()
            .filter_map(|i| i.checked_sub(crate_gaps.len()))
            .filter_map(|i| s.trace_gaps.get(i).cloned())
            .collect();
    }
    v.unexpected_faults = faults
        .iter()
        .filter(|f| !s.expected_faults.iter().any(|(id, _)| id == f.id))
        .cloned()
        .collect();
    v.missing_faults = s
        .expected_faults
        .iter()
        .filter(|(id, _)| !faults.iter().any(|f| f.id == id))
        .map(|(id, _)| id.clone())
        .collect();
    v
}

/// Compare `trees` aux unités de `trace_headers` sur `path` dont le titre figure dans `titles`
/// (hors extradata) ; voir [`compare_trace`].
#[must_use]
pub fn compare_trace_file(
    path: &Path,
    trees: &[UnitTree],
    titles: &[(&str, &str)],
    gaps: &[TraceGap<'_>],
) -> TraceReport {
    let theirs: Vec<_> = crate::trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && titles.iter().any(|(t, _)| *t == u.title))
        .collect();
    compare_trace(trees, &theirs, titles, gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> PublicStream {
        PublicStream {
            name: "X".into(),
            codec: Codec::Hevc,
            covers: vec!["poc".into()],
            trace: true,
            trace_gaps: vec![
                ("*".into(), "a*".into(), "r1".into()),
                ("SPS".into(), "b".into(), "r2".into()),
            ],
            expected_faults: vec![("syn-x".into(), "r3".into()), ("syn-y".into(), "r4".into())],
        }
    }

    const CRATE: &[TraceGap<'static>] = &[TraceGap {
        unit: "*",
        name: "c",
        reason: "r0",
    }];

    fn fault(id: &'static str) -> UnitFault {
        UnitFault {
            unit: 3,
            nal_unit_type: 34,
            id,
            bit: 17,
        }
    }

    #[test]
    fn stream_gaps_puts_the_crate_first() {
        let s = stream();
        let g = stream_gaps(CRATE, &s);
        assert_eq!(g.len(), 3);
        assert_eq!(g[0], CRATE[0]);
        assert_eq!((g[1].unit, g[1].name, g[1].reason), ("*", "a*", "r1"));
        assert_eq!(g[2].name, "b");
    }

    #[test]
    fn judge_sorts_gaps_and_faults() {
        let s = stream();
        // Écart de la crate (0) inutilisé : ignoré ici ; écart de flux 2 (« b ») inutilisé.
        let report = TraceReport {
            mismatches: vec!["m1".into()],
            unused_gaps: vec![0, 2],
        };
        let faults = [fault("syn-x"), fault("syn-z"), fault("syn-x")];
        let v = judge(CRATE, &s, Some(report), &faults);
        assert_eq!(v.mismatches, ["m1"]);
        assert_eq!(
            v.unused_stream_gaps,
            [("SPS".to_owned(), "b".to_owned(), "r2".to_owned())]
        );
        assert_eq!(v.unexpected_faults, [fault("syn-z")]);
        assert_eq!(v.missing_faults, ["syn-y"]);
        let all = v.failures("X", "2 tranches").join("\n");
        for want in [
            "X (2 tranches) : 1 écarts",
            "X : trace_gap inutile",
            "X : faute UnitFault",
            "syn-z",
            "X : faute attendue syn-y absente",
        ] {
            assert!(all.contains(want), "{want} absent de {all}");
        }
        // Sans comparaison : seules les fautes sont jugées.
        let v = judge(CRATE, &s, None, &[fault("syn-x"), fault("syn-y")]);
        assert_eq!(v, Verdict::default());
        assert_eq!(v.failures("X", ""), Vec::<String>::new());
    }

    #[test]
    fn run_parallel_keeps_the_order() {
        let items: Vec<u32> = (0..50).collect();
        let out = run_parallel(&items, |i| vec![i.to_string(); usize::from(*i % 3 == 0)]);
        let want: Vec<String> = (0..50)
            .filter(|i| i % 3 == 0)
            .map(|i| i.to_string())
            .collect();
        assert_eq!(out, want);
        assert_eq!(
            run_parallel(&Vec::<u32>::new(), |_| vec!["x".into()]),
            Vec::<String>::new()
        );
    }

    #[test]
    #[should_panic(expected = "aucun flux Mpeg2 dans corpus/public.toml")]
    fn for_each_public_stream_needs_streams() {
        let _ = for_each_public_stream(Codec::Mpeg2, false, |_| Vec::new());
    }
}
