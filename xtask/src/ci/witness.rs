//! Témoin de passe de `cargo xtask ci` (`target/ci/last-pass.json`) : pour chaque partie (Rust,
//! interface), le commit de la passe et son état. Il dit de quelle passe viennent les fichiers de
//! résultats ; `--rerun-failed` et la traçabilité d'une partie seule s'y fient.
//!
//! Règle de relance (`cargo xtask ci --rerun-failed`) : chaque partie doit avoir tourné jusqu'au
//! bout, son seul échec étant des tests (étape de tests dont le fichier de résultats montre les
//! échecs). Le commit de sa passe doit être `HEAD` ou un ancêtre de `HEAD` : les commits et les
//! changements de l'arbre faits depuis sont censés corriger les tests en échec, et sont listés.
//! Sinon la relance est refusée, avec la commande à lancer. La relance ne repasse ni les étapes
//! hors tests (formatage, clippy, couverture, fuzzing, types, lint, constructions) ni les tests
//! qui passaient : une partie relancée verte est `rerun_passed`, jamais `passed` ; seule une
//! passe la rend `passed`. Une partie seule (`--rust`, `--ui`) ne reprend pour la traçabilité
//! que l'autre partie `passed` au commit `HEAD`. Rien à relancer : pas de traçabilité, et un
//! échec si `HEAD` ou l'arbre ont changé depuis la passe (aucun test n'a tourné sur ce code).
//! La passe complète reste due avant une fusion, et `--release` en exige une.

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;

/// Témoin, relatif à la racine.
pub(crate) const WITNESS: &str = "target/ci/last-pass.json";

/// État d'une partie dans la dernière passe qui l'a lancée.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum State {
    /// Passe en cours, ou tuée avant la fin.
    Running,
    /// Toutes les étapes vertes.
    Passed,
    /// Tests en échec de la passe relancés et verts par `--rerun-failed`, à `head` : ce n'est pas
    /// une passe verte (le code changé depuis la passe n'a pas été testé), jamais reprise pour la
    /// traçabilité d'une autre partie.
    RerunPassed { head: String },
    /// Toutes les étapes ont tourné ; ces étapes de tests ont des tests en échec, consignés dans
    /// leurs fichiers de résultats.
    TestsFailed { steps: Vec<String> },
    /// Arrêt sur cette étape : hors tests, ou étape de tests sans fichier de résultats lisible
    /// (construction en échec, délai dépassé).
    Failed { step: String },
}

/// Une partie lancée : commit de la passe et état.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PartRun {
    pub commit: String,
    #[serde(flatten)]
    pub state: State,
}

/// Parties de la passe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Rust,
    Ui,
}

impl Part {
    fn label(self) -> &'static str {
        match self {
            Part::Rust => "Rust",
            Part::Ui => "interface",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Part::Rust => "--rust",
            Part::Ui => "--ui",
        }
    }
}

/// Témoin : `None` pour une partie jamais lancée (ou effacée par une passe complète arrêtée
/// avant elle).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Witness {
    pub rust: Option<PartRun>,
    pub ui: Option<PartRun>,
}

impl Witness {
    /// Témoin de la racine ; `None` s'il n'existe pas.
    pub fn load(root: &Path) -> anyhow::Result<Option<Witness>> {
        match std::fs::read_to_string(root.join(WITNESS)) {
            Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, root: &Path) -> anyhow::Result<()> {
        let path = root.join(WITNESS);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn part(&self, p: Part) -> Option<&PartRun> {
        match p {
            Part::Rust => self.rust.as_ref(),
            Part::Ui => self.ui.as_ref(),
        }
    }

    pub fn part_mut(&mut self, p: Part) -> &mut Option<PartRun> {
        match p {
            Part::Rust => &mut self.rust,
            Part::Ui => &mut self.ui,
        }
    }

    /// Met l'état de la partie `p` (déjà lancée) et enregistre le témoin.
    pub fn set_state(&mut self, root: &Path, p: Part, state: State) -> anyhow::Result<()> {
        if let Some(run) = self.part_mut(p) {
            run.state = state;
        }
        self.save(root)
    }
}

/// Motif de refus de `--rerun-failed`, ou `None` si la relance est permise (règle du module).
/// `is_ancestor(c)` : vrai si le commit `c` est un ancêtre de `head`.
pub(crate) fn rerun_refusal(
    w: Option<&Witness>,
    head: &str,
    is_ancestor: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let Some(w) = w else {
        return Some(format!(
            "aucune passe enregistrée ({WITNESS}) : lancer `cargo xtask ci`"
        ));
    };
    for p in [Part::Rust, Part::Ui] {
        let (label, flag) = (p.label(), p.flag());
        let Some(run) = w.part(p) else {
            return Some(format!(
                "partie {label} non lancée dans la dernière passe : lancer `cargo xtask ci {flag}`"
            ));
        };
        match &run.state {
            State::Running => {
                return Some(format!(
                    "partie {label} interrompue avant la fin : lancer `cargo xtask ci {flag}`"
                ));
            }
            State::Failed { step } => {
                return Some(format!(
                    "partie {label} arrêtée sur l'étape « {step} » (pas un échec de tests) : \
                     la corriger, puis lancer `cargo xtask ci {flag}`"
                ));
            }
            State::Passed | State::RerunPassed { .. } | State::TestsFailed { .. } => {}
        }
        if run.commit != head && !is_ancestor(&run.commit) {
            return Some(format!(
                "partie {label} passée au commit {}, qui n'est ni HEAD ni un de ses ancêtres : \
                 lancer `cargo xtask ci {flag}`",
                short(&run.commit)
            ));
        }
    }
    None
}

/// Vrai si les résultats de la partie `run` peuvent compléter la traçabilité d'une autre partie
/// lancée seule : passe verte (pas une relance verte) au commit `head`.
pub(crate) fn usable(run: Option<&PartRun>, head: &str) -> bool {
    run.is_some_and(|r| r.state == State::Passed && r.commit == head)
}

/// Vrai si une partie a des tests en échec à relancer.
pub(crate) fn has_failed_tests(w: &Witness) -> bool {
    [Part::Rust, Part::Ui].iter().any(|p| {
        matches!(
            w.part(*p).map(|r| &r.state),
            Some(State::TestsFailed { .. })
        )
    })
}

/// Issue de `--rerun-failed` quand rien n'est à relancer : vrai seulement si la passe est celle
/// du code courant (commit de chaque partie = `head`, aucun fichier changé depuis).
pub(crate) fn idle_rerun_ok(w: &Witness, head: &str, changed: &[String]) -> bool {
    changed.is_empty()
        && [Part::Rust, Part::Ui]
            .iter()
            .all(|p| w.part(*p).is_some_and(|r| r.commit == head))
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// Commit `HEAD` de la racine.
pub(crate) fn head(root: &Path) -> anyhow::Result<String> {
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()?;
    anyhow::ensure!(out.status.success(), "git rev-parse HEAD a échoué");
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Vrai si `commit` est un ancêtre de `HEAD`.
pub(crate) fn is_ancestor(root: &Path, commit: &str) -> bool {
    Command::new("git")
        .args(["merge-base", "--is-ancestor", commit, "HEAD"])
        .current_dir(root)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Fichiers changés depuis `commit` (commits suivants et arbre de travail, fichiers non suivis
/// compris).
pub(crate) fn changed_since(root: &Path, commit: &str) -> Vec<String> {
    let lines = |args: &[&str]| -> Vec<String> {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut files = lines(&["diff", "--name-only", commit]);
    files.extend(lines(&["ls-files", "--others", "--exclude-standard"]));
    files.sort();
    files.dedup();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)] // forme des champs du témoin
    fn run(commit: &str, state: State) -> Option<PartRun> {
        Some(PartRun {
            commit: commit.to_owned(),
            state,
        })
    }

    fn tests_failed(step: &str) -> State {
        State::TestsFailed {
            steps: vec![step.to_owned()],
        }
    }

    const NO_ANCESTOR: &dyn Fn(&str) -> bool = &|_| false;

    #[test]
    fn rerun_is_allowed_when_both_parts_ran_to_the_end_on_head_or_an_ancestor() {
        let w = Witness {
            rust: run("aaa", tests_failed("tests + couverture")),
            ui: run("aaa", State::Passed),
        };
        assert_eq!(rerun_refusal(Some(&w), "aaa", NO_ANCESTOR), None);
        // Correctif commité depuis la passe : `aaa` est un ancêtre de `HEAD`.
        assert_eq!(rerun_refusal(Some(&w), "bbb", &|c| c == "aaa"), None);
    }

    /// Scénario de la revue : la passe s'arrête sur un test Rust avant l'interface (ancien
    /// comportement), ou une partie vient d'une passe sur une autre branche ⇒ refus, jamais une
    /// relance verte sur des résultats qui n'ont pas tourné.
    #[test]
    fn rerun_is_refused_when_a_part_did_not_run_on_this_history() {
        let ui_missing = Witness {
            rust: run("aaa", tests_failed("tests + couverture")),
            ui: None,
        };
        let msg = rerun_refusal(Some(&ui_missing), "aaa", NO_ANCESTOR).unwrap();
        assert!(msg.contains("partie interface non lancée"), "{msg}");
        assert!(msg.contains("cargo xtask ci --ui"), "{msg}");

        let other_branch = Witness {
            rust: run("aaa", State::Passed),
            ui: run("ccc", tests_failed("vitest")),
        };
        let msg = rerun_refusal(Some(&other_branch), "aaa", &|c| c == "aaa").unwrap();
        assert!(msg.contains("commit ccc"), "{msg}");

        let msg = rerun_refusal(None, "aaa", NO_ANCESTOR).unwrap();
        assert!(msg.contains("lancer `cargo xtask ci`"), "{msg}");
    }

    #[test]
    fn rerun_is_refused_on_a_non_test_failure_or_an_interrupted_pass() {
        let clippy = Witness {
            rust: run(
                "aaa",
                State::Failed {
                    step: "clippy".to_owned(),
                },
            ),
            ui: None,
        };
        let msg = rerun_refusal(Some(&clippy), "aaa", NO_ANCESTOR).unwrap();
        assert!(msg.contains("« clippy »"), "{msg}");
        assert!(msg.contains("cargo xtask ci --rust"), "{msg}");

        let killed = Witness {
            rust: run("aaa", State::Passed),
            ui: run("aaa", State::Running),
        };
        let msg = rerun_refusal(Some(&killed), "aaa", NO_ANCESTOR).unwrap();
        assert!(msg.contains("interrompue"), "{msg}");
    }

    #[test]
    fn other_part_completes_the_trace_only_when_green_on_head() {
        assert!(usable(run("aaa", State::Passed).as_ref(), "aaa"));
        // Une passe verte d'un commit ancêtre ne complète pas la trace (code changé depuis).
        assert!(!usable(run("aaa", State::Passed).as_ref(), "bbb"));
        assert!(!usable(run("aaa", tests_failed("vitest")).as_ref(), "aaa"));
        assert!(!usable(None, "aaa"));
    }

    /// Revue N1 : une relance verte n'est pas une passe verte ; rien à relancer sur du code changé
    /// depuis la passe n'est pas un vert.
    #[test]
    fn rerun_green_is_not_a_pass_and_idle_rerun_on_changed_code_is_not_green() {
        let rerun_green = run(
            "aaa",
            State::RerunPassed {
                head: "bbb".to_owned(),
            },
        );
        assert!(!usable(rerun_green.as_ref(), "aaa"));
        assert!(!usable(rerun_green.as_ref(), "bbb"));
        // Une relance verte ne bloque pas la relance de l'autre partie.
        let w = Witness {
            rust: rerun_green,
            ui: run("aaa", tests_failed("vitest")),
        };
        assert_eq!(rerun_refusal(Some(&w), "bbb", &|c| c == "aaa"), None);
        assert!(has_failed_tests(&w));

        let green = Witness {
            rust: run("aaa", State::Passed),
            ui: run("aaa", State::Passed),
        };
        assert!(!has_failed_tests(&green));
        assert!(idle_rerun_ok(&green, "aaa", &[]));
        assert!(!idle_rerun_ok(&green, "bbb", &[]));
        assert!(!idle_rerun_ok(
            &green,
            "aaa",
            &["crates/ma-hls/src/lib.rs".to_owned()]
        ));
    }

    #[test]
    fn witness_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("xtask-witness-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Witness::load(&dir).unwrap(), None);
        let mut w = Witness {
            rust: run("aaa", State::Running),
            ui: None,
        };
        w.save(&dir).unwrap();
        w.set_state(&dir, Part::Rust, tests_failed("tests + couverture"))
            .unwrap();
        let back = Witness::load(&dir).unwrap().unwrap();
        assert_eq!(back.rust, run("aaa", tests_failed("tests + couverture")));
        let text = std::fs::read_to_string(dir.join(WITNESS)).unwrap();
        assert!(text.contains("\"state\": \"tests_failed\""), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
