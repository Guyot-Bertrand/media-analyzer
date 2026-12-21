//! Référentiel d'exigences : modèle, chargement des fichiers YAML et validation.

use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
pub enum Lot {
    #[serde(rename = "MVP")]
    Mvp,
    /// Lot du jalon M8 (OTT et MP4) : entre le MVP et V1.
    M8,
    V1,
    V2,
    V3,
    V4,
    V5,
    #[serde(rename = "LATER")]
    Later,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Unit,
    Ui,
    E2e,
    /// Mesure locale liée au commit (`cargo xtask measure`, `target/measure/results.json`) :
    /// aucun test ne s'y rattache par `covers` ; seule la garde de livraison l'exige.
    Measure,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Unit => "unit",
            Level::Ui => "ui",
            Level::E2e => "e2e",
            Level::Measure => "measure",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Draft,
    Validated,
    Implemented,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRequirement {
    id: String,
    title: String,
    description: String,
    domain: String,
    lot: Lot,
    acceptance: Vec<String>,
    levels: Vec<Level>,
    source: String,
    status: Status,
}

#[derive(Debug, Clone)]
pub struct Requirement {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `F1`..`F18` ou `TRANS`.
    pub domain: String,
    pub lot: Lot,
    pub acceptance: Vec<String>,
    pub levels: Vec<Level>,
    pub source: String,
    pub status: Status,
    pub file: PathBuf,
    pub line: usize,
}

/// Vrai si deux versions d'un fichier YAML de `requirements/` ne diffèrent que par les statuts
/// (`status` des exigences) et les commentaires : identifiants, critères, niveaux et lots égaux.
/// Un fichier illisible d'un côté ou de l'autre n'est jamais « le même ».
pub fn same_but_status(old: &str, new: &str) -> bool {
    fn strip(text: &str) -> Option<serde_json::Value> {
        let mut v: serde_json::Value = serde_saphyr::from_str(text).ok()?;
        if let Some(items) = v.as_array_mut() {
            for item in items {
                if let Some(map) = item.as_object_mut() {
                    map.remove("status");
                }
            }
        }
        Some(v)
    }
    matches!((strip(old), strip(new)), (Some(a), Some(b)) if a == b)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub current_lot: Lot,
}

/// Problème localisé dans un fichier (erreur de chargement, avertissement de scan, erreur de garde).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "{}:{}: {}", self.file.display(), l, self.message),
            None => write!(f, "{}: {}", self.file.display(), self.message),
        }
    }
}

impl Diagnostic {
    pub fn new(file: impl Into<PathBuf>, line: Option<usize>, message: impl Into<String>) -> Self {
        Diagnostic {
            file: file.into(),
            line,
            message: message.into(),
        }
    }
}

/// Vrai si `id` respecte `^[A-Z][A-Z0-9]*(\.[A-Z0-9]+)*\.[0-9]{2}$`
/// (même règle que l'attribut `ma_trace::covers`, qui ne peut pas exporter de fonction).
pub fn valid_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    let Some((last, head)) = parts.split_last() else {
        return false;
    };
    if head.is_empty() || last.len() != 2 || !last.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if !head[0]
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_uppercase)
    {
        return false;
    }
    head.iter().all(|p| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    })
}

fn valid_domain(d: &str) -> bool {
    d == "TRANS"
        || d.strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=18).contains(&n))
}

/// Lignes (1-based) des éléments `- id:` d'un fichier, dans l'ordre.
fn id_lines(text: &str) -> Vec<usize> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            l.trim_start()
                .strip_prefix('-')
                .is_some_and(|r| r.trim_start().starts_with("id:"))
        })
        .map(|(i, _)| i + 1)
        .collect()
}

fn load_config(path: &Path, diags: &mut Vec<Diagnostic>) -> Option<Config> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| {
            diags.push(Diagnostic::new(
                path,
                None,
                format!("configuration illisible : {e}"),
            ));
        })
        .ok()?;
    serde_saphyr::from_str::<Config>(&text)
        .map_err(|e| {
            diags.push(Diagnostic::new(
                path,
                None,
                format!("configuration invalide : {e}"),
            ));
        })
        .ok()
}

fn check_duplicates(reqs: &[Requirement], diags: &mut Vec<Diagnostic>) {
    let mut seen: HashMap<&str, &Requirement> = HashMap::new();
    for r in reqs {
        if let Some(prev) = seen.insert(&r.id, r) {
            diags.push(Diagnostic::new(
                &r.file,
                Some(r.line),
                format!(
                    "identifiant en double {} (déjà défini dans {}:{})",
                    r.id,
                    prev.file.display(),
                    prev.line
                ),
            ));
        }
    }
}

/// Charge `config.yaml` et toutes les exigences (`*.yaml`) sous `dir`.
pub fn load(dir: &Path) -> Result<(Config, Vec<Requirement>), Vec<Diagnostic>> {
    let mut diags = Vec::new();
    let config_path = dir.join("config.yaml");
    let config = load_config(&config_path, &mut diags);

    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .filter(|p| p.extension().is_some_and(|e| e == "yaml") && p != &config_path)
        .collect();
    files.sort();

    let mut reqs = Vec::new();
    for file in files {
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) => {
                diags.push(Diagnostic::new(
                    &file,
                    None,
                    format!("fichier illisible : {e}"),
                ));
                continue;
            }
        };
        let raws: Vec<RawRequirement> = match serde_saphyr::from_str(&text) {
            Ok(r) => r,
            Err(e) => {
                let line = e.location().and_then(|l| usize::try_from(l.line()).ok());
                diags.push(Diagnostic::new(&file, line, format!("YAML invalide : {e}")));
                continue;
            }
        };
        let lines = id_lines(&text);
        for (i, r) in raws.into_iter().enumerate() {
            let line = lines.get(i).copied().unwrap_or(0);
            let at = |msg: String| Diagnostic::new(&file, Some(line), msg);
            if !valid_id(&r.id) {
                diags.push(at(format!("identifiant invalide : {:?}", r.id)));
            }
            if !valid_domain(&r.domain) {
                diags.push(at(format!(
                    "{} : domaine invalide {:?} (F1..F18 ou TRANS)",
                    r.id, r.domain
                )));
            }
            if r.acceptance.is_empty() {
                diags.push(at(format!("{} : aucun critère d'acceptation", r.id)));
            }
            if r.levels.is_empty() {
                diags.push(at(format!("{} : aucun niveau de test", r.id)));
            }
            reqs.push(Requirement {
                id: r.id,
                title: r.title,
                description: r.description,
                domain: r.domain,
                lot: r.lot,
                acceptance: r.acceptance,
                levels: r.levels,
                source: r.source,
                status: r.status,
                file: file.clone(),
                line,
            });
        }
    }

    check_duplicates(&reqs, &mut diags);

    match config {
        Some(c) if diags.is_empty() => Ok((c, reqs)),
        _ => Err(diags),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/req")
            .join(name)
    }

    #[test]
    fn loads_valid_requirements() {
        let (config, reqs) = load(&fixture("ok")).unwrap();
        assert_eq!(config.current_lot, Lot::Mvp);
        assert_eq!(reqs.len(), 3);
        let goto = reqs.iter().find(|r| r.id == "NAV.GOTO.01").unwrap();
        assert_eq!(goto.levels, vec![Level::Ui, Level::E2e]);
        assert_eq!(goto.status, Status::Validated);
        assert_eq!(goto.line, 1);
        let color = reqs.iter().find(|r| r.id == "UI.COLOR.01").unwrap();
        assert_eq!(
            (color.lot, color.line, color.domain.as_str()),
            (Lot::V1, 11, "TRANS")
        );
    }

    #[test]
    fn m8_lot_is_accepted() {
        let (config, reqs) = load(&fixture("m8")).unwrap();
        assert_eq!(config.current_lot, Lot::M8);
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].lot, Lot::M8);
        assert!(Lot::Mvp < Lot::M8 && Lot::M8 < Lot::V1);
    }

    #[test]
    fn rejects_duplicate_id() {
        let diags = load(&fixture("dup")).unwrap_err();
        let d = diags
            .iter()
            .find(|d| d.message.contains("identifiant en double"))
            .unwrap();
        assert!(
            d.message.contains("a.yaml") && d.file.ends_with("b.yaml"),
            "{d}"
        );
    }

    #[test]
    fn rejects_invalid_id() {
        let diags = load(&fixture("bad_id")).unwrap_err();
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("ts.tr1.01") && d.line == Some(1)),
            "{diags:?}"
        );
    }

    #[test]
    fn reports_malformed_yaml_without_panic() {
        let diags = load(&fixture("bad_yaml")).unwrap_err();
        assert!(
            diags
                .iter()
                .any(|d| d.file.ends_with("a.yaml") && d.message.contains("YAML invalide")),
            "{diags:?}"
        );
    }

    #[test]
    fn measure_level_is_parsed() {
        let l: Vec<Level> = serde_saphyr::from_str("[unit, measure]").unwrap();
        assert_eq!(l, [Level::Unit, Level::Measure]);
        assert_eq!(Level::Measure.to_string(), "measure");
    }

    const REQ: &str = "# note\n- id: A.01\n  acceptance:\n    - p95 < 500 ms\n  levels: [measure]\n  status: validated\n";

    #[test]
    fn status_or_comment_change_keeps_the_requirement() {
        let new = REQ
            .replace("validated", "implemented")
            .replace("# note", "# 2026-12-19 : mesurée");
        assert!(same_but_status(REQ, &new));
    }

    #[test]
    fn criterion_or_level_change_is_not_a_status_change() {
        assert!(!same_but_status(REQ, &REQ.replace("500", "600")));
        assert!(!same_but_status(REQ, &REQ.replace("[measure]", "[unit]")));
        assert!(!same_but_status(REQ, &REQ.replace("A.01", "A.02")));
        assert!(!same_but_status(REQ, "- : ["));
    }

    #[test]
    fn rejects_empty_acceptance_or_levels() {
        let diags = load(&fixture("incomplete")).unwrap_err();
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("TS.X.01 : aucun critère"))
        );
        assert!(
            diags
                .iter()
                .any(|d| d.message.contains("TS.X.02 : aucun niveau"))
        );
    }
}
