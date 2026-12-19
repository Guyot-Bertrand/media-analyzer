//! Banc de bisection de la navigation (`cargo xtask nav-bisect <commit>…`, M7 Tâche 17a).
//!
//! Pour chaque commit demandé, dans l'ordre : copie de travail temporaire (`git worktree add
//! --detach`, sous `target/bisect/wt`), interface (`npm run build`) et binaire de mesure (release
//! avec crochets de test, dossier de construction commun `target/bisect/build`) de ce commit ;
//! puis le banc de la fenêtre **de la copie courante** (`app/tests/tauri/measure.e2e.ts`, test
//! `@bisect`, sous Xvfb) sur ce binaire et cette interface : `MA_MEASURE_BISECT_RUNS` tours de
//! pas suivants et précédents sur `uhd_big`, chaque pas découpé en temps du moteur et temps de la
//! page. La copie temporaire est retirée après chaque commit, même en échec ; aucune autre
//! branche, aucun `HEAD` n'est touché (`git bisect` n'est pas utilisé).
//!
//! Binaire et interface de chaque commit gardés dans `target/bisect/<commit>/` (`media-analyzer`,
//! `dist/`) : un commit déjà construit est remesuré sans construction (mesures alternées A, B, A…
//! sous la même charge). Résultats : `target/bisect/<commit>/run-<n>/window.json` (brut, un dossier
//! par passage) et une ligne par passage dans `target/bisect/summary.jsonl`. Une seule
//! construction ou application à la fois ; chaque étape dans son groupe de processus, avec un délai
//! ([`crate::proc`]).

use serde::Serialize;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::measure::git;

/// Dossier du banc, relatif à la racine du dépôt.
const DIR: &str = "target/bisect";
/// Copie de travail temporaire du commit mesuré.
const WORKTREE: &str = "target/bisect/wt";
/// Dossier de construction commun à tous les commits (dépendances compilées une fois).
const BUILD: &str = "target/bisect/build";
/// Limites des étapes.
const NPM_CI_LIMIT: Duration = Duration::from_mins(20);
const NPM_BUILD_LIMIT: Duration = Duration::from_mins(10);
const CARGO_BUILD_LIMIT: Duration = Duration::from_hours(1);
/// Séries par tour du banc `@bisect` : suivant, précédent, sauts, suivant à 200 ms.
const SERIES_PER_RUN: u64 = 4;

/// Délai du banc d'un commit : lancement (15 min), ouverture et analyses (30 min), puis par série
/// 30 min de garde de charge au plus et 2 min de pas. Le délai du test `@bisect` (mocha) est le
/// même sans le lancement : le test échoue de lui-même avant d'être arrêté.
pub fn bench_limit(runs: u32) -> Duration {
    Duration::from_mins(15 + 30 + u64::from(runs) * SERIES_PER_RUN * 32)
}
/// Retrait de la copie temporaire.
const GIT_LIMIT: Duration = Duration::from_mins(2);
/// Critère « mauvais » de la consigne : médiane des p95 précédent > 95 ms, ou suivant > 70 ms.
pub const PREV_BAD_MS: f64 = 95.0;
pub const NEXT_BAD_MS: f64 = 70.0;

#[derive(clap::Args, Debug, Default, PartialEq, Eq)]
pub struct BisectArgs {
    /// Commits à mesurer, dans l'ordre (toute révision que `git rev-parse` comprend).
    #[arg(required = true)]
    pub commits: Vec<String>,
    /// Tours de pas suivants et précédents par commit.
    #[arg(long, default_value_t = 3)]
    pub runs: u32,
}

/// Statistiques d'une série (ms), lues dans `window.json`.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Default)]
pub struct Stat {
    pub p50: f64,
    pub p95: f64,
    pub max: f64,
}

/// Une série de pas : durée entière, part du moteur et part de la page, charge au lancement.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct StepSeries {
    pub whole: Stat,
    pub engine: Stat,
    pub page: Stat,
    pub to_request: Stat,
    pub request_call: Stat,
    pub nav_targets: Stat,
    pub bad_pixels: f64,
    pub launch_load: f64,
    pub end_load: f64,
    /// Temps processeur de l'application pendant la série (ms) : moteur (`media-analyzer`) et
    /// page (`WebKitWebProcess`).
    pub engine_cpu_ms: f64,
    pub page_cpu_ms: f64,
    /// Part occupée de la machine hors de l'application pendant la série (0 à 1).
    pub others_busy: f64,
}

/// Résultat d'un commit : séries par tour, médianes des p95, verdict.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Point {
    pub commit: String,
    pub subject: String,
    /// Dossier du passage (`run-<n>`) et heure de fin du banc (`window.json`).
    pub run: String,
    pub finished: Option<String>,
    pub mode: Option<String>,
    pub next: Vec<StepSeries>,
    pub prev: Vec<StepSeries>,
    pub jump: Vec<StepSeries>,
    pub next200: Vec<StepSeries>,
    pub next_p95_median: f64,
    pub prev_p95_median: f64,
    pub bad: bool,
}

/// Médiane (moyenne des deux du milieu pour un nombre pair) ; `NaN` sans valeur.
pub fn median(values: &[f64]) -> f64 {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        f64::midpoint(v[n / 2 - 1], v[n / 2])
    }
}

/// Critère « mauvais » : médiane des p95 précédent au-delà de [`PREV_BAD_MS`], ou suivant au-delà
/// de [`NEXT_BAD_MS`]. Une médiane absente (série manquante) ne rend jamais un commit « bon ».
pub fn is_bad(prev_p95_median: f64, next_p95_median: f64) -> bool {
    !(prev_p95_median <= PREV_BAD_MS && next_p95_median <= NEXT_BAD_MS)
}

fn stat_at(v: &serde_json::Value) -> Stat {
    let f = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    Stat {
        p50: f("p50"),
        p95: f("p95"),
        max: f("max"),
    }
}

fn step_series(s: &serde_json::Value) -> StepSeries {
    let split = |k: &str| stat_at(&s["split"][k]);
    // Noms de `/proc/<pid>/stat`, coupés à 15 caractères.
    let cpu = |comm: &str| {
        s["cpuMs"][&comm[..comm.len().min(15)]]
            .as_f64()
            .unwrap_or(f64::NAN)
    };
    let num = |k: &str| {
        s.get(k)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(f64::NAN)
    };
    StepSeries {
        whole: stat_at(s),
        engine: split("engine"),
        page: split("page"),
        to_request: split("toRequest"),
        request_call: split("requestCall"),
        nav_targets: split("navTargets"),
        bad_pixels: num("badPixels"),
        launch_load: num("launchLoad"),
        end_load: num("endLoad"),
        engine_cpu_ms: cpu("media-analyzer"),
        page_cpu_ms: cpu("WebKitWebProcess"),
        others_busy: num("othersBusy"),
    }
}

/// Résultat d'un commit d'après le `window.json` du banc (`runs` tours attendus ; une série
/// absente compte `NaN`, donc « mauvais »).
pub fn point_of(commit: &str, subject: &str, window: &serde_json::Value, runs: u32) -> Point {
    let empty = Vec::new();
    let all = window["series"].as_array().unwrap_or(&empty);
    let find = |name: String| {
        all.iter()
            .find(|s| s["name"].as_str() == Some(name.as_str()))
            .map_or_else(
                || StepSeries {
                    whole: Stat {
                        p50: f64::NAN,
                        p95: f64::NAN,
                        max: f64::NAN,
                    },
                    ..StepSeries::default()
                },
                step_series,
            )
    };
    let next: Vec<StepSeries> = (0..runs)
        .map(|i| find(format!("uhd_big:bisect-next-{i}")))
        .collect();
    let prev: Vec<StepSeries> = (0..runs)
        .map(|i| find(format!("uhd_big:bisect-prev-{i}")))
        .collect();
    let jump: Vec<StepSeries> = (0..runs)
        .map(|i| find(format!("uhd_big:bisect-jump-{i}")))
        .collect();
    let next200: Vec<StepSeries> = (0..runs)
        .map(|i| find(format!("uhd_big:bisect-next200-{i}")))
        .collect();
    let next_p95_median = median(&next.iter().map(|s| s.whole.p95).collect::<Vec<_>>());
    let prev_p95_median = median(&prev.iter().map(|s| s.whole.p95).collect::<Vec<_>>());
    Point {
        commit: commit.to_owned(),
        subject: subject.to_owned(),
        run: String::new(),
        finished: window["finished"].as_str().map(str::to_owned),
        mode: window["uhdMode"].as_str().map(str::to_owned),
        next,
        prev,
        jump,
        next200,
        next_p95_median,
        prev_p95_median,
        bad: is_bad(prev_p95_median, next_p95_median),
    }
}

/// Variables du banc de la fenêtre pour le binaire `bin` et l'interface `ui` d'un commit : posées,
/// puis retirées (jamais l'écran réel par une variable héritée, jamais de partage NFS).
pub fn bench_env(
    out: &Path,
    bin: &Path,
    ui: &Path,
    corpus: &Path,
    runs: u32,
) -> (Vec<(String, String)>, Vec<&'static str>) {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    (
        vec![
            ("MA_MEASURE".to_owned(), "1".to_owned()),
            ("MA_MEASURE_OUT".to_owned(), path(out)),
            ("MA_MEASURE_GREP".to_owned(), "@bisect".to_owned()),
            ("MA_MEASURE_BISECT_RUNS".to_owned(), runs.to_string()),
            ("MA_E2E_BIN".to_owned(), path(bin)),
            ("MA_E2E_STATIC".to_owned(), path(ui)),
            ("MA_CORPUS_DIR".to_owned(), path(corpus)),
        ],
        vec![
            "MA_MEASURE_SCREEN",
            "WAYLAND_DISPLAY",
            "MA_MEASURE_NFS_DIR",
            "MA_MEASURE_NFS_SERVER_DIR",
            "MA_MEASURE_CHAIN",
        ],
    )
}

/// Copie de travail temporaire, retirée à la sortie (même en échec ou sur demande d'arrêt : un
/// SIGINT ou SIGTERM reçu entre deux étapes ne fait pas sortir xtask tant qu'elle existe, voir
/// [`crate::proc::hold_exit`] ; la garde est lâchée après le retrait).
struct Worktree {
    root: PathBuf,
    path: PathBuf,
    _hold: crate::proc::ExitHold,
}

impl Worktree {
    /// Retire une copie restée d'une exécution interrompue, puis crée celle de `sha` (détachée).
    fn add(root: &Path, sha: &str) -> anyhow::Result<Worktree> {
        let hold = crate::proc::hold_exit();
        let path = root.join(WORKTREE);
        remove_worktree(root, &path);
        let p = path.to_string_lossy().into_owned();
        git(root, &["worktree", "add", "--detach", &p, sha])?;
        Ok(Worktree {
            root: root.to_path_buf(),
            path,
            _hold: hold,
        })
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        remove_worktree(&self.root, &self.path);
    }
}

/// Retire la copie `path` (lien `node_modules` d'abord : jamais suivi), puis les références
/// mortes ; sans effet si elle n'existe pas. Lancé même après une demande d'arrêt
/// ([`crate::proc::cleanup_limited`]).
fn remove_worktree(root: &Path, path: &Path) {
    let link = path.join("app/node_modules");
    if link.is_symlink() {
        let _ = std::fs::remove_file(&link);
    }
    let git_cleanup = |args: &[&std::ffi::OsStr]| {
        crate::proc::cleanup_limited(
            "git worktree",
            Command::new("git").args(args).current_dir(root),
            GIT_LIMIT,
        )
        .unwrap_or(false)
    };
    if path.exists()
        && !git_cleanup(&[
            "worktree".as_ref(),
            "remove".as_ref(),
            "--force".as_ref(),
            path.as_os_str(),
        ])
    {
        eprintln!(
            "copie temporaire {} non retirée : `git worktree remove --force` à relancer",
            path.display()
        );
    }
    git_cleanup(&["worktree".as_ref(), "prune".as_ref()]);
}

/// `cargo xtask nav-bisect` : mesure chaque commit, imprime son résumé ; vrai si tous ont été
/// mesurés (le verdict « bon » ou « mauvais » n'est pas un échec de la commande).
pub fn run(root: &Path, args: &BisectArgs) -> anyhow::Result<bool> {
    anyhow::ensure!((1..=10).contains(&args.runs), "--runs : de 1 à 10 tours");
    let corpus = std::env::var_os("MA_CORPUS_DIR")
        .map_or_else(|| root.join("corpus/generated"), PathBuf::from);
    anyhow::ensure!(
        corpus.join("uhd_big.ts").is_file(),
        "{} absent : lancer cargo xtask corpus gen --big",
        corpus.join("uhd_big.ts").display()
    );
    crate::proc::install_stop_handler()?;
    let (version, feature) = crate::ci::libavcodec_feature()?;
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let mut ok = true;
    for c in &args.commits {
        let sha = git(root, &["rev-parse", "--verify", &format!("{c}^{{commit}}")])?
            .trim()
            .to_owned();
        match point(root, &sha, feature, &corpus, args.runs) {
            Ok(p) => {
                println!(
                    "==> {} {} : précédent p95 médian {:.0} ms, suivant {:.0} ms ⇒ {}",
                    &p.commit[..12],
                    p.subject,
                    p.prev_p95_median,
                    p.next_p95_median,
                    if p.bad { "mauvais" } else { "bon" }
                );
                let line = serde_json::to_string(&p)? + "\n";
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(root.join(DIR).join("summary.jsonl"))?
                    .write_all(line.as_bytes())?;
            }
            Err(e) => {
                eprintln!("==> {sha} : non mesuré : {e:#}");
                ok = false;
            }
        }
    }
    Ok(ok)
}

/// Construit l'interface et le binaire de `sha` dans sa copie temporaire, lance le banc, rend le
/// résultat ; la copie est retirée au retour.
fn point(root: &Path, sha: &str, feature: &str, corpus: &Path, runs: u32) -> anyhow::Result<Point> {
    let subject = git(root, &["log", "-1", "--format=%s", sha])?
        .trim()
        .to_owned();
    println!("==> {sha} {subject}");
    let dir = root.join(DIR).join(sha);
    if dir.join(BUILT).is_file() {
        println!(
            "==> binaire et interface déjà construits : {}",
            dir.display()
        );
    } else {
        build_point(root, sha, feature, &dir)?;
    }
    // Un dossier par passage : un commit mesuré plusieurs fois (A, B, A…) garde chaque passage.
    let n = next_run(
        std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned()),
    );
    let out = dir.join(format!("run-{n}"));
    let (env, remove) = bench_env(
        &out,
        &dir.join("media-analyzer"),
        &dir.join("dist"),
        corpus,
        runs,
    );
    let mut c = Command::new("npm");
    c.args(["run", "e2e:tauri"])
        .envs(env)
        .current_dir(root.join("app"));
    for v in remove {
        c.env_remove(v);
    }
    let bench_ok = crate::proc::run_limited("banc de bisection", &mut c, bench_limit(runs))?;
    let window: serde_json::Value = std::fs::read_to_string(out.join("window.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or_else(|| anyhow::anyhow!("banc sans window.json (journal ci-dessus)"))?;
    if !bench_ok {
        eprintln!("avertissement : le banc a échoué ; séries absentes comptées NaN");
    }
    let mut p = point_of(sha, &subject, &window, runs);
    p.run = format!("run-{n}");
    Ok(p)
}

/// Numéro du passage suivant : plus grand `run-<n>` existant + 1 (0 sans passage), jamais celui
/// d'un dossier restant après un retrait.
pub fn next_run(names: impl Iterator<Item = String>) -> usize {
    names
        .filter_map(|n| n.strip_prefix("run-").and_then(|i| i.parse::<usize>().ok()))
        .max()
        .map_or(0, |m| m + 1)
}

/// Marque d'un dossier de commit complet (binaire et interface copiés).
const BUILT: &str = "built";

/// Construit l'interface et le binaire de `sha` dans sa copie temporaire, les copie dans `dir`
/// (`media-analyzer`, `dist/`) ; la copie temporaire est retirée au retour, même en échec.
fn build_point(root: &Path, sha: &str, feature: &str, dir: &Path) -> anyhow::Result<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    let wt = Worktree::add(root, sha)?;
    let app = wt.path.join("app");
    // Dépendances de l'interface : celles de la copie courante si le verrou est le même (lien),
    // sinon installées (`npm ci`).
    let same_lock = std::fs::read(root.join("app/package-lock.json"))?
        == std::fs::read(app.join("package-lock.json"))?;
    if same_lock && root.join("app/node_modules").is_dir() {
        std::os::unix::fs::symlink(root.join("app/node_modules"), app.join("node_modules"))?;
    } else {
        step(
            "npm ci",
            Command::new("npm").arg("ci").current_dir(&app),
            NPM_CI_LIMIT,
        )?;
    }
    step(
        "npm run build",
        Command::new("npm").args(["run", "build"]).current_dir(&app),
        NPM_BUILD_LIMIT,
    )?;
    let ffmpeg_env = crate::ci::ffmpeg_link_env(crate::ci::embedded_ffmpeg()?.as_deref());
    let mut build = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    build
        .args(["build", "--release", "-p", "ma-app", "--features"])
        .arg(format!("ma-ffmpeg/{feature},test-hooks"))
        .arg("--target-dir")
        .arg(root.join(BUILD))
        .envs(ffmpeg_env)
        .current_dir(&wt.path);
    step("cargo build", &mut build, CARGO_BUILD_LIMIT)?;
    std::fs::copy(
        root.join(BUILD).join("release/media-analyzer"),
        dir.join("media-analyzer"),
    )?;
    copy_dir(&app.join("dist"), &dir.join("dist"))?;
    std::fs::write(dir.join(BUILT), format!("{sha}\n"))?;
    drop(wt);
    Ok(())
}

/// Copie récursive de `from` dans `to` (fichiers et dossiers seulement ; un lien est refusé).
fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let kind = e.file_type()?;
        let dest = to.join(e.file_name());
        if kind.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), dest)?;
        } else {
            anyhow::bail!("{} : ni fichier ni dossier", e.path().display());
        }
    }
    Ok(())
}

fn step(name: &str, cmd: &mut Command, limit: Duration) -> anyhow::Result<()> {
    println!("==> {name} (limite {} s)", limit.as_secs());
    anyhow::ensure!(
        crate::proc::run_limited(name, cmd, limit)?,
        "échec : {name}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn next_run_follows_the_highest_index() {
        let names = |v: &[&str]| {
            v.iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>()
                .into_iter()
        };
        assert_eq!(next_run(names(&[])), 0);
        assert_eq!(next_run(names(&["run-0", "run-2", "dist", "built"])), 3);
        assert_eq!(next_run(names(&["run-x", "media-analyzer"])), 0);
    }

    #[test]
    fn bench_limit_covers_the_load_guard_of_every_series() {
        // 3 tours de 4 séries : 30 min de garde et 2 min de pas chacune, plus 45 min.
        assert_eq!(bench_limit(3), Duration::from_mins(45 + 12 * 32));
        assert!(bench_limit(1) < bench_limit(2));
    }

    #[test]
    fn median_of_odd_even_and_missing_values() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), 2.5);
        assert_eq!(median(&[f64::NAN, 5.0]), 5.0);
        assert!(median(&[]).is_nan());
    }

    #[test]
    fn bad_when_either_median_is_over_its_limit_or_missing() {
        assert!(!is_bad(95.0, 70.0));
        assert!(is_bad(95.1, 60.0));
        assert!(is_bad(80.0, 70.1));
        assert!(is_bad(f64::NAN, 60.0));
        assert!(is_bad(80.0, f64::NAN));
    }

    #[test]
    fn point_reads_each_run_and_split() {
        let series = |name: &str, p95: f64| {
            json!({
                "name": name, "p50": 50.0, "p95": p95, "max": p95 + 10.0, "badPixels": 0,
                "launchLoad": 0.5, "endLoad": 0.9,
                "split": {
                    "engine": {"p50": 30.0, "p95": 40.0, "max": 41.0},
                    "page": {"p50": 15.0, "p95": 20.0, "max": 22.0},
                    "toRequest": {"p50": 2.0, "p95": 3.0, "max": 4.0},
                    "requestCall": {"p50": 1.0, "p95": 2.0, "max": 3.0},
                    "navTargets": {"p50": 1.0, "p95": 2.0, "max": 3.0}
                }
            })
        };
        let w = json!({
            "uhdMode": "hardware",
            "series": [
                series("uhd_big:bisect-next-0", 60.0), series("uhd_big:bisect-prev-0", 120.0),
                series("uhd_big:bisect-next-1", 65.0), series("uhd_big:bisect-prev-1", 90.0),
                series("uhd_big:bisect-next-2", 62.0), series("uhd_big:bisect-prev-2", 100.0),
                series("uhd_big:bisect-jump-1", 300.0), series("uhd_big:bisect-next200-2", 70.0),
            ]
        });
        let p = point_of("abc", "sujet", &w, 3);
        assert_eq!(p.mode.as_deref(), Some("hardware"));
        assert_eq!(p.prev_p95_median, 100.0);
        assert_eq!(p.next_p95_median, 62.0);
        assert!(p.bad);
        assert_eq!(p.prev[1].engine.p95, 40.0);
        assert_eq!(p.prev[1].page.p50, 15.0);
        assert_eq!(p.next[2].whole.max, 72.0);
        assert_eq!(p.next[0].launch_load, 0.5);
        assert_eq!(p.jump[1].whole.p95, 300.0);
        assert!(p.jump[0].whole.p95.is_nan());
        assert_eq!(p.next200[2].engine.p95, 40.0);
    }

    #[test]
    fn missing_runs_make_a_point_bad() {
        let w = json!({ "series": [ { "name": "uhd_big:bisect-next-0", "p95": 40.0 } ] });
        let p = point_of("abc", "sujet", &w, 1);
        assert!(p.prev_p95_median.is_nan());
        assert!(p.bad);
    }

    #[test]
    fn bench_env_never_reaches_the_real_screen() {
        let (env, remove) = bench_env(
            Path::new("/o"),
            Path::new("/b"),
            Path::new("/u"),
            Path::new("/c"),
            3,
        );
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("MA_MEASURE_GREP"), Some("@bisect"));
        assert_eq!(get("MA_MEASURE_BISECT_RUNS"), Some("3"));
        assert_eq!(get("MA_E2E_BIN"), Some("/b"));
        assert_eq!(get("MA_E2E_STATIC"), Some("/u"));
        assert!(get("MA_MEASURE_SCREEN").is_none());
        assert!(remove.contains(&"MA_MEASURE_SCREEN") && remove.contains(&"WAYLAND_DISPLAY"));
    }
}
