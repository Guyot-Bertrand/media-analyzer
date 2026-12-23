//! Étapes de l'interface (`app/`) dans `cargo xtask ci` et `cargo xtask ui check` ; pont local de
//! développement (`cargo xtask ui serve`).
//!
//! Ordre : installation, types, lint, licences npm, Vitest, construction du mock et Playwright sur
//! le mock, puis les étapes du pont (construction de `ma-bridge` et de l'application, Playwright
//! sur le pont), « sans objet » tant que `app/tests/bridge/` n'a aucun test, puis celles de la
//! fenêtre Tauri (construction de `media-analyzer` avec ses crochets de test, bout en bout
//! `WebdriverIO` sous Xvfb), « sans objet » tant que `app/tests/tauri/` n'a aucun `*.e2e.ts`. Après
//! la construction de l'application, `dist/` (servie par le pont et la fenêtre) est contrôlée : ni
//! le mock ni les enregistrements n'y figurent. Les résultats JSON (`target/ui/*.json`) sont rendus
//! pour la traçabilité, seulement ceux réellement produits.

use crate::requirements::Level;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Une étape de l'interface : programme, arguments, dossier et variables d'environnement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiStep {
    pub name: &'static str,
    pub program: &'static str,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

/// Étapes du pont : « sans objet » tant que `app/tests/bridge/` n'a aucun test (Tâche 5).
const BRIDGE_STEPS: [&str; 4] = [
    "build ma-bridge",
    "build test-http-server",
    "build app",
    "playwright bridge",
];

/// Étapes de la fenêtre Tauri : « sans objet » tant que `app/tests/tauri/` n'a aucun `*.e2e.ts`.
const TAURI_STEPS: [&str; 2] = ["build media-analyzer", "bout en bout Tauri"];

/// Outils des tests bout en bout de la fenêtre : programme et ce qui le fournit.
const TAURI_TOOLS: [(&str, &str); 4] = [
    ("xvfb-run", "paquet xvfb / xorg-x11-server-Xvfb"),
    ("tauri-driver", "cargo install tauri-driver --locked"),
    (
        "WebKitWebDriver",
        "paquet webkit2gtk-driver / webkit2gtk4.1",
    ),
    ("dbus-daemon", "paquet dbus"),
];

/// Message d'échec quand les navigateurs de Playwright ne sont pas installés.
const PLAYWRIGHT_MISSING: &str =
    "navigateurs Playwright absents : npx playwright install chromium (BUILD.md)";
/// Message d'échec quand `node` est introuvable (vérification préalable de Playwright).
const NODE_MISSING: &str = "node introuvable : installer Node 24 (BUILD.md)";

/// Résultat de la vérification préalable des étapes Playwright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Browsers {
    Present,
    Missing,
    NodeMissing,
}

impl Browsers {
    /// Message d'échec, `None` si les navigateurs sont là.
    fn failure(self) -> Option<&'static str> {
        match self {
            Browsers::Present => None,
            Browsers::Missing => Some(PLAYWRIGHT_MISSING),
            Browsers::NodeMissing => Some(NODE_MISSING),
        }
    }
}

/// Résultats JSON, relatifs à la racine du dépôt (écrits par les scripts npm de `app/`).
pub(crate) const VITEST_JSON: &str = "target/ui/vitest.json";
pub(crate) const PLAYWRIGHT_MOCK_JSON: &str = "target/ui/playwright-mock.json";
pub(crate) const PLAYWRIGHT_BRIDGE_JSON: &str = "target/ui/playwright-bridge.json";
/// Rapports JSON des sessions `WebdriverIO` fusionnés (`app/tests/tauri/wdio.conf.ts`), niveau `e2e`.
pub(crate) const TAURI_E2E_JSON: &str = "target/ui/tauri-e2e.json";
/// Rapports JSON de chaque session `WebdriverIO` (`results-<cid>.json`, avant fusion).
pub(crate) const TAURI_E2E_DIR: &str = "target/ui/tauri-e2e";

/// Étapes de tests de l'interface : en échec avec des échecs consignés dans leur fichier de
/// résultats, elles n'arrêtent pas la passe (`cargo xtask ci --rerun-failed` les relance).
pub(crate) const UI_TEST_STEPS: [&str; 4] = [
    "vitest",
    "playwright mock",
    "playwright bridge",
    "bout en bout Tauri",
];

/// Résultats des étapes allées au bout : fichiers et niveau, étapes de tests en échec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiResults {
    pub files: Vec<(Level, PathBuf)>,
    pub failed_tests: Vec<&'static str>,
}

/// Résultats rendus par les étapes ; `Err(étape)` si une étape a arrêté la passe (hors tests, ou
/// étape de tests sans échec consigné dans son fichier de résultats).
pub type Produced = Result<UiResults, &'static str>;

/// Étapes de l'interface dans l'ordre de la CI ; `corpus` : dossier du corpus généré, passé à
/// Playwright sur le pont (`MA_CORPUS_DIR`) avec le binaire du pont (`MA_BRIDGE_BIN`), et aux
/// tests de la fenêtre avec le binaire `media-analyzer` du banc (`MA_E2E_BIN`) et `dist/`
/// (`MA_E2E_STATIC`) ; leur pseudo-langue (`pseudo.e2e.ts`) sert `dist-mock/`, à côté de `dist/`,
/// construit plus tôt par l'étape « build mock ».
#[allow(clippy::too_many_lines)]
pub fn ci_steps(root: &Path, corpus: &Path) -> Vec<UiStep> {
    let app = root.join("app");
    let npm = |name: &'static str, args: &[&str]| UiStep {
        name,
        program: "npm",
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        cwd: app.clone(),
        env: Vec::new(),
    };
    vec![
        npm("npm ci", &["ci"]),
        npm("types", &["run", "typecheck"]),
        npm("lint", &["run", "lint"]),
        npm("licences npm", &["run", "licenses"]),
        npm("vitest", &["run", "test:unit"]),
        npm("build mock", &["run", "build:mock"]),
        npm("playwright mock", &["run", "e2e:mock"]),
        UiStep {
            name: "build ma-bridge",
            program: "cargo",
            args: [
                "build".to_owned(),
                "-p".to_owned(),
                "ma-bridge".to_owned(),
                "--target-dir".to_owned(),
                e2e_target(root).to_string_lossy().into_owned(),
            ]
            .to_vec(),
            cwd: root.to_path_buf(),
            env: Vec::new(),
        },
        // Serveur HTTP local des parcours OTT (`hls.spec.ts`, `hls.e2e.ts`) : corpus HLS servi en
        // local, aucune requête vers Internet.
        UiStep {
            name: "build test-http-server",
            program: "cargo",
            args: [
                "build",
                "-p",
                "ma-testkit",
                "--features",
                "http",
                "--bin",
                "test-http-server",
                "--target-dir",
            ]
            .iter()
            .map(|a| (*a).to_owned())
            .chain([e2e_target(root).to_string_lossy().into_owned()])
            .collect(),
            cwd: root.to_path_buf(),
            env: Vec::new(),
        },
        npm("build app", &["run", "build"]),
        UiStep {
            env: vec![
                (
                    "MA_BRIDGE_BIN".to_owned(),
                    e2e_bridge_bin(root).to_string_lossy().into_owned(),
                ),
                (
                    "MA_CORPUS_DIR".to_owned(),
                    corpus.to_string_lossy().into_owned(),
                ),
                (
                    "MA_TEST_HTTP_SERVER".to_owned(),
                    e2e_http_server_bin(root).to_string_lossy().into_owned(),
                ),
            ],
            ..npm("playwright bridge", &["run", "e2e:bridge"])
        },
        UiStep {
            name: "build media-analyzer",
            program: "cargo",
            args: [
                "build".to_owned(),
                "-p".to_owned(),
                "ma-app".to_owned(),
                "--target-dir".to_owned(),
                e2e_target(root).to_string_lossy().into_owned(),
            ]
            .to_vec(),
            cwd: root.to_path_buf(),
            env: Vec::new(),
        },
        UiStep {
            env: vec![
                (
                    "MA_E2E_BIN".to_owned(),
                    e2e_app_bin(root).to_string_lossy().into_owned(),
                ),
                (
                    "MA_E2E_STATIC".to_owned(),
                    app.join("dist").to_string_lossy().into_owned(),
                ),
                (
                    "MA_CORPUS_DIR".to_owned(),
                    corpus.to_string_lossy().into_owned(),
                ),
                (
                    "MA_TEST_HTTP_SERVER".to_owned(),
                    e2e_http_server_bin(root).to_string_lossy().into_owned(),
                ),
            ],
            ..npm("bout en bout Tauri", &["run", "e2e:tauri"])
        },
    ]
}

/// Ce qui, dans `dist` (construction servie par le pont), trahit le mock : `mock_miss` (genre
/// d'échec propre au mock) ou le chemin d'un enregistrement, `recordings/<nom>.json` (clé de
/// l'`import.meta.glob` de `mock.ts`) ; un nom de fichier du corpus seul (`ts_ref`) n'en est pas
/// un. Aussi la pseudo-langue (`⟦`, encadrement de `app/src/i18n/pseudo.ts`), réservée au
/// développement et au mock. Rend `fichier : motif` pour chaque fuite.
pub fn dist_leaks(dist: &Path, recordings: &Path) -> anyhow::Result<Vec<String>> {
    let mut needles = vec!["mock_miss".to_owned(), "\u{27E6}".to_owned()];
    for entry in std::fs::read_dir(recordings)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json")
            && let Some(stem) = path.file_stem()
        {
            needles.push(format!("recordings/{}.json", stem.to_string_lossy()));
        }
    }
    let mut leaks = Vec::new();
    for entry in walkdir::WalkDir::new(dist).sort_by_file_name() {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let bytes = std::fs::read(entry.path())?;
        let text = String::from_utf8_lossy(&bytes);
        for n in &needles {
            if text.contains(n.as_str()) {
                leaks.push(format!("{} : {n}", entry.path().display()));
            }
        }
    }
    Ok(leaks)
}

/// Contrôle de `app/dist` après sa construction ; affiche les fuites et rend faux s'il y en a.
fn dist_has_no_mock(root: &Path) -> anyhow::Result<bool> {
    println!("==> mock hors de dist");
    let leaks = dist_leaks(&root.join("app/dist"), &root.join("contract/recordings"))?;
    for l in &leaks {
        eprintln!("mock ou pseudo-langue dans la construction servie par le pont : {l}");
    }
    if !leaks.is_empty() {
        eprintln!("échec de l'étape : mock hors de dist");
    }
    Ok(leaks.is_empty())
}

/// Vrai si `app/tests/bridge/` contient au moins un test Playwright (`*.spec.ts`).
pub fn bridge_active(root: &Path) -> bool {
    walkdir::WalkDir::new(root.join("app/tests/bridge"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(".spec.ts"))
}

/// Vrai si `app/tests/tauri/` contient au moins un test de la fenêtre (`*.e2e.ts`).
pub fn tauri_active(root: &Path) -> bool {
    walkdir::WalkDir::new(root.join("app/tests/tauri"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(".e2e.ts"))
}

/// Fichiers de résultats produits par les étapes de l'interface, avec leur niveau : ceux de la
/// fenêtre (`tauri`) au niveau `e2e`.
pub fn produced_results(root: &Path, bridge: bool, tauri: bool) -> Vec<(Level, PathBuf)> {
    let mut files = vec![(Level::Ui, VITEST_JSON), (Level::Ui, PLAYWRIGHT_MOCK_JSON)];
    if bridge {
        files.push((Level::Ui, PLAYWRIGHT_BRIDGE_JSON));
    }
    if tauri {
        files.push((Level::E2e, TAURI_E2E_JSON));
    }
    files
        .into_iter()
        .map(|(level, f)| (level, root.join(f)))
        .collect()
}

/// Vrai si `program` est dans `PATH` (ou, pour `tauri-driver`, dans `~/.cargo/bin`, où
/// `cargo install` le met).
fn tool_present(program: &str) -> bool {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if program == "tauri-driver"
        && let Some(home) = std::env::var_os("HOME")
    {
        dirs.push(PathBuf::from(home).join(".cargo/bin"));
    }
    dirs.iter().any(|d| d.join(program).is_file())
}

/// Outils des tests de la fenêtre absents, avec ce qui les fournit.
fn tauri_tools_missing() -> Vec<String> {
    TAURI_TOOLS
        .iter()
        .filter(|(p, _)| !tool_present(p))
        .map(|(p, from)| format!("{p} ({from})"))
        .collect()
}

/// Message d'échec des tests de la fenêtre quand des outils manquent (jamais un saut en vert).
fn tauri_missing_message(missing: &[String]) -> String {
    format!(
        "bout en bout Tauri : outil(s) absent(s) : {} (BUILD.md §4)",
        missing.join(", ")
    )
}

/// Le navigateur Chromium de Playwright est-il installé (chemin donné par `@playwright/test`) ?
fn playwright_browsers(app: &Path) -> Browsers {
    if !tool_present("node") {
        return Browsers::NodeMissing;
    }
    let status = crate::proc::status_limited(
        "sonde Playwright",
        Command::new("node")
            .args([
                "-e",
                "const { chromium } = require('@playwright/test'); \
                 process.exit(require('node:fs').existsSync(chromium.executablePath()) ? 0 : 1);",
            ])
            .current_dir(app),
        PROBE_LIMIT,
    );
    match status {
        Ok(Some(s)) if s.success() => Browsers::Present,
        _ => Browsers::Missing,
    }
}

/// Variables du banc de mesure (`MA_MEASURE=1` le lance, environ 3 h) : retirées de chaque
/// étape, même exportées dans le shell ou posées par l'étape, pour que la CI ne lance jamais le
/// banc.
const BENCH_ENV: [&str; 3] = ["MA_MEASURE", "MA_MEASURE_GREP", "MA_MEASURE_REST_S"];

/// Commande de l'étape `step` (arguments `extra_args` en plus), sans les variables du banc
/// ([`BENCH_ENV`]).
fn step_command(step: &UiStep, extra_args: &[&str]) -> Command {
    let program = if step.program == "cargo" {
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
    } else {
        step.program.to_owned()
    };
    let mut cmd = Command::new(program);
    cmd.args(&step.args)
        .args(extra_args)
        .envs(step.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&step.cwd);
    for name in BENCH_ENV {
        cmd.env_remove(name);
    }
    cmd
}

/// Délai d'une étape de construction, d'installation ou de contrôle (un groupe qui le dépasse est
/// arrêté, l'étape échoue).
pub(crate) const BUILD_LIMIT: std::time::Duration = std::time::Duration::from_mins(60);
/// Délai d'une étape de tests (Vitest, Playwright, bout en bout Tauri).
pub(crate) const TEST_LIMIT: std::time::Duration = std::time::Duration::from_mins(90);
/// Délai d'une sonde courte (`node -e`, `pkg-config`, `vainfo`).
pub(crate) const PROBE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Délai de l'étape `name` : tests ([`TEST_LIMIT`]) ou le reste ([`BUILD_LIMIT`]).
fn step_limit(name: &str) -> std::time::Duration {
    if ["vitest", "playwright", "bout en bout"]
        .iter()
        .any(|t| name.starts_with(t))
    {
        TEST_LIMIT
    } else {
        BUILD_LIMIT
    }
}

/// Lance l'étape `step` ([`step_command`]) sous son délai ([`step_limit`]) ; rend `true` si elle
/// réussit.
pub(crate) fn run_step(step: &UiStep, extra_args: &[&str]) -> bool {
    println!("==> {}", step.name);
    let ok = match crate::proc::run_limited(
        step.name,
        &mut step_command(step, extra_args),
        step_limit(step.name),
    ) {
        Ok(ok) => ok,
        Err(e) => {
            eprintln!("{} : {e}", step.program);
            false
        }
    };
    if !ok {
        eprintln!("échec de l'étape : {}", step.name);
    }
    ok
}

/// Enchaîne les étapes ; `with_bridge` : inclut les étapes du pont (si `app/tests/bridge/` a des
/// tests). Rend les résultats produits, ou `None` au premier échec.
fn run(root: &Path, features: &str, with_bridge: bool) -> anyhow::Result<Produced> {
    let corpus = crate::corpus::corpus_dir(None);
    run_with(
        root,
        features,
        &corpus,
        with_bridge,
        &Checks {
            browsers: &playwright_browsers,
            tauri_tools: &tauri_tools_missing,
            failures: &|step| crate::ci::failures_recorded(root, step),
        },
        &run_step,
    )
}

/// Vérifications injectées (tests) : navigateurs de Playwright, outils de la fenêtre, échecs
/// consignés dans le fichier de résultats d'une étape de tests en échec.
struct Checks<'a> {
    browsers: &'a dyn Fn(&Path) -> Browsers,
    tauri_tools: &'a dyn Fn() -> Vec<String>,
    failures: &'a dyn Fn(&str) -> bool,
}

/// [`run`] avec les vérifications préalables et l'exécution d'une étape injectées (tests).
fn run_with(
    root: &Path,
    features: &str,
    corpus: &Path,
    with_bridge: bool,
    checks: &Checks<'_>,
    exec: &dyn Fn(&UiStep, &[&str]) -> bool,
) -> anyhow::Result<Produced> {
    std::fs::create_dir_all(root.join("target/ui"))?;
    // Aucun résultat d'une exécution précédente ne doit atteindre la traçabilité.
    for (_, f) in produced_results(root, true, true) {
        if f.exists() {
            std::fs::remove_file(&f)?;
        }
    }
    let wdio = root.join(TAURI_E2E_DIR);
    if wdio.exists() {
        std::fs::remove_dir_all(&wdio)?;
    }
    let mut failed_tests = Vec::new();
    let bridge = with_bridge && bridge_active(root);
    // La fenêtre sert `dist/`, construite avec les étapes du pont.
    let tauri = bridge && tauri_active(root);
    for step in ci_steps(root, corpus) {
        let is_bridge = BRIDGE_STEPS.contains(&step.name);
        let is_tauri = TAURI_STEPS.contains(&step.name);
        if (is_bridge || is_tauri) && !with_bridge {
            continue;
        }
        if is_bridge && !bridge {
            println!(
                "==> {} : sans objet (aucun test dans app/tests/bridge/)",
                step.name
            );
            continue;
        }
        if is_tauri && !tauri {
            println!(
                "==> {} : sans objet (aucun test *.e2e.ts dans app/tests/tauri/ ou pont inactif)",
                step.name
            );
            continue;
        }
        if step.name.starts_with("playwright")
            && let Some(msg) = (checks.browsers)(&step.cwd).failure()
        {
            eprintln!("{msg}");
            eprintln!("échec de l'étape : {}", step.name);
            return Ok(Err(step.name));
        }
        if step.name == TAURI_STEPS[0] {
            let missing = (checks.tauri_tools)();
            if !missing.is_empty() {
                eprintln!("{}", tauri_missing_message(&missing));
                eprintln!("échec de l'étape : {}", TAURI_STEPS[1]);
                return Ok(Err(TAURI_STEPS[1]));
            }
        }
        let bridge_features = e2e_bridge_features(features);
        let app_features = e2e_app_features(features);
        let extra: &[&str] = match step.name {
            "build ma-bridge" => &["--features", &bridge_features],
            "build media-analyzer" => &["--features", &app_features],
            _ => &[],
        };
        if !exec(&step, extra) {
            if UI_TEST_STEPS.contains(&step.name) && (checks.failures)(step.name) {
                println!("==> {} : tests en échec, la passe continue", step.name);
                failed_tests.push(step.name);
                continue;
            }
            return Ok(Err(step.name));
        }
        if step.name == "build app" && !dist_has_no_mock(root)? {
            return Ok(Err(step.name));
        }
    }
    Ok(Ok(UiResults {
        files: produced_results(root, bridge, tauri),
        failed_tests,
    }))
}

/// Features du pont du banc Playwright : celles du moteur, plus `test-hooks` de `ma-bridge`
/// (crochet `MA_TEST_HOLD_INDEX` du banc ; jamais dans le pont de `serve`). Nom nu, pas
/// `ma-bridge/test-hooks` : `ma-bridge` a une auto-dépendance de développement (tests
/// d'intégration, `Auth::Fixed`) que cargo viserait à la place, ignorée par `cargo build`.
fn e2e_bridge_features(features: &str) -> String {
    if features.is_empty() {
        "test-hooks".to_owned()
    } else {
        format!("{features},test-hooks")
    }
}

/// Features du binaire de la fenêtre du banc : celles du moteur, plus `test-hooks` de `ma-app`
/// (crochets `test_drop`, `MA_TEST_DIALOG`, `MA_TEST_LOG` de `ma-desktop` ; jamais livré). Nom
/// nu, pas `ma-app/test-hooks` : avec `-p ma-app`, cargo l'appliquerait à l'auto-dépendance de
/// développement de `ma-app`, ignorée par `cargo build` (binaire construit sans les crochets).
fn e2e_app_features(features: &str) -> String {
    if features.is_empty() {
        "test-hooks".to_owned()
    } else {
        format!("{features},test-hooks")
    }
}

/// Étapes de l'interface de `cargo xtask ci` (`features` : celles du moteur, pour `ma-bridge`).
/// `None` : une étape a échoué (son nom est affiché).
pub fn run_ci(root: &Path, features: &str) -> anyhow::Result<Produced> {
    run(root, features, true)
}

/// `cargo xtask ui check` : les étapes de l'interface, celles du pont comprises dès que
/// `app/tests/bridge/` a un test (pont construit avec la feature `ma-ffmpeg/<ffmpegN>` de la
/// libavcodec installée).
pub fn check(root: &Path) -> anyhow::Result<bool> {
    let features = if bridge_active(root) {
        format!("ma-ffmpeg/{}", crate::ci::libavcodec_feature()?.1)
    } else {
        String::new()
    };
    let produced = run(root, &features, true)?;
    if let Ok(r) = &produced {
        for (_, f) in &r.files {
            println!("    résultats : {}", f.display());
        }
    }
    Ok(produced.is_ok_and(|r| r.failed_tests.is_empty()))
}

/// Origine du serveur Vite de `cargo xtask ui serve --dev`.
pub const VITE_ORIGIN: &str = "http://127.0.0.1:5173";

/// Options de `cargo xtask ui serve`.
#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct ServeArgs {
    /// Construit le pont en mode release.
    #[arg(long)]
    pub release: bool,
    /// Serveur Vite (rechargement à chaud, proxy de `/media-analyzer/ws`, `/media-analyzer/bytes`
    /// et `/media-analyzer/host` vers le pont) au lieu de l'application construite.
    #[arg(long)]
    pub dev: bool,
    /// Port du pont sur 127.0.0.1 (0 : port libre).
    #[arg(long, default_value_t = 0)]
    pub port: u16,
}

/// Étapes de construction de `serve` : le pont (feature `ma-ffmpeg/<feature>`), l'installation
/// des paquets si `app/node_modules` manque, l'application (sauf `--dev`, où Vite la sert).
fn serve_build_steps(root: &Path, args: &ServeArgs, feature: &str, installed: bool) -> Vec<UiStep> {
    let app = root.join("app");
    let mut cargo_args: Vec<String> = ["build", "-p", "ma-bridge", "--features"]
        .map(String::from)
        .to_vec();
    cargo_args.push(format!("ma-ffmpeg/{feature}"));
    if args.release {
        cargo_args.push("--release".into());
    }
    let mut steps = vec![UiStep {
        name: "build ma-bridge",
        program: "cargo",
        args: cargo_args,
        cwd: root.to_path_buf(),
        env: Vec::new(),
    }];
    let npm = |name: &'static str, a: &[&str]| UiStep {
        name,
        program: "npm",
        args: a.iter().map(|x| (*x).to_owned()).collect(),
        cwd: app.clone(),
        env: Vec::new(),
    };
    if !installed {
        steps.push(npm("npm ci", &["ci"]));
    }
    if !args.dev {
        steps.push(npm("build app", &["run", "build"]));
    }
    steps
}

/// Dossier de construction (`CARGO_TARGET_DIR` ou `target/`), toujours absolu : un
/// `CARGO_TARGET_DIR` relatif est résolu, comme cargo le fait, contre le dossier courant de
/// xtask (sinon `MA_BRIDGE_BIN`, lu depuis `app/`, et le binaire de `serve` seraient introuvables).
pub(crate) fn target_dir(root: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_else(|_| root.to_path_buf());
    resolve_target_dir(root, std::env::var_os("CARGO_TARGET_DIR"), &cwd)
}

/// Cœur de [`target_dir`] : `env` (valeur de `CARGO_TARGET_DIR`) résolue contre `cwd`.
fn resolve_target_dir(root: &Path, env: Option<std::ffi::OsString>, cwd: &Path) -> PathBuf {
    match env {
        Some(dir) if !dir.is_empty() => cwd.join(dir),
        _ => root.join("target"),
    }
}

/// Binaire du pont construit par `serve` (`CARGO_TARGET_DIR` ou `target/`), sans crochet de test.
fn bridge_bin(root: &Path, release: bool) -> PathBuf {
    target_dir(root)
        .join(if release { "release" } else { "debug" })
        .join("ma-bridge")
}

/// Serveur HTTP de test des parcours OTT (`test-http-server` de `ma-testkit`, feature `http`),
/// construit à côté du pont du banc.
pub fn e2e_http_server_bin(root: &Path) -> PathBuf {
    e2e_target(root).join("debug").join("test-http-server")
}

/// Dossier de construction à part du pont du banc (`<target>/e2e`) : son binaire porte le crochet
/// `ma-bridge/test-hooks`, jamais celui de `<target>/debug`.
fn e2e_target(root: &Path) -> PathBuf {
    target_dir(root).join("e2e")
}

/// Binaire du pont du banc Playwright.
fn e2e_bridge_bin(root: &Path) -> PathBuf {
    e2e_target(root).join("debug").join("ma-bridge")
}

/// Binaire `media-analyzer` des tests de la fenêtre (crochets de test : jamais celui de
/// `<target>/debug`).
fn e2e_app_bin(root: &Path) -> PathBuf {
    e2e_target(root).join("debug").join("media-analyzer")
}

/// Arguments du pont : port, puis l'origine Vite (`--dev`) ou le dossier `app/dist`.
fn bridge_args(root: &Path, args: &ServeArgs) -> Vec<String> {
    let mut out = vec!["--port".to_owned(), args.port.to_string()];
    if args.dev {
        out.extend(["--dev-origin".to_owned(), VITE_ORIGIN.to_owned()]);
    } else {
        out.extend([
            "--static".to_owned(),
            root.join("app/dist").to_string_lossy().into_owned(),
        ]);
    }
    out
}

/// Origine du pont (`http://127.0.0.1:<port>`) et URL à ouvrir sous Vite (même chemin, préfixe
/// `/media-analyzer/` compris, et même requête), tirées de l'URL imprimée par le pont
/// (`http://127.0.0.1:<port>/media-analyzer/?token=<hex>`).
fn dev_urls(bridge_url: &str) -> Option<(String, String)> {
    let rest = bridge_url.strip_prefix("http://")?;
    let (authority, path) = rest.split_once('/')?;
    if authority.is_empty() || !path.contains('?') {
        return None;
    }
    Some((
        format!("http://{authority}"),
        format!("{VITE_ORIGIN}/{path}"),
    ))
}

/// Port du serveur Vite de `--dev` (celui de [`VITE_ORIGIN`]).
const VITE_PORT: u16 = 5173;

/// Attente maximale de l'URL imprimée par le pont.
const BRIDGE_URL_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Attente maximale du démarrage de Vite.
const VITE_START: std::time::Duration = std::time::Duration::from_secs(60);

/// Attend qu'un serveur écoute sur `addr` tant que `alive()` est vrai, au plus `timeout`.
fn wait_listening(
    addr: std::net::SocketAddr,
    mut alive: impl FnMut() -> bool,
    timeout: std::time::Duration,
) -> Result<(), String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if std::net::TcpStream::connect(addr).is_ok() {
            return Ok(());
        }
        if !alive() {
            return Err(format!(
                "le serveur s'est arrêté avant d'écouter sur {addr}"
            ));
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!("personne n'écoute sur {addr} après {timeout:?}"));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Fil qui fait tourner Vite dans son propre groupe de processus (relais vers le pont `base`),
/// jusqu'à sa fin ou jusqu'à `cancel` ; il rend ce que rend [`crate::proc::serve_group`].
fn spawn_vite(
    root: &Path,
    base: &str,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<anyhow::Result<crate::proc::Ended>> {
    let mut cmd = Command::new("npm");
    cmd.args(["run", "dev", "--", "--host", "127.0.0.1", "--port"])
        .arg(VITE_PORT.to_string())
        .arg("--strictPort")
        .env("MA_BRIDGE_URL", base)
        .current_dir(root.join("app"));
    std::thread::spawn(move || crate::proc::serve_group("Vite", &mut cmd, &cancel, |_| {}))
}

/// `cargo xtask ui serve` : construit le pont et l'application, lance le pont (et Vite avec
/// `--dev`), chacun dans son propre groupe de processus (module `proc`), imprime l'URL à ouvrir ;
/// rend la main quand le pont s'arrête. SIGINT ou SIGTERM de xtask arrêtent les deux groupes
/// (`proc::install_stop_handler`). L'URL (qui porte le jeton) n'est imprimée que si tout a démarré.
pub fn serve(root: &Path, args: &ServeArgs) -> anyhow::Result<bool> {
    use std::io::BufRead;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    crate::proc::install_stop_handler()?;
    let (version, feature) = crate::ci::libavcodec_feature()?;
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let installed = root.join("app/node_modules").is_dir();
    for step in serve_build_steps(root, args, feature, installed) {
        if !run_step(&step, &[]) {
            return Ok(false);
        }
    }
    let vite_addr = std::net::SocketAddr::from(([127, 0, 0, 1], VITE_PORT));
    if args.dev && std::net::TcpStream::connect(vite_addr).is_ok() {
        anyhow::bail!("port {VITE_PORT} déjà pris : arrêter le serveur qui l'occupe");
    }
    let bridge_cancel = Arc::new(AtomicBool::new(false));
    let (url_tx, url_rx) = std::sync::mpsc::channel::<String>();
    let bridge = {
        let mut cmd = Command::new(bridge_bin(root, args.release));
        cmd.args(bridge_args(root, args))
            .stdout(std::process::Stdio::piped());
        let cancel = Arc::clone(&bridge_cancel);
        std::thread::spawn(move || {
            crate::proc::serve_group("ma-bridge", &mut cmd, &cancel, |child| {
                let out = child.stdout.take().expect("sortie du pont");
                // Première ligne `URL: …` rendue au fil principal ; le reste de la sortie est
                // recopié (le tube ne doit jamais se remplir).
                std::thread::spawn(move || {
                    let mut url_tx = Some(url_tx);
                    for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                        match (line.strip_prefix("URL: "), url_tx.take()) {
                            (Some(u), Some(tx)) => {
                                let _ = tx.send(u.to_owned());
                            }
                            (_, tx) => {
                                url_tx = tx;
                                println!("{line}");
                            }
                        }
                    }
                });
            })
        })
    };
    let Ok(url) = url_rx.recv_timeout(BRIDGE_URL_WAIT) else {
        bridge_cancel.store(true, Ordering::SeqCst);
        let ended = bridge.join();
        if let Ok(Err(e)) = ended {
            return Err(e);
        }
        anyhow::bail!(
            "ma-bridge n'a pas imprimé son URL (arrêté, ou plus de {} s)",
            BRIDGE_URL_WAIT.as_secs()
        );
    };
    let vite_cancel = Arc::new(AtomicBool::new(false));
    let mut vite = None;
    let open = if args.dev {
        let started = dev_urls(&url)
            .ok_or_else(|| format!("URL du pont illisible : {url}"))
            .and_then(|(base, open)| {
                let thread = spawn_vite(root, &base, Arc::clone(&vite_cancel));
                let ready = wait_listening(vite_addr, || !thread.is_finished(), VITE_START)
                    .map_err(|e| format!("Vite : {e}"));
                vite = Some(thread);
                ready.map(|()| open)
            });
        match started {
            Ok(open) => open,
            Err(e) => {
                vite_cancel.store(true, Ordering::SeqCst);
                bridge_cancel.store(true, Ordering::SeqCst);
                if let Some(v) = vite {
                    let _ = v.join();
                }
                let _ = bridge.join();
                anyhow::bail!("{e}");
            }
        }
    } else {
        url
    };
    println!("URL: {open}");
    let status = bridge
        .join()
        .map_err(|_| anyhow::anyhow!("fil du pont interrompu"))?;
    vite_cancel.store(true, Ordering::SeqCst);
    if let Some(v) = vite {
        let _ = v.join();
    }
    Ok(status?.is_some_and(|s| s.success()))
}

// Contrôle des couleurs en dur : exécuté par le test `app_sources_have_no_hex_colors` (UI.THEME.01,
// dans l'étape des tests Rust de la CI), d'où `dead_code` hors des tests.

/// Couleur en dur relevée dans les sources de l'interface.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexHit {
    pub file: PathBuf,
    pub line: usize,
    pub text: String,
}

/// Remplace les commentaires par des blancs (fins de ligne conservées) : `/* … */` partout, `// …`
/// hors CSS. Les chaînes (`'…'`, `"…"`, gabarits) sont recopiées telles quelles : un `//` ou un
/// `/*` qu'elles contiennent n'ouvre pas de commentaire.
///
/// Limite connue : les littéraux d'expression régulière et le texte JSX ne sont pas reconnus. Un
/// `//` ou un `/*` qui y figure ouvre un commentaire : `//` masque la fin de la ligne, `/*` masque
/// tout jusqu'au prochain `*/` (fixture `nested/limits.tsx`). Un littéral de couleur ainsi masqué
/// échappe au contrôle ; écrire l'expression avec `\/` ou le texte JSX dans `{"…"}` l'évite.
#[cfg_attr(not(test), allow(dead_code))]
fn strip_comments(src: &str, line_comments: bool) -> String {
    let b: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '/' && b.get(i + 1) == Some(&'*') {
            let mut j = i + 2;
            while j < b.len() && !(b[j] == '*' && b.get(j + 1) == Some(&'/')) {
                j += 1;
            }
            let end = (j + 2).min(b.len());
            out.extend(
                b[i..end]
                    .iter()
                    .map(|c| if *c == '\n' { '\n' } else { ' ' }),
            );
            i = end;
        } else if line_comments && c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '"' || c == '\'' || c == '`' {
            // Chaîne : jusqu'au guillemet fermant non échappé (une chaîne simple s'arrête en fin de ligne).
            out.push(c);
            i += 1;
            while i < b.len() && b[i] != c && (c == '`' || b[i] != '\n') {
                if b[i] == '\\' && i + 1 < b.len() {
                    out.push(b[i]);
                    i += 1;
                }
                out.push(b[i]);
                i += 1;
            }
            if i < b.len() && b[i] == c {
                out.push(c);
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// Vrai si la ligne contient `#[0-9a-fA-F]{3,8}\b`, ou une fonction de couleur `rgb(`, `rgba(`,
/// `hsl(`, `hsla(` (casse indifférente, comme en CSS).
#[cfg_attr(not(test), allow(dead_code))]
fn has_color_literal(line: &str) -> bool {
    let b = line.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let hex = b.iter().enumerate().any(|(i, &c)| {
        if c != b'#' {
            return false;
        }
        let n = b[i + 1..]
            .iter()
            .take_while(|c| c.is_ascii_hexdigit())
            .count();
        (3..=8).contains(&n) && b.get(i + 1 + n).is_none_or(|&c| !word(c))
    });
    let lower = line.to_ascii_lowercase();
    hex || ["rgb(", "rgba(", "hsl(", "hsla("]
        .iter()
        .any(|f| lower.contains(f))
}

/// Couleurs en dur (`#hex`, `rgb(`, `rgba(`, `hsl(`, `hsla(`) dans les `.ts`, `.tsx` et `.css` de
/// `dir`, hors commentaires et hors `test/fixtures/` (fixtures synthétiques des tests).
///
/// Faux positifs possibles, tous dans le sens sûr (signalés à tort, jamais manqués) : champ privé
/// TypeScript fait de lettres hexadécimales (`#add`, `#face`), entité HTML numérique (`&#123;`) ;
/// la correction est de renommer le champ ou d'écrire le caractère lui-même.
#[cfg_attr(not(test), allow(dead_code))]
pub fn hex_colors(dir: &Path) -> Vec<HexHit> {
    let fixtures = dir.join("test/fixtures");
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| e.path() != fixtures && e.file_name() != "node_modules")
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "ts" || e == "tsx" || e == "css")
        })
        .collect();
    files.sort();
    let mut hits = Vec::new();
    for file in files {
        let Ok(src) = std::fs::read_to_string(&file) else {
            continue;
        };
        let css = file.extension().is_some_and(|e| e == "css");
        let code = strip_comments(&src, !css);
        for (n, (stripped, original)) in code.lines().zip(src.lines()).enumerate() {
            if has_color_literal(stripped) {
                hits.push(HexHit {
                    file: file.clone(),
                    line: n + 1,
                    text: original.trim().to_owned(),
                });
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue finale M6a R-I2 : un `CARGO_TARGET_DIR` relatif est résolu contre le dossier courant.
    #[test]
    fn relative_target_dir_is_resolved_against_the_current_dir() {
        let root = Path::new("/repo");
        let cwd = Path::new("/home/u/work");
        assert_eq!(
            resolve_target_dir(root, Some("build/t".into()), cwd),
            PathBuf::from("/home/u/work/build/t")
        );
        assert_eq!(
            resolve_target_dir(root, Some("/abs/t".into()), cwd),
            PathBuf::from("/abs/t")
        );
        assert_eq!(
            resolve_target_dir(root, None, cwd),
            PathBuf::from("/repo/target")
        );
        assert_eq!(
            resolve_target_dir(root, Some("".into()), cwd),
            PathBuf::from("/repo/target")
        );
        assert!(target_dir(root).is_absolute());
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ui/hex")
    }

    #[test]
    fn hex_scan_flags_literals_outside_tokens() {
        let hits = hex_colors(&fixtures());
        let got: Vec<(String, usize)> = hits
            .iter()
            .map(|h| {
                (
                    h.file
                        .strip_prefix(fixtures())
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    h.line,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("a.css".to_owned(), 3),
                ("nested/b.tsx".to_owned(), 4),
                ("nested/b.tsx".to_owned(), 5),
                ("nested/b.tsx".to_owned(), 6),
                ("nested/b.tsx".to_owned(), 7),
                ("nested/b.tsx".to_owned(), 8),
                ("nested/limits.tsx".to_owned(), 7),
            ]
        );
        assert!(hits[0].text.contains("#fff"), "{hits:?}");
        assert!(hits[1].text.contains("#C8323A"), "{hits:?}");
        assert!(hits[2].text.contains("rgba("), "{hits:?}");
        // Un `//` ou un `/*` dans une chaîne n'ouvre pas de commentaire.
        assert!(hits[3].text.contains("#abc"), "{hits:?}");
        // Fonctions de couleur : casse indifférente, `hsl(` et `hsla(` comme `rgb(`.
        assert!(hits[4].text.contains("RGB("), "{hits:?}");
        assert!(hits[5].text.contains("hsla("), "{hits:?}");
        // Limite fixée : après un `//` ou un `/*` dans une regex ou du texte JSX, rien n'est vu
        // jusqu'à la fin de la ligne ou au prochain `*/` (ligne 7 : hors de la zone masquée).
        assert!(hits[6].text.contains("#0f0"), "{hits:?}");
    }

    #[test]
    #[ma_trace::covers("UI.THEME.01")]
    fn app_sources_have_no_hex_colors() {
        let src = crate::repo_root().join("app/src");
        assert!(src.is_dir(), "{} absent", src.display());
        let hits = hex_colors(&src);
        assert!(hits.is_empty(), "couleurs en dur : {hits:?}");
    }

    fn names(steps: &[UiStep]) -> Vec<&'static str> {
        steps.iter().map(|s| s.name).collect()
    }

    /// Revue finale (m2) : les variables du banc n'atteignent jamais une étape, même posées par
    /// l'étape ou exportées (retirées de l'environnement hérité) ; les autres passent. Vérifié
    /// sur la commande, sans lancer de processus.
    #[test]
    fn steps_never_see_the_bench_variables() {
        let step = UiStep {
            name: "banc",
            program: "sh",
            args: Vec::new(),
            cwd: std::env::temp_dir(),
            env: BENCH_ENV
                .iter()
                .map(|n| ((*n).to_owned(), "1".to_owned()))
                .chain([("MA_OTHER".to_owned(), "1".to_owned())])
                .collect(),
        };
        let cmd = step_command(&step, &[]);
        let envs: std::collections::BTreeMap<_, _> = cmd.get_envs().collect();
        for name in BENCH_ENV {
            assert_eq!(envs.get(std::ffi::OsStr::new(name)), Some(&None), "{name}");
        }
        assert_eq!(
            envs.get(std::ffi::OsStr::new("MA_OTHER")),
            Some(&Some(std::ffi::OsStr::new("1")))
        );
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn ui_steps_run_in_order() {
        let root = Path::new("/repo");
        let steps = ci_steps(root, Path::new("/corpus"));
        assert_eq!(
            names(&steps),
            [
                "npm ci",
                "types",
                "lint",
                "licences npm",
                "vitest",
                "build mock",
                "playwright mock",
                "build ma-bridge",
                "build test-http-server",
                "build app",
                "playwright bridge",
                "build media-analyzer",
                "bout en bout Tauri",
            ]
        );
        let app = root.join("app");
        for s in &steps {
            let expected_cwd =
                if s.name.starts_with("build ") && !matches!(s.name, "build mock" | "build app") {
                    root
                } else {
                    &app
                };
            assert_eq!(s.cwd, expected_cwd, "{}", s.name);
        }
        let args = |n: &str| steps.iter().find(|s| s.name == n).unwrap().args.clone();
        assert_eq!(args("npm ci"), ["ci"]);
        assert_eq!(args("vitest"), ["run", "test:unit"]);
        assert_eq!(args("playwright mock"), ["run", "e2e:mock"]);
        assert_eq!(
            args("build ma-bridge"),
            [
                "build",
                "-p",
                "ma-bridge",
                "--target-dir",
                &e2e_target(root).to_string_lossy()
            ]
        );
        assert!(e2e_bridge_bin(root).ends_with("e2e/debug/ma-bridge"));
        assert_ne!(e2e_bridge_bin(root), bridge_bin(root, false));
        assert!(BRIDGE_STEPS.iter().all(|b| names(&steps).contains(b)));
        let env = |n: &str| steps.iter().find(|s| s.name == n).unwrap().env.clone();
        assert_eq!(
            env("playwright bridge"),
            [
                (
                    "MA_BRIDGE_BIN".to_owned(),
                    e2e_bridge_bin(root).to_string_lossy().into_owned()
                ),
                ("MA_CORPUS_DIR".to_owned(), "/corpus".to_owned()),
                (
                    "MA_TEST_HTTP_SERVER".to_owned(),
                    e2e_http_server_bin(root).to_string_lossy().into_owned()
                ),
            ]
        );
        assert_eq!(
            args("build test-http-server"),
            [
                "build",
                "-p",
                "ma-testkit",
                "--features",
                "http",
                "--bin",
                "test-http-server",
                "--target-dir",
                &e2e_target(root).to_string_lossy()
            ]
        );
        assert!(e2e_http_server_bin(root).ends_with("e2e/debug/test-http-server"));
        assert_eq!(env("playwright mock"), Vec::<(String, String)>::new());
        // Fenêtre Tauri : binaire du banc à part (`<target>/e2e`), `dist/`, corpus.
        assert_eq!(
            args("build media-analyzer"),
            [
                "build",
                "-p",
                "ma-app",
                "--target-dir",
                &e2e_target(root).to_string_lossy()
            ]
        );
        assert_eq!(args("bout en bout Tauri"), ["run", "e2e:tauri"]);
        assert!(e2e_app_bin(root).ends_with("e2e/debug/media-analyzer"));
        assert_eq!(
            env("bout en bout Tauri"),
            [
                (
                    "MA_E2E_BIN".to_owned(),
                    e2e_app_bin(root).to_string_lossy().into_owned()
                ),
                ("MA_E2E_STATIC".to_owned(), "/repo/app/dist".to_owned()),
                ("MA_CORPUS_DIR".to_owned(), "/corpus".to_owned()),
                (
                    "MA_TEST_HTTP_SERVER".to_owned(),
                    e2e_http_server_bin(root).to_string_lossy().into_owned()
                ),
            ]
        );
        assert!(TAURI_STEPS.iter().all(|b| names(&steps).contains(b)));
    }

    /// Vérifications préalables toutes satisfaites.
    const ALL_PRESENT: Checks<'static> = Checks {
        browsers: &|_| Browsers::Present,
        tauri_tools: &Vec::new,
        failures: &|_| false,
    };

    /// Racine temporaire d'un essai de `run_with` : `app/tests/bridge/` (avec un test si `bridge`),
    /// `app/dist/` et `contract/recordings/` (un enregistrement `ts_ref`).
    fn fake_root(tag: &str, bridge: bool) -> PathBuf {
        let root = std::env::temp_dir().join(format!("xtask-ui-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("app/tests/bridge")).unwrap();
        std::fs::create_dir_all(root.join("app/dist/assets")).unwrap();
        std::fs::create_dir_all(root.join("contract/recordings")).unwrap();
        std::fs::write(root.join("contract/recordings/ts_ref.json"), "{}").unwrap();
        std::fs::write(root.join("app/dist/assets/index.js"), "console.log(1)").unwrap();
        if bridge {
            std::fs::write(root.join("app/tests/bridge/smoke.spec.ts"), "").unwrap();
        }
        root
    }

    #[test]
    fn bridge_steps_run_with_the_engine_feature_once_a_bridge_test_exists() {
        let root = fake_root("bridge", true);
        assert!(bridge_active(&root));
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(
            &root,
            "ma-ffmpeg/ffmpeg7",
            Path::new("/corpus"),
            true,
            &ALL_PRESENT,
            &|s, extra| {
                ran.borrow_mut().push((s.name, extra.join(" ")));
                true
            },
        )
        .unwrap();
        let ran = ran.into_inner();
        let names: Vec<&str> = ran.iter().map(|(n, _)| *n).collect();
        assert_eq!(&names[names.len() - 4..], BRIDGE_STEPS);
        let extra = |n: &str| ran.iter().find(|(m, _)| *m == n).unwrap().1.clone();
        assert_eq!(
            extra("build ma-bridge"),
            "--features ma-ffmpeg/ffmpeg7,test-hooks"
        );
        assert_eq!(extra("playwright bridge"), "");
        assert_eq!(
            out.unwrap().files.last().unwrap().1,
            root.join("target/ui/playwright-bridge.json")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tauri_steps_follow_the_bridge_with_the_test_hooks() {
        let root = fake_root("tauri", true);
        std::fs::create_dir_all(root.join("app/tests/tauri")).unwrap();
        // Un outil de la fenêtre n'est pas un test : étapes encore sans objet.
        std::fs::write(root.join("app/tests/tauri/harness.ts"), "").unwrap();
        assert!(!tauri_active(&root));
        std::fs::write(root.join("app/tests/tauri/open.e2e.ts"), "").unwrap();
        assert!(tauri_active(&root));
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(
            &root,
            "ma-ffmpeg/ffmpeg7",
            Path::new("/corpus"),
            true,
            &ALL_PRESENT,
            &|s, extra| {
                ran.borrow_mut().push((s.name, extra.join(" ")));
                true
            },
        )
        .unwrap();
        let ran = ran.into_inner();
        let names: Vec<&str> = ran.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            &names[names.len() - 3..],
            [
                "playwright bridge",
                "build media-analyzer",
                "bout en bout Tauri"
            ]
        );
        assert_eq!(
            ran[names.len() - 2].1,
            "--features ma-ffmpeg/ffmpeg7,test-hooks"
        );
        assert_eq!(
            out.unwrap().files.last().unwrap(),
            &(Level::E2e, root.join("target/ui/tauri-e2e.json"))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Outils de la fenêtre absents : l'étape échoue avec un message qui les nomme, avant toute
    /// construction (jamais un saut en vert).
    #[test]
    fn missing_tauri_tools_fail_the_tauri_step() {
        let root = fake_root("tauri-tools", true);
        std::fs::create_dir_all(root.join("app/tests/tauri")).unwrap();
        std::fs::write(root.join("app/tests/tauri/quit.e2e.ts"), "").unwrap();
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(
            &root,
            "",
            Path::new("/corpus"),
            true,
            &Checks {
                browsers: &|_| Browsers::Present,
                tauri_tools: &|| {
                    vec!["tauri-driver (cargo install tauri-driver --locked)".to_owned()]
                },
                failures: &|_| false,
            },
            &|s, _| {
                ran.borrow_mut().push(s.name);
                true
            },
        )
        .unwrap();
        assert_eq!(out, Err("bout en bout Tauri"));
        assert_eq!(ran.into_inner().last(), Some(&"playwright bridge"));
        assert_eq!(
            tauri_missing_message(&["xvfb-run (paquet xvfb / xorg-x11-server-Xvfb)".to_owned()]),
            "bout en bout Tauri : outil(s) absent(s) : xvfb-run (paquet xvfb / \
             xorg-x11-server-Xvfb) (BUILD.md §4)"
        );
        assert_eq!(e2e_app_features(""), "test-hooks");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mock_in_the_bridge_build_fails_after_build_app() {
        let root = fake_root("leak", true);
        // Un nom du corpus seul (texte d'aide, chemin d'exemple) n'est pas une fuite.
        std::fs::write(root.join("app/dist/assets/help.js"), "\"ts_ref.ts\"").unwrap();
        assert_eq!(
            dist_leaks(&root.join("app/dist"), &root.join("contract/recordings")).unwrap(),
            Vec::<String>::new()
        );
        // Pseudo-langue (encadrement ⟦…⟧ de `i18n/pseudo.ts`) : propre au développement et au mock.
        std::fs::write(
            root.join("app/dist/assets/pseudo.js"),
            "const b = (t) => `\u{27E6}${t}\u{27E7}`; export const x = \"⟦\";",
        )
        .unwrap();
        let pseudo_js = root.join("app/dist/assets/pseudo.js").display().to_string();
        assert_eq!(
            dist_leaks(&root.join("app/dist"), &root.join("contract/recordings")).unwrap(),
            [format!("{pseudo_js} : ⟦")]
        );
        std::fs::remove_file(root.join("app/dist/assets/pseudo.js")).unwrap();
        std::fs::write(
            root.join("app/dist/assets/mock.js"),
            "const r = {\"../../../contract/recordings/ts_ref.json\": 1}; throw \"mock_miss\";",
        )
        .unwrap();
        let leaks = dist_leaks(&root.join("app/dist"), &root.join("contract/recordings")).unwrap();
        let mock_js = root.join("app/dist/assets/mock.js").display().to_string();
        assert_eq!(
            leaks,
            [
                format!("{mock_js} : mock_miss"),
                format!("{mock_js} : recordings/ts_ref.json")
            ]
        );
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(
            &root,
            "ma-ffmpeg/ffmpeg7",
            Path::new("/corpus"),
            true,
            &ALL_PRESENT,
            &|s, _| {
                ran.borrow_mut().push(s.name);
                true
            },
        )
        .unwrap();
        assert_eq!(out, Err("build app"));
        assert_eq!(ran.into_inner().last(), Some(&"build app"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn bridge_steps_are_inactive_without_bridge_tests() {
        // De la Tâche 1 à la Tâche 4, `app/tests/bridge/` n'a aucun test : étapes « sans objet »,
        // et aucun JSON du pont n'est passé à la traçabilité.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ui/no-bridge");
        assert!(!bridge_active(&root));
        let produced: Vec<PathBuf> = produced_results(&root, false, false)
            .into_iter()
            .map(|(level, p)| {
                assert_eq!(level, Level::Ui);
                p
            })
            .collect();
        assert_eq!(
            produced,
            [
                root.join("target/ui/vitest.json"),
                root.join("target/ui/playwright-mock.json"),
            ]
        );
        assert_eq!(
            produced_results(&root, true, false).last().unwrap().1,
            root.join("target/ui/playwright-bridge.json")
        );
        assert_eq!(
            produced_results(&root, true, true).last().unwrap(),
            &(Level::E2e, root.join("target/ui/tauri-e2e.json"))
        );
    }

    /// Exécute les étapes sans le pont avec une vérification des navigateurs simulée ; rend le
    /// résultat et les noms des étapes lancées.
    fn run_fake(browsers: Browsers) -> (Produced, Vec<&'static str>) {
        let root =
            std::env::temp_dir().join(format!("xtask-ui-{}-{browsers:?}", std::process::id()));
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(
            &root,
            "",
            Path::new("/corpus"),
            false,
            &Checks {
                browsers: &|_| browsers,
                tauri_tools: &Vec::new,
                failures: &|_| false,
            },
            &|s, _| {
                ran.borrow_mut().push(s.name);
                true
            },
        )
        .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        (out, ran.into_inner())
    }

    #[test]
    fn e2e_bridge_is_built_with_its_test_hooks() {
        assert_eq!(e2e_bridge_features(""), "test-hooks");
        assert_eq!(
            e2e_bridge_features("ma-ffmpeg/ffmpeg7"),
            "ma-ffmpeg/ffmpeg7,test-hooks"
        );
    }

    #[test]
    fn serve_builds_the_bridge_and_runs_it_on_the_app() {
        let root = Path::new("/repo");
        let built = ServeArgs::default();
        let steps = serve_build_steps(root, &built, "ffmpeg7", true);
        assert_eq!(names(&steps), ["build ma-bridge", "build app"]);
        assert_eq!(
            steps[0].args,
            [
                "build",
                "-p",
                "ma-bridge",
                "--features",
                "ma-ffmpeg/ffmpeg7"
            ]
        );
        assert_eq!(steps[0].cwd, root);
        assert_eq!(steps[1].args, ["run", "build"]);
        assert_eq!(steps[1].cwd, root.join("app"));
        assert_eq!(
            bridge_args(root, &built),
            ["--port", "0", "--static", "/repo/app/dist"]
        );

        let dev = ServeArgs {
            release: true,
            dev: true,
            port: 8123,
        };
        let steps = serve_build_steps(root, &dev, "ffmpeg6", false);
        assert_eq!(names(&steps), ["build ma-bridge", "npm ci"]);
        assert_eq!(steps[0].args.last().unwrap(), "--release");
        assert_eq!(
            bridge_args(root, &dev),
            ["--port", "8123", "--dev-origin", "http://127.0.0.1:5173"]
        );
        assert!(bridge_bin(root, true).ends_with("release/ma-bridge"));
        assert!(bridge_bin(root, false).ends_with("debug/ma-bridge"));
        // Préfixe d'URL du pont gardé sous Vite (base de la construction, relais du proxy).
        assert_eq!(
            dev_urls("http://127.0.0.1:8123/media-analyzer/?token=ab12"),
            Some((
                "http://127.0.0.1:8123".to_owned(),
                "http://127.0.0.1:5173/media-analyzer/?token=ab12".to_owned()
            ))
        );
        assert_eq!(dev_urls("http://127.0.0.1:8123/media-analyzer/"), None);
        assert_eq!(dev_urls("127.0.0.1:8123/media-analyzer/?token=ab12"), None);
    }

    #[test]
    fn vite_readiness_is_awaited_and_its_death_reported() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        assert_eq!(
            wait_listening(addr, || true, std::time::Duration::from_secs(5)),
            Ok(())
        );
        drop(listener);
        // Serveur mort avant d'écouter : échec immédiat, sans attendre l'échéance.
        let err = wait_listening(addr, || false, std::time::Duration::from_secs(3600)).unwrap_err();
        assert!(err.contains("s'est arrêté avant d'écouter"), "{err}");
        let err = wait_listening(addr, || true, std::time::Duration::ZERO).unwrap_err();
        assert!(err.starts_with("personne n'écoute"), "{err}");
    }

    #[test]
    fn missing_playwright_browsers_stop_before_playwright() {
        for (browsers, msg) in [
            (Browsers::Missing, PLAYWRIGHT_MISSING),
            (Browsers::NodeMissing, NODE_MISSING),
        ] {
            let (out, ran) = run_fake(browsers);
            assert_eq!(out, Err("playwright mock"));
            assert_eq!(ran.last(), Some(&"build mock"), "{ran:?}");
            assert_eq!(browsers.failure(), Some(msg));
        }
        assert_eq!(
            PLAYWRIGHT_MISSING,
            "navigateurs Playwright absents : npx playwright install chromium (BUILD.md)"
        );
        assert_eq!(
            NODE_MISSING,
            "node introuvable : installer Node 24 (BUILD.md)"
        );
        let (out, ran) = run_fake(Browsers::Present);
        assert_eq!(ran.last(), Some(&"playwright mock"));
        assert_eq!(out.map(|r| r.files.len()), Ok(2));
    }

    /// Une étape de tests en échec dont le fichier de résultats consigne les échecs n'arrête pas
    /// la passe : les étapes suivantes tournent, l'étape est rendue en échec de tests. Sans échec
    /// consigné (construction en échec, délai dépassé), elle arrête la passe.
    #[test]
    fn failed_test_steps_with_recorded_failures_let_the_pass_continue() {
        let root = fake_root("continue", true);
        std::fs::create_dir_all(root.join("app/tests/tauri")).unwrap();
        std::fs::write(root.join("app/tests/tauri/open.e2e.ts"), "").unwrap();
        for (recorded, expected_last) in [(true, "bout en bout Tauri"), (false, "vitest")] {
            let ran = std::cell::RefCell::new(Vec::new());
            let out = run_with(
                &root,
                "ma-ffmpeg/ffmpeg7",
                Path::new("/corpus"),
                true,
                &Checks {
                    browsers: &|_| Browsers::Present,
                    tauri_tools: &Vec::new,
                    failures: &|step| recorded && step == "vitest",
                },
                &|s, _| {
                    ran.borrow_mut().push(s.name);
                    s.name != "vitest"
                },
            )
            .unwrap();
            assert_eq!(ran.into_inner().last(), Some(&expected_last));
            if recorded {
                let r = out.unwrap();
                assert_eq!(r.failed_tests, ["vitest"]);
                assert_eq!(r.files.len(), 4);
            } else {
                assert_eq!(out, Err("vitest"));
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    #[test]
    fn test_steps_get_the_test_limit_and_the_rest_the_build_limit() {
        for t in [
            "vitest",
            "playwright mock",
            "playwright bridge",
            "bout en bout Tauri",
        ] {
            assert_eq!(step_limit(t), TEST_LIMIT, "{t}");
        }
        for b in [
            "npm ci",
            "build app",
            "types",
            "lint",
            "cargo deb",
            "build media-analyzer",
        ] {
            assert_eq!(step_limit(b), BUILD_LIMIT, "{b}");
        }
    }
}
