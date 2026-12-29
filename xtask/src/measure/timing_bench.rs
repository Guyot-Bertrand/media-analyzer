//! Banc de PERF.TIMING.01 (M8f, Tâche 17). Passe des buffers et TR 101 290 du TS long : banc du moteur
//! ([`run`]) ; redessin d'une fenêtre : banc de la fenêtre (`mpts_long:timing-window`). L'indexation, comparée à
//! celle d'avant M8f, demande les deux versions : elle se mesure à la main (`docs/24-mesures-m8f.md`).

use super::{ENGINE_RUNS, Gate, RAW, TARGET, Value, load_1min, median, round3, run_bench};
use std::path::Path;

const PASSES: &str = "engine:timing:mpts_long";
const WINDOW: &str = "mpts_long:timing-window";

/// Critères de `req` lus dans le banc du moteur (vide : aucun).
pub(super) fn engine_values(req: &str) -> Vec<Value> {
    if req != "PERF.TIMING.01" {
        return Vec::new();
    }
    // Au moins la moitié du débit : au plus deux fois la durée, sur les mêmes octets.
    let name = "mpts_long : durée par octet, buffers / TR 101 290";
    vec![
        Value::new(PASSES, "ratio", name, "", Some(2.0))
            .count("runs", ENGINE_RUNS as u64)
            .engine(),
    ]
}

/// Tous les critères de `req`.
pub(super) fn values(req: &str) -> Vec<Value> {
    /// Tout le fichier était analysé : rien d'autre ne tourne, et les graphes sont complets.
    const DONE: &[Gate] = &[Gate::AtLeast("complete", 1.0)];
    let mut out = engine_values(req);
    if !out.is_empty() {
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
    let _ = std::fs::remove_dir_all(&work);
    let series = serde_json::json!({ "series": [series(&runs, &loads)] });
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
