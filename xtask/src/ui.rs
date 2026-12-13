//! Étapes de l'interface (`app/`) dans `cargo xtask ci` et `cargo xtask ui check`.
//!
//! Ordre : installation, types, lint, licences npm, Vitest, construction du mock et Playwright sur
//! le mock, puis les étapes du pont (construction de `ma-bridge` et de l'application, Playwright
//! sur le pont), « sans objet » tant que `app/tests/bridge/` n'a aucun test. Les résultats JSON
//! (`target/ui/*.json`) sont rendus pour la traçabilité, seulement ceux réellement produits.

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
const BRIDGE_STEPS: [&str; 3] = ["build ma-bridge", "build app", "playwright bridge"];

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
const VITEST_JSON: &str = "target/ui/vitest.json";
const PLAYWRIGHT_MOCK_JSON: &str = "target/ui/playwright-mock.json";
const PLAYWRIGHT_BRIDGE_JSON: &str = "target/ui/playwright-bridge.json";

/// Résultats rendus par les étapes : fichiers et niveau, `None` si une étape a échoué.
pub type Produced = Option<Vec<(Level, PathBuf)>>;

/// Étapes de l'interface dans l'ordre de la CI.
pub fn ci_steps(root: &Path) -> Vec<UiStep> {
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
            args: ["build", "-p", "ma-bridge"].map(String::from).to_vec(),
            cwd: root.to_path_buf(),
            env: Vec::new(),
        },
        npm("build app", &["run", "build"]),
        npm("playwright bridge", &["run", "e2e:bridge"]),
    ]
}

/// Vrai si `app/tests/bridge/` contient au moins un test Playwright (`*.spec.ts`).
pub fn bridge_active(root: &Path) -> bool {
    walkdir::WalkDir::new(root.join("app/tests/bridge"))
        .into_iter()
        .filter_map(Result::ok)
        .any(|e| e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(".spec.ts"))
}

/// Fichiers de résultats produits par les étapes de l'interface, avec leur niveau.
pub fn produced_results(root: &Path, bridge: bool) -> Vec<(Level, PathBuf)> {
    let mut files = vec![VITEST_JSON, PLAYWRIGHT_MOCK_JSON];
    if bridge {
        files.push(PLAYWRIGHT_BRIDGE_JSON);
    }
    files
        .into_iter()
        .map(|f| (Level::Ui, root.join(f)))
        .collect()
}

/// Le navigateur Chromium de Playwright est-il installé (chemin donné par `@playwright/test`) ?
fn playwright_browsers(app: &Path) -> Browsers {
    let status = Command::new("node")
        .args([
            "-e",
            "const { chromium } = require('@playwright/test'); \
             process.exit(require('node:fs').existsSync(chromium.executablePath()) ? 0 : 1);",
        ])
        .current_dir(app)
        .status();
    match status {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Browsers::NodeMissing,
        Ok(s) if s.success() => Browsers::Present,
        _ => Browsers::Missing,
    }
}

/// Lance une étape ; affiche son nom en cas d'échec (programme introuvable compris).
fn run_step(step: &UiStep, extra_args: &[&str]) -> bool {
    println!("==> {}", step.name);
    let program = if step.program == "cargo" {
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
    } else {
        step.program.to_owned()
    };
    let status = Command::new(program)
        .args(&step.args)
        .args(extra_args)
        .envs(step.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&step.cwd)
        .status();
    let ok = match status {
        Ok(s) => s.success(),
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
    run_with(root, features, with_bridge, &playwright_browsers, &run_step)
}

/// [`run`] avec la vérification des navigateurs et l'exécution d'une étape injectées (tests).
fn run_with(
    root: &Path,
    features: &str,
    with_bridge: bool,
    browsers: &dyn Fn(&Path) -> Browsers,
    exec: &dyn Fn(&UiStep, &[&str]) -> bool,
) -> anyhow::Result<Produced> {
    std::fs::create_dir_all(root.join("target/ui"))?;
    // Aucun résultat d'une exécution précédente ne doit atteindre la traçabilité.
    for (_, f) in produced_results(root, true) {
        if f.exists() {
            std::fs::remove_file(&f)?;
        }
    }
    let bridge = with_bridge && bridge_active(root);
    for step in ci_steps(root) {
        let is_bridge = BRIDGE_STEPS.contains(&step.name);
        if is_bridge && !with_bridge {
            continue;
        }
        if is_bridge && !bridge {
            println!(
                "==> {} : sans objet (aucun test dans app/tests/bridge/)",
                step.name
            );
            continue;
        }
        if step.name.starts_with("playwright")
            && let Some(msg) = browsers(&step.cwd).failure()
        {
            eprintln!("{msg}");
            eprintln!("échec de l'étape : {}", step.name);
            return Ok(None);
        }
        let extra: &[&str] = if step.name == "build ma-bridge" {
            &["--features", features]
        } else {
            &[]
        };
        if !exec(&step, extra) {
            return Ok(None);
        }
    }
    Ok(Some(produced_results(root, bridge)))
}

/// Étapes de l'interface de `cargo xtask ci` (`features` : celles du moteur, pour `ma-bridge`).
/// `None` : une étape a échoué (son nom est affiché).
pub fn run_ci(root: &Path, features: &str) -> anyhow::Result<Produced> {
    run(root, features, true)
}

/// `cargo xtask ui check` : les étapes de l'interface sans celles du pont.
pub fn check(root: &Path) -> anyhow::Result<bool> {
    let produced = run(root, "", false)?;
    if let Some(files) = &produced {
        for (_, f) in files {
            println!("    résultats : {}", f.display());
        }
    }
    Ok(produced.is_some())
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

    #[test]
    fn ui_steps_run_in_order() {
        let root = Path::new("/repo");
        let steps = ci_steps(root);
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
                "build app",
                "playwright bridge",
            ]
        );
        let app = root.join("app");
        for s in &steps {
            let expected_cwd = if s.name == "build ma-bridge" {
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
        assert_eq!(args("build ma-bridge"), ["build", "-p", "ma-bridge"]);
        assert!(BRIDGE_STEPS.iter().all(|b| names(&steps).contains(b)));
    }

    #[test]
    fn bridge_steps_are_inactive_without_bridge_tests() {
        // De la Tâche 1 à la Tâche 4, `app/tests/bridge/` n'a aucun test : étapes « sans objet »,
        // et aucun JSON du pont n'est passé à la traçabilité.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ui/no-bridge");
        assert!(!bridge_active(&root));
        let produced: Vec<PathBuf> = produced_results(&root, false)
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
            produced_results(&root, true).last().unwrap().1,
            root.join("target/ui/playwright-bridge.json")
        );
    }

    /// Exécute les étapes sans le pont avec une vérification des navigateurs simulée ; rend le
    /// résultat et les noms des étapes lancées.
    fn run_fake(browsers: Browsers) -> (Produced, Vec<&'static str>) {
        let root =
            std::env::temp_dir().join(format!("xtask-ui-{}-{browsers:?}", std::process::id()));
        let ran = std::cell::RefCell::new(Vec::new());
        let out = run_with(&root, "", false, &|_| browsers, &|s, _| {
            ran.borrow_mut().push(s.name);
            true
        })
        .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        (out, ran.into_inner())
    }

    #[test]
    fn missing_playwright_browsers_stop_before_playwright() {
        for (browsers, msg) in [
            (Browsers::Missing, PLAYWRIGHT_MISSING),
            (Browsers::NodeMissing, NODE_MISSING),
        ] {
            let (out, ran) = run_fake(browsers);
            assert_eq!(out, None);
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
        assert_eq!(out.map(|v| v.len()), Some(2));
    }
}
