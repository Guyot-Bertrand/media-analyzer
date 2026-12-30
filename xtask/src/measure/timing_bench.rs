//! Banc de PERF.TIMING.01 (M8f, Tâche 17) et de PERF.LOST.01 (M8f-bis, Tâche 12). Passe des buffers et TR 101 290
//! du TS long : banc du moteur ([`run`]) ; redessin d'une fenêtre : banc de la fenêtre (`mpts_long:timing-window`).
//! L'indexation se compare à celle d'une version de référence : [`REFERENCE`] donne le chemin de son `index_bench` ;
//! sans lui, le critère manque, et l'exigence n'est pas tenue. C'est la version d'avant l'étape mesurée : 7b1e0ce9
//! pour M8f-bis, 4ccc8386 pour M8f. Pour la construire :
//!
//! ```text
//! git worktree add --detach <dossier> 7b1e0ce9
//! (cd <dossier> && cargo build --release -p ma-ts --example index_bench --target-dir <cible>)
//! MA_MEASURE_INDEX_REF=<cible>/release/examples/index_bench cargo xtask measure
//! ```

use super::{ENGINE_RUNS, Gate, RAW, TARGET, Value, load_1min, median, round3, run_bench};
use std::path::Path;

const PASSES: &str = "engine:timing:mpts_long";
const INDEX: &str = "engine:index:mpts_long";
/// Tours alternés de l'indexation : l'écart cherché est de 2 %.
const INDEX_ROUNDS: usize = 14;
/// `index_bench` de la version de référence.
const REFERENCE: &str = "MA_MEASURE_INDEX_REF";
const WINDOW: &str = "mpts_long:timing-window";

/// Critères de `req` lus dans le banc du moteur (vide : aucun).
pub(super) fn engine_values(req: &str) -> Vec<Value> {
    let index = || {
        Value::new(
            INDEX,
            "ratio",
            "mpts_long : indexation, durée contre celle de la version de référence",
            "",
            Some(1.02),
        )
        .count("runs", INDEX_ROUNDS as u64)
        .engine()
    };
    if req == "PERF.LOST.01" {
        return vec![index()];
    }
    if req != "PERF.TIMING.01" {
        return Vec::new();
    }
    // Au moins la moitié du débit : au plus deux fois la durée, sur les mêmes octets.
    let name = "mpts_long : durée par octet, buffers / TR 101 290";
    vec![
        Value::new(PASSES, "ratio", name, "", Some(2.0))
            .count("runs", ENGINE_RUNS as u64)
            .engine(),
        index(),
    ]
}

/// Tous les critères de `req`.
pub(super) fn values(req: &str) -> Vec<Value> {
    /// Tout le fichier était analysé : rien d'autre ne tourne, et les graphes sont complets.
    const DONE: &[Gate] = &[Gate::AtLeast("complete", 1.0)];
    let mut out = engine_values(req);
    if req == "PERF.TIMING.01" {
        out.extend([
            Value::new(
                WINDOW,
                "redraw.p95",
                "mpts_long : graphes redessinés dans la nouvelle fenêtre, p95",
                "ms",
                Some(100.0),
            )
            .count("redraw.n", 40)
            .gates(DONE),
            // Repos de 80 ms compris (la fenêtre se lit quand elle ne change plus), dessin non compris.
            Value::new(
                WINDOW,
                "detail.p95",
                "mpts_long : détail de la fenêtre relu, p95",
                "ms",
                None,
            )
            .count("detail.n", 40)
            .gates(DONE),
        ]);
    }
    out
}

/// Débit (Mio/s) de la passe `kind` d'une sortie de `session_bench --timing`, si elle est allée au bout.
fn rate(run: &serde_json::Value, kind: &str) -> Option<f64> {
    let passes = run.get("passes")?.as_array()?;
    let pass = passes.iter().find(|p| p["kind"] == kind)?;
    pass.get("ms")?.as_f64()?;
    pass["mib_per_s"].as_f64().filter(|r| *r > 0.0)
}

/// Indexation d'aujourd'hui et de la référence, en ms, un tour réussi des deux côtés à chaque rang.
fn index_series(now: &[f64], before: &[f64], loads: &[f64]) -> serde_json::Value {
    let runs = now.len().min(before.len());
    let (mid, reference) = (median(now.to_vec()), median(before.to_vec()));
    serde_json::json!({
        "name": INDEX,
        "runs": runs,
        "loads": loads,
        "nowMs": mid,
        "beforeMs": reference,
        // Sans arrondi : le seuil est à 2 % près.
        "ratio": mid.zip(reference).map(|(n, b)| n / b),
        "now": now,
        "before": before,
    })
}

/// [`INDEX_ROUNDS`] tours alternés de `index_bench --syntax index`, la référence d'abord un tour sur deux. `None` :
/// pas de référence, ce qui est dit. Sorties brutes dans `raw`.
fn index_rounds(
    root: &Path,
    file: &Path,
    raw: &Path,
    work: &Path,
) -> anyhow::Result<Option<serde_json::Value>> {
    let Some(reference) = std::env::var_os(REFERENCE).map(std::path::PathBuf::from) else {
        println!(
            "{REFERENCE} absent : indexation non comparée, critère de PERF.TIMING.01 et de PERF.LOST.01 manquant"
        );
        return Ok(None);
    };
    anyhow::ensure!(
        reference.is_file(),
        "{REFERENCE} : {} n'est pas un fichier",
        reference.display()
    );
    let bin = super::build_bench(root, "ma-ts", "index_bench")?;
    let (mut now, mut before, mut loads) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..INDEX_ROUNDS {
        let load = load_1min();
        println!(
            "==> indexation, tour {} / {INDEX_ROUNDS} (charge à 1 min : {load})",
            k + 1
        );
        loads.push(load);
        let one = |bin: &Path, name: &str| -> anyhow::Result<Option<f64>> {
            let out = raw.join(format!("index-{name}-{k}.json"));
            let run = run_bench(root, bin, work, file, ["--syntax", "index"], &out)?;
            Ok(run.and_then(|r| r["index_ms"].as_f64()))
        };
        let (b, n) = if k % 2 == 0 {
            let b = one(&reference, "before")?;
            (b, one(&bin, "now")?)
        } else {
            let n = one(&bin, "now")?;
            (one(&reference, "before")?, n)
        };
        if let Some((b, n)) = b.zip(n) {
            before.push(b);
            now.push(n);
        }
    }
    Ok(Some(index_series(&now, &before, &loads)))
}

fn series(runs: &[serde_json::Value], loads: &[f64]) -> serde_json::Value {
    let of = |kind| -> Vec<f64> { runs.iter().filter_map(|r| rate(r, kind)).collect() };
    let (tr, buffers) = (of("Tr101290"), of("Buffers"));
    let runs = tr.len().min(buffers.len());
    let (tr, buffers) = (median(tr), median(buffers));
    serde_json::json!({
        "name": PASSES,
        "runs": runs,
        "loads": loads,
        "trMibPerS": tr,
        "buffersMibPerS": buffers,
        "ratio": tr.zip(buffers).map(|(t, b)| round3(t / b)),
    })
}

/// [`ENGINE_RUNS`] tours de `session_bench --timing` sur `mpts_long`. Sorties brutes : `raw/timing/`.
pub(super) fn run(root: &Path) -> anyhow::Result<serde_json::Value> {
    let corpus = std::env::var_os("MA_CORPUS_DIR")
        .map_or_else(|| root.join("corpus/generated"), std::path::PathBuf::from);
    let file = corpus.join("mpts_long.ts");
    anyhow::ensure!(
        file.is_file(),
        "mpts_long.ts absent : lancer cargo xtask corpus gen --big"
    );
    let bin = super::build_bench(root, "ma-engine", "session_bench")?;
    let raw = root.join(RAW).join("timing");
    let work = root.join(TARGET).join("timing-work");
    for d in [&raw, &work] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
        std::fs::create_dir_all(d)?;
    }
    let (mut runs, mut loads) = (Vec::new(), Vec::new());
    for k in 0..ENGINE_RUNS {
        let load = load_1min();
        println!(
            "==> timing, tour {} / {ENGINE_RUNS} (charge à 1 min : {load})",
            k + 1
        );
        loads.push(load);
        let out = raw.join(format!("mpts_long-{k}.json"));
        runs.extend(run_bench(
            root,
            &bin,
            &work,
            &file,
            ["--timing", "80"],
            &out,
        )?);
    }
    let mut all = vec![series(&runs, &loads)];
    let index = index_rounds(root, &file, &raw, &work);
    let _ = std::fs::remove_dir_all(&work);
    all.extend(index?);
    let series = serde_json::json!({ "series": all });
    std::fs::write(
        raw.join("timing.json"),
        serde_json::to_string_pretty(&series)? + "\n",
    )?;
    Ok(series)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{Verdict, join_series, needs_window, window_results};

    /// Sans la version de référence, le critère d'indexation manque : l'exigence n'est jamais tenue sans lui.
    #[test]
    fn indexing_is_judged_against_the_earlier_version() {
        let judge = |all: &serde_json::Value| {
            let joined = join_series(None, Some(all)).unwrap();
            let r = window_results(Some(&joined), None, "PERF.TIMING.01").swap_remove(1);
            assert_eq!(r.threshold, Some(1.02));
            // Seul critère de PERF.LOST.01.
            let lost = window_results(Some(&joined), None, "PERF.LOST.01");
            let lost: Vec<_> = lost.iter().map(|l| (l.value, l.verdict)).collect();
            assert_eq!(lost, [(r.value, r.verdict)]);
            (r.value, r.verdict)
        };
        let none = serde_json::json!({ "series": [] });
        assert_eq!(judge(&none), (None, Verdict::Missing));
        let with = |now: f64, rounds: usize| {
            let (now, before) = (vec![now; rounds], vec![4_000.0; rounds]);
            judge(&serde_json::json!({ "series": [index_series(&now, &before, &[0.1])] }))
        };
        assert_eq!(with(4_060.0, INDEX_ROUNDS), (Some(1.015), Verdict::Passed));
        assert_eq!(with(4_400.0, INDEX_ROUNDS), (Some(1.1), Verdict::Failed));
        // Des tours en échec ne comptent pas.
        assert_eq!(with(4_060.0, INDEX_ROUNDS - 1).1, Verdict::Missing);
    }

    #[test]
    fn the_buffers_pass_is_judged_on_its_rate() {
        let run = |tr: f64, buffers: f64, ms: Option<f64>| {
            serde_json::json!({"passes": [
                {"kind": "Tr101290", "ms": 1.0, "mib_per_s": tr},
                {"kind": "Buffers", "ms": ms, "mib_per_s": buffers},
            ]})
        };
        let judge = |last: serde_json::Value| {
            let runs = [
                run(100.0, 60.0, Some(1.0)),
                run(90.0, 55.0, Some(1.0)),
                last,
            ];
            let all = serde_json::json!({ "series": [series(&runs, &[0.1; 3])] });
            let joined = join_series(None, Some(&all)).unwrap();
            let r = window_results(Some(&joined), None, "PERF.TIMING.01").swap_remove(0);
            (r.value, r.verdict)
        };
        assert_eq!(
            judge(run(110.0, 40.0, Some(1.0))),
            (Some(1.818), Verdict::Passed)
        );
        // Une passe annulée ne compte pas : le critère manque.
        assert_eq!(judge(run(110.0, 40.0, None)), (None, Verdict::Missing));
        assert!(needs_window("PERF.TIMING.01"));
    }
}
