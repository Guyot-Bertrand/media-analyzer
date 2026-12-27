//! Outillage du dépôt : traçabilité exigences ↔ tests, pipeline de vérification locale.

mod bisect;
mod ci;
mod corpus;
mod fetch;
mod fuzz;
mod i18n;
mod inject;
mod matrix;
mod measure;
mod mock;
mod package;
mod proc;
mod requirements;
mod results;
mod scan_rust;
mod scan_ts;
mod ui;

use clap::{Args, Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(about = "Outillage du dépôt Media Analyzer")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Génère la matrice de traçabilité et applique la garde.
    Trace(TraceArgs),
    /// Corpus de test : généré (numéro d'image incrusté) ou de conformité public.
    Corpus {
        #[command(subcommand)]
        cmd: CorpusCmd,
    },
    /// Fuzzing des parseurs TS et ES (nightly + cargo-fuzz, cibles dans `fuzz/`).
    Fuzz {
        /// Durée par cible, en secondes.
        #[arg(long, default_value_t = fuzz::DEFAULT_SECS)]
        time: u64,
        /// Seulement ces cibles (répétable ; défaut : toutes).
        #[arg(long)]
        target: Vec<String>,
        /// Cibles lancées à la fois, de 1 à 8.
        #[arg(long, default_value_t = fuzz::DEFAULT_JOBS, value_parser = fuzz::parse_jobs)]
        jobs: usize,
    },
    /// Enregistrements du mock de M6 (`contract/recordings/`), tirés du corpus généré.
    Mock {
        #[command(subcommand)]
        cmd: MockCmd,
    },
    /// Interface (`app/`) : vérifications sans le pont, pont local de développement.
    Ui {
        #[command(subcommand)]
        cmd: UiCmd,
    },
    /// Catalogues de traduction (`locales/`) : clés, paramètres, textes identiques.
    I18n {
        #[command(subcommand)]
        cmd: I18nCmd,
    },
    /// Paquet `.deb` ou `.rpm` du binaire `media-analyzer` et de l'interface (cargo-deb,
    /// cargo-generate-rpm), écrit dans `target/package/` (ou `--out`).
    Package(package::PackageArgs),
    /// Mesures locales des exigences de niveau `measure` (banc de la fenêtre, sous Xvfb par
    /// défaut), comparées aux seuils et liées au commit : `target/measure/results.json`. Jamais
    /// lancées par `ci` ; exigées par la garde de livraison (`ci --release`).
    Measure(measure::MeasureArgs),
    /// Banc de bisection de la navigation (M7, Tâche 17a) : pour chaque commit, interface et
    /// binaire de mesure construits dans une copie temporaire (`target/bisect/wt`, retirée
    /// ensuite), puis pas suivants et précédents sur `uhd_big` sous Xvfb, temps du moteur et de la
    /// page à part (`target/bisect/summary.jsonl`).
    NavBisect(bisect::BisectArgs),
    /// Enchaîne toutes les vérifications de la CI (ou une partie : `--rust`, `--ui`,
    /// `--rerun-failed`).
    Ci(CiArgs),
}

/// Options de `cargo xtask ci` (drapeaux de la ligne de commande).
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, PartialEq, Eq, clap::Args)]
struct CiArgs {
    /// Applique aussi la garde de livraison de la traçabilité, mesures comprises (lit
    /// `target/measure/results.json`, n'en lance aucune). Passe complète seulement : la garde
    /// ne vaut pas sur une partie seule ni sur une relance.
    #[arg(long, conflicts_with_all = ["rust", "ui", "rerun_failed"])]
    release: bool,
    /// Partie Rust seule : formatage, i18n, clippy, rustdoc, cibles de fuzzing, cargo deny,
    /// corpus, nextest sous couverture, seuil de couverture, fuzzing court.
    #[arg(long, conflicts_with = "rerun_failed")]
    rust: bool,
    /// Partie interface seule : les étapes de `ui check` (Vitest, Playwright, pont, Tauri).
    #[arg(long, conflicts_with = "rerun_failed")]
    ui: bool,
    /// Relance seulement les tests en échec de la dernière passe (nextest, Vitest, Playwright ;
    /// fichiers `.e2e.ts` entiers pour Tauri) et met à jour leurs fichiers de résultats. Refusée
    /// si le témoin de passe (`target/ci/last-pass.json`) montre une partie non lancée,
    /// interrompue, arrêtée sur une étape hors tests ou passée hors de l'historique de `HEAD`.
    #[arg(long)]
    rerun_failed: bool,
}

impl CiArgs {
    fn scope(&self) -> ci::Scope {
        match (self.rerun_failed, self.rust, self.ui) {
            (true, ..) => ci::Scope::RerunFailed,
            (false, true, false) => ci::Scope::Rust,
            (false, false, true) => ci::Scope::Ui,
            _ => ci::Scope::All,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum I18nCmd {
    /// Échoue si une clé manque dans une langue, n'est utilisée nulle part, a des paramètres
    /// différents ou un texte identique non déclaré (`locales/i18n.toml`).
    Check,
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum MockCmd {
    /// Rejoue le scénario du contrat sur le corpus généré et écrit les enregistrements
    /// (`--check` : compare aux enregistrements commités, sans écrire).
    Record(mock::RecordArgs),
}

#[derive(Debug, PartialEq, Eq, Subcommand)]
enum UiCmd {
    /// Étapes de l'interface de la CI : installation, types, lint, licences, Vitest, construction
    /// du mock et Playwright sur le mock, puis (dès que `app/tests/bridge/` a un test) construction
    /// du pont et de l'application, contrôle de `dist/` et Playwright sur le pont (résultats dans
    /// `target/ui/`).
    Check,
    /// Pont local de développement : construit `ma-bridge` et l'application, lance le pont sur
    /// 127.0.0.1 (et Vite avec `--dev`) et imprime l'URL à ouvrir.
    Serve(ui::ServeArgs),
}

#[derive(Subcommand)]
enum CorpusCmd {
    /// Génère les fichiers manquants du corpus (`corpus/manifest.toml`).
    Gen {
        /// Génère aussi les fichiers volumineux (`uhd_big`, ≥ 4 Go).
        #[arg(long)]
        big: bool,
        /// Seulement ces entrées (noms du manifeste, `big` compris ; répétable) : leurs sources
        /// doivent être présentes.
        #[arg(long)]
        only: Vec<String>,
        /// Regénère les entrées à empreinte (sorties d'encodeur : `ts_tr`, `ts_cbr25`, ISO BMFF,
        /// `ts_cbr25_loop` avec `--big`) et réécrit leurs empreintes dans le manifeste après les
        /// contrôles (autre version de `FFmpeg` ou de x264 ; voir BUILD.md).
        #[arg(long)]
        update_fingerprints: bool,
        /// Dossier de sortie (défaut : `$MA_CORPUS_DIR` ou `corpus/generated` du dépôt).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Revérifie les fichiers présents du corpus comme à la génération (empreintes, pistes,
    /// structure) ; échoue au premier écart signalé.
    Check {
        /// Seulement ces entrées (noms du manifeste ; répétable) : absentes, elles échouent.
        #[arg(long)]
        only: Vec<String>,
        /// Dossier du corpus (défaut : `$MA_CORPUS_DIR` ou `corpus/generated` du dépôt).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Rapport d'injection d'un fichier `tr_*` : paquets réels de chaque opération, PID des
    /// paquets touchés et occurrences prévues (aide à l'écriture des attendus du manifeste).
    InjectReport {
        /// Nom du fichier dans le manifeste (`tr_cc`…).
        name: String,
        /// Dossier du corpus (défaut : `$MA_CORPUS_DIR` ou `corpus/generated` du dépôt).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Télécharge le corpus de conformité public (`corpus/public.toml`, archives ITU-T) :
    /// flux absents du cache seulement, empreintes SHA-256 vérifiées.
    Fetch {
        /// Un seul flux (nom du manifeste).
        #[arg(long)]
        only: Option<String>,
        /// Dossier du cache (défaut : `$MA_CORPUS_PUBLIC` ou `corpus/public` du dépôt).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Relève les empreintes et les tailles dans le manifeste au lieu de les comparer
        /// (premier téléchargement ; refusé pour un flux dont les empreintes sont figées).
        #[arg(long)]
        record: bool,
        /// Comme `--record`, en remplaçant des empreintes déjà figées.
        #[arg(long)]
        force_record: bool,
    },
}

#[derive(Args)]
struct TraceArgs {
    /// Fichiers de résultats, préfixés de leur niveau : `unit=…`, `ui=…`, `e2e=…`
    /// (`JUnit` `.xml`, `Playwright` / `Vitest` `.json`). Sans préfixe : `.xml` = unit, `.json` = ui.
    #[arg(long = "results", value_parser = parse_results_arg)]
    results: Vec<(requirements::Level, PathBuf)>,
    /// Garde de livraison : toutes les exigences du lot courant doivent être implémentées et couvertes,
    /// et leurs mesures tenues pour ce commit.
    #[arg(long)]
    release: bool,
    /// Résultats de `cargo xtask measure` (lus seulement, jamais produits par `trace`).
    #[arg(long, default_value = measure::RESULTS)]
    measures: PathBuf,
    /// Dossier de sortie de la matrice.
    #[arg(long, default_value = "target/trace")]
    out: PathBuf,
}

fn parse_results_arg(v: &str) -> Result<(requirements::Level, PathBuf), String> {
    use requirements::Level;
    match v.split_once('=') {
        Some(("unit", p)) => Ok((Level::Unit, p.into())),
        Some(("ui", p)) => Ok((Level::Ui, p.into())),
        Some(("e2e", p)) => Ok((Level::E2e, p.into())),
        Some((other, _)) => Err(format!("niveau inconnu « {other} » (unit, ui, e2e)")),
        None if Path::new(v)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xml")) =>
        {
            Ok((Level::Unit, v.into()))
        }
        None => Ok((Level::Ui, v.into())),
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask est dans le dépôt")
        .to_path_buf()
}

/// Exécute la commande `trace` ; renvoie `false` si la garde échoue.
fn trace(args: &TraceArgs) -> anyhow::Result<bool> {
    let root = repo_root();
    let (config, reqs) = match requirements::load(&root.join("requirements")) {
        Ok(v) => v,
        Err(diags) => {
            for d in diags {
                eprintln!("erreur : {d}");
            }
            return Ok(false);
        }
    };
    let (mut links, mut warnings) = scan_rust::scan_rust(&root);
    let (ts_links, ts_warnings) = scan_ts::scan_ts(&root);
    links.extend(ts_links);
    warnings.extend(ts_warnings);
    for w in &warnings {
        eprintln!("{w}");
    }
    let results = results::load_results(&args.results)?;
    let measures_path = if args.measures.is_absolute() {
        args.measures.clone()
    } else {
        root.join(&args.measures)
    };
    let (measures, measures_error) = match measure::check(&root, &measures_path) {
        Ok(m) => (m, None),
        Err(e) => (None, Some(e.to_string())),
    };
    let (cov, mut errors) = matrix::evaluate(
        &reqs,
        &links,
        &results,
        config.current_lot,
        args.release,
        measures.as_ref(),
    );
    if !args.release
        && let Some(why) = measures.as_ref().and_then(|m| m.stale.as_ref())
    {
        eprintln!("avertissement : mesures sans valeur de preuve : {why}");
    }
    if let Some(e) = measures_error {
        if args.release {
            errors.push(requirements::Diagnostic::new(&measures_path, None, e));
        } else {
            eprintln!("avertissement : mesures : {e}");
        }
    }

    let out = if args.out.is_absolute() {
        args.out.clone()
    } else {
        root.join(&args.out)
    };
    std::fs::create_dir_all(&out)?;
    std::fs::write(out.join("matrix.md"), matrix::render_markdown(&cov))?;
    std::fs::write(out.join("matrix.html"), matrix::render_html(&cov))?;
    println!(
        "{} exigences, {} liens de test, matrice : {}",
        reqs.len(),
        links.len(),
        out.join("matrix.md").display()
    );
    for e in &errors {
        eprintln!("erreur : {e}");
    }
    Ok(errors.is_empty())
}

fn main() -> anyhow::Result<ExitCode> {
    // Pour toute commande : SIGINT/SIGTERM arrêtent les groupes de processus des étapes lancées par
    // `proc` (sinon un Ctrl+C ne tuerait que xtask et laisserait les étapes orphelines).
    proc::install_stop_handler()?;
    let ok = match Cli::parse().cmd {
        Cmd::Trace(args) => trace(&args)?,
        Cmd::Corpus {
            cmd:
                CorpusCmd::Gen {
                    big,
                    only,
                    update_fingerprints,
                    out,
                },
        } => {
            corpus::generate(&repo_root(), big, &only, update_fingerprints, out)?;
            true
        }
        Cmd::Corpus {
            cmd: CorpusCmd::Check { only, out },
        } => {
            corpus::check_present(&repo_root(), &only, out)?;
            true
        }
        Cmd::Corpus {
            cmd: CorpusCmd::InjectReport { name, out },
        } => {
            print!("{}", corpus::inject_report(&repo_root(), &name, out)?);
            true
        }
        Cmd::Corpus {
            cmd:
                CorpusCmd::Fetch {
                    only,
                    out,
                    record,
                    force_record,
                },
        } => {
            let mode = match (force_record, record) {
                (true, _) => fetch::Mode::ForceRecord,
                (false, true) => fetch::Mode::Record,
                (false, false) => fetch::Mode::Verify,
            };
            fetch::run(&repo_root(), only.as_deref(), out, mode)?
        }
        Cmd::Fuzz { time, target, jobs } => fuzz::run(&repo_root(), time, &target, jobs)?,
        Cmd::Mock {
            cmd: MockCmd::Record(args),
        } => mock::record(&repo_root(), &args)?,
        Cmd::Ui { cmd: UiCmd::Check } => ui::check(&repo_root())?,
        Cmd::Ui {
            cmd: UiCmd::Serve(args),
        } => ui::serve(&repo_root(), &args)?,
        Cmd::I18n {
            cmd: I18nCmd::Check,
        } => i18n::run(&repo_root())?,
        Cmd::Package(args) => package::run(&repo_root(), &args)?,
        Cmd::Measure(args) => measure::run(&repo_root(), &args)?,
        Cmd::NavBisect(args) => bisect::run(&repo_root(), &args)?,
        Cmd::Ci(args) => ci::run(&repo_root(), args.scope(), args.release)?,
    };
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tâche 0 de M8b : `ci --rust`, `ci --ui` (une moitié de la passe), `ci --rerun-failed`
    /// (les échecs de la dernière passe), sans option ou avec les deux moitiés : la passe entière.
    #[test]
    fn ci_scope_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Ci(a)) => (a.scope(), a.release),
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(parse(&["xtask", "ci"]), (ci::Scope::All, false));
        assert_eq!(parse(&["xtask", "ci", "--rust"]), (ci::Scope::Rust, false));
        assert_eq!(parse(&["xtask", "ci", "--ui"]), (ci::Scope::Ui, false));
        assert_eq!(
            parse(&["xtask", "ci", "--rust", "--ui"]),
            (ci::Scope::All, false)
        );
        assert_eq!(
            parse(&["xtask", "ci", "--rerun-failed"]),
            (ci::Scope::RerunFailed, false)
        );
        assert_eq!(parse(&["xtask", "ci", "--release"]), (ci::Scope::All, true));
        // La garde de livraison ne vaut que sur une passe complète.
        for partial in ["--rerun-failed", "--rust", "--ui"] {
            assert!(Cli::try_parse_from(["xtask", "ci", partial, "--release"]).is_err());
        }
        assert!(Cli::try_parse_from(["xtask", "ci", "--rerun-failed", "--rust"]).is_err());
        assert!(Cli::try_parse_from(["xtask", "ci", "--rerun-failed", "--ui"]).is_err());
    }

    #[test]
    fn fuzz_command_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Fuzz { time, target, jobs }) => (time, target, jobs),
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(
            parse(&["xtask", "fuzz"]),
            (fuzz::DEFAULT_SECS, Vec::new(), fuzz::DEFAULT_JOBS)
        );
        assert_eq!(
            parse(&[
                "xtask", "fuzz", "--time", "20", "--target", "es_h264", "--target", "conform",
                "--jobs", "6"
            ]),
            (20, vec!["es_h264".to_owned(), "conform".to_owned()], 6)
        );
        for jobs in ["0", "9"] {
            assert!(Cli::try_parse_from(["xtask", "fuzz", "--jobs", jobs]).is_err());
        }
    }

    #[test]
    fn mock_record_command_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Mock {
                cmd: MockCmd::Record(a),
            }) => a,
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(
            parse(&["xtask", "mock", "record"]),
            mock::RecordArgs::default()
        );
        assert_eq!(
            parse(&[
                "xtask", "mock", "record", "--check", "--only", "ts_ref", "--out", "dir"
            ]),
            mock::RecordArgs {
                check: true,
                only: Some("ts_ref".into()),
                out: Some(PathBuf::from("dir")),
            }
        );
        assert!(Cli::try_parse_from(["xtask", "mock", "record", "--bogus"]).is_err());
    }

    #[test]
    fn serve_command_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Ui {
                cmd: UiCmd::Serve(a),
            }) => a,
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(
            parse(&["xtask", "ui", "serve", "--dev", "--port", "0"]),
            ui::ServeArgs {
                release: false,
                dev: true,
                port: 0,
            }
        );
        assert_eq!(parse(&["xtask", "ui", "serve"]), ui::ServeArgs::default());
        assert!(parse(&["xtask", "ui", "serve", "--release"]).release);
        assert!(Cli::try_parse_from(["xtask", "ui", "serve", "--port", "x"]).is_err());
    }

    #[test]
    fn measure_command_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Measure(a)) => a,
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(
            parse(&["xtask", "measure"]),
            measure::MeasureArgs::default()
        );
        assert_eq!(
            parse(&[
                "xtask",
                "measure",
                "--only",
                "PERF.SEEK.01",
                "--screen",
                "real",
                "--real-screen-consent"
            ]),
            measure::MeasureArgs {
                only: Some("PERF.SEEK.01".into()),
                screen: measure::Screen::Real,
                real_screen_consent: true,
                nfs_fstab_line: false,
            }
        );
        assert!(parse(&["xtask", "measure", "--nfs-fstab-line"]).nfs_fstab_line);
        assert!(Cli::try_parse_from(["xtask", "measure", "--screen", "wayland"]).is_err());
    }

    #[test]
    fn package_command_is_parsed() {
        let parse = |args: &[&str]| match Cli::try_parse_from(args).map(|c| c.cmd) {
            Ok(Cmd::Package(a)) => a,
            _ => panic!("{args:?} non reconnue"),
        };
        assert_eq!(
            parse(&["xtask", "package"]),
            package::PackageArgs::default()
        );
        assert_eq!(
            parse(&["xtask", "package", "--format", "rpm", "--out", "dir"]),
            package::PackageArgs {
                format: Some(package::Format::Rpm),
                out: Some(PathBuf::from("dir")),
            }
        );
        assert!(Cli::try_parse_from(["xtask", "package", "--format", "zip"]).is_err());
    }
}
