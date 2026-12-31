//! Mesures locales liées au commit (`cargo xtask measure`, spec M7 §5 et §6).
//!
//! La commande construit le binaire de mesure (release avec crochets de test,
//! `target/measure/`) et `app/dist`, lance le banc de la fenêtre (`app/tests/tauri/measure.e2e.ts`,
//! sous Xvfb par défaut), compare ses séries aux seuils des exigences de niveau `measure` et écrit
//! `target/measure/results.json` : commit, copie de travail modifiée ou non (`dirty`), date, machine
//! (processeur, GPU, écran, sans nom d'utilisateur, de machine ni chemin personnel) et un résultat
//! par critère (`passed`, `failed`, `published` sans seuil, `missing`).
//!
//! Les mesures restent hors de `cargo xtask ci` (trop longues, sensibles à la charge). La garde de
//! livraison (`cargo xtask trace --release`, donc `cargo xtask ci --release`) lit le fichier : un
//! résultat ne vaut que pour son commit, sauf changements postérieurs limités à `docs/`, aux statuts
//! de `requirements/` et aux numéros de version ([`measure_valid`]).
//!
//! Écran réel (`--screen real`) : jamais sans `--real-screen-consent`, posé par le porteur qui a
//! donné son accord pour cette série (spec M7 §5).

mod conf_bench;
mod dash_bench;
mod timing_bench;

use crate::requirements::{self, Level, Status};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Résultats, relatifs à la racine du dépôt.
pub const RESULTS: &str = "target/measure/results.json";
/// Sorties brutes du banc de la fenêtre (`window.json`, [`SOFTWARE_WINDOW`]), vidées avant chaque
/// lancement.
const RAW: &str = "target/measure/raw";
/// Résultats de la passe en décodage logiciel du banc, à côté de `window.json` (Tâche 15a).
const SOFTWARE_WINDOW: &str = "window-software.json";
/// Dossier de construction du binaire de mesure (release, crochets de test).
const TARGET: &str = "target/measure";
/// Corpus de mesure du banc OTT ([`ott_fixtures`]), régénérable, ignoré par git.
const OTT_DIR: &str = "target/measure/ott";
/// `ffmpeg` du corpus de mesure OTT (50 min de vidéo 720p).
const OTT_FFMPEG_LIMIT: Duration = Duration::from_mins(30);
/// Limites de durée des étapes (délai tenu par [`crate::proc`], groupe arrêté à l'expiration).
/// Banc de la fenêtre : somme des limites de ses tests `@measure` (parcours de `uhd_big` 90 min ;
/// 2e test `@uhd`, rapport à 5 M, partage NFS et passe logicielle `@software` 60 min chacun :
/// 5 h 30), plus 30 min de marge (lancement, `before`, relances).
const BENCH_LIMIT: Duration = Duration::from_hours(6);
/// `npm ci` (réseau).
const NPM_CI_LIMIT: Duration = Duration::from_mins(20);
/// `npm run build`.
const NPM_BUILD_LIMIT: Duration = Duration::from_mins(10);
/// Construction release du binaire de mesure.
const CARGO_BUILD_LIMIT: Duration = Duration::from_hours(1);
/// Commandes courtes : `git`, `lspci`.
const SHORT_LIMIT: Duration = Duration::from_secs(60);

/// Fichiers de version : liste fermée, celle du test de cohérence des versions
/// (`package::tests::version_files_carry_the_workspace_version`). Une version se change dans
/// chacun d'eux et nulle part ailleurs (hors `docs/`).
pub const VERSION_FILES: [&str; 6] = [
    "Cargo.toml",
    "Cargo.lock",
    "fuzz/Cargo.lock",
    "app/package.json",
    "app/package-lock.json",
    "crates/ma-app/tests/launcher.rs",
];

#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    /// Fenêtre sous Xvfb (1920×1200), défaut.
    #[default]
    Xvfb,
    /// Fenêtre sur l'écran réel du porteur (`npm run measure:screen`) ; demande
    /// `--real-screen-consent`.
    Real,
}

#[derive(clap::Args, Debug, Default, PartialEq, Eq)]
pub struct MeasureArgs {
    /// Une seule exigence (ex. `PERF.SEEK.01`) ; ses résultats remplacent les siens dans le fichier
    /// existant s'il porte sur le même commit, sans modification ni changement de machine.
    #[arg(long)]
    pub only: Option<String>,
    /// Écran de la fenêtre mesurée.
    #[arg(long, value_enum, default_value_t = Screen::Xvfb)]
    pub screen: Screen,
    /// Accord explicite du porteur pour une série sur son écran (exigé par `--screen real`).
    #[arg(long)]
    pub real_screen_consent: bool,
    /// Imprime la ligne de `/etc/fstab` qui autorise le montage du partage NFS de PERF.NET.01 par
    /// l'utilisateur (sans sudo), puis sort sans rien lancer.
    #[arg(long)]
    pub nfs_fstab_line: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// Sous le seuil du critère.
    Passed,
    /// Au seuil ou au-dessus.
    Failed,
    /// Critère sans seuil : valeur publiée, sans verdict.
    Published,
    /// Non mesurée (banc absent, série incomplète, droits manquants) : jamais une réussite.
    Missing,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub cpu: String,
    pub gpu: String,
    pub screen: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MeasureResult {
    pub req: String,
    pub name: String,
    pub value: Option<f64>,
    pub unit: String,
    /// Seuil strict (`value < threshold`) ; absent si le critère n'en a pas.
    pub threshold: Option<f64>,
    pub verdict: Verdict,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MeasureFile {
    pub commit: String,
    pub dirty: bool,
    pub date: String,
    pub host: Host,
    /// Décodage relevé sur `uhd_big` par chaque passe du banc (`uhdMode` de `window.json` et de
    /// `window-software.json`) : `hardware_pass`, `software_pass`.
    #[serde(
        default,
        rename = "uhdMode",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub uhd_mode: std::collections::BTreeMap<String, String>,
    pub results: Vec<MeasureResult>,
}

/// Mesures lues par la garde : résultats, et raison pour laquelle ils ne valent pas pour l'état
/// courant du dépôt (`stale`), s'il y en a une.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub results: Vec<MeasureResult>,
    pub stale: Option<String>,
}

// ── Validité d'un résultat pour l'état courant du dépôt ─────────────────────────────────────

/// Côté d'une comparaison de fichier : au commit du résultat, ou dans la copie de travail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Result,
    Head,
}

/// Vrai si les mesures prises au commit `result_commit` valent encore pour `head` (commit courant),
/// `changed` étant les fichiers modifiés depuis `result_commit` jusqu'à la copie de travail
/// (commits postérieurs, modifications non commitées et fichiers non suivis). Le contenu « head »
/// est lu dans la copie de travail, celui du résultat par `git show`. Un résultat pris sur une
/// copie modifiée (`dirty`) n'est jamais valable : voir [`check`], qui fait le même calcul une
/// seule fois en gardant les fichiers en cause ([`stale_files`]).
#[cfg_attr(not(test), allow(dead_code))]
pub fn measure_valid(result_commit: &str, head: &str, changed: &[String]) -> bool {
    let root = crate::repo_root();
    let read = |side: Side, path: &str| match side {
        Side::Result => git_show(&root, result_commit, path),
        Side::Head => std::fs::read_to_string(root.join(path)).ok(),
    };
    stale_files(result_commit, head, changed, &read).is_empty()
}

/// Fichiers de `changed` qui retirent sa valeur à la mesure (vide : mesure valable).
/// Permis : `docs/**` ; dans `requirements/**`, les statuts et les commentaires seulement ; dans
/// [`VERSION_FILES`], le passage de la version du workspace à une autre, ligne à ligne.
fn stale_files(
    result_commit: &str,
    head: &str,
    changed: &[String],
    read: &dyn Fn(Side, &str) -> Option<String>,
) -> Vec<String> {
    if result_commit == head && changed.is_empty() {
        return Vec::new();
    }
    let version = |side| read(side, "Cargo.toml").and_then(|t| workspace_version(&t));
    let versions = version(Side::Result).zip(version(Side::Head));
    changed
        .iter()
        .filter(|path| {
            let both = || read(Side::Result, path).zip(read(Side::Head, path));
            let kept = if path.starts_with("docs/") {
                true
            } else if path.starts_with("requirements/") {
                both().is_some_and(|(old, new)| requirements::same_but_status(&old, &new))
            } else if VERSION_FILES.contains(&path.as_str()) {
                both()
                    .zip(versions.as_ref())
                    .is_some_and(|((old, new), (v_old, v_new))| {
                        version_only(&old, &new, v_old, v_new)
                    })
            } else {
                false
            };
            !kept
        })
        .cloned()
        .collect()
}

/// Version du workspace (`[workspace.package] version`) d'un `Cargo.toml`.
fn workspace_version(cargo_toml: &str) -> Option<String> {
    let v: toml::Table = cargo_toml.parse().ok()?;
    v.get("workspace")?
        .get("package")?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

/// Vrai si `new` ne diffère de `old` que par la version citée (`"v_old"` devenu `"v_new"`), ligne
/// à ligne : même nombre de lignes, et chaque ligne changée l'est par cette seule substitution. Une
/// version inchangée ne permet aucune modification.
fn version_only(old: &str, new: &str, v_old: &str, v_new: &str) -> bool {
    if v_old == v_new {
        return old == new;
    }
    let (from, to) = (format!("\"{v_old}\""), format!("\"{v_new}\""));
    old.lines().count() == new.lines().count()
        && old
            .lines()
            .zip(new.lines())
            .all(|(a, b)| a == b || (a.contains(&from) && a.replace(&from, &to) == b))
}

/// État des mesures pour la garde, d'après le fichier lu, le commit courant, les fichiers changés
/// depuis le commit du fichier et un lecteur des deux côtés.
fn checked_with(
    file: MeasureFile,
    head: &str,
    changed: &[String],
    read: &dyn Fn(Side, &str) -> Option<String>,
) -> Checked {
    let stale = if file.dirty {
        Some(format!(
            "mesures prises sur une copie de travail modifiée au commit {}",
            file.commit
        ))
    } else {
        let bad = stale_files(&file.commit, head, changed, read);
        (!bad.is_empty()).then(|| {
            let shown: Vec<&str> = bad.iter().take(5).map(String::as_str).collect();
            format!(
                "mesures du commit {}, changé depuis : {}{}",
                file.commit,
                shown.join(", "),
                if bad.len() > shown.len() { ", …" } else { "" }
            )
        })
    };
    Checked {
        results: file.results,
        stale,
    }
}

fn git_show(root: &Path, rev: &str, path: &str) -> Option<String> {
    let out = crate::proc::output_limited(
        "git show",
        Command::new("git")
            .args(["show", &format!("{rev}:{path}")])
            .current_dir(root),
        SHORT_LIMIT,
    )
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

// ── Commande ────────────────────────────────────────────────────────────────────────────────

/// Raison du refus d'une série sur l'écran réel sans l'accord explicite du porteur.
pub fn screen_refusal(args: &MeasureArgs) -> Option<String> {
    (args.screen == Screen::Real && !args.real_screen_consent).then(|| {
        "--screen real refusé : une série sur l'écran réel ouvre la fenêtre sur l'écran du porteur \
         et ne se lance qu'avec son accord explicite, donné pour cette série (spec M7 §5). \
         Ajouter --real-screen-consent une fois cet accord obtenu, ou mesurer sous Xvfb \
         (--screen xvfb, défaut)."
            .to_owned()
    })
}

/// Lancement du banc de la fenêtre : arguments de `npm`, variables posées et retirées.
#[derive(Debug, PartialEq, Eq)]
struct BenchCmd {
    args: Vec<String>,
    env: Vec<(String, String)>,
    remove: Vec<&'static str>,
}

/// Partage NFS monté par `packaging/ci/nfs-latency.sh` : point de montage (lecture seule) et
/// dossier exporté vu de l'hôte (troncature côté serveur).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NfsShare {
    mount: std::path::PathBuf,
    server: std::path::PathBuf,
}

/// Étiquette des tests du banc à lancer (`MA_MEASURE_GREP`, expression régulière de mocha sur le
/// titre des tests de `measure.e2e.ts`) : `@uhd` (parcours de `uhd_big` : ouverture à froid, sauts,
/// pas, transferts, mémoire, tâches de fond), `@software` (passe en décodage logiciel, instance
/// relancée : sauts et tâches de fond), `@scale` (rapport à 5 M de messages), `@nfs` (partage
/// NFS), `@dash-open` et `@dash-nav` ([`dash_bench`]) ; `@measure` : tous. Une exigence qui a des critères en logiciel lance aussi `@software`.
fn bench_grep(wanted: &[String]) -> &'static str {
    match wanted {
        [one] if one == "RPT.SCALE.01" => "@scale",
        [one] if one == "PERF.NET.01" => "@nfs",
        [one] if one == "PERF.TIMING.01" => "@timing",
        [one] if one.starts_with("PERF.OTT.") => "@ott",
        [one] if one == "PERF.DASH.OPEN.01" => "@dash-open",
        [one] if one == "PERF.DASH.NAV.01" => "@dash-nav",
        [one] if !software_values(one).is_empty() => "@uhd|@software",
        [_] => "@uhd",
        _ => "@measure",
    }
}

/// Banc de la fenêtre (`app/tests/tauri/measure.e2e.ts`, tests choisis par `grep`) :
/// `npm run e2e:tauri` sous Xvfb, `npm run measure:screen` sur l'écran réel. Sous Xvfb,
/// `MA_MEASURE_SCREEN` et `WAYLAND_DISPLAY` sont retirés : jamais de fenêtre sur l'écran réel par
/// une variable héritée. Sans partage NFS monté, ses variables sont retirées de même.
fn bench_cmd(
    root: &Path,
    screen: Screen,
    corpus: &Path,
    grep: &str,
    nfs: Option<&NfsShare>,
) -> BenchCmd {
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let script = match screen {
        Screen::Xvfb => "e2e:tauri",
        Screen::Real => "measure:screen",
    };
    let mut env = vec![
        ("MA_MEASURE".to_owned(), "1".to_owned()),
        ("MA_MEASURE_OUT".to_owned(), path(&root.join(RAW))),
        ("MA_MEASURE_GREP".to_owned(), grep.to_owned()),
        // Repos final réduit à sa dernière minute : aucune exigence mesurée ne le lit.
        ("MA_MEASURE_REST_S".to_owned(), "60".to_owned()),
        (
            "MA_E2E_BIN".to_owned(),
            path(&root.join(TARGET).join("release/media-analyzer")),
        ),
        ("MA_E2E_STATIC".to_owned(), path(&root.join("app/dist"))),
        ("MA_CORPUS_DIR".to_owned(), path(corpus)),
        // Banc OTT (`@ott`) : corpus de mesure ([`ott_fixtures`]) et serveur HTTP local.
        ("MA_MEASURE_OTT_DIR".to_owned(), path(&root.join(OTT_DIR))),
        (
            "MA_TEST_HTTP_SERVER".to_owned(),
            path(&root.join(TARGET).join("release/test-http-server")),
        ),
    ];
    let mut remove = Vec::new();
    if screen == Screen::Real {
        env.push(("MA_MEASURE_SCREEN".to_owned(), "real".to_owned()));
    } else {
        remove.extend(["MA_MEASURE_SCREEN", "WAYLAND_DISPLAY"]);
    }
    match nfs {
        Some(share) => env.extend([
            ("MA_MEASURE_NFS_DIR".to_owned(), path(&share.mount)),
            ("MA_MEASURE_NFS_SERVER_DIR".to_owned(), path(&share.server)),
        ]),
        None => remove.extend(["MA_MEASURE_NFS_DIR", "MA_MEASURE_NFS_SERVER_DIR"]),
    }
    BenchCmd {
        args: vec!["run".to_owned(), script.to_owned()],
        env,
        remove,
    }
}

/// Exigences de niveau `measure` du référentiel, dans l'ordre des fichiers, hors `draft` : une
/// exigence en projet n'a pas encore de banc.
#[cfg(test)]
fn measured_reqs(root: &Path) -> anyhow::Result<Vec<String>> {
    Ok(measure_reqs_split(root)?.0)
}

/// Exigences de niveau `measure` : (mesurées, en projet `draft`), dans l'ordre des fichiers.
fn measure_reqs_split(root: &Path) -> anyhow::Result<(Vec<String>, Vec<String>)> {
    let (_, reqs) = requirements::load(&root.join("requirements")).map_err(|d| {
        let lines: Vec<String> = d.iter().map(ToString::to_string).collect();
        anyhow::anyhow!("référentiel invalide :\n{}", lines.join("\n"))
    })?;
    Ok(split_measured(&reqs))
}

/// Partage des exigences de niveau `measure` : mesurées (hors `draft`) et en projet (`draft`,
/// sans banc) ; les autres niveaux sont ignorés.
fn split_measured(reqs: &[requirements::Requirement]) -> (Vec<String>, Vec<String>) {
    let mut measured = Vec::new();
    let mut drafts = Vec::new();
    for r in reqs.iter().filter(|r| r.levels.contains(&Level::Measure)) {
        if r.status == Status::Draft {
            drafts.push(r.id.clone());
        } else {
            measured.push(r.id.clone());
        }
    }
    (measured, drafts)
}

pub(crate) fn git(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = crate::proc::output_limited(
        "git",
        Command::new("git").args(args).current_dir(root),
        SHORT_LIMIT,
    )?;
    anyhow::ensure!(
        out.status.success(),
        "git {} : {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Commit courant et copie de travail modifiée (fichiers suivis ou non suivis, hors ignorés).
fn git_state(root: &Path) -> anyhow::Result<(String, bool)> {
    let head = git(root, &["rev-parse", "HEAD"])?.trim().to_owned();
    let dirty = !git(root, &["status", "--porcelain"])?.trim().is_empty();
    Ok((head, dirty))
}

/// Vrai si `commit` a la forme d'un identifiant complet (40 chiffres hexadécimaux) : jamais une
/// option ni une expression de révision.
fn commit_form(commit: &str) -> bool {
    commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Fichiers changés depuis `commit` jusqu'à la copie de travail : commits, modifications non
/// commitées, fichiers non suivis (chemins séparés par NUL : aucun nom n'est transformé).
fn changed_since(root: &Path, commit: &str) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(
        commit_form(commit),
        "« {commit} » n'est pas un commit complet"
    );
    git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{commit}^{{commit}}"),
        ],
    )
    .map_err(|_| anyhow::anyhow!("commit {commit} inconnu du dépôt"))?;
    let diff = git(
        root,
        &["diff", "--name-only", "-z", "--no-renames", commit, "--"],
    )?;
    let others = git(root, &["ls-files", "-z", "--others", "--exclude-standard"])?;
    let mut v: Vec<String> = diff
        .split('\0')
        .chain(others.split('\0'))
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}

/// État des mesures pour la garde (`None` : pas de fichier de résultats). Un fichier illisible ou
/// invalide, ou un commit que git ne connaît pas, rend des mesures non valables (`stale`), jamais
/// une erreur muette ; seul un `git` inutilisable est une erreur.
pub fn check(root: &Path, path: &Path) -> anyhow::Result<Option<Checked>> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Ok(Some(Checked {
                results: Vec::new(),
                stale: Some(format!("{} illisible : {e}", path.display())),
            }));
        }
    };
    let file: MeasureFile = match serde_json::from_str(&text) {
        Ok(f) => f,
        Err(e) => {
            return Ok(Some(Checked {
                results: Vec::new(),
                stale: Some(format!("{} invalide : {e}", path.display())),
            }));
        }
    };
    let (head, _) = git_state(root)?;
    let changed = match changed_since(root, &file.commit) {
        Ok(c) => c,
        Err(e) => {
            return Ok(Some(Checked {
                results: file.results,
                stale: Some(format!("commit {} illisible : {e}", file.commit)),
            }));
        }
    };
    let commit = file.commit.clone();
    let read = |side: Side, p: &str| match side {
        Side::Result => git_show(root, &commit, p),
        Side::Head => std::fs::read_to_string(root.join(p)).ok(),
    };
    Ok(Some(checked_with(file, &head, &changed, &read)))
}

/// `cargo xtask measure` : rend vrai si chaque critère mesuré est tenu (ou publié sans seuil).
pub fn run(root: &Path, args: &MeasureArgs) -> anyhow::Result<bool> {
    if args.nfs_fstab_line {
        println!("{}", nfs_fstab_line(root));
        return Ok(true);
    }
    if let Some(why) = screen_refusal(args) {
        eprintln!("{why}");
        return Ok(false);
    }
    let (all, drafts) = measure_reqs_split(root)?;
    let wanted: Vec<String> = match &args.only {
        Some(id) if all.contains(id) => vec![id.clone()],
        Some(id) if drafts.contains(id) => {
            eprintln!(
                "{id} : exigence en projet (draft), sans banc : la passer à validated avec son banc"
            );
            return Ok(false);
        }
        Some(id) => {
            eprintln!(
                "{id} : pas une exigence de niveau measure ({})",
                all.join(", ")
            );
            return Ok(false);
        }
        None => all,
    };
    crate::proc::install_stop_handler()?;
    let before = git_state(root)?;
    let layouts = prebuild(root, &wanted)?;
    let (window, software) = if wanted.iter().any(|r| needs_window(r)) {
        run_window(root, args.screen, &wanted)?
    } else {
        (None, None)
    };
    let engine = if wanted.iter().any(|r| needs_engine(r)) {
        run_engine(root)?
    } else {
        None
    };
    // Séries du banc du moteur jointes à celles de la fenêtre (mêmes noms de critères).
    let joined = join_series(window.as_ref(), engine.as_ref());
    let conf = wanted.iter().any(|r| needs_conf(r));
    let conf = conf.then(|| conf_bench::run(root)).transpose()?;
    let joined = join_series(joined.as_ref(), conf.as_ref());
    let timing = timing_bench::run(root, &wanted, &layouts)?;
    let joined = join_series(joined.as_ref(), timing.as_ref());
    let after = git_state(root)?;
    let (commit, dirty, why) = final_state(&before, &after);
    if let Some(why) = why {
        eprintln!("avertissement : {why} : résultats marqués dirty, qui ne valent pas preuve");
    }
    let results: Vec<MeasureResult> = wanted
        .iter()
        .flat_map(|r| window_results(joined.as_ref(), software.as_ref(), r))
        .collect();
    let file = MeasureFile {
        commit,
        dirty,
        date: iso_utc(std::time::SystemTime::now()),
        host: host(args.screen, window.as_ref(), &identity()),
        uhd_mode: uhd_modes(window.as_ref(), software.as_ref()),
        results,
    };
    let path = root.join(RESULTS);
    let old = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<MeasureFile>(&t).ok());
    let had_old = old.is_some();
    let (file, merged) = merge(old, file, args.only.as_deref());
    if args.only.is_some() && had_old && !merged {
        eprintln!(
            "avertissement : résultats précédents d'un autre commit, d'une copie modifiée ou d'une \
             autre machine : remplacés"
        );
    }
    std::fs::create_dir_all(root.join(TARGET))?;
    std::fs::write(&path, serde_json::to_string_pretty(&file)? + "\n")?;
    let mut ok = true;
    for r in file.results.iter().filter(|r| wanted.contains(&r.req)) {
        // Un rapport se lit au millième : à une décimale, 1,02 et 1,00 se confondent.
        let shown = |v: Option<f64>| match v {
            None => "—".to_owned(),
            Some(v) if r.unit.is_empty() => round3(v).to_string(),
            Some(v) => format!("{v:.1}"),
        };
        println!(
            "{} {} : {} {} (seuil {}) : {}",
            r.req,
            r.name,
            shown(r.value),
            r.unit,
            shown(r.threshold),
            serde_json::to_string(&r.verdict)?.trim_matches('"')
        );
        ok &= matches!(
            (r.verdict, r.threshold),
            (Verdict::Passed, _) | (Verdict::Published, None)
        );
    }
    println!("résultats : {}", path.display());
    Ok(ok)
}

/// Commit et état de la mesure d'après l'état du dépôt avant la construction et après le banc :
/// copie modifiée à l'un des deux relevés, ou commit changé pendant la mesure ⇒ `dirty`, avec la
/// raison. Le commit retenu est celui d'avant (celui qui a été construit).
fn final_state(before: &(String, bool), after: &(String, bool)) -> (String, bool, Option<String>) {
    let why = if before.0 != after.0 {
        Some(format!(
            "commit changé pendant la mesure ({} puis {})",
            before.0, after.0
        ))
    } else if before.1 || after.1 {
        Some(
            if before.1 {
                "copie de travail modifiée avant la mesure"
            } else {
                "copie de travail modifiée pendant la mesure"
            }
            .to_owned(),
        )
    } else {
        None
    };
    (before.0.clone(), why.is_some(), why)
}

/// Construit le binaire de mesure et `app/dist`, lance le banc de la fenêtre et rend son
/// `window.json` et le [`SOFTWARE_WINDOW`] de la passe en décodage logiciel (`None` : fichier
/// absent ou illisible).
fn run_window(
    root: &Path,
    screen: Screen,
    wanted: &[String],
) -> anyhow::Result<(Option<serde_json::Value>, Option<serde_json::Value>)> {
    let corpus = std::env::var_os("MA_CORPUS_DIR")
        .map_or_else(|| root.join("corpus/generated"), std::path::PathBuf::from);
    // `tr_flood_5m` absent : le banc le dit, et ses critères restent manquants.
    anyhow::ensure!(
        bench_grep(wanted) == "@scale" || corpus.join("uhd_big.ts").is_file(),
        "{} absent : lancer cargo xtask corpus gen --big",
        corpus.join("uhd_big.ts").display()
    );
    let (version, feature) = crate::ci::libavcodec_feature()?;
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let app = root.join("app");
    for (name, args, limit) in [
        ("npm ci", ["ci"].as_slice(), NPM_CI_LIMIT),
        ("npm run build", &["run", "build"], NPM_BUILD_LIMIT),
    ] {
        println!("==> {name} (limite {} s)", limit.as_secs());
        anyhow::ensure!(
            crate::proc::run_limited(
                name,
                Command::new("npm").args(args).current_dir(&app),
                limit
            )?,
            "échec : {name}"
        );
    }
    println!(
        "==> binaire de mesure (release, crochets de test, limite {} s)",
        CARGO_BUILD_LIMIT.as_secs()
    );
    let ffmpeg_env = crate::ci::ffmpeg_link_env(crate::ci::embedded_ffmpeg()?.as_deref());
    let mut build = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    build
        .args(["build", "--release", "-p", "ma-app", "--features"])
        .arg(format!("ma-ffmpeg/{feature},test-hooks"))
        .arg("--target-dir")
        .arg(root.join(TARGET))
        .envs(ffmpeg_env)
        .current_dir(root);
    anyhow::ensure!(
        crate::proc::run_limited("cargo build", &mut build, CARGO_BUILD_LIMIT)?,
        "échec de la construction du binaire de mesure"
    );
    let dash = wanted.iter().any(|r| r.starts_with("PERF.DASH."));
    if dash || wanted.iter().any(|r| r.starts_with("PERF.OTT.")) {
        ott_prepare(root, &corpus)?;
    }
    if dash {
        dash_bench::fixtures(&root.join(OTT_DIR), &corpus)?;
    }
    let raw = root.join(RAW);
    if raw.exists() {
        std::fs::remove_dir_all(&raw)?;
    }
    let grep = bench_grep(wanted);
    // Partage NFS seulement pour PERF.NET.01 ; démonté et conteneur arrêté après le banc, même
    // en échec (le banc lui-même est lancé dans tous les cas : sans partage, critères manquants).
    let state = nfs_state_dir(root);
    // Un SIGINT ou SIGTERM reçu entre deux étapes ne fait pas sortir xtask tant que le partage peut
    // être en place : le banc est alors refusé et `nfs_down` passe quand même.
    let hold = wanted
        .iter()
        .any(|r| r == "PERF.NET.01")
        .then(crate::proc::hold_exit);
    let nfs = if wanted.iter().any(|r| r == "PERF.NET.01") {
        Some(nfs_up(root, &state, &corpus))
    } else {
        None
    };
    let share = match &nfs {
        Some(Ok(share)) => share.as_ref(),
        _ => None,
    };
    if !matches!(nfs, Some(Err(_))) {
        wait_calm_start();
    }
    let cmd = bench_cmd(root, screen, &corpus, grep, share);
    println!(
        "==> banc de la fenêtre ({screen:?}, tests {grep}), limite {} s",
        BENCH_LIMIT.as_secs()
    );
    let mut c = Command::new("npm");
    c.args(&cmd.args).envs(cmd.env).current_dir(&app);
    for v in cmd.remove {
        c.env_remove(v);
    }
    let bench = match &nfs {
        Some(Err(e)) => Err(anyhow::anyhow!("partage NFS : {e}")),
        _ => crate::proc::run_limited("banc de la fenêtre", &mut c, BENCH_LIMIT),
    };
    if nfs_down_needed(nfs.as_ref()) {
        nfs_down(root, &state);
    }
    drop(hold);
    if !bench? {
        eprintln!(
            "le banc de la fenêtre a échoué : séries absentes comptées manquantes (journal ci-dessus)"
        );
    }
    let read = |name: &str| {
        std::fs::read_to_string(raw.join(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
    };
    Ok((read("window.json"), read(SOFTWARE_WINDOW)))
}

/// Exécutions entrelacées de chaque fichier du banc du moteur (méthode de
/// `docs/17-mesures-m8-0.md` §1) : médiane retenue.
const ENGINE_RUNS: usize = 3;
/// Série du banc du moteur : `mp4_long` (1re image, indexation, navigation).
const MP4_LONG: &str = "engine:mp4_long";
/// Série du banc du moteur : variante 0 de `hls_cmaf` (navigation, segments en cache).
const CMAF_V0: &str = "engine:hls_cmaf:v0";
/// Limite d'une exécution de `session_bench` (fichier de 773 Mo indexé, 100 sauts, 400 pas).
const ENGINE_RUN_LIMIT: Duration = Duration::from_mins(20);

/// L'exigence a des critères du banc de la fenêtre.
fn needs_window(req: &str) -> bool {
    probes(req)
        .iter()
        .any(|p| !matches!(p, Probe::Value(v) if v.engine))
}

/// L'exigence a des critères du banc du moteur ([`run_engine`]).
fn needs_engine(req: &str) -> bool {
    !mp4_values(req).is_empty()
}

/// L'exigence a des critères du banc de la conformité ([`conf_bench::run`]).
fn needs_conf(req: &str) -> bool {
    !conf_bench::values(req).is_empty()
}

/// Séries de la fenêtre et du moteur réunies (`series`), les autres clés de la fenêtre gardées
/// (`uhdMode`, taille de l'écran) ; `None` si aucun banc n'a tourné.
fn join_series(
    window: Option<&serde_json::Value>,
    engine: Option<&serde_json::Value>,
) -> Option<serde_json::Value> {
    let mut out = window
        .cloned()
        .or_else(|| engine.map(|_| serde_json::json!({ "series": [] })))?;
    if let Some(extra) = engine
        .and_then(|e| e.get("series"))
        .and_then(|s| s.as_array())
    {
        if let Some(series) = out.get_mut("series").and_then(|s| s.as_array_mut()) {
            series.extend(extra.iter().cloned());
        } else {
            out["series"] = serde_json::Value::Array(extra.clone());
        }
    }
    Some(out)
}

/// Médiane (valeur du milieu des valeurs triées ; moyenne des deux du milieu pour un nombre
/// pair) ; `None` sans valeur.
fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some(f64::midpoint(v[n / 2 - 1], v[n / 2])),
    }
}

/// Scénario `name` d'une sortie de `session_bench` (`scenarios[]`).
fn scenario<'a>(run: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    run.get("scenarios")?
        .as_array()?
        .iter()
        .find(|s| s.get("name").and_then(|n| n.as_str()) == Some(name))
}

/// Série de navigation tirée des exécutions `runs` d'un fichier (sorties de `session_bench`) :
/// médianes de la 1re image, de l'indexation et de chaque statistique des sauts (`jump`), pas
/// avant (`next`) et arrière (`prev`) ; `n` : le plus petit nombre de mesures d'une exécution ;
/// `runs` : exécutions complètes ; `loads` : charge à 1 min relevée avant chaque paire.
fn nav_series(name: &str, runs: &[serde_json::Value], loads: &[f64]) -> serde_json::Value {
    let pick =
        |f: &dyn Fn(&serde_json::Value) -> Option<f64>| median(runs.iter().filter_map(f).collect());
    let stat = |scen: &'static str, field: &'static str| {
        pick(&move |r: &serde_json::Value| scenario(r, scen)?.get(field)?.as_f64())
    };
    let n = |scen: &'static str| {
        runs.iter()
            .map(|r| {
                scenario(r, scen)
                    .and_then(|s| s.get("n"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
            })
            .min()
            .unwrap_or(0)
    };
    serde_json::json!({
        "name": name,
        "runs": runs.len(),
        "loads": loads,
        "decodeMode": runs.first().and_then(|r| r.get("decode_mode")).cloned(),
        "firstFrameMs": pick(&|r| r.get("progressive")?.get("first_frame_ms")?.as_f64()),
        "indexMs": pick(&|r| r.get("progressive")?.get("index_ms")?.as_f64()),
        "jump": { "p95": stat("jump", "p95_ms"), "n": n("jump") },
        "next": { "p95": stat("step_forward", "p95_ms"), "n": n("step_forward") },
        "prev": {
            "p95": stat("step_backward", "p95_ms"),
            "max": stat("step_backward", "max_ms"),
            "n": n("step_backward"),
        },
    })
}

/// Séries du banc du moteur : `mp4_long`, `ts_cbr25_loop` et la variante 0 de `hls_cmaf`.
/// `indexPctOfTs` (indexation de `mp4_long` en % de celle de `ts_cbr25_loop`, médianes) reste
/// dans la série de `mp4_long` pour information : depuis la décision du porteur du 2026-12-24
/// (option B), PERF.MP4.OPEN.01 juge l'indexation en valeur absolue (`indexMs`), sans le TS.
fn engine_series(
    mp4: &[serde_json::Value],
    ts: &[serde_json::Value],
    cmaf: &[serde_json::Value],
    loads: &[f64],
) -> serde_json::Value {
    let mut mp4_s = nav_series(MP4_LONG, mp4, loads);
    let ts_s = nav_series("engine:ts_cbr25_loop", ts, loads);
    let pct = match (mp4_s["indexMs"].as_f64(), ts_s["indexMs"].as_f64()) {
        (Some(a), Some(b)) if b > 0.0 => Some(round3(a / b * 100.0)),
        _ => None,
    };
    mp4_s["indexPctOfTs"] = serde_json::json!(pct);
    serde_json::json!({ "series": [mp4_s, ts_s, nav_series(CMAF_V0, cmaf, loads)] })
}

/// Charge à 1 min (`/proc/loadavg`), relevée avant chaque paire ; jamais de reprise pour
/// cause de charge (machine partagée).
fn load_1min() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse().ok())
        .unwrap_or(f64::NAN)
}

/// Départ au calme du banc de la fenêtre : charge à 1 min sous ce nombre…
const CALM_LOAD: f64 = 1.5;
/// … attendue au plus ce temps ; passé ce délai, le banc part quand même.
const CALM_WAIT: Duration = Duration::from_mins(15);
/// Pas de l'attente.
const CALM_STEP: Duration = Duration::from_secs(5);

/// Attend que `load` passe sous [`CALM_LOAD`], au plus [`CALM_WAIT`], ou que `stop` soit vrai. Rend la dernière
/// charge lue et l'attente. Une charge illisible (`NaN`) n'est pas attendue.
fn calm_start(
    mut load: impl FnMut() -> f64,
    stop: impl Fn() -> bool,
    mut sleep: impl FnMut(Duration),
) -> (f64, Duration) {
    let mut waited = Duration::ZERO;
    loop {
        let now = load();
        if now < CALM_LOAD || now.is_nan() || waited >= CALM_WAIT || stop() {
            return (now, waited);
        }
        sleep(CALM_STEP);
        waited += CALM_STEP;
    }
}

/// [`calm_start`] sur ce poste, dit dans le journal.
fn wait_calm_start() {
    println!(
        "==> attente d'une charge sous {CALM_LOAD} (limite {} s)",
        CALM_WAIT.as_secs()
    );
    let (load, waited) = calm_start(load_1min, crate::proc::stop_requested, std::thread::sleep);
    println!(
        "départ du banc de la fenêtre : charge à 1 min {load}, après {} s d'attente",
        waited.as_secs()
    );
}

/// Construit les bancs du moteur demandés par `wanted` avant le banc de la fenêtre : aucune construction n'a
/// lieu entre deux mesures. Rend les binaires de l'indexation.
fn prebuild(root: &Path, wanted: &[String]) -> anyhow::Result<timing_bench::Binaries> {
    let layouts = timing_bench::build(root, wanted)?;
    let conf = wanted.iter().any(|r| needs_conf(r));
    if conf || !layouts.is_empty() || wanted.iter().any(|r| needs_engine(r)) {
        build_bench(root, "ma-engine", "session_bench")?;
    }
    if conf {
        build_bench(root, "ma-open", "syntax_bench")?;
    }
    Ok(layouts)
}

/// Construit l'exemple `example` de `package` (release, [`TARGET`]) ; rend son binaire.
fn build_bench(root: &Path, package: &str, example: &str) -> anyhow::Result<std::path::PathBuf> {
    let (version, feature) = crate::ci::libavcodec_feature()?;
    println!("==> banc du moteur : {example} (release), libavcodec {version}");
    let ffmpeg_env = crate::ci::ffmpeg_link_env(crate::ci::embedded_ffmpeg()?.as_deref());
    let mut build = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    build
        .args(["build", "--release", "-p", package, "--example", example])
        .arg("--target-dir")
        .arg(root.join(TARGET))
        .envs(ffmpeg_env)
        .current_dir(root);
    if package == "ma-engine" {
        build.args(["--features", &format!("ma-ffmpeg/{feature}")]);
    }
    anyhow::ensure!(
        crate::proc::run_limited(
            &format!("cargo build {example}"),
            &mut build,
            CARGO_BUILD_LIMIT
        )?,
        "échec de la construction de {example}"
    );
    Ok(root.join(TARGET).join("release/examples").join(example))
}

/// Une exécution du banc `bin` sur `file`, espace de travail `work` : sa sortie `out`. `None` : en
/// échec, dite et non comptée.
fn run_bench<'a>(
    root: &Path,
    bin: &Path,
    work: &Path,
    file: &Path,
    args: impl IntoIterator<Item = &'a str>,
    out: &Path,
) -> anyhow::Result<Option<serde_json::Value>> {
    let mut c = Command::new(bin);
    c.arg("--file").arg(file).arg("--json").arg(out).args(args);
    c.env("MA_WORK_DIR", work).current_dir(root);
    let name = format!("{} {}", bin.display(), out.display());
    if !crate::proc::run_limited(&name, &mut c, ENGINE_RUN_LIMIT)? {
        eprintln!("{name} : échec, exécution non comptée");
        return Ok(None);
    }
    Ok(std::fs::read_to_string(out)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok()))
}

/// Banc du moteur (M8b, Tâche 21) : `session_bench` (release, [`TARGET`]), scénario de
/// navigation, [`ENGINE_RUNS`] fois sur `mp4_long`, `ts_cbr25_loop` et la variante 0 de
/// `hls_cmaf`, entrelacés (mp4, ts, cmaf, mp4…) ; charge à 1 min relevée avant chaque paire.
/// Espace de travail jetable sous [`TARGET`], retiré à la fin. Une exécution en échec est dite et
/// ne compte pas (ses critères manquent si aucune ne passe). Sorties brutes : `raw/engine/`.
fn run_engine(root: &Path) -> anyhow::Result<Option<serde_json::Value>> {
    let corpus = std::env::var_os("MA_CORPUS_DIR")
        .map_or_else(|| root.join("corpus/generated"), std::path::PathBuf::from);
    let (mp4, ts, cmaf) = (
        corpus.join("mp4_long.mp4"),
        corpus.join("ts_cbr25_loop.ts"),
        corpus.join("hls_cmaf/master.m3u8"),
    );
    for f in [&mp4, &ts, &cmaf] {
        anyhow::ensure!(
            f.is_file(),
            "{} absent : lancer cargo xtask corpus gen --big",
            f.display()
        );
    }
    let bin = build_bench(root, "ma-engine", "session_bench")?;
    let raw = root.join(RAW).join("engine");
    let work = root.join(TARGET).join("engine-work");
    for d in [&raw, &work] {
        if d.exists() {
            std::fs::remove_dir_all(d)?;
        }
        std::fs::create_dir_all(d)?;
    }
    let run = |file: &Path,
               variant: Option<u32>,
               out: &Path|
     -> anyhow::Result<Option<serde_json::Value>> {
        let variant = variant.map(|v| v.to_string());
        let args = variant.iter().flat_map(|v| ["--variant", v]);
        run_bench(root, &bin, &work, file, args, out)
    };
    let (mut m, mut t, mut c, mut loads) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for k in 0..ENGINE_RUNS {
        let load = load_1min();
        println!(
            "==> exécution {} / {ENGINE_RUNS} (charge à 1 min : {load})",
            k + 1
        );
        loads.push(load);
        m.extend(run(&mp4, None, &raw.join(format!("mp4_long-{k}.json")))?);
        t.extend(run(
            &ts,
            None,
            &raw.join(format!("ts_cbr25_loop-{k}.json")),
        )?);
        c.extend(run(
            &cmaf,
            Some(0),
            &raw.join(format!("hls_cmaf-v0-{k}.json")),
        )?);
    }
    let _ = std::fs::remove_dir_all(&work);
    let series = engine_series(&m, &t, &c, &loads);
    std::fs::write(
        raw.join("engine.json"),
        serde_json::to_string_pretty(&series)? + "\n",
    )?;
    Ok(Some(series))
}

/// Banc OTT : serveur HTTP de test (release, dans [`TARGET`]) et corpus de mesure
/// ([`ott_fixtures`]).
fn ott_prepare(root: &Path, corpus: &Path) -> anyhow::Result<()> {
    println!("==> serveur HTTP de test (release) et corpus de mesure OTT");
    let mut server = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    server
        .args([
            "build",
            "--release",
            "-p",
            "ma-testkit",
            "--features",
            "http",
        ])
        .args(["--bin", "test-http-server", "--target-dir"])
        .arg(root.join(TARGET))
        .current_dir(root);
    anyhow::ensure!(
        crate::proc::run_limited(
            "cargo build test-http-server",
            &mut server,
            CARGO_BUILD_LIMIT
        )?,
        "échec de la construction de test-http-server"
    );
    ott_fixtures(root, corpus)
}

/// Variantes et segments du gros manifeste de PERF.OTT.OPEN.01 (VOD de 3 h en segments de 6 s).
const OTT_OPEN_VARIANTS: u32 = 5;
const OTT_OPEN_SEGMENTS: u32 = 1800;
/// Segments de 6 s de la variante de PERF.OTT.SEEK.01 : plus que la borne basse de l'espace de
/// travail (1 024 Mio) n'en garde à 6 Mb/s, pour que la tête de la variante sorte du cache.
const OTT_SEEK_SEGMENTS: u32 = 500;

/// Corpus de mesure OTT dans [`OTT_DIR`], créé s'il manque (le gros fichier seulement une fois,
/// marqué complet par `.complete`) :
/// - `open/` : `master.m3u8` de [`OTT_OPEN_VARIANTS`] variantes, chacune de [`OTT_OPEN_SEGMENTS`]
///   segments de 6 s déclarés (`v<n>/seg<k>.ts`, liens vers un même segment de `hls_ts_ref`) ;
/// - `seek/` : une variante 1280×720 à 25 i/s, H.264 à 6 Mb/s constants, sans B, image IDR toutes
///   les 6 s, [`OTT_SEEK_SEGMENTS`] segments de 6 s (`-f hls`, VOD) et sa playlist maître.
fn ott_fixtures(root: &Path, corpus: &Path) -> anyhow::Result<()> {
    use std::fmt::Write as _;
    let dir = root.join(OTT_DIR);
    let open = dir.join("open");
    if !open.join(".complete").is_file() {
        if open.exists() {
            std::fs::remove_dir_all(&open)?;
        }
        std::fs::create_dir_all(&open)?;
        let seg = corpus.join("hls_ts_ref/v0/seg0.ts");
        anyhow::ensure!(
            seg.is_file(),
            "{} absent : lancer cargo xtask corpus gen",
            seg.display()
        );
        std::fs::copy(&seg, open.join("seg.ts"))?;
        let sizes = ["640x360", "960x540", "1280x720", "1600x900", "1920x1080"];
        let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
        for v in 0..OTT_OPEN_VARIANTS {
            let size = sizes[v as usize % sizes.len()];
            let _ = write!(
                master,
                "#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION={size},CODECS=\"avc1.64001f,mp4a.40.2\"\nv{v}/index.m3u8\n",
                (v + 1) * 1_000_000
            );
            let vdir = open.join(format!("v{v}"));
            std::fs::create_dir_all(&vdir)?;
            let mut media = String::from(
                "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n\
                 #EXT-X-PLAYLIST-TYPE:VOD\n",
            );
            for k in 0..OTT_OPEN_SEGMENTS {
                let _ = write!(media, "#EXTINF:6.000,\nseg{k}.ts\n");
                std::os::unix::fs::symlink("../seg.ts", vdir.join(format!("seg{k}.ts")))?;
            }
            media.push_str("#EXT-X-ENDLIST\n");
            std::fs::write(vdir.join("index.m3u8"), media)?;
        }
        std::fs::write(open.join("master.m3u8"), master)?;
        std::fs::write(open.join(".complete"), "")?;
    }
    let seek = dir.join("seek");
    if !seek.join(".complete").is_file() {
        if seek.exists() {
            std::fs::remove_dir_all(&seek)?;
        }
        std::fs::create_dir_all(&seek)?;
        let secs = OTT_SEEK_SEGMENTS * 6;
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg
            .current_dir(&seek)
            .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("testsrc2=size=1280x720:rate=25:duration={secs}"))
            .args([
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-profile:v",
                "high",
            ])
            .args([
                "-pix_fmt",
                "yuv420p",
                "-bf",
                "0",
                "-g",
                "150",
                "-keyint_min",
                "150",
            ])
            .args([
                "-sc_threshold",
                "0",
                "-b:v",
                "6M",
                "-minrate",
                "6M",
                "-maxrate",
                "6M",
            ])
            .args(["-bufsize", "6M", "-x264-params", "nal-hrd=cbr"])
            .args(["-f", "hls", "-hls_time", "6", "-hls_playlist_type", "vod"])
            .args([
                "-hls_segment_filename",
                "seg%d.ts",
                "-master_pl_name",
                "master.m3u8",
            ])
            .arg("index.m3u8");
        println!(
            "==> corpus de mesure OTT : {OTT_SEEK_SEGMENTS} segments de 6 s à 6 Mb/s (limite {} s)",
            OTT_FFMPEG_LIMIT.as_secs()
        );
        anyhow::ensure!(
            crate::proc::run_limited("ffmpeg (corpus OTT)", &mut ffmpeg, OTT_FFMPEG_LIMIT)?,
            "échec de la génération du corpus de mesure OTT"
        );
        std::fs::write(seek.join(".complete"), "")?;
    }
    Ok(())
}

/// Script du partage NFS (serveur en conteneur, latence de 5 ms, montage en lecture seule).
const NFS_SCRIPT: &str = "packaging/ci/nfs-latency.sh";
/// Adresse fixe du serveur NFS dans son réseau Docker dédié (`SERVER_IP` du script ; hors des
/// plages automatiques de Docker et du réseau local).
const NFS_SERVER_IP: &str = "10.250.250.2";
/// Options de montage (`MOUNT_OPTS` du script), sans `user,noauto` ajoutés par la ligne fstab.
const NFS_MOUNT_OPTS: &str = "vers=4.2,proto=tcp,port=2049,ro,soft,timeo=50,retrans=2";

/// Dossier d'état du partage : fixe, un seul à la fois (le point de montage est écrit tel quel dans
/// `/etc/fstab`).
fn nfs_state_dir(root: &Path) -> std::path::PathBuf {
    root.join("target/measure-nfs")
}

/// Ligne de `/etc/fstab` qui laisse l'utilisateur monter le partage (`mount <point>`, sans sudo).
fn nfs_fstab_line(root: &Path) -> String {
    format!(
        "{NFS_SERVER_IP}:/ {} nfs4 {NFS_MOUNT_OPTS},user,noauto 0 0",
        nfs_state_dir(root).join("mnt").display()
    )
}

/// Code de sortie de `nfs-latency.sh up` quand l'état est tenu par une autre mesure vivante.
const NFS_STATE_HELD: i32 = 4;

/// État du partage tenu par une autre mesure vivante : cette mesure n'a rien mis en place et ne doit
/// rien démonter.
#[derive(Debug)]
struct NfsStateHeld;

impl std::fmt::Display for NfsStateHeld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "partage tenu par une autre mesure en cours (un seul à la fois) : critères de \
             PERF.NET.01 manquants, rien démonté",
        )
    }
}

impl std::error::Error for NfsStateHeld {}

/// Faut-il lancer `nfs-latency.sh down` après le banc ? Non si le partage n'a pas été demandé, ou
/// s'il est tenu par une autre mesure vivante (le démonter la casserait).
fn nfs_down_needed(nfs: Option<&anyhow::Result<Option<NfsShare>>>) -> bool {
    match nfs {
        None => false,
        Some(Err(e)) => e.downcast_ref::<NfsStateHeld>().is_none(),
        Some(Ok(_)) => true,
    }
}

/// Code de sortie de `nfs-latency.sh up` quand une commande privilégiée est nécessaire (commandes
/// imprimées pour le porteur).
const NFS_NEEDS_PRIVILEGE: i32 = 3;
/// Mise en place du partage : conteneur, période de grâce `NFSv4` (90 s) comprise.
const NFS_UP_LIMIT: Duration = Duration::from_mins(10);
/// Démontage et arrêt du conteneur.
const NFS_DOWN_LIMIT: Duration = Duration::from_mins(3);

/// Partage NFS monté par `nfs-latency.sh up <state> <corpus>` (variables `MOUNT` et `SERVER` de
/// `<state>/share.env`) ; `Ok(None)` si le script n'a pas pu le monter (droits manquants : les
/// commandes à lancer par le porteur sont imprimées, et les critères NFS restent manquants).
fn nfs_up(root: &Path, state: &Path, corpus: &Path) -> anyhow::Result<Option<NfsShare>> {
    println!(
        "==> partage NFS ({NFS_SCRIPT} up), limite {} s",
        NFS_UP_LIMIT.as_secs()
    );
    let mut c = Command::new("bash");
    c.arg(root.join(NFS_SCRIPT))
        .arg("up")
        .arg(state)
        .arg(corpus)
        .current_dir(root);
    match crate::proc::status_limited("partage NFS", &mut c, NFS_UP_LIMIT)? {
        Some(s) if s.success() => {}
        Some(s) if s.code() == Some(NFS_STATE_HELD) => return Err(NfsStateHeld.into()),
        end => {
            eprintln!(
                "partage NFS non monté ({}) : critères de PERF.NET.01 manquants",
                nfs_up_failure(end)
            );
            return Ok(None);
        }
    }
    let env = std::fs::read_to_string(state.join("share.env"))?;
    Ok(parse_share(&env))
}

/// `MOUNT=…` et `SERVER=…` d'un `share.env`.
fn parse_share(env: &str) -> Option<NfsShare> {
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(std::path::PathBuf::from)
    };
    Some(NfsShare {
        mount: get("MOUNT")?,
        server: get("SERVER")?,
    })
}

/// Cause d'un échec de `nfs-latency.sh up`, d'après sa fin (`None` : délai dépassé).
fn nfs_up_failure(end: Option<std::process::ExitStatus>) -> String {
    match end.map(|s| s.code()) {
        None => format!("délai de {} s dépassé", NFS_UP_LIMIT.as_secs()),
        Some(None) => "script arrêté par un signal".to_owned(),
        Some(Some(NFS_NEEDS_PRIVILEGE)) => format!(
            "code {NFS_NEEDS_PRIVILEGE} : droits du porteur nécessaires, commandes ci-dessus"
        ),
        Some(Some(code)) => format!("code {code} : échec, message ci-dessus"),
    }
}

/// Démonte le partage et arrête le conteneur (`nfs-latency.sh down`), même après une demande
/// d'arrêt ; un échec est dit, avec ce qui reste à faire.
fn nfs_down(root: &Path, state: &Path) {
    println!("==> partage NFS : démontage et arrêt du conteneur");
    let mut c = Command::new("bash");
    c.arg(root.join(NFS_SCRIPT))
        .arg("down")
        .arg(state)
        .current_dir(root);
    match crate::proc::cleanup_limited("partage NFS (arrêt)", &mut c, NFS_DOWN_LIMIT) {
        Ok(true) => {}
        Ok(false) => eprintln!(
            "AVERTISSEMENT : arrêt du partage NFS incomplet : voir les commandes ci-dessus \
             ({NFS_SCRIPT} down {})",
            state.display()
        ),
        Err(e) => eprintln!("AVERTISSEMENT : arrêt du partage NFS impossible : {e}"),
    }
}

// ── Résultats du banc de la fenêtre ─────────────────────────────────────────────────────────

/// Ce qu'une exigence lit dans `window.json`.
#[derive(Clone, Copy, Debug)]
enum Probe {
    /// Statistique `stat` (ms) d'une série de navigation d'au moins `min_n` mesures ; `hardware` :
    /// critère du décodage matériel (en logiciel, valeur publiée et critère manquant) ; `pixels` :
    /// le banc contrôle le numéro incrusté de chaque image (faux à 100 %, où il n'est pas dans la
    /// région visible : `check: false` du banc).
    Nav {
        series: &'static str,
        stat: &'static str,
        min_n: u64,
        threshold: f64,
        hardware: bool,
        pixels: bool,
    },
    /// Pic de la somme des RSS de l'application (`peak.totalMiB`), en Mo (10⁶ octets : « 2 Go » lu
    /// au plus strict). Relevé `memory-run` : il démarre juste après l'ouverture (`waitOpened` du
    /// banc : titre de la fenêtre affiché), pendant l'indexation et les analyses, et court jusqu'à
    /// la fin des séries ; il contient les sauts et les pas du critère et les dépasse. Le tout début
    /// de l'ouverture, avant `waitOpened`, n'est pas relevé.
    Rss {
        series: &'static str,
        threshold_mo: f64,
    },
    /// Valeur d'un champ d'une série (bancs de la Tâche 14).
    Value(Value),
}

/// Condition sans laquelle une série ne mesure pas ce que dit l'exigence : le critère compte
/// alors manquant, jamais tenu.
#[derive(Clone, Copy, Debug)]
enum Gate {
    /// Champ (chemin pointé) au plus égal à la borne : pages encore résidentes après l'éviction
    /// du cache, en %.
    AtMost(&'static str, f64),
    /// Champ au moins égal à la borne : essai fait (`tested`), fichier sur NFS (`onNfs`), nombre
    /// de messages du rapport.
    AtLeast(&'static str, f64),
}

/// Critère lu dans un champ d'une série du banc de la fenêtre.
#[derive(Clone, Copy, Debug)]
struct Value {
    series: &'static str,
    /// Chemin pointé de la valeur dans la série (`show.max`).
    field: &'static str,
    /// Nom du critère dans les résultats.
    name: &'static str,
    unit: &'static str,
    /// Facteur vers l'unité du critère (octets → Mo : 10⁻⁶ ; Mio → Mo : 1,048 576).
    scale: f64,
    /// Seuil strict ; `None` : valeur publiée.
    threshold: Option<f64>,
    /// Champ du nombre de mesures et minimum exigé.
    count: Option<(&'static str, u64)>,
    gates: &'static [Gate],
    /// Critère du décodage matériel : manquant si le banc n'a pas décodé en matériel.
    hardware: bool,
    /// Critère de la passe en décodage logiciel : lu dans `window-software.json`, manquant si
    /// cette passe n'a pas décodé en logiciel.
    software: bool,
    /// Critère du banc du moteur ([`run_engine`], [`conf_bench`], [`timing_bench`]) : ses séries sont jointes à
    /// celles de la fenêtre ; il ne fait pas lancer le banc de la fenêtre.
    engine: bool,
}

impl Value {
    const fn new(
        series: &'static str,
        field: &'static str,
        name: &'static str,
        unit: &'static str,
        threshold: Option<f64>,
    ) -> Self {
        Value {
            series,
            field,
            name,
            unit,
            scale: 1.0,
            threshold,
            count: None,
            gates: &[],
            hardware: false,
            software: false,
            engine: false,
        }
    }

    const fn count(self, field: &'static str, min: u64) -> Self {
        Value {
            count: Some((field, min)),
            ..self
        }
    }

    const fn gates(self, gates: &'static [Gate]) -> Self {
        Value { gates, ..self }
    }

    const fn scale(self, scale: f64) -> Self {
        Value { scale, ..self }
    }

    const fn hardware(self) -> Self {
        Value {
            hardware: true,
            ..self
        }
    }

    const fn software(self) -> Self {
        Value {
            software: true,
            ..self
        }
    }

    const fn engine(self) -> Self {
        Value {
            engine: true,
            ..self
        }
    }
}

/// Valeur arrondie au millième (durées de la page : `performance.now` donne des restes binaires).
fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// Mio → Mo (10⁶ octets).
const MIB_TO_MO: f64 = 1.048_576;

/// Critères des bancs de la Tâche 14 (`app/tests/tauri/measure.e2e.ts`), par exigence : une table,
/// plus lisible d'un seul tenant.
#[allow(clippy::too_many_lines)]
fn task14_values(req: &str) -> Vec<Value> {
    const FROZEN: &[Gate] = &[Gate::AtMost("residentPct.max", 1.0)];
    const TESTED: &[Gate] = &[Gate::AtLeast("tested", 1.0)];
    const NFS: &[Gate] = &[Gate::AtLeast("onNfs", 1.0)];
    const NFS_COLD: &[Gate] = &[
        Gate::AtLeast("onNfs", 1.0),
        Gate::AtMost("residentPct", 1.0),
    ];
    const NFS_TESTED: &[Gate] = &[Gate::AtLeast("onNfs", 1.0), Gate::AtLeast("tested", 1.0)];
    const FIVE_MILLION: &[Gate] = &[Gate::AtLeast("messages", 5_000_000.0)];
    // Hausse de mémoire : seulement sur une instance neuve (un moteur qui a déjà ouvert un autre
    // gros fichier réutilise la mémoire libérée et sous-estime la hausse).
    const FRESH_FIVE_MILLION: &[Gate] = &[
        Gate::AtLeast("messages", 5_000_000.0),
        Gate::AtLeast("freshInstance", 1.0),
    ];
    match req {
        // 1re image < 2 s à cache froid du fichier, application déjà lancée (chaque ouverture :
        // le maximum) ; saut au-delà de la partie indexée : attente signalée par son propre
        // indicateur (`goto-pending`, pas la seule barre d'état), puis image, aucun refus.
        "PERF.OPEN.01" => vec![
            Value::new(
                "uhd_big:open-cold",
                "firstImageMs.max",
                "uhd_big:open-cold première image max (cache froid)",
                "ms",
                Some(2000.0),
            )
            .count("firstImageMs.n", 3)
            .gates(FROZEN),
            Value::new(
                "uhd_big:jump-beyond-index",
                "failures",
                "uhd_big:jump-beyond-index échecs (attente puis image)",
                "",
                Some(1.0),
            )
            .gates(TESTED),
        ],
        // Octets par image < 4 Mo au zoom Ajusté ; compteur du moteur nul en matériel.
        "PERF.XFER.01" => vec![
            Value::new(
                "uhd_big:xfer-fit",
                "bytes.max",
                "uhd_big:xfer-fit octets par image max (zoom Ajusté)",
                "Mo",
                Some(4.0),
            )
            .count("bytes.n", 20)
            .scale(1e-6),
            Value::new(
                "uhd_big:xfer-fit",
                "transfers",
                "uhd_big:xfer-fit transferts pleine résolution (décodage matériel)",
                "transferts",
                Some(1.0),
            )
            .count("bytes.n", 20)
            .hardware(),
        ],
        // Réponse à une navigation < 100 ms pendant l'indexation et l'analyse ; annulation
        // < 500 ms (chaque essai : le maximum), résultats partiels lisibles.
        "PERF.JOB.01" => vec![
            Value::new(
                "uhd_big:job-respond",
                "indexing.p95",
                "uhd_big:job-respond p95 pendant l'indexation",
                "ms",
                Some(100.0),
            )
            .count("indexing.n", 10),
            Value::new(
                "uhd_big:job-respond",
                "analysis.p95",
                "uhd_big:job-respond p95 pendant l'analyse",
                "ms",
                Some(100.0),
            )
            .count("analysis.n", 10),
            Value::new(
                "uhd_big:job-cancel",
                "max",
                "uhd_big:job-cancel max",
                "ms",
                Some(500.0),
            )
            .count("n", 5),
            Value::new(
                "uhd_big:job-cancel",
                "partialFailures",
                "uhd_big:job-cancel résultats partiels illisibles",
                "essais",
                Some(1.0),
            )
            .count("n", 5),
        ],
        // NFS à 5 ms : 1re image et sauts publiés ; troncature : message, application utilisable.
        "PERF.NET.01" => vec![
            Value::new(
                "nfs:uhd_big",
                "firstImageMs",
                "nfs:uhd_big première image (cache froid, 5 ms)",
                "ms",
                None,
            )
            .gates(NFS_COLD),
            Value::new(
                "nfs:uhd_big",
                "jump.p95",
                "nfs:uhd_big:jump p95 (5 ms)",
                "ms",
                None,
            )
            .count("jump.n", 100)
            .gates(NFS),
            Value::new(
                "nfs:truncate",
                "failures",
                "nfs:truncate échecs (message, application utilisable)",
                "",
                Some(1.0),
            )
            .gates(NFS_TESTED),
        ],
        // Rapport d'au moins 5 M de messages : affichage et fin < 1 s (chaque essai : le
        // maximum) ; mémoire du moteur < +200 Mo.
        "RPT.SCALE.01" => vec![
            Value::new(
                "tr_flood_5m:report",
                "show.max",
                "tr_flood_5m:report affichage max",
                "ms",
                Some(1000.0),
            )
            .count("show.n", 10)
            .gates(FIVE_MILLION),
            Value::new(
                "tr_flood_5m:report",
                "end.max",
                "tr_flood_5m:report fin max",
                "ms",
                Some(1000.0),
            )
            .count("end.n", 10)
            .gates(FIVE_MILLION),
            Value::new(
                "tr_flood_5m:report",
                "engineRiseMiB",
                "tr_flood_5m:report hausse mémoire du moteur",
                "Mo",
                Some(200.0),
            )
            .scale(MIB_TO_MO)
            .gates(FRESH_FIVE_MILLION),
        ],
        _ => Vec::new(),
    }
}

/// Critères du banc OTT (M8a, Tâche 20 ; test `@ott` de `measure.e2e.ts`), corpus de mesure de
/// [`ott_fixtures`] servi en local par `test-http-server` :
/// - PERF.OTT.OPEN.01 : manifeste de 5 variantes de 1 800 segments de 6 s, latence de 1 ms par
///   requête ; arbre des 5 variantes affiché (chaque ouverture : le maximum) ; réponse de l'arbre à
///   un clic pendant le contrôle de fond, publiée.
/// - PERF.OTT.SEEK.01 : variante de segments de 6 s à 6 Mb/s, débit du serveur bridé à 1 Gb/s,
///   espace de travail à sa borne basse (1 024 Mio) : après l'indexation et les analyses, la tête
///   de la variante n'est plus en cache. 50 sauts vers des segments hors cache (état relu au
///   moteur avant la série), p95 sous 1 s ; puis, dans les segments mis en cache par ces sauts,
///   les seuils du MVP : pas suivants (PERF.STEP.01, p95 sous 100 ms) et sauts (PERF.SEEK.01, p95
///   sous 500 ms).
fn ott_values(req: &str) -> Vec<Value> {
    const BIG_VOD: &[Gate] = &[
        Gate::AtLeast("variants", 5.0),
        Gate::AtLeast("segmentsPerVariant", 1800.0),
    ];
    const UNCACHED: &[Gate] = &[Gate::AtLeast("uncachedTargets", 50.0)];
    const CACHED: &[Gate] = &[Gate::AtLeast("cachedTargets", 1.0)];
    match req {
        "PERF.OTT.OPEN.01" => vec![
            Value::new(
                "ott:open-tree",
                "treeMs.max",
                "ott:open-tree arbre des variantes max (5 × 1 800 segments, 1 ms)",
                "ms",
                Some(2000.0),
            )
            .count("treeMs.n", 5)
            .gates(BIG_VOD),
            Value::new(
                "ott:open-tree",
                "respond.p95",
                "ott:open-tree réponse de l'arbre p95 pendant le contrôle de fond",
                "ms",
                None,
            )
            .count("respond.n", 20)
            .gates(BIG_VOD),
        ],
        "PERF.OTT.SEEK.01" => vec![
            Value::new(
                "ott:seek-uncached",
                "p95",
                "ott:seek-uncached saut vers un segment hors cache p95 (6 s à 6 Mb/s, 1 Gb/s)",
                "ms",
                Some(1000.0),
            )
            .count("n", 50)
            .gates(UNCACHED),
            Value::new(
                "ott:seek-uncached",
                "failures",
                "ott:seek-uncached sauts sans image",
                "sauts",
                Some(1.0),
            )
            .count("n", 50)
            .gates(UNCACHED),
            Value::new(
                "ott:step-cached",
                "p95",
                "ott:step-cached pas suivant p95 dans un segment en cache (PERF.STEP.01)",
                "ms",
                Some(100.0),
            )
            .count("n", 200)
            .gates(CACHED),
            Value::new(
                "ott:seek-cached",
                "p95",
                "ott:seek-cached saut p95 dans un segment en cache (PERF.SEEK.01)",
                "ms",
                Some(500.0),
            )
            .count("n", 100)
            .gates(CACHED),
        ],
        _ => Vec::new(),
    }
}

/// Critères du banc du moteur (M8b, Tâche 21 ; [`run_engine`]) : `session_bench`, scénario de
/// navigation (1re image demandée dès `Ready`, indexation, 100 sauts, pas avant et arrière),
/// [`ENGINE_RUNS`] exécutions entrelacées, médiane retenue :
/// - PERF.MP4.OPEN.01 : 1re image de `mp4_long` sous 1 s ; indexation de `mp4_long` sous 200 ms
///   (décision du porteur du 2026-12-24, option B ; l'ancien critère « sous 10 % de celle de
///   `ts_cbr25_loop` » n'est plus qu'une information, `indexPctOfTs`).
/// - PERF.MP4.NAV.01 : seuils du MVP (PERF.SEEK.01 : sauts p95 sous 500 ms ; PERF.STEP.01 : pas
///   avant p95 sous 100 ms ; PERF.STEP.02 : pas arrière p95 sous 100 ms et max sous 250 ms) sur
///   `mp4_long` et sur la variante 0 de `hls_cmaf` (segments en cache après l'indexation ; 250
///   images : 123 pas par sens). Le banc compte les pas après le 1er (`first_ms`, à part) : 199
///   pour 200 pas sur `mp4_long`. Le banc contrôle le numéro incrusté de chaque image et s'arrête au
///   premier écart : une série publiée n'a aucune image fausse.
fn mp4_values(req: &str) -> Vec<Value> {
    // Médiane de [`ENGINE_RUNS`] exécutions, comme PERF.MP4.OPEN.01 : une série plus courte manque
    // (le compte par statistique, `count`, porte déjà sur les mesures d'une exécution).
    #[allow(clippy::cast_precision_loss)]
    const RUNS: &[Gate] = &[Gate::AtLeast("runs", ENGINE_RUNS as f64)];
    let nav = |series: &'static str, steps: u64| {
        [
            Value::new(series, "jump.p95", "", "ms", Some(500.0))
                .count("jump.n", 100)
                .gates(RUNS),
            Value::new(series, "next.p95", "", "ms", Some(100.0))
                .count("next.n", steps)
                .gates(RUNS),
            Value::new(series, "prev.p95", "", "ms", Some(100.0))
                .count("prev.n", steps)
                .gates(RUNS),
            Value::new(series, "prev.max", "", "ms", Some(250.0))
                .count("prev.n", steps)
                .gates(RUNS),
        ]
    };
    let named = |mut v: [Value; 4], names: [&'static str; 4]| {
        for (v, n) in v.iter_mut().zip(names) {
            v.name = n;
        }
        v.map(Value::engine)
    };
    match req {
        "PERF.MP4.OPEN.01" => vec![
            Value::new(
                MP4_LONG,
                "firstFrameMs",
                "mp4_long première image (médiane de 3)",
                "ms",
                Some(1000.0),
            )
            .count("runs", ENGINE_RUNS as u64)
            .engine(),
            Value::new(
                MP4_LONG,
                "indexMs",
                "mp4_long indexation (médiane de 3)",
                "ms",
                Some(200.0),
            )
            .count("runs", ENGINE_RUNS as u64)
            .engine(),
        ],
        "PERF.MP4.NAV.01" => named(
            nav(MP4_LONG, 199),
            [
                "mp4_long:jump p95 (PERF.SEEK.01)",
                "mp4_long:next p95 (PERF.STEP.01)",
                "mp4_long:prev p95 (PERF.STEP.02)",
                "mp4_long:prev max (PERF.STEP.02)",
            ],
        )
        .into_iter()
        .chain(named(
            nav(CMAF_V0, 100),
            [
                "hls_cmaf:v0:jump p95, segments en cache (PERF.SEEK.01)",
                "hls_cmaf:v0:next p95, segments en cache (PERF.STEP.01)",
                "hls_cmaf:v0:prev p95, segments en cache (PERF.STEP.02)",
                "hls_cmaf:v0:prev max, segments en cache (PERF.STEP.02)",
            ],
        ))
        .collect(),
        _ => Vec::new(),
    }
}

/// Critères de la passe en décodage logiciel (Tâche 15a), lus dans `window-software.json` : même
/// fichier `uhd_big`, mêmes séries que la passe matérielle, instance relancée avec
/// `video.hw_decode = off`. PERF.SEEK.01 (2e critère) : 100 sauts, même graine, p95 publié sans
/// seuil ; PERF.JOB.01 : réponse à une navigation pendant l'indexation et l'analyse, à cache froid
/// du fichier, aux seuils du matériel (le critère ne fixe pas le mode).
fn software_values(req: &str) -> Vec<Value> {
    // Réponse à cache froid du fichier, comme la passe matérielle (ouverture après éviction) : plus
    // de 1 % de `uhd_big` encore résident, ou taux non relevé, et le critère manque.
    const COLD: &[Gate] = &[Gate::AtMost("residentPct", 1.0)];
    match req {
        "PERF.SEEK.01" => vec![
            Value::new(
                "uhd_big:jump",
                "p95",
                "uhd_big:jump p95 (décodage logiciel)",
                "ms",
                None,
            )
            .count("n", 100)
            .software(),
        ],
        "PERF.JOB.01" => vec![
            Value::new(
                "uhd_big:job-respond",
                "indexing.p95",
                "uhd_big:job-respond p95 pendant l'indexation (décodage logiciel)",
                "ms",
                Some(100.0),
            )
            .count("indexing.n", 10)
            .gates(COLD)
            .software(),
            Value::new(
                "uhd_big:job-respond",
                "analysis.p95",
                "uhd_big:job-respond p95 pendant l'analyse (décodage logiciel)",
                "ms",
                Some(100.0),
            )
            .count("analysis.n", 10)
            .gates(COLD)
            .software(),
        ],
        _ => Vec::new(),
    }
}

/// Nombre au chemin pointé `path` de `v`.
fn number_at(v: &serde_json::Value, path: &str) -> Option<f64> {
    path.split('.').try_fold(v, |v, k| v.get(k))?.as_f64()
}

/// Valeur d'un critère [`Value`] lu dans la série `s`, dans l'unité du critère (au millième) ;
/// `None` si la série manque, est trop courte, ne remplit pas ses conditions, ou n'est pas dans le
/// décodage (matériel ou logiciel) qu'exige le critère.
fn value_of(v: &Value, s: Option<&serde_json::Value>, mode: Option<&str>) -> Option<f64> {
    let s = s?;
    if (v.hardware && mode != Some("hardware")) || (v.software && mode != Some("software")) {
        return None;
    }
    if let Some((field, min)) = v.count {
        #[allow(clippy::cast_precision_loss)]
        let enough = number_at(s, field).is_some_and(|n| n >= min as f64);
        if !enough {
            return None;
        }
    }
    let gated = v.gates.iter().all(|g| match *g {
        Gate::AtMost(field, max) => number_at(s, field).is_some_and(|x| x <= max),
        Gate::AtLeast(field, min) => number_at(s, field).is_some_and(|x| x >= min),
    });
    if !gated {
        return None;
    }
    number_at(s, v.field).map(|x| round3(x * v.scale))
}

/// Critères de l'exigence `req` lus dans le banc de la fenêtre (vide : aucun banc) : passe
/// matérielle, puis passe en décodage logiciel ([`software_values`]).
fn probes(req: &str) -> Vec<Probe> {
    let nav = |series, stat, min_n, threshold, hardware| Probe::Nav {
        series,
        stat,
        min_n,
        threshold,
        hardware,
        pixels: series != "uhd_big:next-100pct",
    };
    let mut out = match req {
        "PERF.SEEK.01" => vec![nav("uhd_big:jump", "p95", 100, 500.0, true)],
        "PERF.STEP.01" => vec![
            nav("uhd_big:next", "p95", 200, 100.0, false),
            nav("uhd_big:next-100pct", "p95", 200, 100.0, false),
        ],
        "PERF.STEP.02" => vec![
            nav("uhd_big:prev", "p95", 200, 100.0, false),
            nav("uhd_big:prev", "max", 200, 250.0, false),
        ],
        "PERF.MEM.01" => vec![Probe::Rss {
            series: "memory-run",
            threshold_mo: 2000.0,
        }],
        _ => task14_values(req)
            .into_iter()
            .chain(ott_values(req))
            .chain(dash_bench::values(req))
            .chain(mp4_values(req))
            .chain(conf_bench::values(req))
            .chain(timing_bench::values(req))
            .map(Probe::Value)
            .collect(),
    };
    out.extend(software_values(req).into_iter().map(Probe::Value));
    out
}

/// Nom du critère d'une série de navigation ; il dit quand le banc ne contrôle pas les images
/// (à 100 %, le numéro incrusté n'est pas dans la région visible).
fn nav_label(series: &str, stat: &str, pixels: bool) -> String {
    if pixels {
        format!("{series} {stat}")
    } else {
        format!("{series} {stat} (images non contrôlées à 100 %)")
    }
}

/// Critères attendus d'une exigence dans les résultats, nom et seuil (`None` : aucun banc, la
/// mesure ne peut pas être tenue). La garde les exige tous, chacun à son seuil.
pub fn expected_criteria(req: &str) -> Option<Vec<(String, Option<f64>)>> {
    let probes = probes(req);
    if probes.is_empty() {
        return None;
    }
    let mut out: Vec<(String, Option<f64>)> = Vec::new();
    for p in probes {
        match p {
            Probe::Nav {
                series,
                stat,
                threshold,
                pixels,
                ..
            } => {
                out.push((nav_label(series, stat, pixels), Some(threshold)));
                let images = format!("{series} images fausses");
                if pixels && !out.iter().any(|(n, _)| *n == images) {
                    out.push((images, Some(1.0)));
                }
            }
            Probe::Rss {
                series,
                threshold_mo,
            } => out.push((format!("{series} pic RSS"), Some(threshold_mo))),
            Probe::Value(v) => out.push((v.name.to_owned(), v.threshold)),
        }
    }
    Some(out)
}

/// Verdict d'une valeur : seuil strict, publiée sans seuil, manquante si elle n'est pas finie.
pub fn judge(value: Option<f64>, threshold: Option<f64>) -> Verdict {
    match (value, threshold) {
        (Some(v), _) if !v.is_finite() => Verdict::Missing,
        (None, _) => Verdict::Missing,
        (Some(_), None) => Verdict::Published,
        (Some(v), Some(t)) if v < t => Verdict::Passed,
        (Some(_), Some(_)) => Verdict::Failed,
    }
}

/// Résultats de l'exigence `req` d'après `window.json` (`window`) et `window-software.json`
/// (`software`, passe en décodage logiciel) ; `None` : banc ou passe non lancés, ou sans fichier.
/// Une série absente ou incomplète compte manquante ; chaque série de navigation lue ajoute son
/// contrôle d'images (`badPixels`, images affichées qui ne sont pas celles demandées : 0 attendu).
fn window_results(
    window: Option<&serde_json::Value>,
    software: Option<&serde_json::Value>,
    req: &str,
) -> Vec<MeasureResult> {
    let result =
        |name: String, value: Option<f64>, unit: &str, threshold: Option<f64>| MeasureResult {
            req: req.to_owned(),
            name,
            value,
            unit: unit.to_owned(),
            verdict: judge(value, threshold),
            threshold,
        };
    let probes = probes(req);
    if probes.is_empty() {
        return vec![MeasureResult {
            verdict: Verdict::Missing,
            ..result(
                "aucun banc de mesure pour cette exigence".into(),
                None,
                "",
                None,
            )
        }];
    }
    let find = |w: Option<&'_ serde_json::Value>, name: &str| {
        w?.get("series")?
            .as_array()?
            .iter()
            .find(|s| s.get("name").and_then(|n| n.as_str()) == Some(name))
            .cloned()
    };
    let series = |name: &str| find(window, name);
    let mode = uhd_mode_of(window);
    let mut out = Vec::new();
    let mut checked: Vec<&str> = Vec::new();
    for p in probes {
        match p {
            Probe::Nav {
                series: name,
                stat,
                min_n,
                threshold,
                hardware,
                pixels,
            } => {
                let s = series(name)
                    .filter(|s| s.get("n").and_then(serde_json::Value::as_u64) >= Some(min_n));
                let value = s.as_ref().and_then(|s| number_at(s, stat)).map(round3);
                let label = nav_label(name, stat, pixels);
                // Passe matérielle tombée en logiciel : critère matériel manquant ; la valeur en
                // logiciel publiée est celle de la passe logicielle ([`software_values`]).
                if hardware && mode != Some("hardware") {
                    out.push(MeasureResult {
                        verdict: Verdict::Missing,
                        ..result(
                            format!("{label} (décodage matériel)"),
                            None,
                            "ms",
                            Some(threshold),
                        )
                    });
                } else {
                    out.push(result(label, value, "ms", Some(threshold)));
                }
                if pixels && !checked.contains(&name) {
                    checked.push(name);
                    let bad = s.as_ref().and_then(bad_images);
                    out.push(result(
                        format!("{name} images fausses"),
                        bad,
                        "images",
                        Some(1.0),
                    ));
                }
            }
            Probe::Rss {
                series: name,
                threshold_mo,
            } => {
                let mo = series(name).as_ref().and_then(peak_mo);
                out.push(result(
                    format!("{name} pic RSS"),
                    mo,
                    "Mo",
                    Some(threshold_mo),
                ));
            }
            Probe::Value(v) => {
                let (w, m) = if v.software {
                    (software, uhd_mode_of(software))
                } else {
                    (window, mode)
                };
                let value = value_of(&v, find(w, v.series).as_ref(), m);
                out.push(result(v.name.to_owned(), value, v.unit, v.threshold));
            }
        }
    }
    out
}

/// Décodage relevé par une passe du banc sur `uhd_big` (`uhdMode` : `hardware`, `software`).
fn uhd_mode_of(window: Option<&serde_json::Value>) -> Option<&str> {
    window?.get("uhdMode")?.as_str()
}

/// Décodage de chaque passe lancée, pour `results.json` (`hardware_pass`, `software_pass`).
fn uhd_modes(
    window: Option<&serde_json::Value>,
    software: Option<&serde_json::Value>,
) -> std::collections::BTreeMap<String, String> {
    [("hardware_pass", window), ("software_pass", software)]
        .into_iter()
        .filter_map(|(k, w)| Some((k.to_owned(), uhd_mode_of(w)?.to_owned())))
        .collect()
}

/// Images fausses d'une série (`badPixels`), si le banc en a contrôlé au moins une (`unchecked`
/// inférieur à `n`) ; sinon aucune valeur : le contrôle compte manquant.
fn bad_images(series: &serde_json::Value) -> Option<f64> {
    let n = series.get("n")?.as_u64()?;
    let unchecked = series.get("unchecked")?.as_u64()?;
    if unchecked >= n {
        return None;
    }
    series.get("badPixels")?.as_f64()
}

/// Pic de la somme des RSS d'un relevé de mémoire (`peak.totalMiB`), en Mo (10⁶ octets), au
/// dixième.
fn peak_mo(series: &serde_json::Value) -> Option<f64> {
    let mib = series.get("peak")?.get("totalMiB")?.as_f64()?;
    Some((mib * 1.048_576 * 10.0).round() / 10.0)
}

/// Mode d'écran d'une description (`xvfb` ou `real`), sans la taille relevée par le banc.
fn screen_mode(screen: &str) -> &str {
    screen.split_whitespace().next().unwrap_or("")
}

/// Même machine : processeur, GPU et mode d'écran (la taille n'est connue que si le banc de la
/// fenêtre a tourné).
fn same_machine(a: &Host, b: &Host) -> bool {
    a.cpu == b.cpu && a.gpu == b.gpu && screen_mode(&a.screen) == screen_mode(&b.screen)
}

/// Réunit les résultats d'une exigence (`only`) à ceux du fichier précédent s'il porte sur le
/// même commit, sans copie modifiée de part et d'autre, et sur la même machine ; sinon le nouveau
/// fichier remplace l'ancien. Fusion sans fenêtre lancée (écran sans taille) : l'écran relevé
/// par l'ancien fichier est gardé. Rend le fichier et vrai s'il y a eu fusion.
fn merge(old: Option<MeasureFile>, new: MeasureFile, only: Option<&str>) -> (MeasureFile, bool) {
    match (old, only) {
        (Some(old), Some(only))
            if old.commit == new.commit
                && !old.dirty
                && !new.dirty
                && same_machine(&old.host, &new.host) =>
        {
            let host = if new.host.screen == screen_mode(&new.host.screen) {
                Host {
                    screen: old.host.screen.clone(),
                    ..new.host
                }
            } else {
                new.host
            };
            let mut results: Vec<MeasureResult> =
                old.results.into_iter().filter(|r| r.req != only).collect();
            results.extend(new.results);
            // Mode des passes : celui de la nouvelle exécution par-dessus l'ancien ; une exigence à
            // critères logiciels relance la passe logicielle, dont l'ancien mode ne vaut plus.
            let mut uhd_mode = old.uhd_mode;
            if !software_values(only).is_empty() {
                uhd_mode.remove("software_pass");
            }
            uhd_mode.extend(new.uhd_mode);
            (
                MeasureFile {
                    host,
                    uhd_mode,
                    results,
                    ..new
                },
                true,
            )
        }
        _ => (new, false),
    }
}

// ── Machine ─────────────────────────────────────────────────────────────────────────────────

/// Ce qui identifierait le porteur ou sa machine : nom d'utilisateur, nom de machine, dossier
/// personnel. Retiré de tout ce qui décrit la machine.
fn identity() -> Vec<String> {
    let mut v: Vec<String> = ["USER", "LOGNAME", "HOME"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .collect();
    v.extend(
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .ok()
            .map(|h| h.trim().to_owned()),
    );
    v.retain(|s| s.len() >= 2);
    // Le plus long d'abord : le dossier personnel avant le nom d'utilisateur qu'il contient.
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v
}

/// `text` sans aucune des valeurs de `secrets`, remplacées par `…`.
fn scrub(text: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .fold(text.to_owned(), |t, s| t.replace(s.as_str(), "…"))
}

/// Processeur, GPU et écran de la mesure, sans identité (`secrets`).
fn host(screen: Screen, window: Option<&serde_json::Value>, secrets: &[String]) -> Host {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|t| cpu_model(&t))
        .unwrap_or_else(|| "inconnu".into());
    let gpu = crate::proc::output_limited("lspci", Command::new("lspci").arg("-mm"), SHORT_LIMIT)
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| gpu_model(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_else(|| "inconnu".into());
    Host {
        cpu: scrub(&cpu, secrets),
        gpu: scrub(&gpu, secrets),
        screen: scrub(&screen_label(screen, window), secrets),
    }
}

/// Modèle du processeur (`model name` de `/proc/cpuinfo`).
fn cpu_model(cpuinfo: &str) -> Option<String> {
    cpuinfo
        .lines()
        .find_map(|l| l.strip_prefix("model name")?.split_once(':'))
        .map(|(_, v)| v.trim().to_owned())
}

/// GPU (fabricant et modèle) des contrôleurs d'affichage de `lspci -mm`, séparés par « ; ».
fn gpu_model(lspci: &str) -> Option<String> {
    let names: Vec<String> = lspci
        .lines()
        .filter_map(|l| {
            let q: Vec<&str> = l.split('"').collect();
            // 0: emplacement, 1: classe, 3: fabricant, 5: modèle.
            let class = q.get(1)?;
            let (vendor, model) = (q.get(3)?, q.get(5)?);
            (class.contains("VGA") || class.contains("Display") || class.contains("3D"))
                .then(|| format!("{vendor} {model}"))
        })
        .collect();
    (!names.is_empty()).then(|| names.join(" ; "))
}

/// Écran de la mesure : mode (`xvfb` ou `real`), taille intérieure et `devicePixelRatio` relevés
/// par le banc.
fn screen_label(screen: Screen, window: Option<&serde_json::Value>) -> String {
    let mode = match screen {
        Screen::Xvfb => "xvfb",
        Screen::Real => "real",
    };
    let inner = window
        .and_then(|w| w.get("inner"))
        .and_then(|i| i.as_array())
        .map(|i| {
            i.iter()
                .filter_map(serde_json::Value::as_f64)
                .collect::<Vec<_>>()
        });
    match inner.as_deref() {
        Some([w, h, dpr]) => format!("{mode} {w}x{h} dpr {dpr}"),
        _ => mode.to_owned(),
    }
}

/// Date ISO 8601 en UTC, à la seconde.
fn iso_utc(at: std::time::SystemTime) -> String {
    let secs = at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Jours depuis 1970 vers date civile (H. Hinnant, `civil_from_days`).
    let shifted = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

// ── Tests ───────────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashMap};

    /// Départ au calme avec ces charges successives (la dernière se répète) : charge et attente en s.
    fn calm(loads: &[f64], stop: bool) -> (f64, u64) {
        let mut slept = Duration::ZERO;
        let mut it = loads.iter().copied();
        let mut last = f64::NAN;
        let load = || {
            last = it.next().unwrap_or(last);
            last
        };
        let (load, waited) = calm_start(load, || stop, |d| slept += d);
        assert_eq!(slept, waited);
        (load, waited.as_secs())
    }

    #[test]
    fn window_bench_waits_for_a_calm_machine() {
        assert_eq!(calm(&[1.49], false), (1.49, 0));
        assert_eq!(calm(&[3.0, 1.5, 1.4], false), (1.4, 10));
    }

    #[test]
    fn window_bench_starts_anyway_after_fifteen_minutes() {
        assert_eq!(calm(&[4.0], false), (4.0, 900));
    }

    #[test]
    fn calm_wait_ends_on_stop_or_unreadable_load() {
        assert_eq!(calm(&[4.0], true), (4.0, 0));
        assert_eq!(calm(&[f64::NAN], false).1, 0);
    }

    const REQ_OLD: &str =
        "- id: A.01\n  acceptance:\n    - p95 < 500 ms\n  levels: [measure]\n  status: validated\n";

    fn cargo_toml(v: &str) -> String {
        format!("[workspace.package]\nedition = \"2024\"\nversion = \"{v}\"\n")
    }

    fn lock(v: &str, serde: &str) -> String {
        format!(
            "[[package]]\nname = \"ma-core\"\nversion = \"{v}\"\n\n[[package]]\nname = \"serde\"\nversion = \"{serde}\"\nchecksum = \"{serde}abc\"\n"
        )
    }

    /// Lecteur de fichiers des deux côtés, d'après deux tables.
    fn files(
        result: &[(&str, String)],
        head: &[(&str, String)],
    ) -> impl Fn(Side, &str) -> Option<String> + use<> {
        let own = |t: &[(&str, String)]| -> HashMap<String, String> {
            t.iter()
                .map(|(p, c)| ((*p).to_owned(), c.clone()))
                .collect()
        };
        let (r, h) = (own(result), own(head));
        move |side, path| match side {
            Side::Result => r.get(path).cloned(),
            Side::Head => h.get(path).cloned(),
        }
    }

    fn changed(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    fn valid(changed: &[String], read: &dyn Fn(Side, &str) -> Option<String>) -> bool {
        stale_files("aaa", "bbb", changed, read).is_empty()
    }

    #[test]
    fn measure_valid_reads_the_repository() {
        let root = crate::repo_root();
        let head = git(&root, &["rev-parse", "HEAD"]).unwrap();
        let head = head.trim();
        assert!(measure_valid(head, head, &[]));
        assert!(measure_valid(head, head, &changed(&["docs/n'importe.md"])));
        assert!(!measure_valid(
            head,
            head,
            &changed(&["xtask/src/measure.rs"])
        ));
    }

    #[test]
    fn same_commit_is_valid() {
        let read = files(&[], &[]);
        assert_eq!(stale_files("aaa", "aaa", &[], &read), Vec::<String>::new());
    }

    #[test]
    fn docs_only_changes_keep_the_measure() {
        let read = files(&[], &[]);
        assert!(valid(
            &changed(&["docs/14-mesures-m7.md", "docs/a/b.md"]),
            &read
        ));
    }

    #[test]
    fn requirement_status_change_keeps_the_measure() {
        let new = REQ_OLD.replace("validated", "implemented");
        let p = "requirements/mvp/performance.yaml";
        let read = files(&[(p, REQ_OLD.into())], &[(p, new)]);
        assert!(valid(&changed(&[p]), &read));
    }

    #[test]
    fn requirement_criterion_or_threshold_change_invalidates() {
        let p = "requirements/mvp/performance.yaml";
        let read = files(
            &[(p, REQ_OLD.into())],
            &[(p, REQ_OLD.replace("500", "600"))],
        );
        assert_eq!(stale_files("aaa", "bbb", &changed(&[p]), &read), [p]);
        // Fichier retiré ou ajouté : pas un changement de statut.
        let read = files(&[(p, REQ_OLD.into())], &[]);
        assert!(!valid(&changed(&[p]), &read));
    }

    #[test]
    fn any_other_file_invalidates() {
        let read = files(&[], &[]);
        let ch = changed(&["docs/x.md", "crates/ma-ts/src/lib.rs", "README.md"]);
        assert_eq!(
            stale_files("aaa", "bbb", &ch, &read),
            ["crates/ma-ts/src/lib.rs", "README.md"]
        );
        // `docs` seul, pas un dossier qui commence pareil.
        assert!(!valid(&changed(&["docsx/a.md"]), &read));
    }

    #[test]
    fn version_bump_keeps_the_measure() {
        let read = files(
            &[
                ("Cargo.toml", cargo_toml("0.7.0")),
                ("Cargo.lock", lock("0.7.0", "1.0.0")),
                (
                    "app/package.json",
                    "{\n  \"version\": \"0.7.0\",\n}\n".into(),
                ),
            ],
            &[
                ("Cargo.toml", cargo_toml("0.8.0")),
                ("Cargo.lock", lock("0.8.0", "1.0.0")),
                (
                    "app/package.json",
                    "{\n  \"version\": \"0.8.0\",\n}\n".into(),
                ),
            ],
        );
        assert!(valid(
            &changed(&[
                "Cargo.toml",
                "Cargo.lock",
                "app/package.json",
                "docs/versions/0.8.0.md"
            ]),
            &read
        ));
    }

    #[test]
    fn version_file_with_another_change_invalidates() {
        // Dépendance changée avec la version.
        let read = files(
            &[
                ("Cargo.toml", cargo_toml("0.7.0")),
                ("Cargo.lock", lock("0.7.0", "1.0.0")),
            ],
            &[
                ("Cargo.toml", cargo_toml("0.8.0")),
                ("Cargo.lock", lock("0.8.0", "1.0.1")),
            ],
        );
        assert_eq!(
            stale_files("aaa", "bbb", &changed(&["Cargo.toml", "Cargo.lock"]), &read),
            ["Cargo.lock"]
        );
        // Fichier de version modifié sans changement de version.
        let read = files(
            &[("Cargo.toml", cargo_toml("0.7.0"))],
            &[("Cargo.toml", cargo_toml("0.7.0").replace("2024", "2021"))],
        );
        assert!(!valid(&changed(&["Cargo.toml"]), &read));
        // Une dépendance qui passe de l'ancienne à la nouvelle version, empreinte comprise.
        let read = files(
            &[
                ("Cargo.toml", cargo_toml("0.7.0")),
                ("Cargo.lock", lock("0.7.0", "0.7.0")),
            ],
            &[
                ("Cargo.toml", cargo_toml("0.8.0")),
                ("Cargo.lock", lock("0.8.0", "0.8.0")),
            ],
        );
        assert!(!valid(&changed(&["Cargo.toml", "Cargo.lock"]), &read));
        // Ligne ajoutée.
        let read = files(
            &[
                ("Cargo.toml", cargo_toml("0.7.0")),
                (
                    "app/package.json",
                    "{\n  \"version\": \"0.7.0\"\n}\n".into(),
                ),
            ],
            &[
                ("Cargo.toml", cargo_toml("0.8.0")),
                (
                    "app/package.json",
                    "{\n  \"version\": \"0.8.0\",\n  \"private\": true\n}\n".into(),
                ),
            ],
        );
        assert!(!valid(&changed(&["Cargo.toml", "app/package.json"]), &read));
    }

    #[test]
    fn dirty_result_is_never_valid() {
        let file = MeasureFile {
            commit: "aaa".into(),
            dirty: true,
            date: "2026-12-19T00:00:00Z".into(),
            host: Host {
                cpu: "c".into(),
                gpu: "g".into(),
                screen: "xvfb".into(),
            },
            uhd_mode: BTreeMap::new(),
            results: Vec::new(),
        };
        let read = files(&[], &[]);
        let c = checked_with(file.clone(), "aaa", &[], &read);
        assert!(c.stale.is_some_and(|s| s.contains("modifiée")));
        let c = checked_with(
            MeasureFile {
                dirty: false,
                ..file
            },
            "aaa",
            &[],
            &read,
        );
        assert_eq!(c.stale, None);
    }
    /// `window.json` réduit de la campagne t4b (2026-12-18, `target/bench/m7/ui/t4b/`, code
    /// b1a2821, `14-mesures-m7.md` §7) : séries `uhd_big` lues par les exigences, tirées telles
    /// quelles. Mémoire : `uhd_big:memory-course` (pic 1 027,6 Mio, relevé pendant les seules séries
    /// de navigation) et `memory-run` (pic 1 169,3 Mio, de la fin de l'ouverture à la fin : la valeur que
    /// `14-mesures-m7.md` §7.2 cite « au pic du parcours (banc) »), lu par PERF.MEM.01.
    fn window() -> serde_json::Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/measure/window.json");
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn verdicts(rs: &[MeasureResult]) -> Vec<(String, Option<f64>, Verdict)> {
        rs.iter()
            .map(|r| (r.name.clone(), r.value, r.verdict))
            .collect()
    }

    #[test]
    fn window_series_become_results_against_thresholds() {
        let w = window();
        let seek = window_results(Some(&w), None, "PERF.SEEK.01");
        assert_eq!(
            verdicts(&seek),
            [
                ("uhd_big:jump p95".into(), Some(340.0), Verdict::Passed),
                (
                    "uhd_big:jump images fausses".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
                // Passe en décodage logiciel non lancée : manquante, jamais tenue.
                (
                    "uhd_big:jump p95 (décodage logiciel)".into(),
                    None,
                    Verdict::Missing
                ),
            ]
        );
        assert!(seek.iter().all(|r| r.req == "PERF.SEEK.01"));
        assert_eq!(
            (seek[0].unit.as_str(), seek[0].threshold),
            ("ms", Some(500.0))
        );
        let back = window_results(Some(&w), None, "PERF.STEP.02");
        assert_eq!(
            verdicts(&back),
            [
                ("uhd_big:prev p95".into(), Some(80.0), Verdict::Passed),
                (
                    "uhd_big:prev images fausses".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
                ("uhd_big:prev max".into(), Some(216.0), Verdict::Passed),
            ]
        );
        let mem = window_results(Some(&w), None, "PERF.MEM.01");
        assert_eq!(
            verdicts(&mem),
            [("memory-run pic RSS".into(), Some(1226.1), Verdict::Passed)]
        );
        assert_eq!(
            (mem[0].unit.as_str(), mem[0].threshold),
            ("Mo", Some(2000.0))
        );
        // À 100 %, le numéro n'est pas dans la région visible : pas de contrôle d'images.
        let fwd = window_results(Some(&w), None, "PERF.STEP.01");
        assert_eq!(
            fwd.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            [
                "uhd_big:next p95",
                "uhd_big:next images fausses",
                "uhd_big:next-100pct p95 (images non contrôlées à 100 %)"
            ]
        );
        assert!(fwd.iter().all(|r| r.verdict == Verdict::Passed), "{fwd:?}");
        // Les résultats rendus sont exactement les critères attendus par la garde.
        for req in [
            "PERF.SEEK.01",
            "PERF.STEP.01",
            "PERF.STEP.02",
            "PERF.MEM.01",
        ] {
            let got: Vec<(String, Option<f64>)> = window_results(Some(&w), None, req)
                .into_iter()
                .map(|r| (r.name, r.threshold))
                .collect();
            assert_eq!(Some(got), expected_criteria(req), "{req}");
        }
        assert_eq!(expected_criteria("X.01"), None);
    }

    #[test]
    fn unchecked_images_are_missing_not_passed() {
        let mut w = window();
        let jump = w["series"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["name"] == "uhd_big:jump")
            .unwrap();
        jump["unchecked"] = jump["n"].clone();
        let r = window_results(Some(&w), None, "PERF.SEEK.01");
        assert_eq!(
            (r[1].name.as_str(), r[1].value, r[1].verdict),
            ("uhd_big:jump images fausses", None, Verdict::Missing)
        );
    }

    #[test]
    fn over_threshold_is_failed_and_wrong_images_fail() {
        let mut w = window();
        let jump = w["series"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["name"] == "uhd_big:jump")
            .unwrap();
        jump["p95"] = 500.0.into();
        jump["badPixels"] = 3.into();
        let v: Vec<Verdict> = window_results(Some(&w), None, "PERF.SEEK.01")
            .iter()
            .map(|r| r.verdict)
            .collect();
        assert_eq!(v, [Verdict::Failed, Verdict::Failed, Verdict::Missing]);
    }

    #[test]
    fn absent_or_short_series_and_requirements_without_bench_are_missing() {
        assert!(
            window_results(None, None, "PERF.STEP.01")
                .iter()
                .all(|r| r.verdict == Verdict::Missing && r.value.is_none())
        );
        let mut w = window();
        let prev = w["series"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["name"] == "uhd_big:prev")
            .unwrap();
        prev["n"] = 150.into();
        assert!(
            window_results(Some(&w), None, "PERF.STEP.02")
                .iter()
                .all(|r| r.verdict == Verdict::Missing)
        );
        // Séries des bancs de la Tâche 14 absentes (fixture t4b) : tous leurs critères manquent.
        for req in [
            "PERF.OPEN.01",
            "PERF.XFER.01",
            "PERF.NET.01",
            "PERF.JOB.01",
            "RPT.SCALE.01",
        ] {
            let r = window_results(Some(&window()), None, req);
            assert_eq!(r.len(), expected_criteria(req).unwrap().len(), "{req}");
            assert!(
                r.iter()
                    .all(|r| r.req == req && r.verdict == Verdict::Missing && r.value.is_none()),
                "{req}"
            );
        }
        // Une exigence inconnue n'a pas de banc.
        let r = window_results(Some(&window()), None, "X.01");
        assert_eq!((r.len(), r[0].verdict), (1, Verdict::Missing));
    }

    #[test]
    fn hardware_pass_in_software_decoding_misses_the_hardware_criterion() {
        // Passe matérielle tombée en logiciel (pas de GPU) : le critère matériel manque ; le saut
        // en logiciel ne vient que de la passe logicielle (aucun doublon de nom).
        let mut w = window();
        w["uhdMode"] = "software".into();
        let r = window_results(Some(&w), Some(&window_sw()), "PERF.SEEK.01");
        assert_eq!(
            r.iter()
                .map(|r| (r.name.as_str(), r.threshold, r.verdict))
                .collect::<Vec<_>>(),
            [
                (
                    "uhd_big:jump p95 (décodage matériel)",
                    Some(500.0),
                    Verdict::Missing
                ),
                ("uhd_big:jump images fausses", Some(1.0), Verdict::Passed),
                (
                    "uhd_big:jump p95 (décodage logiciel)",
                    None,
                    Verdict::Published
                ),
            ]
        );
    }

    /// `window-software.json` de la passe en décodage logiciel (valeurs d'essai, forme écrite par
    /// `app/tests/tauri/measure.e2e.ts`) : sauts de `uhd_big` et réponse pendant les tâches de fond.
    fn window_sw() -> serde_json::Value {
        let stats = |n: u64, p95: f64, max: f64| serde_json::json!({ "n": n, "p50": p95 / 2.0, "p95": p95, "p99": max, "max": max });
        let mut jump = stats(100, 912.5, 1400.0);
        jump["name"] = "uhd_big:jump".into();
        jump["badPixels"] = 0.into();
        jump["unchecked"] = 0.into();
        serde_json::json!({
            "uhdMode": "software",
            "series": [
                jump,
                { "name": "uhd_big:job-respond", "indexing": stats(40, 55.0, 80.0), "analysis": stats(120, 62.0, 90.0),
                    "residentPct": 0.2 },
            ]
        })
    }

    #[test]
    fn software_pass_criteria_are_judged() {
        let (w, sw) = (window_t14(), window_sw());
        let got = |sw: &serde_json::Value, req| {
            window_results(Some(&w), Some(sw), req)
                .into_iter()
                .filter(|r| r.name.ends_with("(décodage logiciel)"))
                .map(|r| (r.name, r.value, r.threshold, r.verdict))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            got(&sw, "PERF.SEEK.01"),
            [(
                "uhd_big:jump p95 (décodage logiciel)".to_owned(),
                Some(912.5),
                None,
                Verdict::Published
            )]
        );
        assert_eq!(
            got(&sw, "PERF.JOB.01"),
            [
                (
                    "uhd_big:job-respond p95 pendant l'indexation (décodage logiciel)".to_owned(),
                    Some(55.0),
                    Some(100.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:job-respond p95 pendant l'analyse (décodage logiciel)".to_owned(),
                    Some(62.0),
                    Some(100.0),
                    Verdict::Passed
                ),
            ]
        );
        // Même seuil qu'en matériel : au seuil ou au-dessus, échec.
        let mut slow = window_sw();
        series_mut(&mut slow, "uhd_big:job-respond")["analysis"]["p95"] = 100.0.into();
        assert_eq!(got(&slow, "PERF.JOB.01")[1].3, Verdict::Failed);
        // Trop peu de sauts ou de réponses : manquant.
        let mut short = window_sw();
        series_mut(&mut short, "uhd_big:jump")["n"] = 99.into();
        series_mut(&mut short, "uhd_big:job-respond")["indexing"]["n"] = 9.into();
        assert_eq!(got(&short, "PERF.SEEK.01")[0].3, Verdict::Missing);
        assert_eq!(got(&short, "PERF.JOB.01")[0].3, Verdict::Missing);
        // Les critères matériels ne changent pas avec la passe logicielle.
        for req in ["PERF.SEEK.01", "PERF.JOB.01"] {
            let hw = |sw| {
                window_results(Some(&w), sw, req)
                    .into_iter()
                    .filter(|r| !r.name.ends_with("(décodage logiciel)"))
                    .collect::<Vec<_>>()
            };
            assert_eq!(hw(Some(&sw)), hw(None), "{req}");
        }
    }

    #[test]
    fn absent_software_pass_makes_its_criteria_missing() {
        let w = window_t14();
        // Fichier absent, ou passe restée en décodage matériel (réglage sans effet) : manquant.
        let mut ignored = window_sw();
        ignored["uhdMode"] = "hardware".into();
        let mut unknown = window_sw();
        unknown.as_object_mut().unwrap().remove("uhdMode");
        for sw in [None, Some(&ignored), Some(&unknown)] {
            for req in ["PERF.SEEK.01", "PERF.JOB.01"] {
                let soft: Vec<MeasureResult> = window_results(Some(&w), sw, req)
                    .into_iter()
                    .filter(|r| r.name.ends_with("(décodage logiciel)"))
                    .collect();
                assert!(!soft.is_empty(), "{req}");
                assert!(
                    soft.iter()
                        .all(|r| r.verdict == Verdict::Missing && r.value.is_none()),
                    "{req} : {soft:?}"
                );
            }
        }
        // Et la garde les exige : ils font partie des critères attendus.
        let names = |req| -> Vec<String> {
            expected_criteria(req)
                .unwrap()
                .into_iter()
                .map(|(n, _)| n)
                .collect()
        };
        assert!(names("PERF.SEEK.01").contains(&"uhd_big:jump p95 (décodage logiciel)".to_owned()));
        assert_eq!(
            expected_criteria("PERF.JOB.01")
                .unwrap()
                .into_iter()
                .filter(|(n, _)| n.ends_with("(décodage logiciel)"))
                .map(|(_, t)| t)
                .collect::<Vec<_>>(),
            [Some(100.0), Some(100.0)]
        );
    }

    #[test]
    fn software_job_response_needs_a_cold_cache() {
        let w = window_t14();
        let job = |sw: &serde_json::Value| {
            window_results(Some(&w), Some(sw), "PERF.JOB.01")
                .into_iter()
                .filter(|r| r.name.ends_with("(décodage logiciel)"))
                .map(|r| r.verdict)
                .collect::<Vec<_>>()
        };
        assert_eq!(job(&window_sw()), [Verdict::Passed, Verdict::Passed]);
        // Plus de 1 % du fichier encore en cache, ou taux non relevé : manquant, jamais tenu.
        let mut warm = window_sw();
        series_mut(&mut warm, "uhd_big:job-respond")["residentPct"] = 1.5.into();
        assert_eq!(job(&warm), [Verdict::Missing, Verdict::Missing]);
        let mut unknown = window_sw();
        series_mut(&mut unknown, "uhd_big:job-respond")
            .as_object_mut()
            .unwrap()
            .remove("residentPct");
        assert_eq!(job(&unknown), [Verdict::Missing, Verdict::Missing]);
        // Le saut en logiciel ne dépend pas du cache.
        let seek = window_results(Some(&w), Some(&warm), "PERF.SEEK.01");
        assert_eq!(seek[2].verdict, Verdict::Published);
    }

    #[test]
    fn only_replaces_the_software_pass_mode_of_its_requirement() {
        let mut hw = window();
        hw["uhdMode"] = "hardware".into();
        let mut sw_hw = window_sw();
        sw_hw["uhdMode"] = "hardware".into();
        let old = || {
            let mut f = file("aaa", false, &[("A.01", "old a")]);
            f.uhd_mode = uhd_modes(Some(&hw), Some(&window_sw()));
            f
        };
        let run = |sw: Option<&serde_json::Value>, only: &str| {
            let mut new = file("aaa", false, &[(only, "new")]);
            new.uhd_mode = uhd_modes(Some(&hw), sw);
            merge(Some(old()), new, Some(only)).0.uhd_mode
        };
        // Exigence à critères logiciels sans passe logicielle écrite : l'ancien mode est retiré.
        assert_eq!(run(None, "PERF.SEEK.01").get("software_pass"), None);
        // Passe relancée : son nouveau mode remplace l'ancien.
        assert_eq!(
            run(Some(&sw_hw), "PERF.JOB.01")
                .get("software_pass")
                .map(String::as_str),
            Some("hardware")
        );
        // Exigence sans passe logicielle : l'ancien mode reste (ses résultats aussi).
        assert_eq!(
            run(None, "PERF.STEP.01")
                .get("software_pass")
                .map(String::as_str),
            Some("software")
        );
    }

    #[test]
    fn decoding_of_each_pass_is_recorded() {
        let mut hw = window();
        hw["uhdMode"] = "hardware".into();
        let m = uhd_modes(Some(&hw), Some(&window_sw()));
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            serde_json::json!({ "hardware_pass": "hardware", "software_pass": "software" })
        );
        assert!(uhd_modes(None, None).is_empty());
        // `--only` : modes de l'ancien fichier gardés, ceux de la nouvelle passe par-dessus.
        let mut old = file("aaa", false, &[("A.01", "old a")]);
        old.uhd_mode = uhd_modes(Some(&hw), Some(&window_sw()));
        let mut new = file("aaa", false, &[("B.01", "new b")]);
        new.uhd_mode = uhd_modes(Some(&hw), None);
        let (f, merged) = merge(Some(old), new, Some("B.01"));
        assert!(merged);
        assert_eq!(
            f.uhd_mode.get("software_pass").map(String::as_str),
            Some("software")
        );
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["uhdMode"]["software_pass"], "software");
    }

    #[test]
    fn real_screen_requires_explicit_consent() {
        let mut args = MeasureArgs {
            screen: Screen::Real,
            ..MeasureArgs::default()
        };
        assert!(screen_refusal(&args).is_some_and(|w| w.contains("--real-screen-consent")));
        args.real_screen_consent = true;
        assert_eq!(screen_refusal(&args), None);
        assert_eq!(screen_refusal(&MeasureArgs::default()), None);
    }

    #[test]
    fn bench_runs_the_tests_of_the_wanted_requirements() {
        let all = measured_reqs(&crate::repo_root()).unwrap();
        assert_eq!(bench_grep(&all), "@measure");
        let one = |r: &str| bench_grep(&[r.to_owned()]);
        assert_eq!(one("RPT.SCALE.01"), "@scale");
        assert_eq!(one("PERF.NET.01"), "@nfs");
        assert_eq!(one("PERF.OTT.OPEN.01"), "@ott");
        assert_eq!(one("PERF.OTT.SEEK.01"), "@ott");
        assert_eq!(one("PERF.DASH.OPEN.01"), "@dash-open");
        assert_eq!(one("PERF.DASH.NAV.01"), "@dash-nav");
        for r in [
            "PERF.OPEN.01",
            "PERF.STEP.01",
            "PERF.STEP.02",
            "PERF.XFER.01",
            "PERF.MEM.01",
        ] {
            assert_eq!(one(r), "@uhd", "{r}");
        }
        // Exigences qui ont des critères en décodage logiciel : passe logicielle lancée aussi
        // (expression régulière de mocha).
        for r in ["PERF.SEEK.01", "PERF.JOB.01"] {
            assert_eq!(one(r), "@uhd|@software", "{r}");
            assert!(software_values(r).iter().all(|v| v.software), "{r}");
            assert!(!software_values(r).is_empty(), "{r}");
        }
        // Et seulement celles-là.
        for r in &all {
            assert_eq!(
                one(r).contains("@software"),
                !software_values(r).is_empty(),
                "{r}"
            );
        }
        let root = Path::new("/repo");
        let has = |c: &BenchCmd, k: &str, v: &str| c.env.contains(&(k.to_owned(), v.to_owned()));
        let x = bench_cmd(root, Screen::Xvfb, Path::new("/c"), "@scale", None);
        assert!(has(&x, "MA_MEASURE_GREP", "@scale"));
        // Sans partage monté : jamais un dossier NFS hérité de l'environnement.
        assert!(
            x.remove.contains(&"MA_MEASURE_NFS_DIR")
                && x.remove.contains(&"MA_MEASURE_NFS_SERVER_DIR")
        );
        let share = NfsShare {
            mount: "/t/mnt".into(),
            server: "/t/export".into(),
        };
        let x = bench_cmd(root, Screen::Xvfb, Path::new("/c"), "@nfs", Some(&share));
        assert!(has(&x, "MA_MEASURE_NFS_DIR", "/t/mnt"));
        assert!(has(&x, "MA_MEASURE_NFS_SERVER_DIR", "/t/export"));
        assert!(!x.remove.contains(&"MA_MEASURE_NFS_DIR"));
        assert_eq!(parse_share("MOUNT=/t/mnt\nSERVER=/t/export\n"), Some(share));
        assert_eq!(parse_share("MOUNT=/t/mnt\n"), None);
    }

    #[test]
    fn xvfb_bench_never_reaches_the_real_screen() {
        let root = Path::new("/repo");
        let x = bench_cmd(root, Screen::Xvfb, Path::new("/c"), "@measure", None);
        assert_eq!(x.args, ["run", "e2e:tauri"]);
        assert!(x.remove.contains(&"MA_MEASURE_SCREEN") && x.remove.contains(&"WAYLAND_DISPLAY"));
        assert!(!x.env.iter().any(|(k, _)| k == "MA_MEASURE_SCREEN"));
        assert!(x.env.contains(&("MA_MEASURE".into(), "1".into())));
        assert!(
            x.env
                .contains(&("MA_MEASURE_OUT".into(), "/repo/target/measure/raw".into()))
        );
        let r = bench_cmd(root, Screen::Real, Path::new("/c"), "@measure", None);
        assert_eq!(r.args, ["run", "measure:screen"]);
        assert!(r.env.contains(&("MA_MEASURE_SCREEN".into(), "real".into())));
        assert!(!r.remove.contains(&"WAYLAND_DISPLAY") && !r.remove.contains(&"MA_MEASURE_SCREEN"));
    }

    #[test]
    fn repository_state_is_read_before_and_after_the_bench() {
        let clean = |c: &str| (c.to_owned(), false);
        assert_eq!(
            final_state(&clean("a"), &clean("a")),
            ("a".into(), false, None)
        );
        let (commit, dirty, why) = final_state(&clean("a"), &clean("b"));
        assert_eq!((commit.as_str(), dirty), ("a", true));
        assert!(why.is_some_and(|w| w.contains("commit changé")));
        let (_, dirty, why) = final_state(&clean("a"), &("a".into(), true));
        assert!(dirty && why.is_some_and(|w| w.contains("pendant")));
        let (_, dirty, why) = final_state(&("a".into(), true), &clean("a"));
        assert!(dirty && why.is_some_and(|w| w.contains("avant")));
    }

    #[test]
    fn changed_files_come_from_git_without_mangling() {
        let dir = std::env::temp_dir().join(format!("ma-measure-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                o.status.success(),
                "{args:?} : {}",
                String::from_utf8_lossy(&o.stderr)
            );
            String::from_utf8_lossy(&o.stdout).trim().to_owned()
        };
        g(&["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        g(&["add", "."]);
        g(&[
            "-c",
            "user.name=essai",
            "-c",
            "user.email=essai@example.invalid",
            "commit",
            "-q",
            "-m",
            "a",
        ]);
        let head = g(&["rev-parse", "HEAD"]);
        assert_eq!(changed_since(&dir, &head).unwrap(), Vec::<String>::new());
        std::fs::write(dir.join("a.txt"), "b").unwrap();
        std::fs::write(dir.join("é t\"é.md"), "x").unwrap();
        assert_eq!(changed_since(&dir, &head).unwrap(), ["a.txt", "é t\"é.md"]);
        // Ni option, ni révision abrégée ou inconnue.
        for bad in ["--output=/tmp/x", &head[..12], &"0".repeat(40)] {
            assert!(changed_since(&dir, bad).is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn file(commit: &str, dirty: bool, results: &[(&str, &str)]) -> MeasureFile {
        MeasureFile {
            commit: commit.into(),
            dirty,
            date: "d".into(),
            host: Host {
                cpu: "c".into(),
                gpu: "g".into(),
                screen: "xvfb".into(),
            },
            uhd_mode: BTreeMap::new(),
            results: results
                .iter()
                .map(|(req, name)| MeasureResult {
                    req: (*req).into(),
                    name: (*name).into(),
                    value: None,
                    unit: String::new(),
                    threshold: None,
                    verdict: Verdict::Missing,
                })
                .collect(),
        }
    }

    fn names(f: &MeasureFile) -> Vec<&str> {
        f.results.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn only_merges_with_results_of_the_same_commit() {
        let old = file("aaa", false, &[("A.01", "old a"), ("B.01", "old b")]);
        let new = file("aaa", false, &[("A.01", "new a")]);
        let (f, merged) = merge(Some(old.clone()), new.clone(), Some("A.01"));
        assert!(merged);
        assert_eq!(names(&f), ["old b", "new a"]);
        // Autre commit, copie modifiée, autre machine, ou sans --only : remplacement.
        let other = file("bbb", false, &[("A.01", "new a")]);
        assert_eq!(
            names(&merge(Some(old.clone()), other, Some("A.01")).0),
            ["new a"]
        );
        let dirty = file("aaa", true, &[("A.01", "new a")]);
        assert!(!merge(Some(old.clone()), dirty, Some("A.01")).1);
        let mut moved = new.clone();
        moved.host.screen = "real".into();
        assert!(!merge(Some(old.clone()), moved, Some("A.01")).1);
        let mut gpu = new.clone();
        gpu.host.gpu = "autre".into();
        assert!(!merge(Some(old.clone()), gpu, Some("A.01")).1);
        assert_eq!(names(&merge(Some(old), new, None).0), ["new a"]);
    }

    #[test]
    fn only_without_window_keeps_the_measured_screen() {
        // Mesure complète (écran relevé par le banc), puis `--only` d'une exigence sans banc.
        let mut old = file("aaa", false, &[("A.01", "old a"), ("B.01", "old b")]);
        old.host.screen = "xvfb 1920x1080 dpr 1".into();
        let new = file("aaa", false, &[("B.01", "new b")]);
        let (f, merged) = merge(Some(old), new, Some("B.01"));
        assert!(merged);
        assert_eq!(names(&f), ["old a", "new b"]);
        assert_eq!(f.host.screen, "xvfb 1920x1080 dpr 1");
    }

    #[test]
    fn results_json_has_the_published_shape() {
        let mut f = file("aaa", false, &[]);
        f.results.push(MeasureResult {
            req: "PERF.SEEK.01".into(),
            name: "uhd_big:jump p95".into(),
            value: Some(340.0),
            unit: "ms".into(),
            threshold: Some(500.0),
            verdict: Verdict::Passed,
        });
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "commit": "aaa", "dirty": false, "date": "d",
                "host": { "cpu": "c", "gpu": "g", "screen": "xvfb" },
                "results": [{ "req": "PERF.SEEK.01", "name": "uhd_big:jump p95", "value": 340.0,
                    "unit": "ms", "threshold": 500.0, "verdict": "passed" }]
            })
        );
        for (verdict, text) in [
            (Verdict::Failed, "\"failed\""),
            (Verdict::Published, "\"published\""),
            (Verdict::Missing, "\"missing\""),
        ] {
            assert_eq!(serde_json::to_string(&verdict).unwrap(), text);
        }
    }

    #[test]
    fn host_description_has_no_identity() {
        let secrets = vec![
            "/home/porteur".to_owned(),
            "poste-42".to_owned(),
            "porteur".to_owned(),
        ];
        let mut w = window();
        w["inner"] = serde_json::json!([2560, 1440, 1.25]);
        assert_eq!(
            screen_label(Screen::Real, Some(&w)),
            "real 2560x1440 dpr 1.25"
        );
        assert_eq!(screen_label(Screen::Xvfb, None), "xvfb");
        assert_eq!(
            scrub("GPU de porteur sur poste-42 (/home/porteur/x)", &secrets),
            "GPU de … sur … (…/x)"
        );
        // Sur cette machine : rien de l'identité réelle dans ce qui serait publié.
        let me = identity();
        let h = host(Screen::Xvfb, Some(&window()), &me);
        for field in [&h.cpu, &h.gpu, &h.screen] {
            for s in &me {
                assert!(!field.contains(s.as_str()), "{field}");
            }
        }
        assert_eq!(h.screen, "xvfb 1920x1080 dpr 1");
    }

    #[test]
    fn cpu_and_gpu_models_are_read() {
        assert_eq!(
            cpu_model("processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-10710U CPU @ 1.10GHz\n"),
            Some("Intel(R) Core(TM) i7-10710U CPU @ 1.10GHz".into())
        );
        let lspci = "00:00.0 \"Host bridge\" \"Intel Corporation\" \"Comet Lake\" -r0c \"x\" \"y\"\n\
                     00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"Comet Lake UHD Graphics\" -r04 -p00 \"x\" \"y\"\n";
        assert_eq!(
            gpu_model(lspci),
            Some("Intel Corporation Comet Lake UHD Graphics".into())
        );
        assert_eq!(gpu_model(""), None);
    }

    #[test]
    fn dates_are_iso_utc() {
        let at = |s| iso_utc(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_797_581_224), "2026-12-18T08:07:04Z");
    }

    /// Fixture t4b complétée des séries des bancs de la Tâche 14 (valeurs d'essai, forme écrite par
    /// `app/tests/tauri/measure.e2e.ts`) : ouverture à froid, saut au-delà de l'index, transferts
    /// au zoom Ajusté, réponse pendant les tâches de fond, annulation, NFS et rapport à 5 M.
    fn window_t14() -> serde_json::Value {
        let stats = |n: u64, p95: f64, max: f64| serde_json::json!({ "n": n, "p50": p95 / 2.0, "p95": p95, "p99": max, "max": max });
        let mut w = window();
        w["series"].as_array_mut().unwrap().extend([
            serde_json::json!({ "name": "uhd_big:open-cold", "firstImageMs": stats(3, 900.0, 950.0),
                "residentPct": stats(3, 0.2, 0.3) }),
            serde_json::json!({ "name": "uhd_big:jump-beyond-index", "tested": 1, "failures": 0 }),
            serde_json::json!({ "name": "uhd_big:xfer-fit", "bytes": stats(50, 3_100_000.0, 3_110_400.0),
                "transfers": 0 }),
            serde_json::json!({ "name": "uhd_big:job-respond", "indexing": stats(30, 40.0, 60.0),
                "analysis": stats(80, 45.0, 70.0) }),
            serde_json::json!({ "name": "uhd_big:job-cancel", "n": 5, "max": 210.0, "partialFailures": 0 }),
            serde_json::json!({ "name": "nfs:uhd_big", "onNfs": 1, "firstImageMs": 1200.0, "residentPct": 0.1,
                "jump": stats(100, 420.0, 600.0) }),
            serde_json::json!({ "name": "nfs:truncate", "onNfs": 1, "tested": 1, "failures": 0 }),
            serde_json::json!({ "name": "tr_flood_5m:report", "messages": 5_060_000, "show": stats(10, 300.0, 320.0),
                "end": stats(10, 150.0, 160.0), "engineRiseMiB": 120.0, "freshInstance": 1 }),
        ]);
        w
    }

    fn series_mut<'a>(w: &'a mut serde_json::Value, name: &str) -> &'a mut serde_json::Value {
        w["series"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["name"] == name)
            .unwrap()
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn task14_series_become_results_against_thresholds() {
        let w = window_t14();
        let got = |req| verdicts(&window_results(Some(&w), None, req));
        assert_eq!(
            got("PERF.OPEN.01"),
            [
                (
                    "uhd_big:open-cold première image max (cache froid)".into(),
                    Some(950.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:jump-beyond-index échecs (attente puis image)".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
            ]
        );
        assert_eq!(
            got("PERF.XFER.01"),
            [
                (
                    "uhd_big:xfer-fit octets par image max (zoom Ajusté)".into(),
                    Some(3.11),
                    Verdict::Passed
                ),
                (
                    "uhd_big:xfer-fit transferts pleine résolution (décodage matériel)".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
            ]
        );
        assert_eq!(
            got("PERF.JOB.01"),
            [
                (
                    "uhd_big:job-respond p95 pendant l'indexation".into(),
                    Some(40.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:job-respond p95 pendant l'analyse".into(),
                    Some(45.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:job-cancel max".into(),
                    Some(210.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:job-cancel résultats partiels illisibles".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
                (
                    "uhd_big:job-respond p95 pendant l'indexation (décodage logiciel)".into(),
                    None,
                    Verdict::Missing
                ),
                (
                    "uhd_big:job-respond p95 pendant l'analyse (décodage logiciel)".into(),
                    None,
                    Verdict::Missing
                ),
            ]
        );
        assert_eq!(
            got("PERF.NET.01"),
            [
                (
                    "nfs:uhd_big première image (cache froid, 5 ms)".into(),
                    Some(1200.0),
                    Verdict::Published
                ),
                (
                    "nfs:uhd_big:jump p95 (5 ms)".into(),
                    Some(420.0),
                    Verdict::Published
                ),
                (
                    "nfs:truncate échecs (message, application utilisable)".into(),
                    Some(0.0),
                    Verdict::Passed
                ),
            ]
        );
        assert_eq!(
            got("RPT.SCALE.01"),
            [
                (
                    "tr_flood_5m:report affichage max".into(),
                    Some(320.0),
                    Verdict::Passed
                ),
                (
                    "tr_flood_5m:report fin max".into(),
                    Some(160.0),
                    Verdict::Passed
                ),
                (
                    "tr_flood_5m:report hausse mémoire du moteur".into(),
                    Some(125.829),
                    Verdict::Passed
                ),
            ]
        );
        // Unités et seuils : 2 s, 4 Mo, 100 ms, 500 ms, 1 s, 200 Mo ; NFS publié sans seuil.
        let first = |req| window_results(Some(&w), None, req).remove(0);
        for (req, unit, threshold) in [
            ("PERF.OPEN.01", "ms", Some(2000.0)),
            ("PERF.XFER.01", "Mo", Some(4.0)),
            ("PERF.JOB.01", "ms", Some(100.0)),
            ("PERF.NET.01", "ms", None),
            ("RPT.SCALE.01", "ms", Some(1000.0)),
        ] {
            let r = first(req);
            assert_eq!((r.unit.as_str(), r.threshold), (unit, threshold), "{req}");
        }
        assert_eq!(
            window_results(Some(&w), None, "RPT.SCALE.01")[2].threshold,
            Some(200.0)
        );
        assert_eq!(
            window_results(Some(&w), None, "PERF.JOB.01")[2].threshold,
            Some(500.0)
        );
    }

    #[test]
    fn every_measured_requirement_has_a_bench_and_its_results_are_the_expected_criteria() {
        let (w, sw) = (window_t14(), window_sw());
        for req in measured_reqs(&crate::repo_root()).unwrap() {
            let got: Vec<(String, Option<f64>)> = window_results(Some(&w), Some(&sw), &req)
                .into_iter()
                .map(|r| (r.name, r.threshold))
                .collect();
            assert_eq!(Some(got), expected_criteria(&req), "{req}");
        }
    }

    #[test]
    fn held_state_never_triggers_nfs_down() {
        let held: anyhow::Result<Option<NfsShare>> = Err(NfsStateHeld.into());
        let other: anyhow::Result<Option<NfsShare>> = Err(anyhow::anyhow!("autre"));
        assert!(!nfs_down_needed(None));
        assert!(!nfs_down_needed(Some(&held)));
        assert!(nfs_down_needed(Some(&other)));
        assert!(nfs_down_needed(Some(&Ok(None))));
        assert!(NfsStateHeld.to_string().contains("rien démonté"));
        // Le code du script est celui de xtask.
        let script = include_str!("../../packaging/ci/nfs-latency.sh");
        assert!(script.contains(&format!("HELD={NFS_STATE_HELD}\n")));
    }

    #[test]
    fn script_down_refuses_a_state_held_by_a_live_process() {
        // Sans docker ni montage : un état factice tenu par un `sleep` vivant, lancé et tué ici.
        struct Kill(std::process::Child);
        impl Drop for Kill {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let holder = Kill(Command::new("sleep").arg("30").spawn().unwrap());
        let dir = std::env::temp_dir().join(format!("ma-nfs-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mnt")).unwrap();
        std::fs::write(dir.join("owner.pid"), holder.0.id().to_string()).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging/ci/nfs-latency.sh");
        let out = Command::new("timeout")
            .args(["20", "bash"])
            .arg(script)
            .arg("down")
            .arg(&dir)
            .output()
            .unwrap();
        let intact = dir.join("owner.pid").is_file() && dir.join("mnt").is_dir();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out.status.code(), Some(NFS_STATE_HELD), "{out:?}");
        assert!(intact, "l'état de la mesure vivante a été touché");
        assert!(String::from_utf8_lossy(&out.stderr).contains("rien n'est démonté"));
    }

    #[test]
    fn nfs_state_dir_is_fixed() {
        let root = Path::new("/repo");
        assert_eq!(nfs_state_dir(root), Path::new("/repo/target/measure-nfs"));
        assert!(!nfs_state_dir(root).to_string_lossy().contains("nfs-"));
    }

    #[test]
    fn fstab_line_matches_the_mount_options() {
        let line = nfs_fstab_line(Path::new("/repo"));
        assert_eq!(
            line,
            "10.250.250.2:/ /repo/target/measure-nfs/mnt nfs4 \
             vers=4.2,proto=tcp,port=2049,ro,soft,timeo=50,retrans=2,user,noauto 0 0"
        );
        // Les constantes du script sont celles de la ligne.
        let script = include_str!("../../packaging/ci/nfs-latency.sh");
        assert!(script.contains(&format!("SERVER_IP={NFS_SERVER_IP}\n")));
        assert!(script.contains(&format!("MOUNT_OPTS=\"{NFS_MOUNT_OPTS}\"\n")));
    }

    #[test]
    fn nfs_setup_failures_name_their_cause() {
        use std::os::unix::process::ExitStatusExt;
        let code = |c: i32| Some(std::process::ExitStatus::from_raw(c << 8));
        assert!(nfs_up_failure(code(3)).contains("droits du porteur"));
        assert!(nfs_up_failure(code(1)).contains("code 1 : échec"));
        assert!(!nfs_up_failure(code(1)).contains("droits"));
        assert!(nfs_up_failure(None).contains("délai"));
        // Tué par SIGTERM (statut brut 15).
        let killed = Some(std::process::ExitStatus::from_raw(15));
        assert!(nfs_up_failure(killed).contains("signal"));
    }

    #[test]
    fn navigation_values_are_rounded_like_the_others() {
        let mut w = window_t14();
        series_mut(&mut w, "uhd_big:prev")["p95"] = 80.999_999_999_970_9.into();
        let r = window_results(Some(&w), None, "PERF.STEP.02");
        assert_eq!(r[0].value, Some(81.0));
    }

    #[test]
    fn invalid_conditions_make_task14_criteria_missing() {
        let missing = |w: &serde_json::Value, req: &str, i: usize| {
            let r = &window_results(Some(w), None, req)[i];
            (r.value, r.verdict)
        };
        // Cache pas assez froid : plus de 1 % des pages encore résidentes.
        let mut w = window_t14();
        series_mut(&mut w, "uhd_big:open-cold")["residentPct"]["max"] = 1.5.into();
        assert_eq!(missing(&w, "PERF.OPEN.01", 0), (None, Verdict::Missing));
        // Index déjà complet au saut : rien n'est éprouvé.
        series_mut(&mut w, "uhd_big:jump-beyond-index")["tested"] = 0.into();
        assert_eq!(missing(&w, "PERF.OPEN.01", 1), (None, Verdict::Missing));
        // Trop peu de réponses pendant l'indexation ; trop peu d'annulations.
        series_mut(&mut w, "uhd_big:job-respond")["indexing"]["n"] = 5.into();
        assert_eq!(missing(&w, "PERF.JOB.01", 0), (None, Verdict::Missing));
        assert_eq!(missing(&w, "PERF.JOB.01", 1).1, Verdict::Passed);
        series_mut(&mut w, "uhd_big:job-cancel")["n"] = 4.into();
        assert_eq!(missing(&w, "PERF.JOB.01", 2), (None, Verdict::Missing));
        // Fichier hors NFS : rien n'est publié.
        series_mut(&mut w, "nfs:uhd_big")["onNfs"] = 0.into();
        assert_eq!(missing(&w, "PERF.NET.01", 0), (None, Verdict::Missing));
        assert_eq!(missing(&w, "PERF.NET.01", 1), (None, Verdict::Missing));
        // Moins de 5 millions de messages : ce n'est pas le rapport de l'exigence.
        series_mut(&mut w, "tr_flood_5m:report")["messages"] = 4_999_999.into();
        for i in 0..3 {
            assert_eq!(missing(&w, "RPT.SCALE.01", i), (None, Verdict::Missing));
        }
        // Hausse de mémoire prise sur un moteur qui a déjà ouvert un autre gros fichier : sous-estimée.
        let mut w = window_t14();
        series_mut(&mut w, "tr_flood_5m:report")
            .as_object_mut()
            .unwrap()
            .remove("freshInstance");
        assert_eq!(missing(&w, "RPT.SCALE.01", 2), (None, Verdict::Missing));
        assert_eq!(missing(&w, "RPT.SCALE.01", 0).1, Verdict::Passed);
        // Compteur de transferts : critère du décodage matériel, manquant en logiciel.
        let mut w = window_t14();
        w["uhdMode"] = "software".into();
        assert_eq!(missing(&w, "PERF.XFER.01", 1), (None, Verdict::Missing));
        assert_eq!(missing(&w, "PERF.XFER.01", 0).1, Verdict::Passed);
        // Seuils dépassés : échecs.
        let mut w = window_t14();
        series_mut(&mut w, "uhd_big:xfer-fit")["bytes"]["max"] = 4_000_000.into();
        series_mut(&mut w, "uhd_big:jump-beyond-index")["failures"] = 1.into();
        series_mut(&mut w, "nfs:truncate")["failures"] = 1.into();
        assert_eq!(missing(&w, "PERF.XFER.01", 0).1, Verdict::Failed);
        assert_eq!(missing(&w, "PERF.OPEN.01", 1).1, Verdict::Failed);
        assert_eq!(missing(&w, "PERF.NET.01", 2).1, Verdict::Failed);
    }

    /// Séries du banc OTT (`@ott`) aux valeurs tenues.
    fn window_ott() -> serde_json::Value {
        serde_json::json!({ "series": [
            { "name": "ott:open-tree", "variants": 5, "segmentsPerVariant": 1800,
              "treeMs": { "n": 5, "max": 640.0 }, "respond": { "n": 20, "p95": 18.0 } },
            { "name": "ott:seek-uncached", "n": 50, "p95": 420.0, "failures": 0,
              "uncachedTargets": 50 },
            { "name": "ott:step-cached", "n": 200, "p95": 30.0, "cachedTargets": 50 },
            { "name": "ott:seek-cached", "n": 100, "p95": 90.0, "cachedTargets": 50 },
        ]})
    }

    #[test]
    fn ott_series_become_results_against_thresholds() {
        let got = |w: &serde_json::Value, req: &str| -> Vec<(Option<f64>, Option<f64>, Verdict)> {
            window_results(Some(w), None, req)
                .into_iter()
                .map(|r| (r.value, r.threshold, r.verdict))
                .collect()
        };
        let w = window_ott();
        assert_eq!(
            got(&w, "PERF.OTT.OPEN.01"),
            [
                (Some(640.0), Some(2000.0), Verdict::Passed),
                (Some(18.0), None, Verdict::Published),
            ]
        );
        assert_eq!(
            got(&w, "PERF.OTT.SEEK.01"),
            [
                (Some(420.0), Some(1000.0), Verdict::Passed),
                (Some(0.0), Some(1.0), Verdict::Passed),
                (Some(30.0), Some(100.0), Verdict::Passed),
                (Some(90.0), Some(500.0), Verdict::Passed),
            ]
        );
        // Manifeste plus petit que celui du critère, sauts vers des segments déjà en cache, série
        // courte : critères manquants, jamais tenus.
        let mut small = window_ott();
        small["series"][0]["segmentsPerVariant"] = 100.into();
        small["series"][1]["uncachedTargets"] = 49.into();
        small["series"][2]["n"] = 199.into();
        assert!(
            got(&small, "PERF.OTT.OPEN.01")
                .iter()
                .all(|r| r.2 == Verdict::Missing)
        );
        let seek = got(&small, "PERF.OTT.SEEK.01");
        assert_eq!(seek[0].2, Verdict::Missing);
        assert_eq!(seek[1].2, Verdict::Missing);
        assert_eq!(seek[2].2, Verdict::Missing);
        assert_eq!(seek[3].2, Verdict::Passed);
        // Seuil dépassé : échec.
        let mut slow = window_ott();
        slow["series"][1]["p95"] = 1000.into();
        assert_eq!(got(&slow, "PERF.OTT.SEEK.01")[0].2, Verdict::Failed);
    }

    /// Sortie de `session_bench` (scénario de navigation) réduite aux champs lus.
    fn bench_run(
        first: f64,
        index: f64,
        jump: f64,
        next: f64,
        prev: (f64, f64),
        n: u64,
    ) -> serde_json::Value {
        serde_json::json!({
            "decode_mode": "Hardware",
            "progressive": { "first_frame_ms": first, "index_ms": index },
            "scenarios": [
                { "name": "jump", "n": 100, "p95_ms": jump, "max_ms": jump },
                { "name": "step_forward", "n": n, "p95_ms": next, "max_ms": next },
                { "name": "step_backward", "n": n, "p95_ms": prev.0, "max_ms": prev.1 },
            ],
        })
    }

    #[test]
    fn engine_bench_takes_medians_and_judges_mp4_criteria() {
        assert!(!needs_window("PERF.MP4.OPEN.01") && needs_engine("PERF.MP4.OPEN.01"));
        assert!(!needs_window("PERF.MP4.NAV.01") && needs_engine("PERF.MP4.NAV.01"));
        assert!(!needs_window("PERF.CONF.01") && needs_conf("PERF.CONF.01"));
        assert!(needs_window("PERF.SEEK.01") && !needs_engine("PERF.SEEK.01"));
        let mp4 = [
            bench_run(300.0, 60.0, 40.0, 5.0, (6.0, 30.0), 199),
            bench_run(500.0, 80.0, 60.0, 7.0, (8.0, 50.0), 200),
            bench_run(400.0, 70.0, 50.0, 6.0, (7.0, 40.0), 200),
        ];
        let ts = [
            bench_run(100.0, 20_000.0, 1.0, 1.0, (1.0, 1.0), 200),
            bench_run(100.0, 21_000.0, 1.0, 1.0, (1.0, 1.0), 200),
            bench_run(100.0, 19_000.0, 1.0, 1.0, (1.0, 1.0), 200),
        ];
        let cmaf = [
            bench_run(30.0, 40.0, 11.0, 0.5, (0.6, 12.0), 123),
            bench_run(31.0, 41.0, 12.0, 0.6, (0.7, 13.0), 123),
            bench_run(29.0, 39.0, 10.0, 0.4, (0.5, 11.0), 123),
        ];
        let engine = engine_series(&mp4, &ts, &cmaf, &[0.5, 0.7, 0.6]);
        let joined = join_series(None, Some(&engine)).unwrap();
        let open = window_results(Some(&joined), None, "PERF.MP4.OPEN.01");
        assert_eq!(open[0].value, Some(400.0));
        assert_eq!(open[0].verdict, Verdict::Passed);
        // Indexation : médiane de 60, 80 et 70 ms, sous le seuil absolu de 200 ms (option B).
        assert_eq!(open[1].value, Some(70.0));
        assert_eq!(open[1].verdict, Verdict::Passed);
        // Le rapport au TS reste dans la série, pour information seulement : 70 sur 20 000 ms.
        assert_eq!(engine["series"][0]["indexPctOfTs"], serde_json::json!(0.35));
        // Au-dessus de 200 ms : échec, quel que soit le temps du TS.
        let slow: Vec<_> = mp4
            .iter()
            .map(|r| {
                let mut r = r.clone();
                r["progressive"]["index_ms"] = serde_json::json!(250.0);
                r
            })
            .collect();
        let slow = engine_series(&slow, &ts, &cmaf, &[0.5, 0.7, 0.6]);
        let slow = join_series(None, Some(&slow)).unwrap();
        let open_slow = window_results(Some(&slow), None, "PERF.MP4.OPEN.01");
        assert_eq!(open_slow[1].value, Some(250.0));
        assert_eq!(open_slow[1].verdict, Verdict::Failed);
        // Le TS n'est plus un critère : une série de TS incomplète ne rend pas manquant le MP4.
        let ts_short = engine_series(&mp4, &ts[..1], &cmaf, &[0.5, 0.7, 0.6]);
        let ts_short = join_series(None, Some(&ts_short)).unwrap();
        assert!(
            window_results(Some(&ts_short), None, "PERF.MP4.OPEN.01")
                .iter()
                .all(|r| r.verdict == Verdict::Passed)
        );
        let nav = window_results(Some(&joined), None, "PERF.MP4.NAV.01");
        let values: Vec<Option<f64>> = nav.iter().map(|r| r.value).collect();
        assert_eq!(
            values,
            [
                Some(50.0),
                Some(6.0),
                Some(7.0),
                Some(40.0),
                Some(11.0),
                Some(0.5),
                Some(0.6),
                Some(12.0)
            ]
        );
        assert!(nav.iter().all(|r| r.verdict == Verdict::Passed));
        // Fenêtre lancée aussi : ses séries sont gardées, celles du moteur ajoutées.
        let w = serde_json::json!({ "uhdMode": "hardware", "series": [{ "name": "x" }] });
        let both = join_series(Some(&w), Some(&engine)).unwrap();
        assert_eq!(both["series"].as_array().unwrap().len(), 4);
        assert_eq!(both["uhdMode"], "hardware");
        // Exécutions manquantes : critères manquants (moins de trois exécutions).
        let short = engine_series(&mp4[..2], &ts[..2], &cmaf[..1], &[0.5]);
        let short = join_series(None, Some(&short)).unwrap();
        for req in ["PERF.MP4.OPEN.01", "PERF.MP4.NAV.01"] {
            assert!(
                window_results(Some(&short), None, req)
                    .iter()
                    .all(|r| r.verdict == Verdict::Missing),
                "{req}"
            );
        }
        assert_eq!(median(vec![3.0, 1.0, 2.0, 4.0]), Some(2.5));
        assert_eq!(median(Vec::new()), None);
    }

    #[test]
    fn measured_requirements_are_the_eighteen() {
        let reqs = measured_reqs(&crate::repo_root()).unwrap();
        assert_eq!(
            reqs.iter()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            [
                "PERF.OPEN.01",
                "PERF.SEEK.01",
                "PERF.STEP.01",
                "PERF.STEP.02",
                "PERF.XFER.01",
                "PERF.MEM.01",
                "PERF.NET.01",
                "PERF.JOB.01",
                "RPT.SCALE.01",
                // M8a, Tâche 20 : banc `@ott`.
                "PERF.OTT.OPEN.01",
                "PERF.OTT.SEEK.01",
                // M8d, Tâche 18 : bancs `@dash-open` et `@dash-nav`.
                "PERF.DASH.OPEN.01",
                "PERF.DASH.NAV.01",
                // M8b, Tâche 21 : banc du moteur (`session_bench`).
                "PERF.MP4.OPEN.01",
                "PERF.MP4.NAV.01",
                // M8e, Tâche 17 : `syntax_bench` et `session_bench`.
                "PERF.CONF.01",
                // M8f, Tâche 17 : `session_bench --timing` et `@timing`.
                "PERF.TIMING.01",
                // M8f-bis, Tâche 12 : `index_bench`.
                "PERF.LOST.01",
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn draft_measure_requirements_are_set_apart() {
        use crate::requirements::{Lot, Requirement};
        let req = |id: &str, levels: Vec<Level>, status: Status| Requirement {
            id: id.to_owned(),
            title: String::new(),
            description: String::new(),
            domain: "TRANS".to_owned(),
            lot: Lot::M8,
            acceptance: Vec::new(),
            levels,
            source: String::new(),
            status,
            file: std::path::PathBuf::new(),
            line: 0,
        };
        let reqs = [
            req("PERF.A", vec![Level::Measure], Status::Validated),
            req("PERF.B", vec![Level::Measure], Status::Draft),
            req("PERF.C", vec![Level::Measure], Status::Implemented),
            req("UNIT.D", vec![Level::Unit], Status::Draft),
        ];
        let (measured, drafts) = split_measured(&reqs);
        assert_eq!(measured, ["PERF.A", "PERF.C"]);
        assert_eq!(drafts, ["PERF.B"]);
    }
}
