//! Banc du moteur de PERF.CONF.01 (M8e, Tâche 17) : coût de la conformité vidéo dans le contrôle de
//! syntaxe, et navigation pendant ce contrôle. Le contrôle ne commence qu'une fois l'index complet :
//! il ne peut pas ralentir l'indexation (PERF.INDEX.02, PERF.MP4.OPEN.01 jugent celle-ci).

use super::{
    ENGINE_RUNS, Gate, RAW, TARGET, Value, load_1min, median, nav_series, round3, run_bench,
};
use std::path::Path;

/// Séries du coût, par fichier du corpus : la plus petite image du corpus long (cas le plus
/// défavorable, le coût suit le nombre d'images et non leur taille), et une vidéo 1080p.
const MPTS: &str = "engine:conf:mpts_long";
const MP4: &str = "engine:conf:mp4_long";
/// Navigation dans `mp4_long` pendant le contrôle.
const NAV: &str = "engine:conf:mp4_long:nav";

/// Critères de `req` (vide : aucun).
pub(super) fn values(req: &str) -> Vec<Value> {
    #[allow(clippy::cast_precision_loss)]
    const RUNS: &[Gate] = &[Gate::AtLeast("runs", ENGINE_RUNS as f64)];
    if req != "PERF.CONF.01" {
        return Vec::new();
    }
    let ratio = |series, name, threshold| {
        Value::new(series, "ratio", name, "", threshold).count("runs", ENGINE_RUNS as u64)
    };
    let nav = |field, count, name, threshold| {
        Value::new(NAV, field, name, "ms", Some(threshold))
            .count(count, 100)
            .gates(RUNS)
    };
    // Le seuil porte sur « le TS long du corpus » (1,5 : décision du porteur, 2026-12-27) ; le MP4 est publié.
    [
        ratio(
            MPTS,
            "mpts_long : contrôle avec conformité / syntaxe seule",
            Some(1.5),
        ),
        ratio(
            MP4,
            "mp4_long : contrôle avec conformité / syntaxe seule",
            None,
        ),
        nav(
            "jump.p95",
            "jump.n",
            "mp4_long:jump p95 pendant le contrôle (PERF.SEEK.01)",
            500.0,
        ),
        nav(
            "next.p95",
            "next.n",
            "mp4_long:next p95 pendant le contrôle (PERF.STEP.01)",
            100.0,
        ),
        nav(
            "prev.p95",
            "prev.n",
            "mp4_long:prev p95 pendant le contrôle (PERF.STEP.02)",
            100.0,
        ),
        nav(
            "prev.max",
            "prev.n",
            "mp4_long:prev max pendant le contrôle (PERF.STEP.02)",
            250.0,
        ),
    ]
    .map(Value::engine)
    .into()
}

/// Durées du contrôle seul (`plain`) et avec la conformité (`full`), en ms ; `ratio` : rapport des
/// médianes ; `runs` : tours complets.
fn cost_series(name: &str, plain: &[f64], full: &[f64], loads: &[f64]) -> serde_json::Value {
    let (a, b) = (median(plain.to_vec()), median(full.to_vec()));
    let ratio = a
        .zip(b)
        .filter(|(a, _)| *a > 0.0)
        .map(|(a, b)| round3(b / a));
    serde_json::json!({
        "name": name,
        "runs": plain.len().min(full.len()),
        "loads": loads,
        "syntaxMs": a,
        "conformanceMs": b,
        "ratio": ratio,
    })
}

/// [`ENGINE_RUNS`] tours : contrôle sans puis avec conformité de chaque fichier (`syntax_bench`), puis
/// navigation dans `mp4_long`, contrôle relancé dès qu'il finit (`session_bench --analysis
/// loop-syntax`). Sorties brutes : `raw/conf/`.
pub(super) fn run(root: &Path) -> anyhow::Result<serde_json::Value> {
    let corpus = std::env::var_os("MA_CORPUS_DIR")
        .map_or_else(|| root.join("corpus/generated"), std::path::PathBuf::from);
    let files = [(MPTS, "mpts_long.ts"), (MP4, "mp4_long.mp4")];
    for (_, f) in files {
        anyhow::ensure!(
            corpus.join(f).is_file(),
            "{f} absent : lancer cargo xtask corpus gen --big"
        );
    }
    let syntax = super::build_bench(root, "ma-open", "syntax_bench")?;
    let session = super::build_bench(root, "ma-engine", "session_bench")?;
    let raw = root.join(RAW).join("conf");
    let work = root.join(TARGET).join("conf-work");
    for d in [&raw, &work] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
        std::fs::create_dir_all(d)?;
    }
    let (mut plain, mut full) = ([Vec::new(), Vec::new()], [Vec::new(), Vec::new()]);
    let (mut nav, mut loads) = (Vec::new(), Vec::new());
    for k in 0..ENGINE_RUNS {
        let load = load_1min();
        println!(
            "==> conformité, tour {} / {ENGINE_RUNS} (charge à 1 min : {load})",
            k + 1
        );
        loads.push(load);
        for (i, (_, f)) in files.iter().enumerate() {
            let file = corpus.join(f);
            for (extra, tag, into) in [
                (None, "syntax", &mut plain[i]),
                (Some("--conformance"), "conf", &mut full[i]),
            ] {
                let args = ["--mode", "check"].into_iter().chain(extra);
                let out = raw.join(format!("{f}-{tag}-{k}.json"));
                let r = run_bench(root, &syntax, &work, &file, args, &out)?;
                into.extend(r.and_then(|r| r.get("check_ms")?.as_f64()));
            }
        }
        let args = ["--analysis", "loop-syntax"];
        let out = raw.join(format!("nav-{k}.json"));
        let file = corpus.join("mp4_long.mp4");
        nav.extend(run_bench(root, &session, &work, &file, args, &out)?);
    }
    let _ = std::fs::remove_dir_all(&work);
    let mut series: Vec<_> = files
        .iter()
        .zip(plain.iter().zip(&full))
        .map(|((name, _), (p, f))| cost_series(name, p, f, &loads))
        .collect();
    series.push(nav_series(NAV, &nav, &loads));
    let series = serde_json::json!({ "series": series });
    std::fs::write(
        raw.join("conf.json"),
        serde_json::to_string_pretty(&series)? + "\n",
    )?;
    Ok(series)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{Verdict, join_series, needs_window, window_results};

    #[test]
    fn cost_is_the_ratio_of_the_medians() {
        let loads = [0.5, 0.6, 0.7];
        let series = |full: &[f64]| {
            let s = cost_series(MPTS, &[100.0, 110.0, 90.0], full, &loads);
            join_series(None, Some(&serde_json::json!({ "series": [s] }))).unwrap()
        };
        let judge = |full: &[f64]| {
            let r = window_results(Some(&series(full)), None, "PERF.CONF.01").swap_remove(0);
            (r.value, r.verdict)
        };
        assert_eq!(judge(&[120.0, 500.0, 110.0]), (Some(1.2), Verdict::Passed));
        assert_eq!(judge(&[140.0, 500.0, 110.0]), (Some(1.4), Verdict::Passed));
        assert_eq!(judge(&[160.0, 500.0, 110.0]), (Some(1.6), Verdict::Failed));
        // Un tour manque : le critère aussi.
        assert_eq!(judge(&[120.0, 110.0]), (None, Verdict::Missing));
        assert!(!needs_window("PERF.CONF.01"));
    }
}
