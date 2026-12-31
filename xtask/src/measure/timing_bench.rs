//! Banc de PERF.TIMING.01 (M8f, Tâche 17) et de PERF.LOST.01 (M8f-bis, Tâche 12). Passe des buffers et TR 101 290
//! du TS long : banc du moteur ([`run`]) ; redessin d'une fenêtre : banc de la fenêtre (`mpts_long:timing-window`).
//!
//! L'indexation se compare à celle de versions de référence ([`REFERENCES`]) : 7b1e0ce9, avant M8f-bis, pour
//! PERF.LOST.01 ; 4ccc8386, avant M8f, pour PERF.TIMING.01. Un même code varie de plusieurs % selon la place de ses
//! fonctions dans le binaire, plus que le seuil de 2 % : un binaire par version ne juge rien. Chaque version est donc
//! construite de la même façon, depuis les sources de son commit, et reliée dans [`LAYOUTS`] ordres de sections
//! (`mold --shuffle-sections=<graine>`) ; tous les binaires passent une fois par tour ([`INDEX_ROUNDS`]). La durée
//! d'une version est la moyenne, sur ses dispositions, de la médiane de chacune. L'écart entre dispositions est
//! publié à côté du rapport. Graines, tours et calcul sont fixés ici : ils ne se choisissent pas après un résultat.

use super::{ENGINE_RUNS, Gate, RAW, TARGET, Value, load_1min, median, round3, run_bench};
use std::path::{Path, PathBuf};
use std::process::Command;

const PASSES: &str = "engine:timing:mpts_long";
/// Versions de référence de l'indexation : exigence, commit, série du rapport.
const REFERENCES: [Reference; 2] = [
    Reference {
        req: "PERF.LOST.01",
        commit: "7b1e0ce9",
        series: "engine:index:mpts_long:7b1e0ce9",
    },
    Reference {
        req: "PERF.TIMING.01",
        commit: "4ccc8386",
        series: "engine:index:mpts_long:4ccc8386",
    },
];
/// Graines des dispositions, les mêmes pour chaque version.
const LAYOUTS: [u32; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
/// Tours de l'indexation : chaque disposition de chaque version y passe une fois.
const INDEX_ROUNDS: usize = 6;
/// Passages attendus par version.
const INDEX_RUNS: usize = LAYOUTS.len() * INDEX_ROUNDS;
/// Loi de Student, 95 %, 14 degrés de liberté (deux fois huit dispositions).
const STUDENT_95: f64 = 2.145;
const WINDOW: &str = "mpts_long:timing-window";

struct Reference {
    req: &'static str,
    commit: &'static str,
    series: &'static str,
}

/// Critères de `req` lus dans le banc du moteur (vide : aucun).
pub(super) fn engine_values(req: &str) -> Vec<Value> {
    let Some(reference) = REFERENCES.iter().find(|r| r.req == req) else {
        return Vec::new();
    };
    let index = Value::new(
        reference.series,
        "ratio",
        "mpts_long : indexation, durée contre celle de la version de référence",
        "",
        Some(1.02),
    )
    .count("runs", INDEX_RUNS as u64)
    .engine();
    if req != "PERF.TIMING.01" {
        return vec![index];
    }
    // Au moins la moitié du débit : au plus deux fois la durée, sur les mêmes octets.
    let name = "mpts_long : durée par octet, buffers / TR 101 290";
    vec![
        Value::new(PASSES, "ratio", name, "", Some(2.0))
            .count("runs", ENGINE_RUNS as u64)
            .engine(),
        index,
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

/// Passages d'une version : une liste de durées (ms) par disposition, dans l'ordre de [`LAYOUTS`].
type Layouts = Vec<Vec<f64>>;

/// Moyenne et erreur type des médianes `v` de chaque disposition ; `None` sous deux dispositions.
fn mean_and_error(v: &[f64]) -> Option<(f64, f64)> {
    if v.len() < 2 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
    Some((mean, (var / n).sqrt()))
}

/// Une version : médiane de chaque disposition, leur moyenne et leurs extrêmes, passages bruts.
fn version_json(runs: &Layouts) -> (Option<(f64, f64)>, serde_json::Value) {
    let medians: Vec<f64> = runs.iter().filter_map(|r| median(r.clone())).collect();
    let mean = mean_and_error(&medians);
    let min = medians.iter().copied().reduce(f64::min);
    let max = medians.iter().copied().reduce(f64::max);
    let json = serde_json::json!({
        "meanMs": mean.map(|m| m.0),
        "minMs": min,
        "maxMs": max,
        // Écart entre la disposition la plus lente et la plus rapide, en % de la plus rapide.
        "spreadPct": min.zip(max).map(|(a, b)| round3((b / a - 1.0) * 100.0)),
        "layoutsMs": medians,
        "raw": runs,
    });
    (mean, json)
}

/// Rapport de l'indexation d'aujourd'hui à celle d'une référence, moyenné sur les dispositions, son intervalle à
/// 95 % (dispersion entre dispositions des deux côtés) et l'écart entre dispositions de chaque version.
fn index_series(name: &str, now: &Layouts, before: &Layouts, loads: &[f64]) -> serde_json::Value {
    let total = |v: &Layouts| v.iter().map(Vec::len).sum::<usize>();
    let runs = total(now).min(total(before));
    let ((n, now), (b, before)) = (version_json(now), version_json(before));
    // Sans arrondi : le seuil est à 2 % près.
    let ratio = n.zip(b).map(|(n, b)| n.0 / b.0);
    let margin = n
        .zip(b)
        .zip(ratio)
        .map(|((n, b), r)| STUDENT_95 * r * (n.1 / n.0).hypot(b.1 / b.0));
    serde_json::json!({
        "name": name,
        "runs": runs,
        "loads": loads,
        "seeds": LAYOUTS,
        "ratio": ratio,
        "interval95": ratio.zip(margin).map(|(r, m)| [r - m, r + m]),
        "now": now,
        "before": before,
    })
}

/// Ordre du tour `round` : (version, disposition). Les dispositions tournent d'un tour à l'autre et les versions se
/// relaient dans chacune, pour qu'aucune ne soit toujours la première ni à la suite d'une même autre.
fn index_order(round: usize, versions: usize) -> Vec<(usize, usize)> {
    let mut order = Vec::with_capacity(versions * LAYOUTS.len());
    for l in 0..LAYOUTS.len() {
        let layout = (l + round) % LAYOUTS.len();
        for v in 0..versions {
            let v = if round.is_multiple_of(2) {
                v
            } else {
                versions - 1 - v
            };
            order.push(((v + layout + round / 2) % versions, layout));
        }
    }
    order
}

/// Sources de `commit` sous `dir`, extraites une fois (un commit ne change pas).
fn reference_sources(root: &Path, dir: &Path, commit: &str) -> anyhow::Result<PathBuf> {
    let src = dir.join(commit);
    if src.join(".complete").is_file() {
        return Ok(src);
    }
    if src.exists() {
        std::fs::remove_dir_all(&src)?;
    }
    std::fs::create_dir_all(&src)?;
    let tar = dir.join(format!("{commit}.tar"));
    let out = format!("--output={}", tar.display());
    super::git(root, &["archive", &out, commit, "--", ".", ":!docs"])?;
    let mut x = Command::new("tar");
    x.arg("-xf").arg(&tar).arg("-C").arg(&src);
    anyhow::ensure!(
        crate::proc::run_limited("tar", &mut x, super::SHORT_LIMIT)?,
        "échec de l'extraction des sources de {commit}"
    );
    std::fs::remove_file(&tar)?;
    std::fs::write(src.join(".complete"), "")?;
    Ok(src)
}

/// `cargo rustc` de l'`index_bench` des sources `src`, sections dans l'ordre de la graine `seed`. Les drapeaux de
/// `.cargo/config.toml` sont posés ici : sous `target/`, cargo cumulerait ceux de la référence et du dépôt.
fn layout_build(src: &Path, target: &Path, seed: u32) -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.args(["rustc", "--release", "--locked", "-p", "ma-ts"])
        .args(["--example", "index_bench", "--target-dir"])
        .arg(target)
        .arg("--")
        .arg("-C")
        .arg(format!("link-arg=-Wl,--shuffle-sections={seed}"))
        .env("CARGO_ENCODED_RUSTFLAGS", "-C\u{1f}link-arg=-fuse-ld=mold")
        .env_remove("RUSTFLAGS")
        .current_dir(src);
    c
}

/// Un `index_bench` par disposition des sources `src`, sous `bin/<version>.<graine>`.
fn build_layouts(dir: &Path, version: &str, src: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let target = dir.join("target");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin)?;
    let env = crate::ci::ffmpeg_link_env(crate::ci::embedded_ffmpeg()?.as_deref());
    let mut out = Vec::new();
    for seed in LAYOUTS {
        println!("==> index_bench de {version}, disposition {seed}");
        let name = format!("cargo rustc index_bench ({version}, {seed})");
        let mut build = layout_build(src, &target, seed);
        build.envs(env.clone());
        anyhow::ensure!(
            crate::proc::run_limited(&name, &mut build, super::CARGO_BUILD_LIMIT)?,
            "échec : {name}"
        );
        let to = bin.join(format!("{version}.{seed}"));
        std::fs::copy(target.join("release/examples/index_bench"), &to)?;
        out.push(to);
    }
    // Deux dispositions identiques : l'éditeur de liens n'a pas tiré les sections au sort.
    let bytes: Vec<Vec<u8>> = out.iter().map(std::fs::read).collect::<Result<_, _>>()?;
    anyhow::ensure!(
        (1..bytes.len()).all(|i| !bytes[..i].contains(&bytes[i])),
        "{version} : deux dispositions donnent le même binaire"
    );
    Ok(out)
}

/// Binaires de l'indexation : une version (« now » en tête, puis les références), un par disposition.
pub(super) type Binaries = Vec<(&'static str, Vec<PathBuf>)>;

/// Références de l'indexation demandées par `wanted`.
fn references(wanted: &[String]) -> Vec<&'static Reference> {
    REFERENCES
        .iter()
        .filter(|r| wanted.iter().any(|w| w == r.req))
        .collect()
}

/// Construit les binaires de l'indexation demandés par `wanted` ; vide : aucun.
pub(super) fn build(root: &Path, wanted: &[String]) -> anyhow::Result<Binaries> {
    let references = references(wanted);
    if references.is_empty() {
        return Ok(Vec::new());
    }
    let dir = root.join(TARGET).join("index-layouts");
    std::fs::create_dir_all(&dir)?;
    let mut bins = vec![("now", build_layouts(&dir, "now", root)?)];
    for r in &references {
        let src = reference_sources(root, &dir, r.commit)?;
        bins.push((r.commit, build_layouts(&dir, r.commit, &src)?));
    }
    Ok(bins)
}

/// Comparaisons de l'indexation demandées par `wanted`, entre les binaires `bins` de [`build`]. Sorties brutes
/// dans `raw`.
fn index_rounds(
    root: &Path,
    file: &Path,
    raw: &Path,
    work: &Path,
    wanted: &[String],
    bins: &Binaries,
) -> anyhow::Result<Vec<serde_json::Value>> {
    let references = references(wanted);
    if references.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = vec![vec![Vec::new(); LAYOUTS.len()]; bins.len()];
    let mut loads = Vec::new();
    for k in 0..INDEX_ROUNDS {
        let load = load_1min();
        println!(
            "==> indexation, tour {} / {INDEX_ROUNDS} (charge à 1 min : {load})",
            k + 1
        );
        loads.push(load);
        for (v, l) in index_order(k, bins.len()) {
            let (name, paths) = &bins[v];
            let out = raw.join(format!("index-{name}-{}-{k}.json", LAYOUTS[l]));
            let run = run_bench(root, &paths[l], work, file, ["--syntax", "index"], &out)?;
            seen[v][l].extend(run.and_then(|r| r["index_ms"].as_f64()));
        }
    }
    let mut out = Vec::new();
    for (r, before) in references.iter().zip(&seen[1..]) {
        let s = index_series(r.series, &seen[0], before, &loads);
        println!(
            "indexation contre {} : rapport {}, intervalle à 95 % {} ; écart entre dispositions {} % (référence {} %)",
            r.commit, s["ratio"], s["interval95"], s["now"]["spreadPct"], s["before"]["spreadPct"]
        );
        out.push(s);
    }
    Ok(out)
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

/// [`ENGINE_RUNS`] tours de `session_bench --timing` sur `mpts_long`, puis l'indexation contre les versions de
/// référence des exigences `wanted` (binaires `bins` de [`build`]). Sorties brutes : `raw/timing/`.
/// `None` : aucune n'a de critère ici.
pub(super) fn run(
    root: &Path,
    wanted: &[String],
    bins: &Binaries,
) -> anyhow::Result<Option<serde_json::Value>> {
    if wanted.iter().all(|r| engine_values(r).is_empty()) {
        return Ok(None);
    }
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
    let index = index_rounds(root, &file, &raw, &work, wanted, bins);
    let _ = std::fs::remove_dir_all(&work);
    all.extend(index?);
    let series = serde_json::json!({ "series": all });
    std::fs::write(
        raw.join("timing.json"),
        serde_json::to_string_pretty(&series)? + "\n",
    )?;
    Ok(Some(series))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{Verdict, join_series, needs_window, window_results};

    /// Un nombre de tours par disposition, `ms` pour la première, `step` de plus à chaque suivante.
    fn layouts(ms: f64, step: f64, rounds: usize) -> Layouts {
        (0..LAYOUTS.len())
            .map(|l| vec![ms + step * f64::from(u8::try_from(l).unwrap()); rounds])
            .collect()
    }

    /// Chaque exigence est jugée sur sa propre référence ; sans tous ses passages, son critère manque.
    #[test]
    fn indexing_is_judged_against_its_own_earlier_version() {
        let judge = |all: &serde_json::Value| {
            let joined = join_series(None, Some(all)).unwrap();
            ["PERF.LOST.01", "PERF.TIMING.01"].map(|req| {
                let r = window_results(Some(&joined), None, req)
                    .into_iter()
                    .find(|r| r.name.contains("indexation"))
                    .unwrap();
                assert_eq!(r.threshold, Some(1.02));
                (r.value, r.verdict)
            })
        };
        let none = serde_json::json!({ "series": [] });
        assert_eq!(judge(&none), [(None, Verdict::Missing); 2]);
        let with = |lost: Layouts, timing: Layouts| {
            let now = layouts(4_060.0, 0.0, INDEX_ROUNDS);
            let [a, b] = [(0, lost), (1, timing)]
                .map(|(i, before)| index_series(REFERENCES[i].series, &now, &before, &[0.1]));
            judge(&serde_json::json!({ "series": [a, b] }))
        };
        let same = || layouts(4_000.0, 0.0, INDEX_ROUNDS);
        assert_eq!(
            with(same(), layouts(3_500.0, 0.0, INDEX_ROUNDS)),
            [
                (Some(1.015), Verdict::Passed),
                (Some(1.16), Verdict::Failed)
            ]
        );
        // Un seul passage en échec : le critère manque.
        let mut short = same();
        short[3].pop();
        assert_eq!(with(short, same())[0].1, Verdict::Missing);
    }

    /// Le rapport moyenne les dispositions, sans qu'une seule en décide, et l'écart entre elles est publié.
    #[test]
    fn the_ratio_averages_the_layouts_and_shows_their_spread() {
        // Dispositions de 4 000 à 4 140 ms, puis toutes à 4 070 : même moyenne, même durée.
        let now = layouts(4_000.0, 20.0, INDEX_ROUNDS);
        let flat = layouts(4_070.0, 0.0, INDEX_ROUNDS);
        let close = |a: &serde_json::Value, b: f64| {
            let a = a.as_f64().unwrap();
            assert!((a - b).abs() < 1e-3, "{a} contre {b}");
        };
        let s = index_series("x", &now, &flat, &[0.1]);
        close(&s["ratio"], 1.0);
        close(&s["now"]["minMs"], 4_000.0);
        close(&s["now"]["maxMs"], 4_140.0);
        close(&s["now"]["spreadPct"], 3.5);
        close(&s["before"]["spreadPct"], 0.0);
        // Erreur type 17,32 ms, fois 2,145, sur 4 070 ms.
        close(&s["interval95"][0], 0.9909);
        close(&s["interval95"][1], 1.0091);
        // Un tour très lent d'une disposition ne la déplace pas : médiane d'abord.
        let mut spike = flat.clone();
        spike[0][0] = 40_000.0;
        close(&index_series("x", &spike, &flat, &[0.1])["ratio"], 1.0);
        // Une disposition lente ne pèse qu'un huitième.
        let mut slow = flat.clone();
        slow[0] = vec![4_070.0 * 1.08; INDEX_ROUNDS];
        close(&index_series("x", &slow, &flat, &[0.1])["ratio"], 1.01);
    }

    #[test]
    fn each_round_runs_every_layout_once_and_versions_share_the_places() {
        for versions in [2, 3] {
            // Place d'une version dans sa disposition, sur tous les tours.
            let mut places = vec![vec![0; versions]; versions];
            for round in 0..INDEX_ROUNDS {
                let order = index_order(round, versions);
                let all: std::collections::BTreeSet<_> = order.iter().copied().collect();
                assert_eq!(
                    (order.len(), all.len()),
                    (versions * LAYOUTS.len(), versions * LAYOUTS.len())
                );
                for (at, (v, _)) in order.iter().enumerate() {
                    places[*v][at % versions] += 1;
                }
            }
            assert!(
                places.iter().flatten().all(|n| *n == INDEX_RUNS / versions),
                "{places:?}"
            );
        }
    }

    /// Toutes les versions sont construites par la même commande ; seule la graine change.
    #[test]
    fn a_layout_only_changes_the_link_seed() {
        let args = |seed| -> Vec<String> {
            layout_build(Path::new("/src"), Path::new("/cible"), seed)
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let (one, two) = (args(1), args(2));
        assert_eq!(one.last().unwrap(), "link-arg=-Wl,--shuffle-sections=1");
        assert_eq!(two.last().unwrap(), "link-arg=-Wl,--shuffle-sections=2");
        assert_eq!(one[..one.len() - 1], two[..two.len() - 1]);
        assert!(one.iter().any(|a| a == "--locked"));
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
