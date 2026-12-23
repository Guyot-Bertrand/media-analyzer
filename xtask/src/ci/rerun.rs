//! `cargo xtask ci --rerun-failed` : relance seulement les tests en échec de la dernière passe et
//! met à jour leurs fichiers de résultats, pour que `cargo xtask trace` reste exact.
//!
//! - **Rust** : cas en échec du rapport `JUnit` de nextest (`target/nextest/ci/junit.xml`), relancés
//!   par un filtre exact `binary_id(=…) & test(=…)` sur leurs seuls paquets ; les nouveaux cas
//!   remplacent les anciens dans le rapport, compteurs des suites recalculés.
//! - **Vitest** (`target/ui/vitest.json`) : tests en échec relancés par leur fichier et leur nom
//!   complet (`-t`, ancré en fin) ; un fichier en échec sans test en échec (fichier qui ne se
//!   charge pas) est relancé entier. Les tests exécutés remplacent les anciens, les tests sautés
//!   par le filtre ne changent rien.
//! - **Playwright** (`target/ui/playwright-{mock,bridge}.json`) : tests en échec (ou non exécutés)
//!   relancés par `fichier:ligne` ; les nouveaux `specs` remplacent les anciens (même `id`).
//! - **Tauri** (`target/ui/tauri-e2e.json`) : `WebdriverIO` n'a pas de filtre par test fiable ; les
//!   fichiers `.e2e.ts` dont une session a échoué (`target/ui/tauri-e2e/results-*.json`) sont
//!   relancés entiers (`--spec`) ; les rapports des autres sessions sont gardés sous un nom
//!   `kept-<n>.json` qui ne croise jamais ceux de la relance, puis le tout est refusionné comme
//!   le fait `wdio.conf.ts`.
//!
//! La relance n'est permise que selon le témoin de passe (voir [`super::witness`]) : chaque
//! partie est allée au bout, ses seuls échecs sont des tests, et sa passe est sur l'historique de
//! `HEAD`. Elle suppose que la passe a construit ce qu'elle utilise (pont, application, `dist/`,
//! corpus). Toutes les relances sont faites même si l'une échoue ; une partie dont les fichiers
//! ne consignent plus d'échec est marquée verte dans le témoin, et la traçabilité est recalculée
//! quand les deux le sont.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::witness::{self, Part, State, Witness};

/// Cas `JUnit` désigné par sa classe (`binary_id` de nextest) et son nom.
pub(super) type Case = (String, String);

fn attr(e: &BytesStart<'_>, key: &str) -> String {
    e.attributes()
        .filter_map(Result::ok)
        .find(|a| a.key.as_ref() == key)
        .and_then(|a| {
            a.normalized_value(quick_xml::XmlVersion::default())
                .ok()
                .map(std::borrow::Cow::into_owned)
        })
        .unwrap_or_default()
}

/// Élément `testcase` : classe, nom, plage d'octets dans le texte, en échec (`failure` ou
/// `error`).
struct Span {
    case: Case,
    range: Range<usize>,
    failed: bool,
}

fn testcases(text: &str) -> anyhow::Result<Vec<Span>> {
    let mut r = Reader::from_str(text);
    let mut out = Vec::new();
    let mut open: Option<(Case, usize, bool)> = None;
    loop {
        let before = usize::try_from(r.buffer_position())?;
        match r.read_event()? {
            Event::Start(e) if e.name().as_ref() == "testcase" => {
                open = Some(((attr(&e, "classname"), attr(&e, "name")), before, false));
            }
            Event::Empty(e) if e.name().as_ref() == "testcase" => out.push(Span {
                case: (attr(&e, "classname"), attr(&e, "name")),
                range: before..usize::try_from(r.buffer_position())?,
                failed: false,
            }),
            Event::Start(e) | Event::Empty(e)
                if matches!(e.name().as_ref(), "failure" | "error") =>
            {
                if let Some(o) = open.as_mut() {
                    o.2 = true;
                }
            }
            Event::End(e) if e.name().as_ref() == "testcase" => {
                if let Some((case, start, failed)) = open.take() {
                    out.push(Span {
                        case,
                        range: start..usize::try_from(r.buffer_position())?,
                        failed,
                    });
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// Cas en échec (`failure` ou `error`) d'un rapport `JUnit`, dans l'ordre du rapport.
pub(super) fn junit_failed(text: &str) -> anyhow::Result<Vec<Case>> {
    Ok(testcases(text)?
        .into_iter()
        .filter(|s| s.failed)
        .map(|s| s.case)
        .collect())
}

/// Filtre nextest qui désigne exactement `cases`.
pub(super) fn nextest_filter(cases: &[Case]) -> String {
    cases
        .iter()
        .map(|(class, name)| format!("(binary_id(={class}) & test(={name}))"))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Paquets des cas (1er segment du `binary_id`), triés, sans doublon.
pub(super) fn nextest_packages(cases: &[Case]) -> Vec<String> {
    cases
        .iter()
        .map(|(class, _)| class.split("::").next().unwrap_or(class).to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Remplace `key="…"` dans la balise ouvrante `tag` (ajouté s'il manque).
fn set_attr(tag: &str, key: &str, value: usize) -> String {
    let needle = format!(" {key}=\"");
    if let Some(at) = tag.find(&needle) {
        let start = at + needle.len();
        if let Some(len) = tag[start..].find('"') {
            return format!("{}{value}{}", &tag[..start], &tag[start + len..]);
        }
    }
    let end = tag.rfind('>').unwrap_or(tag.len());
    let end = if tag[..end].ends_with('/') {
        end - 1
    } else {
        end
    };
    format!("{} {key}=\"{value}\"{}", &tag[..end], &tag[end..])
}

/// Compteurs `tests`, `failures`, `errors` et `skipped` des suites et de la racine, recalculés
/// d'après leurs `testcase`.
fn recount_junit(text: &str) -> anyhow::Result<String> {
    #[derive(Default, Clone, Copy)]
    struct Counts {
        tests: usize,
        failures: usize,
        errors: usize,
        skipped: usize,
    }
    let mut r = Reader::from_str(text);
    // Balises ouvrantes à réécrire : plage et compteurs (`None` : la racine, totalisée à la fin).
    let mut tags: Vec<(Range<usize>, Option<Counts>)> = Vec::new();
    let mut suite: Option<usize> = None;
    let mut total = Counts::default();
    let mut case: Option<(bool, bool, bool)> = None;
    loop {
        let before = usize::try_from(r.buffer_position())?;
        let ev = r.read_event()?;
        let after = usize::try_from(r.buffer_position())?;
        match ev {
            Event::Start(e) if e.name().as_ref() == "testsuites" => {
                tags.push((before..after, None));
            }
            Event::Start(e) if e.name().as_ref() == "testsuite" => {
                suite = Some(tags.len());
                tags.push((before..after, Some(Counts::default())));
            }
            Event::Start(e) if e.name().as_ref() == "testcase" => {
                case = Some((false, false, false));
            }
            Event::Empty(e) if e.name().as_ref() == "testcase" => {
                total.tests += 1;
                if let Some(Some(c)) = suite.and_then(|i| tags.get_mut(i)).map(|t| t.1.as_mut()) {
                    c.tests += 1;
                }
            }
            Event::Start(e) | Event::Empty(e) if case.is_some() => {
                if let Some(c) = case.as_mut() {
                    match e.name().as_ref() {
                        "failure" => c.0 = true,
                        "error" => c.1 = true,
                        "skipped" => c.2 = true,
                        _ => {}
                    }
                }
            }
            Event::End(e) if e.name().as_ref() == "testcase" => {
                if let Some((f, err, s)) = case.take() {
                    let add = |c: &mut Counts| {
                        c.tests += 1;
                        c.failures += usize::from(f);
                        c.errors += usize::from(err);
                        c.skipped += usize::from(s);
                    };
                    add(&mut total);
                    if let Some(Some(c)) = suite.and_then(|i| tags.get_mut(i)).map(|t| t.1.as_mut())
                    {
                        add(c);
                    }
                }
            }
            Event::End(e) if e.name().as_ref() == "testsuite" => suite = None,
            Event::Eof => break,
            _ => {}
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, counts) in tags {
        let c = counts.unwrap_or(total);
        let mut tag = text[range.clone()].to_owned();
        for (key, v) in [
            ("tests", c.tests),
            ("failures", c.failures),
            ("errors", c.errors),
            ("skipped", c.skipped),
        ] {
            tag = set_attr(&tag, key, v);
        }
        out.push_str(&text[at..range.start]);
        out.push_str(&tag);
        at = range.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// Rapport `old` dont les cas présents dans `new` (relance) sont remplacés par leur nouvelle
/// version ; compteurs recalculés.
pub(super) fn merge_junit(old: &str, new: &str) -> anyhow::Result<String> {
    let fresh: HashMap<Case, &str> = testcases(new)?
        .into_iter()
        .map(|s| (s.case, &new[s.range]))
        .collect();
    let mut out = String::with_capacity(old.len());
    let mut at = 0;
    for s in testcases(old)? {
        if let Some(text) = fresh.get(&s.case) {
            out.push_str(&old[at..s.range.start]);
            out.push_str(text);
            at = s.range.end;
        }
    }
    out.push_str(&old[at..]);
    recount_junit(&out)
}

/// Statuts Vitest d'un test non exécuté (sauté par le filtre, ou marqué).
fn vitest_not_run(status: &str) -> bool {
    matches!(status, "skipped" | "pending" | "todo" | "disabled")
}

/// Tests Vitest à relancer : `(fichier, nom complet)` des tests en échec, et fichiers en échec
/// sans test en échec (à relancer entiers).
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct VitestFailed {
    pub(super) tests: Vec<(String, String)>,
    pub(super) files: Vec<String>,
}

pub(super) fn vitest_failed(v: &Value) -> VitestFailed {
    let mut out = VitestFailed::default();
    for file in v["testResults"].as_array().into_iter().flatten() {
        let name = file["name"].as_str().unwrap_or_default().to_owned();
        let mut any = false;
        for a in file["assertionResults"].as_array().into_iter().flatten() {
            let status = a["status"].as_str().unwrap_or_default();
            if status != "passed" && !vitest_not_run(status) {
                any = true;
                out.tests.push((name.clone(), vitest_filter_name(a)));
            }
        }
        if !any && file["status"].as_str() == Some("failed") {
            out.files.push(name);
        }
    }
    out
}

/// Nom qu'attend le `-t` de Vitest : les titres des `describe` puis celui du test, joints par
/// « > » (Vitest 5). Le `fullName` du rapport JSON les joint par une espace : un `-t` construit sur
/// lui ne retient aucun test placé dans un `describe`.
fn vitest_filter_name(a: &Value) -> String {
    let ancestors: Vec<&str> = a["ancestorTitles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if ancestors.is_empty() {
        return a["fullName"].as_str().unwrap_or_default().to_owned();
    }
    let mut parts = ancestors;
    parts.push(a["title"].as_str().unwrap_or_default());
    parts.join(" > ")
}

/// Motif `-t` de Vitest qui désigne les noms complets `names` (expression régulière, chaque nom
/// échappé et ancré en fin).
pub(super) fn vitest_pattern(names: &[String]) -> String {
    names
        .iter()
        .map(|n| {
            let mut s = String::with_capacity(n.len() + 1);
            for c in n.chars() {
                if "\\^$.|?*+()[]{}/".contains(c) {
                    s.push('\\');
                }
                s.push(c);
            }
            s.push('$');
            s
        })
        .collect::<Vec<_>>()
        .join("|")
}

/// Rapport Vitest `old` dont les tests exécutés par la relance `new` sont remplacés ; état des
/// fichiers et compteurs de tests recalculés.
pub(super) fn merge_vitest(mut old: Value, new: &Value) -> Value {
    let Some(files) = old["testResults"].as_array_mut() else {
        return new.clone();
    };
    for nf in new["testResults"].as_array().into_iter().flatten() {
        let name = nf["name"].as_str().unwrap_or_default();
        let Some(of) = files.iter_mut().find(|f| f["name"].as_str() == Some(name)) else {
            files.push(nf.clone());
            continue;
        };
        let fresh: Vec<&Value> = nf["assertionResults"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| !vitest_not_run(a["status"].as_str().unwrap_or_default()))
            .collect();
        if let Some(asserts) = of["assertionResults"].as_array_mut() {
            for a in fresh {
                match asserts.iter_mut().find(|o| o["fullName"] == a["fullName"]) {
                    Some(o) => *o = a.clone(),
                    None => asserts.push(a.clone()),
                }
            }
        } else {
            of["assertionResults"] = nf["assertionResults"].clone();
        }
        let failed = of["assertionResults"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| a["status"].as_str() == Some("failed"))
            || (nf["status"].as_str() == Some("failed")
                && nf["assertionResults"].as_array().is_none_or(Vec::is_empty));
        of["status"] = json!(if failed { "failed" } else { "passed" });
        of["message"] = if failed {
            nf["message"].clone()
        } else {
            json!("")
        };
    }
    let all: Vec<String> = files
        .iter()
        .flat_map(|f| f["assertionResults"].as_array().into_iter().flatten())
        .map(|a| a["status"].as_str().unwrap_or_default().to_owned())
        .collect();
    let count = |s: &[&str]| all.iter().filter(|a| s.contains(&a.as_str())).count();
    let failed_files = files
        .iter()
        .filter(|f| f["status"].as_str() == Some("failed"))
        .count();
    old["numTotalTests"] = json!(all.len());
    old["numPassedTests"] = json!(count(&["passed"]));
    old["numFailedTests"] = json!(count(&["failed"]));
    old["numPendingTests"] = json!(count(&["skipped", "pending", "disabled"]));
    old["numTodoTests"] = json!(count(&["todo"]));
    old["success"] = json!(count(&["failed"]) == 0 && failed_files == 0);
    old
}

/// Résultat d'un `spec` Playwright, comme la traçabilité le lit : `true` s'il est passé ou sauté.
fn playwright_spec_ok(spec: &Value) -> bool {
    let statuses: Vec<&str> = spec["tests"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|t| t["results"].as_array().into_iter().flatten())
        .filter_map(|r| r["status"].as_str())
        .collect();
    !statuses.is_empty()
        && ((spec["ok"].as_bool() == Some(true) && statuses.contains(&"passed"))
            || statuses.iter().all(|s| *s == "skipped"))
}

fn playwright_walk<'a>(suite: &'a Value, out: &mut Vec<&'a Value>) {
    out.extend(suite["specs"].as_array().into_iter().flatten());
    for sub in suite["suites"].as_array().into_iter().flatten() {
        playwright_walk(sub, out);
    }
}

fn playwright_specs(v: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    for s in v["suites"].as_array().into_iter().flatten() {
        playwright_walk(s, &mut out);
    }
    out
}

/// Tests Playwright à relancer (en échec ou non exécutés), en `fichier:ligne` relatifs au dossier
/// racine de la configuration, sans doublon, dans l'ordre du rapport.
pub(super) fn playwright_failed(v: &Value) -> Vec<String> {
    let mut seen = BTreeSet::new();
    playwright_specs(v)
        .into_iter()
        .filter(|s| !playwright_spec_ok(s))
        .map(|s| {
            format!(
                "{}:{}",
                s["file"].as_str().unwrap_or_default(),
                s["line"].as_u64().unwrap_or(0)
            )
        })
        .filter(|l| seen.insert(l.clone()))
        .collect()
}

fn playwright_replace(suite: &mut Value, fresh: &HashMap<String, Value>) {
    if let Some(specs) = suite["specs"].as_array_mut() {
        for s in specs {
            if let Some(n) = s["id"].as_str().and_then(|id| fresh.get(id)) {
                *s = n.clone();
            }
        }
    }
    if let Some(subs) = suite["suites"].as_array_mut() {
        for sub in subs {
            playwright_replace(sub, fresh);
        }
    }
}

/// Rapport Playwright `old` dont les `specs` relancés (`new`, même `id`) sont remplacés ;
/// compteurs `stats` recalculés, erreurs globales prises de la relance.
pub(super) fn merge_playwright(mut old: Value, new: &Value) -> Value {
    let fresh: HashMap<String, Value> = playwright_specs(new)
        .into_iter()
        .filter_map(|s| Some((s["id"].as_str()?.to_owned(), s.clone())))
        .collect();
    if let Some(suites) = old["suites"].as_array_mut() {
        for s in suites {
            playwright_replace(s, &fresh);
        }
    }
    let statuses: Vec<String> = playwright_specs(&old)
        .into_iter()
        .flat_map(|s| s["tests"].as_array().into_iter().flatten())
        .map(|t| t["status"].as_str().unwrap_or_default().to_owned())
        .collect();
    for key in ["expected", "unexpected", "skipped", "flaky"] {
        old["stats"][key] = json!(statuses.iter().filter(|s| *s == key).count());
    }
    old["errors"] = new["errors"].clone();
    old
}

/// Vrai si une session `WebdriverIO` (rapport `results-*.json`) a un test qui n'est ni passé ni
/// sauté, ou un crochet en échec.
pub(super) fn wdio_runner_failed(v: &Value) -> bool {
    v["state"]["failed"].as_u64().unwrap_or(0) > 0
        || v["suites"].as_array().into_iter().flatten().any(|s| {
            s["tests"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|t| !matches!(t["state"].as_str(), Some("passed" | "skipped" | "pending")))
                || s["hooks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|h| h["state"].as_str() == Some("failed"))
        })
}

/// Fichiers de test d'une session `WebdriverIO` (chemins, sans `file://`).
pub(super) fn wdio_runner_specs(v: &Value) -> Vec<String> {
    v["specs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.strip_prefix("file://").unwrap_or(s).to_owned())
        .collect()
}

/// Fusion des rapports de sessions, comme `mergeResults` de `app/tests/tauri/wdio.conf.ts`.
pub(super) fn merge_wdio(runners: &[Value]) -> Value {
    let mut state = [("passed", 0u64), ("failed", 0), ("skipped", 0)];
    for r in runners {
        for (k, n) in &mut state {
            *n += r["state"][*k].as_u64().unwrap_or(0);
        }
    }
    json!({
        "framework": "webdriverio",
        "suites": runners
            .iter()
            .flat_map(|r| r["suites"].as_array().cloned().unwrap_or_default())
            .collect::<Vec<_>>(),
        "state": {
            "passed": state[0].1,
            "failed": state[1].1,
            "skipped": state[2].1,
        },
    })
}

/// Fichier de résultats relu, relance faite par `rerun`, puis réécrit fusionné par `merge`. Le
/// fichier d'origine est gardé en mémoire : la relance l'écrase avec ses seuls tests.
fn rerun_merge(
    path: &Path,
    rerun: impl FnOnce() -> bool,
    merge: impl FnOnce(&str, &str) -> anyhow::Result<String>,
) -> anyhow::Result<bool> {
    let old = std::fs::read_to_string(path)?;
    let ok = rerun();
    let new = std::fs::read_to_string(path).unwrap_or_default();
    let merged = if new.trim().is_empty() {
        old
    } else {
        merge(&old, &new)?
    };
    std::fs::write(path, merged)?;
    Ok(ok)
}

fn json_merge(
    f: impl Fn(Value, &Value) -> Value,
) -> impl FnOnce(&str, &str) -> anyhow::Result<String> {
    move |old, new| {
        let old: Value = serde_json::from_str(old)?;
        let new: Value = serde_json::from_str(new)?;
        Ok(serde_json::to_string_pretty(&f(old, &new))?)
    }
}

/// Tests Rust en échec du rapport de la dernière passe, relancés (voir le module).
fn rerun_rust(root: &Path, ran: &mut bool) -> anyhow::Result<bool> {
    let junit = root.join(super::CI_JUNIT);
    let Ok(text) = std::fs::read_to_string(&junit) else {
        println!(
            "==> Rust : pas de rapport {} : rien à relancer",
            super::CI_JUNIT
        );
        return Ok(true);
    };
    let failed = junit_failed(&text)?;
    if failed.is_empty() {
        println!("==> Rust : aucun test en échec");
        return Ok(true);
    }
    *ran = true;
    println!("==> Rust : {} test(s) en échec à relancer", failed.len());
    for (class, name) in &failed {
        println!("    relance : {class} {name}");
    }
    let m = super::machine()?;
    let filter = nextest_filter(&failed);
    let mut packages = nextest_packages(&failed);
    // `--features ma-ffmpeg/ffmpegN` n'est accepté que si `ma-ffmpeg` est sélectionné.
    if !packages.iter().any(|p| p == "ma-ffmpeg") {
        packages.push("ma-ffmpeg".to_owned());
    }
    let mut args: Vec<String> = vec!["nextest".into(), "run".into()];
    for p in &packages {
        args.extend(["-p".into(), p.clone()]);
    }
    args.extend([
        "--features".into(),
        m.features.clone(),
        "--profile".into(),
        "ci".into(),
        "-E".into(),
        filter,
    ]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let work = super::work_dir(root)?;
    let env = super::test_env(&m.env, &work);
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    rerun_merge(
        &junit,
        || super::step("tests (relance des échecs)", &cargo, &args, root, &env).unwrap_or(false),
        merge_junit,
    )
}

fn ui_step(root: &Path, name: &str) -> anyhow::Result<crate::ui::UiStep> {
    let corpus = crate::corpus::corpus_dir(None);
    crate::ui::ci_steps(root, &corpus)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| anyhow::anyhow!("étape de l'interface inconnue : {name}"))
}

/// Chemin `p` relatif à `base` s'il y est.
fn relative(p: &str, base: &Path) -> String {
    Path::new(p)
        .strip_prefix(base)
        .map_or_else(|_| p.to_owned(), |r| r.to_string_lossy().into_owned())
}

fn rerun_vitest(root: &Path, ran: &mut bool) -> anyhow::Result<bool> {
    let path = root.join(crate::ui::VITEST_JSON);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("==> Vitest : pas de résultats : rien à relancer");
        return Ok(true);
    };
    let failed = vitest_failed(&serde_json::from_str(&text)?);
    if failed == VitestFailed::default() {
        println!("==> Vitest : aucun test en échec");
        return Ok(true);
    }
    *ran = true;
    let step = ui_step(root, "vitest")?;
    let app = root.join("app");
    let mut ok = true;
    if !failed.tests.is_empty() {
        let files: BTreeSet<String> = failed
            .tests
            .iter()
            .map(|(f, _)| relative(f, &app))
            .collect();
        let names: Vec<String> = failed.tests.iter().map(|(_, n)| n.clone()).collect();
        let pattern = vitest_pattern(&names);
        let mut extra: Vec<&str> = vec!["--"];
        extra.extend(files.iter().map(String::as_str));
        extra.extend(["-t", &pattern]);
        ok &= rerun_merge(
            &path,
            || crate::ui::run_step(&step, &extra),
            json_merge(merge_vitest),
        )?;
    }
    if !failed.files.is_empty() {
        let files: Vec<String> = failed.files.iter().map(|f| relative(f, &app)).collect();
        let mut extra: Vec<&str> = vec!["--"];
        extra.extend(files.iter().map(String::as_str));
        ok &= rerun_merge(
            &path,
            || crate::ui::run_step(&step, &extra),
            json_merge(merge_vitest),
        )?;
    }
    Ok(ok)
}

fn rerun_playwright(
    root: &Path,
    step_name: &str,
    file: &str,
    ran: &mut bool,
) -> anyhow::Result<bool> {
    let path = root.join(file);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("==> {step_name} : pas de résultats : rien à relancer");
        return Ok(true);
    };
    let failed = playwright_failed(&serde_json::from_str(&text)?);
    if failed.is_empty() {
        println!("==> {step_name} : aucun test en échec");
        return Ok(true);
    }
    *ran = true;
    let step = ui_step(root, step_name)?;
    let mut extra: Vec<&str> = vec!["--"];
    extra.extend(failed.iter().map(String::as_str));
    rerun_merge(
        &path,
        || crate::ui::run_step(&step, &extra),
        json_merge(merge_playwright),
    )
}

/// Rapports des sessions `WebdriverIO` : nom du fichier et contenu, triés par nom.
fn wdio_runners(dir: &Path) -> anyhow::Result<Vec<(String, Value)>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let p = e?.path();
        if p.extension().is_some_and(|x| x == "json") {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            out.push((name, serde_json::from_str(&std::fs::read_to_string(&p)?)?));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

fn rerun_tauri(root: &Path, ran: &mut bool) -> anyhow::Result<bool> {
    let step = ui_step(root, "bout en bout Tauri")?;
    rerun_tauri_with(root, ran, &|specs| {
        let mut extra: Vec<&str> = vec!["--"];
        for s in specs {
            extra.extend(["--spec", s.as_str()]);
        }
        crate::ui::run_step(&step, &extra)
    })
}

/// Cœur de [`rerun_tauri`], la relance des fichiers `.e2e.ts` (`exec`) injectée (tests).
fn rerun_tauri_with(
    root: &Path,
    ran: &mut bool,
    exec: &dyn Fn(&[String]) -> bool,
) -> anyhow::Result<bool> {
    let dir = root.join(crate::ui::TAURI_E2E_DIR);
    let Ok(runners) = wdio_runners(&dir) else {
        println!("==> bout en bout Tauri : pas de résultats : rien à relancer");
        return Ok(true);
    };
    let (failed, kept): (Vec<_>, Vec<_>) = runners
        .into_iter()
        .partition(|(_, v)| wdio_runner_failed(v));
    if failed.is_empty() {
        println!("==> bout en bout Tauri : aucun test en échec");
        return Ok(true);
    }
    *ran = true;
    let specs: Vec<String> = failed
        .iter()
        .flat_map(|(_, v)| wdio_runner_specs(v))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    println!(
        "==> bout en bout Tauri : relance de {} fichier(s)",
        specs.len()
    );
    for s in &specs {
        println!("    relance : {s}");
    }
    // Les rapports d'avant la relance sont gardés en mémoire et retirés du dossier : après la
    // relance, il ne contient que les siens (`wdio.conf.ts` le vide aussi à son démarrage).
    for (name, _) in failed.iter().chain(&kept) {
        std::fs::remove_file(dir.join(name))?;
    }
    let ok = exec(&specs);
    std::fs::create_dir_all(&dir)?;
    let fresh: BTreeSet<String> = wdio_runners(&dir)?
        .iter()
        .flat_map(|(_, v)| wdio_runner_specs(v))
        .collect();
    // Rapports gardés : sessions vertes, et sessions en échec que la relance n'a pas rejouées
    // (arrêtée avant elles), qui restent rouges. Noms `kept-<n>` : jamais ceux de la relance.
    let stale = failed
        .iter()
        .filter(|(_, v)| wdio_runner_specs(v).iter().any(|s| !fresh.contains(s)));
    for (n, (_, v)) in kept.iter().chain(stale).enumerate() {
        std::fs::write(
            dir.join(format!("kept-{n}.json")),
            serde_json::to_string_pretty(v)?,
        )?;
    }
    let all: Vec<Value> = wdio_runners(&dir)?.into_iter().map(|(_, v)| v).collect();
    std::fs::write(
        root.join(crate::ui::TAURI_E2E_JSON),
        serde_json::to_string_pretty(&merge_wdio(&all))?,
    )?;
    Ok(ok)
}

/// Vrai si le fichier de résultats de l'étape de tests `step` consigne des tests en échec : ses
/// échecs sont alors relançables, et l'étape n'arrête pas la passe.
pub(crate) fn failures_recorded(root: &Path, step: &str) -> bool {
    let json = |f: &str| -> Option<Value> {
        serde_json::from_str(&std::fs::read_to_string(root.join(f)).ok()?).ok()
    };
    match step {
        "tests + couverture" => std::fs::read_to_string(root.join(super::CI_JUNIT))
            .ok()
            .and_then(|t| junit_failed(&t).ok())
            .is_some_and(|f| !f.is_empty()),
        "vitest" => json(crate::ui::VITEST_JSON)
            .is_some_and(|v| vitest_failed(&v) != VitestFailed::default()),
        "playwright mock" => {
            json(crate::ui::PLAYWRIGHT_MOCK_JSON).is_some_and(|v| !playwright_failed(&v).is_empty())
        }
        "playwright bridge" => json(crate::ui::PLAYWRIGHT_BRIDGE_JSON)
            .is_some_and(|v| !playwright_failed(&v).is_empty()),
        "bout en bout Tauri" => wdio_runners(&root.join(crate::ui::TAURI_E2E_DIR))
            .is_ok_and(|r| r.iter().any(|(_, v)| wdio_runner_failed(v))),
        _ => false,
    }
}

/// Fichiers de résultats de l'interface présents (ceux de la dernière passe), avec leur niveau.
pub(super) fn existing_ui_results(root: &Path) -> Vec<(crate::requirements::Level, PathBuf)> {
    crate::ui::produced_results(root, true, true)
        .into_iter()
        .filter(|(_, p)| p.exists())
        .collect()
}

/// Relance des étapes de tests de l'interface ; rend aussi les étapes encore en échec.
fn rerun_ui(root: &Path, ran: &mut bool) -> anyhow::Result<(bool, Vec<String>)> {
    let mut ok = rerun_vitest(root, ran)?;
    ok &= rerun_playwright(
        root,
        "playwright mock",
        crate::ui::PLAYWRIGHT_MOCK_JSON,
        ran,
    )?;
    ok &= rerun_playwright(
        root,
        "playwright bridge",
        crate::ui::PLAYWRIGHT_BRIDGE_JSON,
        ran,
    )?;
    ok &= rerun_tauri(root, ran)?;
    let still = crate::ui::UI_TEST_STEPS
        .iter()
        .filter(|s| failures_recorded(root, s))
        .map(|s| (*s).to_owned())
        .collect();
    Ok((ok, still))
}

/// `cargo xtask ci --rerun-failed` (voir le module) : refusée selon le témoin de passe ; sinon
/// les tests en échec sont relancés, puis la traçabilité recalculée quand les deux parties sont
/// vertes.
pub fn run(root: &Path) -> anyhow::Result<bool> {
    let head = witness::head(root)?;
    let w = Witness::load(root)?;
    if let Some(msg) = witness::rerun_refusal(w.as_ref(), &head, &|c| witness::is_ancestor(root, c))
    {
        eprintln!("relance refusée : {msg}");
        return Ok(false);
    }
    let Some(mut w) = w else {
        unreachable!("témoin absent : relance refusée plus haut")
    };
    let commits: BTreeSet<String> = [Part::Rust, Part::Ui]
        .iter()
        .filter_map(|p| w.part(*p).map(|r| r.commit.clone()))
        .collect();
    let changed: Vec<String> = commits
        .iter()
        .flat_map(|c| witness::changed_since(root, c))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let list_changed = || {
        println!(
            "    {} fichier(s) changé(s) depuis la passe ({}) :",
            changed.len(),
            commits
                .iter()
                .map(|c| c.get(..12).unwrap_or(c))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for f in &changed {
            println!("      {f}");
        }
    };
    if !witness::has_failed_tests(&w) {
        println!("==> rien à relancer : aucune partie n'a de test en échec dans la dernière passe");
        if witness::idle_rerun_ok(&w, &head, &changed) {
            return Ok(true);
        }
        eprintln!(
            "aucun test n'a tourné sur le code courant (HEAD ou arbre changés depuis la passe) : \
             lancer `cargo xtask ci`"
        );
        if !changed.is_empty() {
            list_changed();
        }
        return Ok(false);
    }
    // Une matrice d'avant la relance ne doit pas rester affichée si elle échoue.
    super::clear_trace(root)?;
    let failed =
        |w: &Witness, p| matches!(w.part(p).map(|r| &r.state), Some(State::TestsFailed { .. }));
    let rerun_green = State::RerunPassed { head: head.clone() };
    let mut ran = false;
    let mut ok = true;
    if failed(&w, Part::Rust) {
        ok &= rerun_rust(root, &mut ran)?;
        if !failures_recorded(root, "tests + couverture") {
            w.set_state(root, Part::Rust, rerun_green.clone())?;
        }
    }
    if failed(&w, Part::Ui) {
        let (ui_ok, still) = rerun_ui(root, &mut ran)?;
        ok &= ui_ok;
        let state = if still.is_empty() {
            rerun_green.clone()
        } else {
            State::TestsFailed { steps: still }
        };
        w.set_state(root, Part::Ui, state)?;
    }
    if failed(&w, Part::Rust) || failed(&w, Part::Ui) {
        eprintln!("tests encore en échec : traçabilité non recalculée");
        return Ok(false);
    }
    let trace = super::trace_args(root, &existing_ui_results(root), false);
    let trace: Vec<&str> = trace.iter().map(String::as_str).collect();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let traced = super::step("traçabilité", &cargo, &trace, root, &[])?;
    println!(
        "==> relance verte ≠ passe verte : seuls les tests en échec de la passe ont tourné ; \
         `cargo xtask ci` reste dû avant une fusion"
    );
    if !changed.is_empty() {
        list_changed();
    }
    Ok(traced && ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::requirements::Level;
    use crate::results::{Outcome, load_results};

    const OLD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="3" skipped="0" failures="2" errors="0" uuid="u">
    <testsuite name="ma-a" tests="2" skipped="0" errors="0" failures="1">
        <testcase name="tests::ok" classname="ma-a" time="0.1"/>
        <testcase name="tests::bad" classname="ma-a" time="0.2">
            <failure type="test failure">assertion failed</failure>
            <system-out>sortie</system-out>
        </testcase>
    </testsuite>
    <testsuite name="xtask::bin/xtask" tests="1" skipped="0" errors="0" failures="1">
        <testcase name="ci::tests::flaky" classname="xtask::bin/xtask" time="1.0">
            <failure type="test failure">délai</failure>
        </testcase>
    </testsuite>
</testsuites>
"#;

    const NEW: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="2" skipped="0" failures="1" errors="0" uuid="v">
    <testsuite name="ma-a" tests="1" skipped="0" errors="0" failures="0">
        <testcase name="tests::bad" classname="ma-a" time="0.3"/>
    </testsuite>
    <testsuite name="xtask::bin/xtask" tests="1" skipped="0" errors="0" failures="1">
        <testcase name="ci::tests::flaky" classname="xtask::bin/xtask" time="2.0">
            <failure type="test failure">encore</failure>
        </testcase>
    </testsuite>
</testsuites>
"#;

    /// Dossier temporaire propre au test, supprimé au `Drop`.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let dir =
                std::env::temp_dir().join(format!("xtask-rerun-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Tmp(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn case(c: &str, n: &str) -> Case {
        (c.to_owned(), n.to_owned())
    }

    #[test]
    fn failed_junit_cases_become_an_exact_nextest_filter() {
        let failed = junit_failed(OLD).unwrap();
        assert_eq!(
            failed,
            [
                case("ma-a", "tests::bad"),
                case("xtask::bin/xtask", "ci::tests::flaky")
            ]
        );
        assert_eq!(
            nextest_filter(&failed),
            "(binary_id(=ma-a) & test(=tests::bad)) | (binary_id(=xtask::bin/xtask) & test(=ci::tests::flaky))"
        );
        assert_eq!(nextest_packages(&failed), ["ma-a", "xtask"]);
        assert_eq!(junit_failed(NEW).unwrap().len(), 1);
    }

    /// Le rapport fusionné garde les cas non relancés, prend la nouvelle version des autres, et
    /// ses compteurs suivent ; la traçabilité le lit comme tel.
    #[test]
    fn merged_junit_replaces_rerun_cases_and_recounts() {
        let merged = merge_junit(OLD, NEW).unwrap();
        assert!(merged.contains(r#"<testcase name="tests::ok" classname="ma-a" time="0.1"/>"#));
        assert!(merged.contains(r#"<testcase name="tests::bad" classname="ma-a" time="0.3"/>"#));
        assert!(!merged.contains("assertion failed"));
        assert!(merged.contains("encore") && !merged.contains("délai"));
        assert!(merged.contains(r#"<testsuites name="nextest-run" tests="3" skipped="0" failures="1" errors="0" uuid="u">"#), "{merged}");
        assert!(
            merged.contains(
                r#"<testsuite name="ma-a" tests="2" skipped="0" errors="0" failures="0">"#
            ),
            "{merged}"
        );
        assert!(merged.contains(
            r#"<testsuite name="xtask::bin/xtask" tests="1" skipped="0" errors="0" failures="1">"#
        ));
        let dir = Tmp::new("junit");
        let p = dir.path().join("junit.xml");
        std::fs::write(&p, &merged).unwrap();
        let r = load_results(&[(Level::Unit, p)]).unwrap();
        assert_eq!(
            r[&(Level::Unit, "ma-a::tests::bad".to_owned())],
            Outcome::Passed
        );
        assert_eq!(
            r[&(Level::Unit, "ma-a::tests::ok".to_owned())],
            Outcome::Passed
        );
        assert_eq!(
            r[&(Level::Unit, "xtask::bin/xtask::ci::tests::flaky".to_owned())],
            Outcome::Failed
        );
        assert_eq!(set_attr("<a x=\"1\"/>", "y", 2), "<a x=\"1\" y=\"2\"/>");
        assert_eq!(set_attr("<a x=\"1\">", "x", 3), "<a x=\"3\">");
    }

    fn vitest_old() -> Value {
        json!({"numTotalTests": 4, "success": false, "testResults": [
            {"name": "/r/app/src/A.test.tsx", "status": "failed", "message": "", "assertionResults": [
                {"fullName": "A ok", "title": "ok", "status": "passed"},
                {"fullName": "A (focus) $1", "title": "(focus) $1", "status": "failed"},
                {"fullName": "A plus tard", "title": "plus tard", "status": "pending"}]},
            {"name": "/r/app/src/B.test.tsx", "status": "failed", "message": "échec du chargement", "assertionResults": []},
            {"name": "/r/app/src/C.test.tsx", "status": "passed", "assertionResults": [
                {"fullName": "C ok", "title": "c ok", "status": "passed"}]}]})
    }

    #[test]
    fn vitest_failures_are_rerun_by_exact_full_name_or_whole_file() {
        let f = vitest_failed(&vitest_old());
        assert_eq!(
            f.tests,
            [(
                "/r/app/src/A.test.tsx".to_owned(),
                "A (focus) $1".to_owned()
            )]
        );
        assert_eq!(f.files, ["/r/app/src/B.test.tsx"]);
        assert_eq!(
            vitest_pattern(&["A (focus) $1".to_owned(), "x.y".to_owned()]),
            r"A \(focus\) \$1$|x\.y$"
        );
        assert_eq!(
            relative("/r/app/src/A.test.tsx", Path::new("/r/app")),
            "src/A.test.tsx"
        );
    }

    #[test]
    fn vitest_failures_inside_a_describe_are_named_as_vitest_filters_them() {
        let v = json!({"testResults": [
            {"name": "/r/app/src/D.test.tsx", "status": "failed", "assertionResults": [
                {"ancestorTitles": ["outer", "inner"], "fullName": "outer inner t (1)",
                 "title": "t (1)", "status": "failed"},
                {"ancestorTitles": [], "fullName": "top", "title": "top", "status": "failed"}]}]});
        let f = vitest_failed(&v);
        let names: Vec<&str> = f.tests.iter().map(|(_, n)| n.as_str()).collect();
        assert_eq!(names, ["outer > inner > t (1)", "top"]);
        assert_eq!(
            vitest_pattern(&["outer > inner > t (1)".to_owned()]),
            r"outer > inner > t \(1\)$"
        );
    }

    #[test]
    fn merged_vitest_takes_only_the_tests_that_ran() {
        // Relance filtrée par `-t` : les autres tests du fichier sont sautés.
        let new = json!({"testResults": [
            {"name": "/r/app/src/A.test.tsx", "status": "passed", "message": "", "assertionResults": [
                {"fullName": "A ok", "title": "ok", "status": "skipped"},
                {"fullName": "A (focus) $1", "title": "(focus) $1", "status": "passed"},
                {"fullName": "A plus tard", "title": "plus tard", "status": "skipped"}]}]});
        let merged = merge_vitest(vitest_old(), &new);
        let a = &merged["testResults"][0];
        assert_eq!(a["status"], "passed");
        let statuses: Vec<&str> = a["assertionResults"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["status"].as_str().unwrap())
            .collect();
        assert_eq!(statuses, ["passed", "passed", "pending"]);
        // B n'a pas été relancé : toujours en échec.
        assert_eq!(merged["testResults"][1]["status"], "failed");
        assert_eq!(merged["numFailedTests"], 0);
        assert_eq!(merged["numPassedTests"], 3);
        assert_eq!(merged["success"], false);
        // B relancé entier, toujours illisible : reste en échec.
        let b = json!({"testResults": [{"name": "/r/app/src/B.test.tsx", "status": "failed", "message": "toujours", "assertionResults": []}]});
        let merged = merge_vitest(merged, &b);
        assert_eq!(merged["testResults"][1]["status"], "failed");
        assert_eq!(merged["testResults"][1]["message"], "toujours");
        let b = json!({"testResults": [{"name": "/r/app/src/B.test.tsx", "status": "passed", "assertionResults": [
            {"fullName": "B ok", "title": "b ok", "status": "passed"}]}]});
        let merged = merge_vitest(merged, &b);
        assert_eq!(merged["success"], true);
        let dir = Tmp::new("vitest");
        let p = dir.path().join("vitest.json");
        std::fs::write(&p, merged.to_string()).unwrap();
        let r = load_results(&[(Level::Ui, p)]).unwrap();
        assert_eq!(r[&(Level::Ui, "(focus) $1".to_owned())], Outcome::Passed);
        assert_eq!(r[&(Level::Ui, "b ok".to_owned())], Outcome::Passed);
    }

    fn pw_spec(id: &str, title: &str, line: u64, status: &str) -> Value {
        let (ok, test) = match status {
            "passed" => (true, "expected"),
            "skipped" => (true, "skipped"),
            _ => (false, "unexpected"),
        };
        let results = if status == "notrun" {
            json!([])
        } else {
            json!([{"status": status}])
        };
        json!({"id": id, "title": title, "ok": ok, "file": "tests/mock/a.spec.ts", "line": line,
               "tests": [{"status": test, "results": results}]})
    }

    #[test]
    fn playwright_failures_are_rerun_by_file_and_line_and_replaced_by_id() {
        let old = json!({"config": {}, "errors": [], "stats": {"expected": 2, "unexpected": 1},
            "suites": [{"title": "tests/mock/a.spec.ts", "file": "tests/mock/a.spec.ts",
                "specs": [pw_spec("1", "ouvre", 5, "passed")],
                "suites": [{"title": "groupe", "specs": [
                    pw_spec("2", "va à l'image", 12, "failed"),
                    pw_spec("3", "jamais lancé", 20, "notrun"),
                    pw_spec("4", "sauté", 30, "skipped")]}]}]});
        assert_eq!(
            playwright_failed(&old),
            ["tests/mock/a.spec.ts:12", "tests/mock/a.spec.ts:20"]
        );
        let new = json!({"errors": [], "suites": [{"title": "tests/mock/a.spec.ts", "specs": [],
            "suites": [{"title": "groupe", "specs": [
                pw_spec("2", "va à l'image", 12, "passed"),
                pw_spec("3", "jamais lancé", 20, "passed")]}]}]});
        let merged = merge_playwright(old, &new);
        assert_eq!(playwright_failed(&merged), Vec::<String>::new());
        assert_eq!(merged["stats"]["expected"], 3);
        assert_eq!(merged["stats"]["unexpected"], 0);
        assert_eq!(merged["stats"]["skipped"], 1);
        let dir = Tmp::new("pw");
        let p = dir.path().join("pw.json");
        std::fs::write(&p, merged.to_string()).unwrap();
        let r = load_results(&[(Level::Ui, p)]).unwrap();
        assert_eq!(r[&(Level::Ui, "va à l'image".to_owned())], Outcome::Passed);
        assert_eq!(r[&(Level::Ui, "ouvre".to_owned())], Outcome::Passed);
    }

    fn runner(spec: &str, test_state: &str, hook: Option<&str>) -> Value {
        let failed = u64::from(test_state == "failed");
        json!({"specs": [format!("file:///r/app/tests/tauri/{spec}")],
               "state": {"passed": 1 - failed, "failed": failed, "skipped": 0},
               "suites": [{"name": spec, "tests": [{"name": format!("{spec} t"), "state": test_state}],
                           "hooks": hook.map_or_else(|| json!([]), |h| json!([{"title": h, "state": "failed"}]))}]})
    }

    #[test]
    fn failed_wdio_sessions_rerun_their_whole_file_and_reports_merge_like_wdio_conf() {
        let passed = runner("a.e2e.ts", "passed", None);
        let failed = runner("b.e2e.ts", "failed", None);
        let hook = runner("c.e2e.ts", "passed", Some("\"after each\" hook"));
        assert!(!wdio_runner_failed(&passed));
        assert!(wdio_runner_failed(&failed));
        assert!(wdio_runner_failed(&hook));
        assert_eq!(wdio_runner_specs(&failed), ["/r/app/tests/tauri/b.e2e.ts"]);
        let merged = merge_wdio(&[passed, runner("b.e2e.ts", "passed", None)]);
        assert_eq!(merged["framework"], "webdriverio");
        assert_eq!(
            merged["state"],
            json!({"passed": 2, "failed": 0, "skipped": 0})
        );
        assert_eq!(merged["suites"].as_array().unwrap().len(), 2);
        let dir = Tmp::new("wdio");
        let p = dir.path().join("tauri-e2e.json");
        std::fs::write(&p, merged.to_string()).unwrap();
        let r = load_results(&[(Level::E2e, p)]).unwrap();
        assert_eq!(r[&(Level::E2e, "b.e2e.ts t".to_owned())], Outcome::Passed);
    }

    /// Relance Tauri où le fichier en échec n'est pas le premier : la relance écrit
    /// `results-0-0.json`, nom d'un rapport vert gardé, qui ne doit pas être perdu. Une relance
    /// arrêtée avant d'écrire garde le rapport rouge.
    #[test]
    fn tauri_rerun_keeps_every_green_report_whatever_the_rerun_names() {
        for rerun_writes in [true, false] {
            let root = Tmp::new(&format!("tauri-{rerun_writes}"));
            let dir = root.path().join(crate::ui::TAURI_E2E_DIR);
            std::fs::create_dir_all(&dir).unwrap();
            for (name, v) in [
                ("results-0-0.json", runner("a.e2e.ts", "passed", None)),
                ("results-0-1.json", runner("b.e2e.ts", "failed", None)),
                ("results-0-2.json", runner("c.e2e.ts", "passed", None)),
            ] {
                std::fs::write(dir.join(name), v.to_string()).unwrap();
            }
            let mut ran = false;
            let ok = rerun_tauri_with(root.path(), &mut ran, &|specs| {
                assert_eq!(specs, ["/r/app/tests/tauri/b.e2e.ts"]);
                if rerun_writes {
                    std::fs::write(
                        dir.join("results-0-0.json"),
                        runner("b.e2e.ts", "passed", None).to_string(),
                    )
                    .unwrap();
                }
                rerun_writes
            })
            .unwrap();
            assert!(ran);
            assert_eq!(ok, rerun_writes);
            let merged: Value = serde_json::from_str(
                &std::fs::read_to_string(root.path().join(crate::ui::TAURI_E2E_JSON)).unwrap(),
            )
            .unwrap();
            let expected = if rerun_writes {
                json!({"passed": 3, "failed": 0, "skipped": 0})
            } else {
                json!({"passed": 2, "failed": 1, "skipped": 0})
            };
            assert_eq!(merged["state"], expected);
            let mut suites: Vec<&str> = merged["suites"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["name"].as_str().unwrap())
                .collect();
            suites.sort_unstable();
            assert_eq!(suites, ["a.e2e.ts", "b.e2e.ts", "c.e2e.ts"]);
            assert_eq!(
                failures_recorded(root.path(), "bout en bout Tauri"),
                !rerun_writes
            );
        }
    }

    #[test]
    fn recorded_failures_are_read_from_each_results_file() {
        let root = Tmp::new("recorded");
        let r = root.path();
        assert!(!failures_recorded(r, "vitest"));
        assert!(!failures_recorded(r, "tests + couverture"));
        std::fs::create_dir_all(r.join("target/nextest/ci")).unwrap();
        std::fs::write(r.join(super::super::CI_JUNIT), OLD).unwrap();
        assert!(failures_recorded(r, "tests + couverture"));
        std::fs::write(
            r.join(super::super::CI_JUNIT),
            NEW.replace("<failure type=\"test failure\">encore</failure>", ""),
        )
        .unwrap();
        assert!(!failures_recorded(r, "tests + couverture"));
        assert!(!failures_recorded(r, "clippy"));
    }

    /// Le fichier d'origine est fusionné avec ce que la relance a écrit ; une relance qui n'écrit
    /// rien (construction en échec) le laisse intact.
    #[test]
    fn results_file_is_merged_after_the_rerun_or_kept() {
        let dir = Tmp::new("merge");
        let p = dir.path().join("junit.xml");
        std::fs::write(&p, OLD).unwrap();
        let ok = rerun_merge(
            &p,
            || {
                std::fs::write(&p, NEW).unwrap();
                false
            },
            merge_junit,
        )
        .unwrap();
        assert!(!ok);
        assert_eq!(
            junit_failed(&std::fs::read_to_string(&p).unwrap())
                .unwrap()
                .len(),
            1
        );
        std::fs::write(&p, OLD).unwrap();
        assert!(
            rerun_merge(
                &p,
                || {
                    std::fs::write(&p, "").unwrap();
                    true
                },
                merge_junit
            )
            .unwrap()
        );
        assert_eq!(std::fs::read_to_string(&p).unwrap(), OLD);
    }
}
