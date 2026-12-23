//! Pipeline de vérification locale (`cargo xtask ci`), identique à celui de la CI. Une partie
//! seulement avec `--rust` ou `--ui` ; `--rerun-failed` relance les seuls tests en échec de la
//! dernière passe ([`rerun`]).

mod rerun;
mod witness;

pub(crate) use rerun::failures_recorded;
use witness::{Part, PartRun, State, Witness};

use crate::requirements::Level;
use std::collections::BTreeMap;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Seuil de couverture des lignes pour les crates du moteur (`crates/ma-*`, hors `ma-trace`).
pub const COVERAGE_THRESHOLD: f64 = 90.0;
/// Crates exemptées du seuil : `ma-trace` est une proc-macro, exécutée par le compilateur et non
/// par les tests : sa couverture d'exécution n'est pas représentative.
const EXEMPT: [&str; 1] = ["ma-trace"];

/// Couverture des lignes (en %) par crate `crates/<nom>`, à partir d'un rapport lcov.
pub fn coverage_by_crate(lcov: &str, root: &Path) -> BTreeMap<String, f64> {
    let crates = root.join("crates");
    let mut acc: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in lcov.lines() {
        if let Some(file) = line.strip_prefix("SF:") {
            current = Path::new(file)
                .strip_prefix(&crates)
                .ok()
                .and_then(|r| r.components().next())
                .map(|c| c.as_os_str().to_string_lossy().into_owned());
        } else if let Some(name) = &current {
            let entry = acc.entry(name.clone()).or_default();
            if let Some(v) = line.strip_prefix("LF:") {
                entry.0 += v.trim().parse::<u64>().unwrap_or(0);
            } else if let Some(v) = line.strip_prefix("LH:") {
                entry.1 += v.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }
    acc.into_iter()
        .filter(|(_, (found, _))| *found > 0)
        .map(|(name, (found, hit))| {
            #[allow(clippy::cast_precision_loss)]
            let pct = hit as f64 * 100.0 / found as f64;
            (name, pct)
        })
        .collect()
}

/// Crates du moteur (`crates/ma-*` hors exemptées) sous le seuil ; `None` = aucune donnée de couverture.
pub fn crates_below(
    cov: &BTreeMap<String, f64>,
    threshold: f64,
    engine: &[String],
) -> Vec<(String, Option<f64>)> {
    engine
        .iter()
        .filter(|n| !EXEMPT.contains(&n.as_str()))
        .filter_map(|n| match cov.get(n) {
            Some(p) if *p >= threshold => None,
            other => Some((n.clone(), other.copied())),
        })
        .collect()
}

/// Crate dont la couverture n'est garantie qu'avec un périphérique VA-API (chemin matériel).
const GPU_CRATE: &str = "ma-ffmpeg";

/// Feature de `ma-ffmpeg` pour la version de libavcodec `modversion` (`pkg-config --modversion
/// libavcodec`) : 60 ⇒ `ffmpeg6`, 61 ⇒ `ffmpeg7`, 62 ⇒ `ffmpeg8` ; `None` pour une autre version.
pub fn ffmpeg_feature(modversion: &str) -> Option<&'static str> {
    match modversion.trim().split('.').next()? {
        "60" => Some("ffmpeg6"),
        "61" => Some("ffmpeg7"),
        "62" => Some("ffmpeg8"),
        _ => None,
    }
}

/// Vrai si l'un des noms d'entrée de `/dev/dri` est un nœud de rendu (`renderD*`).
pub fn has_render_node<I: IntoIterator<Item = String>>(names: I) -> bool {
    names.into_iter().any(|n| n.starts_with("renderD"))
}

/// Vrai si la sortie de `vainfo` annonce le traitement vidéo VA-API (VPP), nécessaire à la
/// réduction sur le GPU.
pub fn vainfo_has_vpp(vainfo: &str) -> bool {
    vainfo.contains("VAEntrypointVideoProc")
}

/// Sépare les crates sous le seuil en échecs et en avertissements : sans GPU complet
/// (`vaapi_vpp` faux : pas de VA-API avec VPP), la couverture de `ma-ffmpeg` n'est pas
/// bloquante. Rend les crates en échec, et vrai si `ma-ffmpeg` n'a donné qu'un avertissement.
pub fn split_gpu_exempt(
    below: Vec<(String, Option<f64>)>,
    vaapi_vpp: bool,
) -> (Vec<(String, Option<f64>)>, bool) {
    let (warned, failing): (Vec<_>, Vec<_>) = below
        .into_iter()
        .partition(|(n, _)| !vaapi_vpp && n == GPU_CRATE);
    (failing, !warned.is_empty())
}

/// Variable qui désigne un `FFmpeg` intégré : dossier des `.pc` de bibliothèques statiques
/// construites par `packaging/ci/build-ffmpeg.sh` (paquet Ubuntu 22.04). Lue aussi par
/// `rusty_ffmpeg` à la construction de `ma-ffmpeg`.
pub const FFMPEG_PC_VAR: &str = "FFMPEG_PKG_CONFIG_PATH";

/// Dossier des `.pc` du `FFmpeg` intégré ([`FFMPEG_PC_VAR`]), s'il est désigné. Une variable posée
/// mais vide est une erreur (`rusty_ffmpeg` la traite comme posée) : la retirer ou la remplir.
pub fn embedded_ffmpeg() -> anyhow::Result<Option<String>> {
    embedded_from(std::env::var(FFMPEG_PC_VAR).ok())
}

/// Cœur pur d'[`embedded_ffmpeg`] : `None` (variable absente) reste `None`, une valeur vide est
/// refusée, toute autre est gardée.
fn embedded_from(value: Option<String>) -> anyhow::Result<Option<String>> {
    if let Some(v) = &value {
        anyhow::ensure!(
            !v.is_empty(),
            "{FFMPEG_PC_VAR} est posée mais vide : la retirer, ou y mettre le dossier des .pc \
             de FFmpeg (packaging/ci/build-ffmpeg.sh, BUILD.md)"
        );
    }
    Ok(value)
}

/// Environnement de `pkg-config` pour lire la version de `libavcodec` : avec un `FFmpeg` intégré
/// (`ffmpeg_pc`), `PKG_CONFIG_PATH` = son dossier de `.pc`, comme le fait `rusty_ffmpeg` ; sinon
/// rien (`FFmpeg` du système).
pub fn pkg_config_env(ffmpeg_pc: Option<&str>) -> Vec<(String, String)> {
    ffmpeg_pc
        .map(|pc| ("PKG_CONFIG_PATH".to_owned(), pc.to_owned()))
        .into_iter()
        .collect()
}

/// Environnement de la construction de `ma-ffmpeg` : avec un `FFmpeg` intégré (`ffmpeg_pc`), son
/// dossier de `.pc` ([`FFMPEG_PC_VAR`]) et `FFMPEG_LINK_MODE=static` (`rusty_ffmpeg` lie alors les
/// bibliothèques `FFmpeg` en statique, et leurs dépendances du système, `libva` et `libdrm`, en
/// dynamique) ; sinon rien (`FFmpeg` du système, liaison dynamique).
pub fn ffmpeg_link_env(ffmpeg_pc: Option<&str>) -> Vec<(String, String)> {
    ffmpeg_pc
        .map(|pc| {
            [
                (FFMPEG_PC_VAR.to_owned(), pc.to_owned()),
                ("FFMPEG_LINK_MODE".to_owned(), "static".to_owned()),
            ]
        })
        .into_iter()
        .flatten()
        .collect()
}

/// Version de `libavcodec` (`FFmpeg` intégré si [`FFMPEG_PC_VAR`] est posée, sinon du système) et
/// feature de `ma-ffmpeg` qui lui correspond.
pub fn libavcodec_feature() -> anyhow::Result<(String, &'static str)> {
    let embedded = embedded_ffmpeg()?;
    if let Some(pc) = &embedded {
        // `PKG_CONFIG_PATH` s'ajoute aux dossiers du système : sans ce contrôle, un `libavcodec`
        // du système serait lu à la place de celui du dossier désigné.
        anyhow::ensure!(
            std::path::Path::new(pc).join("libavcodec.pc").is_file(),
            "{pc}/libavcodec.pc absent ({FFMPEG_PC_VAR}) : lancer packaging/ci/build-ffmpeg.sh \
             <préfixe> (BUILD.md)"
        );
    }
    let out = crate::proc::output_limited(
        "pkg-config",
        Command::new("pkg-config")
            .args(["--modversion", "libavcodec"])
            .envs(pkg_config_env(embedded.as_deref())),
        crate::ui::PROBE_LIMIT,
    )
    .map_err(|e| anyhow::anyhow!("pkg-config inutilisable ({e}) : voir BUILD.md"))?;
    if let Some(pc) = &embedded {
        anyhow::ensure!(
            out.status.success(),
            "pkg-config ne trouve pas libavcodec dans {FFMPEG_PC_VAR}={pc} : lancer \
             packaging/ci/build-ffmpeg.sh <préfixe> (BUILD.md)"
        );
    }
    anyhow::ensure!(
        out.status.success(),
        "pkg-config ne trouve pas libavcodec : installer les paquets de développement FFmpeg (BUILD.md)"
    );
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let feature = ffmpeg_feature(&version).ok_or_else(|| {
        anyhow::anyhow!("libavcodec {version} non prise en charge (60, 61 ou 62 attendue)")
    })?;
    Ok((version, feature))
}

/// VPP détectée par `vainfo` (absent ou en échec : non détectée).
fn vpp_present() -> bool {
    crate::proc::output_limited(
        "vainfo",
        &mut Command::new("vainfo"),
        crate::ui::PROBE_LIMIT,
    )
    .is_ok_and(|o| o.status.success() && vainfo_has_vpp(&String::from_utf8_lossy(&o.stdout)))
}

fn render_node_present() -> bool {
    std::fs::read_dir("/dev/dri").is_ok_and(|d| {
        has_render_node(
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned()),
        )
    })
}

/// Noms des crates du moteur présentes sous `crates/` (dossiers `ma-*`).
pub fn engine_crates(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root.join("crates"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| e.path().join("Cargo.toml").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("ma-"))
        .collect();
    v.sort();
    v
}

fn step(
    name: &str,
    program: &str,
    args: &[&str],
    root: &Path,
    env: &[(&str, &str)],
) -> anyhow::Result<bool> {
    println!("==> {name}");
    let limit = if name.starts_with("tests") {
        crate::ui::TEST_LIMIT
    } else {
        crate::ui::BUILD_LIMIT
    };
    let ok = crate::proc::run_limited(
        name,
        Command::new(program)
            .args(args)
            .envs(env.iter().copied())
            .current_dir(root),
        limit,
    )?;
    if !ok {
        eprintln!("échec de l'étape : {name}");
    }
    Ok(ok)
}

/// Configuration de nextest (groupes de tests), relative à la racine.
const NEXTEST_CONFIG: &str = ".config/nextest.toml";
/// Rapport `JUnit` du profil `ci`, relatif à la racine.
const CI_JUNIT: &str = "target/nextest/ci/junit.xml";

/// Arguments des prédicats exacts `pred(=…)` d'un filtre nextest, dans l'ordre.
fn exact_args<'a>(filter: &'a str, pred: &str) -> Vec<&'a str> {
    let open = format!("{pred}(=");
    filter
        .match_indices(&open)
        .filter_map(|(at, _)| {
            let rest = &filter[at + open.len()..];
            rest.find(')').map(|end| rest[..end].trim())
        })
        .collect()
}

/// Tests (`classname`, `name`) d'un rapport `JUnit` de nextest : `classname` est `<crate>` (tests
/// de la bibliothèque, `name` = chemin du module compris) ou `<crate>::<binaire>`.
fn junit_cases(text: &str) -> anyhow::Result<Vec<(String, String)>> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(text);
    let mut out = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) if e.name().as_ref() == "testcase" => {
                let attr = |key: &str| {
                    e.attributes()
                        .filter_map(Result::ok)
                        .find(|a| a.key.as_ref() == key)
                        .map(|a| a.value.into_owned())
                        .unwrap_or_default()
                };
                out.push((attr("classname"), attr("name")));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Termes d'un filtre nextest séparés par `|` hors parenthèses (chacun est une conjonction, ou
/// un prédicat seul).
fn top_level_terms(filter: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, ch) in filter.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            '|' if depth == 0 => {
                out.push(filter[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(filter[start..].trim());
    out.retain(|t| !t.is_empty());
    out
}

/// Vrai si le `classname` `JUnit` `class` est celui du binaire nextest `bin` : `<crate>::<bin>`
/// pour un test d'intégration, `<crate>::<genre>/<bin>` pour une autre cible (`bin/` d'une cible
/// `[[bin]]`, `example/`, `bench/`), `<crate>` seul pour les tests de la bibliothèque (nommée par
/// le paquet ou par sa cible, `-` devenu `_`).
fn class_is_binary(class: &str, bin: &str) -> bool {
    match class.split_once("::") {
        Some((_, b)) => b.rsplit_once('/').map_or(b, |(_, name)| name) == bin,
        None => class == bin || class.replace('-', "_") == bin,
    }
}

/// Noms des fonctions marquées `#[ignore…]` ou `#[cfg_attr(…, ignore…)]` dans les sources Rust
/// de `root` (`crates/`, `xtask/`) : absentes du rapport `JUnit` (non exécutées par la CI, ou
/// pas sous toutes les configurations), elles restent désignables par un filtre. Recherche
/// textuelle : l'attribut sur une ligne, puis la 1re ligne `fn` dans les 4 lignes suivantes.
fn ignored_test_names(root: &Path) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    for dir in ["crates", "xtask"] {
        for entry in walkdir::WalkDir::new(root.join(dir))
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "rs"))
        {
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            out.extend(ignored_in(&text));
        }
    }
    out
}

/// [`ignored_test_names`] d'un fichier.
fn ignored_in(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if !is_ignore_attr(l.trim_start()) {
            continue;
        }
        let name = lines[i + 1..lines.len().min(i + 5)].iter().find_map(|l| {
            let rest = l
                .trim_start()
                .strip_prefix("pub ")
                .unwrap_or(l.trim_start());
            let rest = rest.strip_prefix("fn ")?;
            Some(
                rest.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()?
                    .to_owned(),
            )
        });
        out.extend(name);
    }
    out
}

/// Vrai si la ligne `l` (sans son retrait) est un attribut `#[ignore…]`, ou un
/// `#[cfg_attr(condition, …)]` dont un des attributs est `ignore` (seul ou `ignore = "…"`).
fn is_ignore_attr(l: &str) -> bool {
    let is_ignore = |a: &str| {
        a.strip_prefix("ignore")
            .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    };
    if l.strip_prefix("#[").is_some_and(is_ignore) {
        return true;
    }
    let Some(inner) = l.strip_prefix("#[cfg_attr(") else {
        return false;
    };
    // Éléments séparés par les virgules hors parenthèses et hors chaînes ; le 1er est la
    // condition.
    let (mut depth, mut quoted, mut start) = (0i32, false, 0);
    let mut items = Vec::new();
    for (i, ch) in inner.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted && depth == 0 => {
                items.push(&inner[start..i]);
                break;
            }
            ')' if !quoted => depth -= 1,
            ',' if !quoted && depth == 0 => {
                items.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.iter().skip(1).any(|a| is_ignore(a.trim()))
}

/// Prédicats `test(=…)` et `binary(=…)` des surcharges de la configuration de nextest (tous les
/// profils) qui ne désignent aucun test exécuté (rapport `JUnit`) : nom nu d'un test interne
/// (`module::tests::nom`), test renommé ou supprimé, test nommé avec un binaire qui ne le
/// contient pas (`binary(=b) & test(=t)` : `t` cherché dans `b` seulement). Un test `#[ignore]`
/// (`ignored`, par son dernier segment) n'est pas signalé. Un tel filtre ne fait pas échouer
/// nextest : le test sortirait du groupe `serial-timing` sans bruit.
fn stale_filters(
    config: &str,
    junit: &str,
    ignored: &std::collections::HashSet<String>,
) -> anyhow::Result<Vec<String>> {
    let config: toml::Table = toml::from_str(config)?;
    let cases = junit_cases(junit)?;
    let overrides: Vec<toml::Value> = config
        .get("profile")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|profiles| profiles.values())
        .filter_map(|p| p.get("overrides").and_then(toml::Value::as_array))
        .flatten()
        .cloned()
        .collect();
    let is_ignored = |name: &str| ignored.contains(name.rsplit("::").next().unwrap_or(name));
    let mut stale = Vec::new();
    for o in &overrides {
        let Some(filter) = o.get("filter").and_then(toml::Value::as_str) else {
            continue;
        };
        for term in top_level_terms(filter) {
            let bins = exact_args(term, "binary");
            for bin in &bins {
                if !cases.iter().any(|(c, _)| class_is_binary(c, bin)) {
                    stale.push(format!("binary(={bin})"));
                }
            }
            for name in exact_args(term, "test") {
                let found = cases.iter().any(|(c, n)| {
                    n == name && (bins.is_empty() || bins.iter().any(|b| class_is_binary(c, b)))
                });
                if !found && !is_ignored(name) {
                    stale.push(match bins.as_slice() {
                        [] => format!("test(={name})"),
                        _ => format!("{} & test(={name})", bins.join(",")),
                    });
                }
            }
        }
    }
    Ok(stale)
}

/// Vérifie les filtres de [`NEXTEST_CONFIG`] contre le rapport `JUnit` de l'étape des tests.
fn check_serial_filters(root: &Path) -> anyhow::Result<bool> {
    println!("==> filtres des groupes de nextest");
    let config = std::fs::read_to_string(root.join(NEXTEST_CONFIG))?;
    let junit = std::fs::read_to_string(root.join(CI_JUNIT))?;
    let stale = stale_filters(&config, &junit, &ignored_test_names(root))?;
    for f in &stale {
        eprintln!("filtre de {NEXTEST_CONFIG} sans test exécuté : {f}");
    }
    Ok(stale.is_empty())
}

/// Variable d'environnement de l'étape rustdoc : tout avertissement (lien vers un élément privé
/// depuis une doc publique, lien cassé) fait échouer la CI.
const RUSTDOC_DENY: (&str, &str) = ("RUSTDOCFLAGS", "-D warnings");

/// Nom de l'étape rustdoc (liste des étapes et environnement propre).
const RUSTDOC_STEP: &str = "documentation (rustdoc)";

/// Variables d'environnement propres à une étape de [`steps`], en plus de celles de la machine.
fn step_env(name: &str) -> &'static [(&'static str, &'static str)] {
    match name {
        RUSTDOC_STEP => &[RUSTDOC_DENY],
        _ => &[],
    }
}

/// Étapes `cargo` de la CI avant le seuil de couverture, dans l'ordre. `bench_features` :
/// `features` plus la feature `bench` de `ma-engine` (crochets des bancs, hors produit), que
/// l'étape `clippy` du workspace ne compile pas.
fn steps<'a>(
    features: &'a str,
    bench_features: &'a str,
    lcov_arg: &'a str,
) -> Vec<(&'static str, Vec<&'a str>)> {
    let mut steps: Vec<(&'static str, Vec<&'a str>)> = vec![
        ("formatage", vec!["fmt", "--check"]),
        // Catalogues de traduction (I18N.KEYS.01) : avant les étapes longues.
        ("i18n", vec!["xtask", "i18n", "check"]),
        (
            "clippy",
            vec![
                "clippy",
                "--workspace",
                "--all-targets",
                "--features",
                features,
                "--",
                "-D",
                "warnings",
            ],
        ),
        (
            "clippy des bancs (feature bench de ma-engine)",
            vec![
                "clippy",
                "-p",
                "ma-engine",
                "--all-targets",
                "--features",
                bench_features,
                "--",
                "-D",
                "warnings",
            ],
        ),
        // Sans `--document-private-items` : la doc publique ne doit lier aucun élément privé.
        (
            RUSTDOC_STEP,
            vec!["doc", "--workspace", "--no-deps", "--features", features],
        ),
    ];
    // Crate `fuzz/` hors workspace : sans ces étapes, une casse d'API n'y serait pas vue.
    steps.extend(
        crate::fuzz::GATE
            .iter()
            .map(|(name, args)| (*name, args.to_vec())),
    );
    steps.extend([
        ("licences et avis (cargo deny)", vec!["deny", "check"]),
        ("corpus gen", vec!["xtask", "corpus", "gen"]),
        (
            "tests + couverture",
            vec![
                "llvm-cov",
                "nextest",
                "--workspace",
                "--features",
                features,
                "--profile",
                "ci",
                // Tests en échec : le rapport lcov est quand même produit et la passe continue ;
                // l'échec est lu dans le `JUnit` (`--rerun-failed` le relance).
                "--ignore-run-fail",
                "--lcov",
                "--output-path",
                lcov_arg,
            ],
        ),
    ]);
    steps
}

/// Environnement de l'étape des tests : `env` (VA-API), le dossier de travail SQLite des tests,
/// `MA_REQUIRE_ACL=1` (un test sauté faute d'ACL POSIX dans `TMPDIR` y échoue) et
/// `MA_REQUIRE_XVFB=1` (un test de la fenêtre sauté faute de `xvfb-run` ou de `dbus-daemon` y
/// échoue).
fn test_env<'a>(env: &[(&'a str, &'a str)], work_dir: &'a str) -> Vec<(&'a str, &'a str)> {
    env.iter()
        .copied()
        .chain([
            ("MA_WORK_DIR", work_dir),
            ("MA_REQUIRE_ACL", "1"),
            ("MA_REQUIRE_XVFB", "1"),
        ])
        .collect()
}

/// Partie de la passe lancée par `cargo xtask ci`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Toute la passe (sans option, ou `--rust --ui`).
    All,
    /// `--rust` : étapes `cargo`, tests sous couverture, seuil, fuzzing court.
    Rust,
    /// `--ui` : étapes de l'interface (celles de `ui check`).
    Ui,
    /// `--rerun-failed` : tests en échec de la dernière passe seulement ([`rerun`]).
    RerunFailed,
}

/// Machine de la passe : feature `FFmpeg` de `ma-ffmpeg`, VPP présente, variables VA-API des
/// tests.
struct Machine {
    features: String,
    vpp: bool,
    env: Vec<(&'static str, &'static str)>,
}

/// Version de `FFmpeg` et périphérique VA-API de la machine (affichés).
fn machine() -> anyhow::Result<Machine> {
    let (version, feature) = libavcodec_feature()?;
    let features = format!("ma-ffmpeg/{feature}");
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let gpu = render_node_present();
    let vpp = gpu && vpp_present();
    let env: &[(&str, &str)] = match (gpu, vpp) {
        (true, true) => {
            println!(
                "==> VA-API : périphérique et VPP présents ⇒ MA_REQUIRE_GPU=1, MA_REQUIRE_VPP=1"
            );
            &[("MA_REQUIRE_GPU", "1"), ("MA_REQUIRE_VPP", "1")]
        }
        (true, false) => {
            println!(
                "==> VA-API : périphérique présent, VPP non détectée (vainfo) ⇒ MA_REQUIRE_GPU=1, \
                 tests VPP sautés"
            );
            &[("MA_REQUIRE_GPU", "1")]
        }
        _ => {
            println!("==> VA-API : aucun périphérique /dev/dri/renderD*");
            &[]
        }
    };
    Ok(Machine {
        features,
        vpp,
        env: env.to_vec(),
    })
}

/// Dossier de travail SQLite des tests (`target/work`, 0700), créé au besoin.
fn work_dir(root: &Path) -> anyhow::Result<String> {
    // Espace de travail SQLite des tests : dans `target/`, jamais dans le cache de l'utilisateur.
    // Dossier propre à la CI, mis en 0700 (jamais à travers un lien) : les tests ne dépendent
    // pas des comptes de la machine. En contrepartie, la CI n'exerce pas le cas d'un dossier en
    // 0775 avec le groupe privé de l'utilisateur (couvert par les tests unitaires de ma-store).
    let work_path = root.join("target/work");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&work_path)?;
    let md = std::fs::symlink_metadata(&work_path)?;
    anyhow::ensure!(
        md.is_dir() && !md.file_type().is_symlink(),
        "{} n'est pas un dossier (lien symbolique ?) : refusé",
        work_path.display()
    );
    std::fs::set_permissions(&work_path, std::fs::Permissions::from_mode(0o700))?;
    Ok(work_path.to_string_lossy().into_owned())
}

/// Lance la partie `scope` de la passe et tient le témoin de passe ([`witness`]). Une étape
/// hors tests en échec arrête la passe ; une étape de tests dont le fichier de résultats consigne
/// les échecs la laisse continuer, pour que chaque partie lancée aille au bout. Renvoie `false`
/// en cas d'échec. La traçabilité ne tourne que si tout est vert ; une partie seule (`Rust` ou
/// `Ui`) la complète avec les résultats de l'autre si sa dernière passe est verte au
/// commit `HEAD` (une relance verte ne compte pas), sinon l'annonce sans la lancer.
pub fn run(root: &Path, scope: Scope, release: bool) -> anyhow::Result<bool> {
    if scope == Scope::RerunFailed {
        return rerun::run(root);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let head = witness::head(root)?;
    // Une passe complète repart d'un témoin vide : une partie qu'elle n'atteint pas est « non
    // lancée », jamais celle d'une passe antérieure.
    let mut w = if scope == Scope::All {
        Witness::default()
    } else {
        Witness::load(root)?.unwrap_or_default()
    };
    // Une passe rouge ne doit pas laisser affichée la matrice d'une trace antérieure.
    clear_trace(root)?;
    let m = machine()?;
    let mut green = true;
    let start = |w: &mut Witness, p: Part| -> anyhow::Result<()> {
        *w.part_mut(p) = Some(PartRun {
            commit: head.clone(),
            state: State::Running,
        });
        w.save(root)
    };
    if scope != Scope::Ui {
        start(&mut w, Part::Rust)?;
        let state = run_rust(root, &m)?;
        w.set_state(root, Part::Rust, state.clone())?;
        match state {
            State::Failed { .. } => return Ok(false),
            State::TestsFailed { .. } => green = false,
            State::Passed | State::RerunPassed { .. } | State::Running => {}
        }
    }
    let ui = if scope == Scope::Rust {
        rerun::existing_ui_results(root)
    } else {
        start(&mut w, Part::Ui)?;
        match crate::ui::run_ci(root, &m.features)? {
            Err(step) => {
                w.set_state(
                    root,
                    Part::Ui,
                    State::Failed {
                        step: step.to_owned(),
                    },
                )?;
                return Ok(false);
            }
            Ok(r) => {
                let state = if r.failed_tests.is_empty() {
                    State::Passed
                } else {
                    green = false;
                    State::TestsFailed {
                        steps: r.failed_tests.iter().map(|s| (*s).to_owned()).collect(),
                    }
                };
                w.set_state(root, Part::Ui, state)?;
                r.files
            }
        }
    };
    if !green {
        eprintln!(
            "tests en échec (voir plus haut) : `cargo xtask ci --rerun-failed` les relance, puis \
             recalcule la traçabilité"
        );
        return Ok(false);
    }
    if scope != Scope::All {
        let other = if scope == Scope::Rust {
            Part::Ui
        } else {
            Part::Rust
        };
        if !witness::usable(w.part(other), &head) {
            println!(
                "==> traçabilité : sans objet (l'autre partie n'a pas de passe verte au commit \
                 HEAD : lancer `cargo xtask ci`)"
            );
            return Ok(true);
        }
        println!("==> traçabilité : résultats de l'autre partie repris de sa dernière passe verte");
    }
    let trace = trace_args(root, &ui, release);
    let trace: Vec<&str> = trace.iter().map(String::as_str).collect();
    step("traçabilité", &cargo, &trace, root, &[])
}

/// Sorties de `cargo xtask trace` (dossier par défaut), relatives à la racine.
const TRACE_OUT: &str = "target/trace";

/// Efface les sorties de la traçabilité (`target/trace/`) : seule une trace de la passe ou de la
/// relance en cours peut y être lue ensuite.
fn clear_trace(root: &Path) -> anyhow::Result<()> {
    let dir = root.join(TRACE_OUT);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// Étape des tests Rust (rapport `JUnit` et lcov).
const TEST_STEP: &str = "tests + couverture";

/// Partie Rust de la passe : étapes `cargo`, filtres des groupes de nextest, seuil de
/// couverture, fuzzing court. Rend l'état de la partie pour le témoin.
fn run_rust(root: &Path, m: &Machine) -> anyhow::Result<State> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let lcov = root.join("target/lcov.info");
    let lcov_arg = lcov.to_string_lossy().into_owned();
    // Aucun résultat d'une passe antérieure ne doit être lu pour celle-ci.
    for f in [root.join(CI_JUNIT), lcov.clone()] {
        if f.exists() {
            std::fs::remove_file(&f)?;
        }
    }
    let failed = |step: &str| State::Failed {
        step: step.to_owned(),
    };
    let (features, vpp, env) = (&m.features, m.vpp, &m.env[..]);
    let work_dir = work_dir(root)?;
    let test_env = test_env(env, &work_dir);
    let bench_features = format!("{features},ma-engine/bench");
    let steps = steps(features, &bench_features, &lcov_arg);
    let mut tests_failed = false;
    for (name, args) in &steps {
        let base = if *name == TEST_STEP {
            &test_env[..]
        } else {
            env
        };
        let envs: Vec<(&str, &str)> = base.iter().chain(step_env(name)).copied().collect();
        if !step(name, &cargo, args, root, &envs)? {
            return Ok(failed(name));
        }
        if *name == TEST_STEP {
            if !root.join(CI_JUNIT).exists() {
                eprintln!("échec de l'étape : {name} (pas de rapport {CI_JUNIT})");
                return Ok(failed(name));
            }
            if failures_recorded(root, name) {
                eprintln!("==> {name} : tests en échec, la passe continue");
                tests_failed = true;
            }
        }
    }
    if !check_serial_filters(root)? {
        return Ok(failed("filtres des groupes de nextest"));
    }

    println!("==> seuil de couverture ({COVERAGE_THRESHOLD} %)");
    let cov = coverage_by_crate(&std::fs::read_to_string(&lcov)?, root);
    for (name, pct) in &cov {
        println!("    {name} : {pct:.1} %");
    }
    let below = crates_below(&cov, COVERAGE_THRESHOLD, &engine_crates(root));
    let (below, warned) = split_gpu_exempt(below, vpp);
    if warned {
        eprintln!("avertissement : couverture de ma-ffmpeg non garantie : pas de VA-API avec VPP");
    }
    if !below.is_empty() {
        for (name, pct) in below {
            match pct {
                Some(p) => {
                    eprintln!("couverture insuffisante : {name} {p:.1} % < {COVERAGE_THRESHOLD} %");
                }
                None => {
                    eprintln!("couverture absente : {name} n'apparaît pas dans le rapport lcov");
                }
            }
        }
        return Ok(failed("seuil de couverture"));
    }

    if !crate::fuzz::short_run(root)? {
        return Ok(failed("fuzzing court"));
    }
    Ok(if tests_failed {
        State::TestsFailed {
            steps: vec![TEST_STEP.to_owned()],
        }
    } else {
        State::Passed
    })
}

/// Arguments de `cargo xtask trace` : le `JUnit` des tests Rust, puis les résultats de l'interface
/// réellement produits (`ui`). Les mesures (`target/measure/results.json`) sont lues par `trace`
/// lui-même, jamais lancées ici ; elles ne comptent qu'avec `--release`.
fn trace_args(root: &Path, ui: &[(Level, PathBuf)], release: bool) -> Vec<String> {
    let mut args: Vec<String> = vec!["xtask".into(), "trace".into()];
    let junit = (Level::Unit, root.join(CI_JUNIT));
    for (level, path) in std::iter::once(&junit).chain(ui) {
        args.push("--results".into());
        args.push(format!("{level}={}", path.to_string_lossy()));
    }
    if release {
        args.push("--release".into());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const LCOV: &str = "SF:/repo/crates/ma-good/src/lib.rs\nLF:100\nLH:95\nend_of_record\n\
SF:/repo/crates/ma-bad/src/lib.rs\nLF:50\nLH:40\nend_of_record\n\
SF:/repo/crates/ma-bad/src/x.rs\nLF:50\nLH:40\nend_of_record\n\
SF:/repo/crates/ma-trace/src/lib.rs\nLF:10\nLH:0\nend_of_record\n\
SF:/repo/xtask/src/main.rs\nLF:10\nLH:0\nend_of_record\n";

    #[test]
    fn stale_filters_name_bare_internal_tests_and_missing_binaries() {
        let config = r#"
[[profile.default.overrides]]
filter = """
test(=five_million)
| test(=far_jump)
| test(=service::tests::near)
| (binary(=export) & (test(=export_fast) | test(=gone)))
| (binary(=nobin) & test(=five_million))
| (binary(=export) & test(=five_million))
| (binary(=ma_decode) & test(=service::tests::near))
| binary(=ma-decode)
| test(=regen_fixture)
| test(=guard::regen_fixture)
"""
test-group = "serial-timing"

[[profile.ci.overrides]]
filter = "test(=only_in_ci) | test(=export_fast)"
"#;
        let junit = r#"<testsuites><testsuite name="x">
<testcase name="five_million" classname="ma-store::report_scale" time="1"/>
<testcase name="service::tests::far_jump" classname="ma-decode" time="1"></testcase>
<testcase name="service::tests::near" classname="ma-decode" time="1"/>
<testcase name="export_fast" classname="ma-engine::export" time="1"/>
</testsuite></testsuites>"#;
        let ignored = std::collections::HashSet::from(["regen_fixture".to_owned()]);
        let mut got = stale_filters(config, junit, &ignored).unwrap();
        got.sort();
        let mut want = [
            // Nom nu d'un test interne.
            "test(=far_jump)",
            // Test absent du binaire nommé.
            "export & test(=gone)",
            // Binaire absent, et le test nommé n'y est pas.
            "binary(=nobin)",
            "nobin & test(=five_million)",
            // Test présent ailleurs que dans le binaire de la conjonction.
            "export & test(=five_million)",
            // Profil autre que `default`.
            "test(=only_in_ci)",
        ];
        want.sort_unstable();
        assert_eq!(got, want);
        assert_eq!(
            exact_args("test(= a ) | test(=b) & binary(=c)", "test"),
            ["a", "b"]
        );
        assert_eq!(
            top_level_terms("a | (b & (c | d)) |  "),
            ["a", "(b & (c | d))"]
        );
        assert_eq!(
            ignored_in(
                "#[test]\n#[ignore = \"lent\"]\nfn regen() {}\n#[ignore]\npub fn other_one() {}\n"
            ),
            ["regen", "other_one"]
        );
    }

    /// Revue finale du lot fix/dette-post-m5 : formats réels du `classname` `JUnit` de nextest
    /// (cible `[[bin]]` : `<crate>::bin/<nom>` ; test d'intégration : `<crate>::<nom>`, sans
    /// préfixe), et `#[cfg_attr(…, ignore)]`.
    #[test]
    fn binary_classnames_and_conditional_ignores_are_recognised() {
        assert!(class_is_binary("xtask::bin/xtask", "xtask"));
        assert!(class_is_binary("ma-cli::bin/ma", "ma"));
        assert!(!class_is_binary("xtask::bin/xtask", "bin"));
        assert!(class_is_binary("ma-open::syntax", "syntax"));
        assert!(class_is_binary("ma-open", "ma_open"));
        assert!(!class_is_binary("ma-open::syntax", "ma-open"));
        let config = r#"
[[profile.default.overrides]]
filter = "(binary(=xtask) & test(=ci::tests::slow)) | test(=gated) | test(=other)"
"#;
        let junit = r#"<testsuites><testsuite name="x">
<testcase name="ci::tests::slow" classname="xtask::bin/xtask" time="1"/>
</testsuite></testsuites>"#;
        let ignored: std::collections::HashSet<String> = ignored_in(
            "#[test]\n#[cfg_attr(not(feature = \"ffmpeg6\"), ignore = \"sans FFmpeg\")]\n\
             fn gated() {}\n#[cfg_attr(miri, ignore)]\nfn other() {}\n\
             #[cfg_attr(test, ignore_me)]\nfn not_ignored() {}\n#[cfg_attr(feature = \"ignore\", allow(dead_code))]\nfn neither() {}\n",
        )
        .into_iter()
        .collect();
        assert_eq!(
            ignored,
            std::collections::HashSet::from(["gated".to_owned(), "other".to_owned()])
        );
        assert_eq!(
            stale_filters(config, junit, &ignored).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn test_step_requires_posix_acl_support() {
        // Revue finale du lot fix/dette-post-m5 : le test de l'ACL du descripteur (ma-store) ne
        // se saute pas en vert dans la CI.
        // M6b : les tests de la fenêtre sous Xvfb (lanceur de ma-app) ne se sautent pas en vert
        // dans la CI.
        let env = test_env(&[("MA_REQUIRE_GPU", "1")], "/w");
        assert_eq!(
            env,
            [
                ("MA_REQUIRE_GPU", "1"),
                ("MA_WORK_DIR", "/w"),
                ("MA_REQUIRE_ACL", "1"),
                ("MA_REQUIRE_XVFB", "1")
            ]
        );
    }

    #[test]
    fn ci_launches_no_measure() {
        // Mesures hors de `cargo xtask ci` (spec M7 §5) : ni `xtask measure`, ni le banc de la
        // fenêtre (`MA_MEASURE`), ni `measure:screen`, même avec `--release` (qui les lit).
        for (name, args) in steps("f", "f,b", "lcov") {
            assert!(!args.contains(&"measure"), "{name} : {args:?}");
        }
        for step in crate::ui::ci_steps(Path::new("/repo"), Path::new("/c")) {
            assert!(
                !step.args.iter().any(|a| a.contains("measure")),
                "{} : {:?}",
                step.name,
                step.args
            );
            assert!(
                !step.env.iter().any(|(k, _)| k.starts_with("MA_MEASURE")),
                "{}",
                step.name
            );
        }
        let args = trace_args(Path::new("/repo"), &[], true);
        assert_eq!(args.last().map(String::as_str), Some("--release"));
        assert!(!args.iter().any(|a| a == "measure"));
    }

    #[test]
    fn i18n_check_runs_before_the_long_steps() {
        let steps = steps("f", "f,b", "lcov");
        let pos = |n: &str| steps.iter().position(|(name, _)| *name == n).unwrap();
        assert_eq!(steps[pos("i18n")].1, ["xtask", "i18n", "check"]);
        assert!(pos("i18n") < pos("clippy"));
        assert!(pos("i18n") < pos("tests + couverture"));
    }

    #[test]
    fn trace_receives_ui_results() {
        let root = Path::new("/repo");
        // Étapes du pont sans objet (Tâches 1 à 4) : pas de JSON du pont.
        let ui = crate::ui::produced_results(root, false, false);
        assert_eq!(
            trace_args(root, &ui, false),
            [
                "xtask",
                "trace",
                "--results",
                "unit=/repo/target/nextest/ci/junit.xml",
                "--results",
                "ui=/repo/target/ui/vitest.json",
                "--results",
                "ui=/repo/target/ui/playwright-mock.json",
            ]
        );
        let ui = crate::ui::produced_results(root, true, false);
        let args = trace_args(root, &ui, true);
        assert_eq!(
            &args[args.len() - 3..],
            [
                "--results",
                "ui=/repo/target/ui/playwright-bridge.json",
                "--release"
            ]
        );
        // M6b : tests de la fenêtre Tauri au niveau e2e, après ceux du pont.
        let ui = crate::ui::produced_results(root, true, true);
        let args = trace_args(root, &ui, false);
        assert_eq!(
            &args[args.len() - 3..],
            [
                "ui=/repo/target/ui/playwright-bridge.json",
                "--results",
                "e2e=/repo/target/ui/tauri-e2e.json",
            ]
        );
    }

    #[test]
    fn fuzz_crate_is_formatted_checked_and_tested() {
        let names: Vec<&str> = steps(
            "ma-ffmpeg/ffmpeg6",
            "ma-ffmpeg/ffmpeg6,ma-engine/bench",
            "lcov",
        )
        .iter()
        .map(|s| s.0)
        .collect();
        assert_eq!(
            names,
            [
                "formatage",
                "i18n",
                "clippy",
                "clippy des bancs (feature bench de ma-engine)",
                RUSTDOC_STEP,
                "formatage des cibles de fuzzing",
                "compilation des cibles de fuzzing",
                "clippy des cibles de fuzzing",
                "tests de la bibliothèque de fuzzing",
                "licences et avis (cargo deny)",
                "corpus gen",
                "tests + couverture",
            ]
        );
        let all = steps("f", "f,b", "l");
        let args = |n: &str| all.iter().find(|s| s.0 == n).unwrap().1.clone();
        assert_eq!(
            args("clippy des bancs (feature bench de ma-engine)"),
            [
                "clippy",
                "-p",
                "ma-engine",
                "--all-targets",
                "--features",
                "f,b",
                "--",
                "-D",
                "warnings"
            ]
        );
        assert_eq!(
            args(RUSTDOC_STEP),
            ["doc", "--workspace", "--no-deps", "--features", "f"]
        );
        assert_eq!(step_env(RUSTDOC_STEP), [RUSTDOC_DENY]);
        assert_eq!(step_env("clippy"), []);
        assert_eq!(
            args("formatage des cibles de fuzzing"),
            ["fmt", "--manifest-path", "fuzz/Cargo.toml", "--check"]
        );
        assert_eq!(
            args("compilation des cibles de fuzzing"),
            [
                "check",
                "--manifest-path",
                "fuzz/Cargo.toml",
                "--bins",
                "--locked"
            ]
        );
        assert_eq!(
            args("clippy des cibles de fuzzing"),
            [
                "clippy",
                "--manifest-path",
                "fuzz/Cargo.toml",
                "--bins",
                "--lib",
                "--tests",
                "--locked",
                "--",
                "-D",
                "warnings"
            ]
        );
        assert_eq!(
            args("tests de la bibliothèque de fuzzing"),
            [
                "test",
                "--manifest-path",
                "fuzz/Cargo.toml",
                "--lib",
                "--locked"
            ]
        );
    }

    #[test]
    fn coverage_is_aggregated_per_crate() {
        let cov = coverage_by_crate(LCOV, Path::new("/repo"));
        assert_eq!(cov.len(), 3);
        assert!((cov["ma-good"] - 95.0).abs() < 1e-9);
        assert!((cov["ma-bad"] - 80.0).abs() < 1e-9);
    }

    fn engine(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn coverage_gate_lists_crates_below_threshold() {
        let cov = coverage_by_crate(LCOV, Path::new("/repo"));
        let below = crates_below(&cov, 90.0, &engine(&["ma-good", "ma-bad", "ma-trace"]));
        assert_eq!(below, vec![("ma-bad".to_owned(), Some(80.0))]);
    }

    #[test]
    fn ffmpeg_feature_follows_the_libavcodec_major() {
        assert_eq!(ffmpeg_feature("60.31.102"), Some("ffmpeg6"));
        assert_eq!(ffmpeg_feature("61.19.100\n"), Some("ffmpeg7"));
        assert_eq!(ffmpeg_feature("62.11.100"), Some("ffmpeg8"));
        assert_eq!(ffmpeg_feature("59.37.100"), None);
        assert_eq!(ffmpeg_feature("600.1"), None);
        assert_eq!(ffmpeg_feature(""), None);
    }

    /// `FFMPEG_PKG_CONFIG_PATH` vide : refusée avec un message qui la nomme.
    #[test]
    fn embedded_ffmpeg_refuses_an_empty_variable() {
        assert_eq!(embedded_from(None).unwrap(), None);
        assert_eq!(
            embedded_from(Some("/opt/ff".into())).unwrap().as_deref(),
            Some("/opt/ff")
        );
        let e = embedded_from(Some(String::new())).unwrap_err().to_string();
        assert!(
            e.contains("FFMPEG_PKG_CONFIG_PATH") && e.contains("vide"),
            "{e}"
        );
    }

    /// `FFmpeg` intégré (`FFMPEG_PKG_CONFIG_PATH`) : `pkg-config` lit ses `.pc` (son dossier
    /// s'ajoute à ceux du système ; `libavcodec_feature` exige `libavcodec.pc` dedans), comme
    /// `rusty_ffmpeg` ; sans la variable, l'environnement de `pkg-config` n'est pas touché.
    #[test]
    fn embedded_ffmpeg_points_pkg_config_at_its_pc_files() {
        assert_eq!(
            pkg_config_env(Some("/opt/ff/lib/pkgconfig")),
            [(
                "PKG_CONFIG_PATH".to_owned(),
                "/opt/ff/lib/pkgconfig".to_owned()
            )]
        );
        assert_eq!(pkg_config_env(None), []);
    }

    /// `FFmpeg` intégré : la construction le reçoit avec la liaison statique ; sans la variable,
    /// rien n'est ajouté (`FFmpeg` du système, liaison dynamique).
    #[test]
    fn embedded_ffmpeg_is_linked_statically() {
        assert_eq!(
            ffmpeg_link_env(Some("/opt/ff/lib/pkgconfig")),
            [
                (
                    "FFMPEG_PKG_CONFIG_PATH".to_owned(),
                    "/opt/ff/lib/pkgconfig".to_owned()
                ),
                ("FFMPEG_LINK_MODE".to_owned(), "static".to_owned())
            ]
        );
        assert_eq!(ffmpeg_link_env(None), []);
    }

    #[test]
    fn render_nodes_are_detected() {
        let names = |v: &[&str]| v.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert!(has_render_node(names(&["by-path", "card0", "renderD128"])));
        assert!(!has_render_node(names(&["by-path", "card0"])));
        assert!(!has_render_node(Vec::new()));
    }

    #[test]
    fn vpp_is_detected_in_vainfo_output() {
        let with = "VAProfileNone                   :\tVAEntrypointVideoProc\n";
        let without = "VAProfileHEVCMain10             :\tVAEntrypointVLD\n";
        assert!(vainfo_has_vpp(with));
        assert!(!vainfo_has_vpp(without));
        assert!(!vainfo_has_vpp(""));
    }

    #[test]
    fn ffmpeg_coverage_is_not_blocking_without_gpu() {
        let below = vec![
            ("ma-ffmpeg".to_owned(), Some(70.0)),
            ("ma-bad".to_owned(), Some(80.0)),
        ];
        let (failing, warned) = split_gpu_exempt(below.clone(), false);
        assert_eq!(failing, vec![("ma-bad".to_owned(), Some(80.0))]);
        assert!(warned);
        let (failing, warned) = split_gpu_exempt(below, true);
        assert_eq!(failing.len(), 2);
        assert!(!warned);
        let (failing, warned) = split_gpu_exempt(vec![("ma-bad".to_owned(), None)], false);
        assert_eq!(failing.len(), 1);
        assert!(!warned);
    }

    #[test]
    fn engine_crate_without_coverage_data_fails() {
        let cov = coverage_by_crate(LCOV, Path::new("/repo"));
        let below = crates_below(&cov, 90.0, &engine(&["ma-good", "ma-missing"]));
        assert_eq!(below, vec![("ma-missing".to_owned(), None)]);
    }
}
