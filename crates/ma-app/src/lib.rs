//! Binaire livré `media-analyzer` : ouvre la fenêtre de l'application (Tauri, [`ma_desktop`]) ;
//! avec `--browser`, démarre le moteur et le pont local sur un port libre de 127.0.0.1, avec un
//! jeton aléatoire de la session, et ouvre le navigateur dessus (mode de la 0.6).
//!
//! - `media-analyzer [--static DIR] [FICHIER]` : fenêtre, ouverte sur `FICHIER` s'il est donné.
//!   Elle tourne sur le fil principal, hors de tout runtime tokio (exigence de GTK). Une fenêtre
//!   déjà ouverte (même session D-Bus) reçoit le fichier et passe au premier plan ; la 2e
//!   commande sort alors (code 0) sans démarrer de moteur. Fermer la fenêtre arrête
//!   l'application. Sans affichage (ni `DISPLAY` ni `WAYLAND_DISPLAY`), avec un affichage
//!   désigné mais inutilisable, ou si la fenêtre ne s'ouvre pas : échec (code 1) avec un message
//!   qui propose `--browser`.
//! - `media-analyzer --browser [--no-browser] [--static DIR]` : premier plan de la 0.6. Chaque
//!   lancement est indépendant (port et jeton propres) ; il imprime `URL: <url>` (jeton compris,
//!   sur la sortie standard seulement), ouvre le navigateur par une page de lancement (le jeton
//!   n'est jamais un argument de `xdg-open`, voir [`browser`]) et tourne jusqu'à Ctrl+C, SIGTERM
//!   ou « Quitter l'application ».
//!
//! Plus de sous-commande, de port fixe ni de `launcher.toml` (service de session retiré en 0.8.0).
//!
//! Erreurs du lancement : sur la sortie d'erreur, et en notification du bureau quand elle n'est
//! pas un terminal (lancement depuis le menu, voir [`notify`]).
//!
//! Dossier de l'interface (les deux modes) : `--static`, sinon `MA_APP_DIR` fixé à la
//! compilation par `cargo xtask package` (`/usr/share/media-analyzer/app`). À l'arrêt, le binaire
//! attend la fin du nettoyage de la session (bases temporaires) avant de libérer l'espace de
//! travail et de sortir.

pub mod browser;
pub mod notify;
pub mod usage;

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{ArgAction, Args, Parser};
use ma_bridge::{Auth, Bridge, BridgeConfig, Mode, URL_PREFIX};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, TestHooks};
use tokio::signal::unix::{SignalKind, signal};

use crate::browser::Opener;
use crate::notify::{Notifier, Report};

/// Version du binaire (celle de l'espace de travail).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Attente, au plus, de la fin du nettoyage de la session après l'arrêt du moteur.
pub const CLEANUP_WAIT: Duration = Duration::from_secs(2);

/// Code de sortie d'un usage invalide (comme `clap`).
const USAGE_EXIT: u8 = 2;

/// Texte de `--version` après le nom, par exemple `0.7.0 (FFmpeg ffmpeg6)`.
#[must_use]
pub fn version_line() -> String {
    format!("{VERSION} (FFmpeg {})", ma_ffmpeg::FFMPEG_FEATURE)
}

/// Ligne de commande ; aide et erreurs d'usage en français ([`usage`]).
#[derive(Debug, Parser)]
#[command(
    name = "media-analyzer",
    version = VERSION,
    about = "Media Analyzer : analyse de flux vidéo, en fenêtre ou dans le navigateur \
             (--browser, servie sur 127.0.0.1)",
    disable_help_flag = true,
    disable_version_flag = true,
    override_usage = usage::USAGE,
    help_template = usage::HELP
)]
pub struct Cli {
    #[command(flatten)]
    pub foreground: Foreground,
    /// Affiche l'aide.
    #[arg(short = 'h', long, action = ArgAction::Help, global = true)]
    help: Option<bool>,
    /// Affiche la version.
    #[arg(short = 'V', long, action = ArgAction::Version)]
    version: Option<bool>,
}

impl Cli {
    /// Lit la ligne de commande du processus ; `--version` imprime `media-analyzer <version>`.
    ///
    /// # Errors
    /// Usage invalide, ou `--help` et `--version` (`clap::Error::exit` les imprime), en
    /// français.
    pub fn parse_with_version(
        version: &'static str,
    ) -> Result<Cli, clap::error::Error<usage::Francais>> {
        Self::parse_fr(std::env::args_os(), version)
    }

    /// Lit `argv` (programme compris) comme [`Cli::parse_with_version`], version de
    /// l'espace de travail.
    ///
    /// # Errors
    /// Voir [`Cli::parse_with_version`].
    pub fn try_parse_fr<I, T>(argv: I) -> Result<Cli, clap::error::Error<usage::Francais>>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        Self::parse_fr(argv, VERSION)
    }

    fn parse_fr<I, T>(
        argv: I,
        version: &'static str,
    ) -> Result<Cli, clap::error::Error<usage::Francais>>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        let matches = <Cli as clap::CommandFactory>::command()
            .version(version)
            .try_get_matches_from(argv)
            .map_err(clap::Error::apply::<usage::Francais>)?;
        <Cli as clap::FromArgMatches>::from_arg_matches(&matches)
            .map_err(clap::Error::apply::<usage::Francais>)
    }

    /// Vrai pour le mode fenêtre : sans `--browser`.
    #[must_use]
    pub fn is_window(&self) -> bool {
        !self.foreground.browser
    }

    /// Fichier à ouvrir dans la fenêtre, tel qu'il est écrit (peut-être relatif).
    #[must_use]
    pub fn window_path(&self) -> Option<&Path> {
        self.foreground.file.as_deref()
    }
}

/// Fenêtre (défaut) ou premier plan de la 0.6 (`--browser`).
#[derive(Debug, Args)]
pub struct Foreground {
    /// Mode de la 0.6 : moteur et pont sur 127.0.0.1, interface dans le navigateur.
    #[arg(long)]
    pub browser: bool,
    /// N'ouvre pas le navigateur.
    #[arg(long, requires = "browser")]
    pub no_browser: bool,
    /// Dossier de l'interface construite (défaut : celui du paquet).
    #[arg(long = "static", value_name = "DIR")]
    pub static_dir: Option<PathBuf>,
    /// Fichier à ouvrir dans la fenêtre.
    // Incompatible avec chaque option de `--browser` : `requires = "browser"` ne serait pas
    // vérifié en présence d'un argument incompatible avec `--browser` (`--no-browser f.ts`).
    // `serve` et `url` seuls (sous-commandes retirées) ne sont jamais pris pour un fichier.
    #[arg(
        value_name = "FICHIER",
        conflicts_with_all = ["browser", "no_browser"],
        value_parser = usage::file
    )]
    pub file: Option<PathBuf>,
}

/// Attend au plus `timeout` que `arc` n'ait plus que `baseline` détenteurs ; rend `true` s'il y
/// est arrivé. Sert à l'arrêt : les fils de fermeture du moteur (détachés) tiennent l'espace de
/// travail jusqu'à la suppression des bases de la session.
pub fn wait_for_owners<T>(arc: &Arc<T>, baseline: usize, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if Arc::strong_count(arc) <= baseline {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Suite proposée quand la fenêtre ne peut pas s'ouvrir.
pub const RETRY_BROWSER: &str = "relancer avec media-analyzer --browser";

/// Vrai si un affichage est désigné (`DISPLAY` ou `WAYLAND_DISPLAY` non vide).
#[must_use]
pub fn has_display(display: Option<OsString>, wayland: Option<OsString>) -> bool {
    [display, wayland]
        .into_iter()
        .any(|v| v.is_some_and(|v| !v.is_empty()))
}

/// Fichier d'une 2e commande `media-analyzer …` (`argv`, programme compris), rendu absolu
/// d'après son dossier courant `cwd` ; `None` sans fichier, hors du mode fenêtre ou si la ligne
/// de commande est invalide.
#[must_use]
pub fn forwarded_path(argv: &[String], cwd: &str) -> Option<PathBuf> {
    let cli = Cli::try_parse_from(argv).ok()?;
    let path = cli.window_path().filter(|_| cli.is_window())?;
    Some(Path::new(cwd).join(path))
}

/// Mode fenêtre (sur le fil principal, hors de tout runtime tokio) ; `notifier` montre les
/// erreurs du lancement quand la sortie d'erreur n'est pas un terminal.
pub fn run_window(cli: &Cli, notifier: &dyn Notifier) -> ExitCode {
    let display = has_display(
        std::env::var_os("DISPLAY"),
        std::env::var_os("WAYLAND_DISPLAY"),
    );
    run_window_with(cli, &Report::for_stderr(notifier), config_dir(), display)
}

/// [`run_window`] avec les erreurs dites par `report`, le dossier des réglages `config_dir` et
/// la présence d'un affichage `display` (vérifiée avant Tauri, qui échouerait sans).
fn run_window_with(
    cli: &Cli,
    report: &Report<'_>,
    config_dir: Option<PathBuf>,
    display: bool,
) -> ExitCode {
    if !display {
        report.error(&format!(
            "aucun affichage (ni DISPLAY ni WAYLAND_DISPLAY) : la fenêtre ne peut pas s'ouvrir ; \
             {RETRY_BROWSER}"
        ));
        return ExitCode::FAILURE;
    }
    let Some(config_dir) = config_dir else {
        report.error("dossier des réglages introuvable : ni XDG_CONFIG_HOME ni HOME");
        return ExitCode::FAILURE;
    };
    let static_dir = match static_dir(cli.foreground.static_dir.clone()) {
        Ok(d) => d,
        Err(e) => {
            report.error(&e);
            return ExitCode::from(USAGE_EXIT);
        }
    };
    // Chemin absolu : l'interface et le moteur ne connaissent pas le dossier courant.
    let initial_path = cli
        .window_path()
        .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()));
    let cfg = ma_desktop::DesktopConfig {
        static_dir,
        initial_path,
        version: VERSION.to_owned(),
    };
    // Une 2e instance sort ici (code 0), avant de démarrer un moteur.
    let forward = |argv: Vec<String>, cwd: String| forwarded_path(&argv, &cwd);
    let Some(window) = open_or_report(report, || ma_desktop::Window::open(cfg, forward)) else {
        return ExitCode::FAILURE;
    };
    // Signaux d'arrêt (fin de session, `kill`, Ctrl+C) : fermeture de la fenêtre, donc arrêt
    // propre, comme le mode de la 0.6 ; sans gestionnaire, ils tueraient le processus sans
    // nettoyage.
    if let Err(e) = close_on_signals(window.closer()) {
        report.error(&format!("signaux d'arrêt : {e}"));
        return ExitCode::FAILURE;
    }
    #[cfg(feature = "test-hooks")]
    let _hold = test_hold_index();
    let Some((engine, events, workspace)) = start_engine(config_dir, report) else {
        return ExitCode::FAILURE;
    };
    window.run(Arc::clone(&engine), events);
    stop_engine_now(engine, workspace.as_ref());
    ExitCode::SUCCESS
}

/// Message d'une fenêtre qui n'a pas pu s'ouvrir alors qu'un affichage est désigné : `tao`
/// panique (au lieu de rendre une erreur) quand GTK ne s'initialise pas.
pub const UNUSABLE_DISPLAY: &str = "la fenêtre ne peut pas s'ouvrir : affichage inutilisable \
     (DISPLAY ou WAYLAND_DISPLAY ne mène à aucun affichage accessible) ou GTK en échec";

/// Ouvre la fenêtre par `open` ; en cas d'échec, erreur rendue ou panique (affichage désigné
/// mais inutilisable, voir [`UNUSABLE_DISPLAY`]), le dit par `report` avec la suite
/// [`RETRY_BROWSER`] et rend `None`. Le texte de la panique n'est jamais imprimé.
fn open_or_report<T, E: std::fmt::Display>(
    report: &Report<'_>,
    open: impl FnOnce() -> Result<T, E>,
) -> Option<T> {
    match quiet_catch(open) {
        Some(Ok(w)) => Some(w),
        Some(Err(e)) => {
            report.error(&format!("{e} ; {RETRY_BROWSER}"));
            None
        }
        None => {
            report.error(&format!("{UNUSABLE_DISPLAY} ; {RETRY_BROWSER}"));
            None
        }
    }
}

/// Rend `f()`, ou `None` si `f` panique, sans imprimer la panique : le crochet de panique est
/// tu pour le fil appelant le temps de l'appel (les autres fils gardent le crochet habituel),
/// puis rétabli.
pub fn quiet_catch<T>(f: impl FnOnce() -> T) -> Option<T> {
    type Hook = dyn Fn(&std::panic::PanicHookInfo<'_>) + Send + Sync + 'static;
    let previous: Arc<Hook> = Arc::from(std::panic::take_hook());
    let caller = std::thread::current().id();
    let hook = Arc::clone(&previous);
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() != caller {
            hook(info);
        }
    }));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    std::panic::set_hook(Box::new(move |info| previous(info)));
    result.ok()
}

/// Lance le fil `ma-signals` : à chaque SIGINT, SIGTERM ou SIGHUP, ferme la fenêtre
/// (`closer`). Rend après l'installation des gestionnaires (un signal reçu ensuite n'a plus son
/// effet par défaut). Runtime tokio propre au fil : la fenêtre reste hors de tout runtime.
fn close_on_signals(closer: ma_desktop::Closer) -> std::io::Result<()> {
    let (ready, installed) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("ma-signals".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready.send(Err(e));
                    return;
                }
            };
            rt.block_on(async move {
                let (mut term, mut int, mut hup) = match (
                    signal(SignalKind::terminate()),
                    signal(SignalKind::interrupt()),
                    signal(SignalKind::hangup()),
                ) {
                    (Ok(t), Ok(i), Ok(h)) => (t, i, h),
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                // Toujours à l'écoute après la fermeture : un 2e Ctrl+C n'interrompt pas le
                // nettoyage (borné par `CLEANUP_WAIT`).
                loop {
                    tokio::select! {
                        _ = term.recv() => {}
                        _ = int.recv() => {}
                        _ = hup.recv() => {}
                    }
                    closer.close();
                }
            });
        })?;
    installed
        .recv()
        .unwrap_or_else(|_| Err(std::io::Error::other("fil des signaux arrêté")))
}

/// Crochet de test : `MA_TEST_HOLD_INDEX=<taille>` retient la première passe d'indexation d'un
/// fichier de cette taille à mi-parcours, images publiées, jusqu'à son annulation (comme le pont
/// de développement) : une indexation en cours que les tests du lanceur interrompent sans
/// dépendre du minutage.
#[cfg(feature = "test-hooks")]
fn test_hold_index() -> Option<ma_ts::test_hooks::Hold> {
    let len = std::env::var("MA_TEST_HOLD_INDEX").ok()?.parse().ok()?;
    Some(ma_ts::test_hooks::hold(
        len,
        ma_ts::test_hooks::HoldPoint::Published,
    ))
}

/// Exécute la ligne de commande hors mode fenêtre (voir [`run_window`]) ; `opener` ouvre le
/// navigateur (premier plan sans `--no-browser`) ; `notifier` montre les erreurs du lancement
/// quand la sortie d'erreur n'est pas un terminal.
pub async fn run(cli: Cli, opener: &dyn Opener, notifier: &dyn Notifier) -> ExitCode {
    run_with(cli, opener, &Report::for_stderr(notifier), config_dir()).await
}

/// [`run`] avec les erreurs dites par `report` et le dossier des réglages `config_dir`.
pub async fn run_with(
    cli: Cli,
    opener: &dyn Opener,
    report: &Report<'_>,
    config_dir: Option<PathBuf>,
) -> ExitCode {
    let Some(config_dir) = config_dir else {
        report.error("dossier des réglages introuvable : ni XDG_CONFIG_HOME ni HOME");
        return ExitCode::FAILURE;
    };
    // Premier plan de la 0.6 (`--browser` ; le mode fenêtre passe par `run_window`).
    let Foreground {
        no_browser,
        static_dir,
        ..
    } = cli.foreground;
    let opener = (!no_browser).then_some(opener);
    start(config_dir, static_dir, opener, report).await
}

/// Imprime `URL: <url>` (jeton compris : la sortie standard est celle de l'utilisateur qui a
/// lancé ; jamais sur la sortie d'erreur) ; puis ouvre le navigateur si `opener` (par la page de
/// lancement, voir [`browser`] : l'URL qui porte le jeton ne passe jamais en argument).
fn announce(bridge: &Bridge, opener: Option<&dyn Opener>, page_dir: &Path) {
    println!("URL: {}", bridge.url());
    let _ = std::io::stdout().flush();
    if let Some(o) = opener {
        let url = format!("http://{}{URL_PREFIX}/", bridge.addr());
        browser::open_app(o, &url, bridge.token(), page_dir, &mut std::io::stderr());
    }
}

/// Dossier de l'interface : `--static`, sinon `MA_APP_DIR` de la compilation.
fn static_dir(cli: Option<PathBuf>) -> Result<PathBuf, String> {
    let dir = cli
        .or_else(|| option_env!("MA_APP_DIR").map(PathBuf::from))
        .ok_or_else(|| {
            "dossier de l'interface inconnu (binaire construit sans MA_APP_DIR) : passer \
             --static DIR"
                .to_owned()
        })?;
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err(format!(
            "dossier de l'interface introuvable : {}",
            dir.display()
        ))
    }
}

/// Démarre le moteur et le pont (port libre, jeton aléatoire), puis sert jusqu'à l'arrêt.
async fn start(
    config_dir: PathBuf,
    static_cli: Option<PathBuf>,
    opener: Option<&dyn Opener>,
    report: &Report<'_>,
) -> ExitCode {
    let static_dir = match static_dir(static_cli) {
        Ok(d) => d,
        Err(e) => {
            report.error(&e);
            return ExitCode::from(USAGE_EXIT);
        }
    };
    let Some((engine, events, workspace)) = start_engine(config_dir.clone(), report) else {
        return ExitCode::FAILURE;
    };
    let cfg = BridgeConfig {
        port: 0,
        static_dir: Some(static_dir),
        dev_origin: None,
        auth: Auth::Random,
        mode: Mode::Foreground,
        version: VERSION.to_owned(),
    };
    let bridge = match Bridge::start(Arc::clone(&engine), events, cfg).await {
        Ok(b) => b,
        Err(e) => {
            report.error(&format!("démarrage du pont : {e}"));
            stop_engine(engine, workspace).await;
            return ExitCode::FAILURE;
        }
    };
    // Signaux installés avant l'impression de l'URL : un SIGTERM reçu dès qu'elle est lue
    // arrête proprement.
    // SIGHUP : terminal fermé ; sans gestionnaire, il tuerait le processus sans
    // nettoyage.
    let (mut term, mut int, mut hup) = match (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
        signal(SignalKind::hangup()),
    ) {
        (Ok(t), Ok(i), Ok(h)) => (t, i, h),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
            report.error(&format!("signaux d'arrêt : {e}"));
            bridge.shutdown().await;
            stop_engine(engine, workspace).await;
            return ExitCode::FAILURE;
        }
    };
    let page_dir = browser::page_dir(std::env::var_os("XDG_RUNTIME_DIR"), &config_dir);
    announce(&bridge, opener, &page_dir);
    let quit = bridge.quit_requested();
    tokio::select! {
        _ = int.recv() => {}
        _ = term.recv() => {}
        _ = hup.recv() => {}
        () = quit => {}
    }
    bridge.shutdown().await;
    browser::remove_launch_page(&page_dir);
    stop_engine(engine, workspace).await;
    ExitCode::SUCCESS
}

/// Moteur démarré sur l'espace de travail partagé, son récepteur d'événements et cet espace.
type Started = (Arc<Engine>, EventReceiver, Option<Arc<ma_store::Workspace>>);

/// Démarre le moteur (réglages dans `config_dir`, espace de travail partagé) ; échec dit par
/// `report`.
fn start_engine(config_dir: PathBuf, report: &Report<'_>) -> Option<Started> {
    let opts = EngineOptions {
        config_dir: Some(config_dir),
        // Espace partagé (`shared_workspace`), ouvert par le moteur avec son rapport de
        // nettoyage ; repris ci-dessous pour attendre la fin du nettoyage à l'arrêt.
        workspace: None,
        decoders: Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        resolver: Arc::new(ma_open::FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions {
            app: env!("CARGO_PKG_VERSION").to_owned(),
            ffmpeg: ma_ffmpeg::version(),
        },
        test: TestHooks::default(),
    };
    let (engine, events) = match Engine::start(opts) {
        Ok(started) => started,
        Err(e) => {
            report.error(&format!("démarrage du moteur : {}", StartFailure(&e)));
            ma_store::release_shared_workspace();
            return None;
        }
    };
    engine.sweep_unfinished_downloads();
    // Même `Arc` que celui du moteur (l'espace partagé est ouvert une fois par processus).
    let workspace = ma_store::shared_workspace().ok().map(|(w, _)| w);
    Some((Arc::new(engine), events, workspace))
}

/// [`stop_engine_now`] sur un fil bloquant.
async fn stop_engine(engine: Arc<Engine>, workspace: Option<Arc<ma_store::Workspace>>) {
    let _ = tokio::task::spawn_blocking(move || stop_engine_now(engine, workspace.as_ref())).await;
}

/// Lâche le moteur, attend (au plus [`CLEANUP_WAIT`] en tout) que ses fils de fermeture aient
/// lâché l'espace de travail partagé et celui d'un dossier personnalisé (`logs.work_dir`) :
/// bases de la session supprimées ; puis lâche l'espace personnalisé (dernier détenteur : verrou
/// rendu) et libère l'espace partagé (verrou). Bloquant.
fn stop_engine_now(engine: Arc<Engine>, workspace: Option<&Arc<ma_store::Workspace>>) {
    // Pris avant l'arrêt : le moteur le tient jusqu'à la fin de ses fils de fermeture.
    let custom = engine.custom_workspace();
    // `Engine::drop` arrête l'ordonnanceur et les fils du moteur (bloquant).
    drop(engine);
    let deadline = Instant::now() + CLEANUP_WAIT;
    let left = || deadline.saturating_duration_since(Instant::now());
    // Détenteurs restants attendus : la `static` de l'espace partagé et `ws` ; `ws` seul pour
    // l'espace personnalisé. Un appel encore en cours d'exécution au retour du pont ou de la
    // fenêtre tient le moteur (donc les espaces) jusqu'à sa fin : l'attente peut alors expirer,
    // et ses fichiers temporaires restent jusqu'au démarrage suivant qui ouvre ce dossier, qui
    // les supprime.
    let waits = workspace
        .map(|ws| (ws, 2))
        .into_iter()
        .chain(custom.as_ref().map(|ws| (ws, 1)));
    for (ws, baseline) in waits {
        if !wait_for_owners(ws, baseline, left()) {
            eprintln!(
                "arrêt : une opération en cours retient la session ; ses fichiers temporaires \
                 ({}) seront supprimés au prochain démarrage",
                ws.dir().display()
            );
        }
    }
    drop(custom);
    ma_store::release_shared_workspace();
}

/// Échec du démarrage du moteur, en clair.
struct StartFailure<'a>(&'a ma_engine::StartError);

impl std::fmt::Display for StartFailure<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ma_engine::StartError;
        let detail = |e: &ma_engine::api::ApiError| {
            let m = e.message();
            let params: Vec<String> = m
                .params
                .iter()
                .map(|(k, v)| format!("{k} = {v:?}"))
                .collect();
            if params.is_empty() {
                m.id
            } else {
                format!("{}, {}", m.id, params.join(", "))
            }
        };
        match self.0 {
            StartError::Workspace(e) => {
                write!(f, "dossier de travail indisponible ({})", detail(e))
            }
            StartError::ConfigDirMissing => {
                write!(
                    f,
                    "dossier des réglages introuvable (ni XDG_CONFIG_HOME ni HOME)"
                )
            }
            StartError::Internal(e) => write!(f, "erreur interne ({})", detail(e)),
        }
    }
}

/// Dossier des réglages de `media-analyzer` selon l'environnement.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    ma_engine::settings::config_dir_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::tests::Recorder;
    use std::ffi::{OsStr, OsString};
    use std::sync::Mutex;

    /// Navigateur de test : garde les cibles ouvertes.
    #[derive(Default)]
    struct Opened(Mutex<Vec<OsString>>);

    impl Opener for Opened {
        fn open(&self, target: &OsStr) -> std::io::Result<()> {
            self.0.lock().unwrap().push(target.to_owned());
            Ok(())
        }
    }

    impl Opened {
        fn targets(&self) -> Vec<OsString> {
            self.0.lock().unwrap().clone()
        }
    }

    /// Échec du démarrage du moteur, en clair, pour chaque cas.
    #[test]
    fn start_failures_are_spelled_out() {
        use ma_engine::StartError;
        use ma_engine::api::{ApiError, MsgRef, ParamValue};
        let msg = |params: Vec<(String, ParamValue)>| MsgRef {
            id: "api-internal".into(),
            params,
        };
        let internal = ApiError::Internal {
            message: msg(vec![]),
        };
        assert_eq!(
            StartFailure(&StartError::Internal(internal)).to_string(),
            "erreur interne (api-internal)"
        );
        let workspace = ApiError::Workspace {
            message: msg(vec![("path".into(), ParamValue::Text("/w".into()))]),
        };
        assert_eq!(
            StartFailure(&StartError::Workspace(workspace)).to_string(),
            "dossier de travail indisponible (api-internal, path = Text(\"/w\"))"
        );
        assert_eq!(
            StartFailure(&StartError::ConfigDirMissing).to_string(),
            "dossier des réglages introuvable (ni XDG_CONFIG_HOME ni HOME)"
        );
    }

    /// Revue finale (paquets 0.6) I3 : lancé depuis le menu (sortie d'erreur hors terminal), une
    /// erreur du lancement est aussi notifiée ; dans un terminal, elle ne l'est pas.
    #[tokio::test]
    async fn launch_errors_are_notified_without_a_terminal() {
        let no_browser = Opened::default();
        for terminal in [false, true] {
            let rec = Recorder::default();
            let cli = Cli::try_parse_from(["media-analyzer", "--browser"]).unwrap();
            let code = run_with(cli, &no_browser, &Report::new(&rec, terminal), None).await;
            assert_eq!(code, ExitCode::FAILURE);
            let want = if terminal {
                vec![]
            } else {
                vec!["dossier des réglages introuvable : ni XDG_CONFIG_HOME ni HOME".to_owned()]
            };
            assert_eq!(rec.messages(), want);
        }
        assert_eq!(no_browser.targets(), Vec::<OsString>::new());
    }

    /// Reports de la 0.6 : à l'arrêt, le binaire attend aussi le nettoyage d'un dossier de
    /// travail personnalisé (`logs.work_dir`). Ici, un détenteur de son espace (comme un fil de
    /// fermeture détaché du moteur) le lâche 300 ms après l'arrêt : `stop_engine_now` ne rend la
    /// main qu'ensuite, base supprimée et verrou rendu.
    #[test]
    fn custom_work_dir_is_cleaned_before_exit() {
        let config = tempfile::tempdir().unwrap();
        let custom = tempfile::tempdir().unwrap();
        std::fs::write(
            config.path().join("settings.toml"),
            format!(
                "version = 1\n[logs]\nwork_dir = {:?}\n",
                custom.path().to_str().unwrap()
            ),
        )
        .unwrap();
        let shared = Arc::new(ma_store::Workspace::temporary().unwrap());
        let (engine, _events) = Engine::start(EngineOptions {
            config_dir: Some(config.path().to_owned()),
            workspace: Some(Arc::clone(&shared)),
            decoders: Arc::new(ma_ffmpeg::FfmpegFactory::default()),
            resolver: Arc::new(ma_open::FsResolver),
            downloads_dir: None,
            versions: ma_engine::Versions::default(),
            test: TestHooks::default(),
        })
        .unwrap();
        engine.open(&ma_testkit::corpus_file("ts_ref"), None);
        let t0 = Instant::now();
        while engine.session().state != ma_engine::api::SessionState::Ready {
            assert!(
                t0.elapsed() < Duration::from_secs(30),
                "{:?}",
                engine.session()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let prefix = format!("ma-{}-", std::process::id());
        let ours = || -> Vec<String> {
            std::fs::read_dir(custom.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(&prefix))
                .collect()
        };
        let files = ours();
        let has_ext = |ext: &str| {
            files
                .iter()
                .any(|f| Path::new(f).extension().is_some_and(|e| e == ext))
        };
        assert!(has_ext("sqlite") && has_ext("lock"), "{files:?}");
        let held = engine
            .custom_workspace()
            .expect("espace personnalisé ouvert");
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        stop_engine_now(Arc::new(engine), None);
        assert_eq!(ours(), Vec::<String>::new(), "fichiers restés");
        late.join().unwrap();
        drop(shared);
    }

    #[test]
    fn wait_for_owners_returns_once_clones_are_dropped() {
        let a = Arc::new(());
        let held = Arc::clone(&a);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(held);
        });
        assert!(wait_for_owners(&a, 1, Duration::from_secs(5)));
        assert_eq!(Arc::strong_count(&a), 1);
        t.join().unwrap();
    }

    #[test]
    fn wait_for_owners_gives_up_after_the_timeout() {
        let a = Arc::new(());
        let _held = Arc::clone(&a);
        let t0 = Instant::now();
        assert!(!wait_for_owners(&a, 1, Duration::from_millis(50)));
        assert!(t0.elapsed() >= Duration::from_millis(50));
    }

    #[test]
    fn bare_command_selects_window() {
        let c = Cli::try_parse_from(["media-analyzer"]).unwrap();
        assert!(c.is_window());
        assert_eq!(c.window_path(), None);
        // L'interface d'un autre dossier vaut aussi pour la fenêtre.
        let c = Cli::try_parse_from(["media-analyzer", "--static", "d"]).unwrap();
        assert!(c.is_window());
        assert_eq!(c.foreground.static_dir.as_deref(), Some(Path::new("d")));
    }

    #[test]
    fn file_argument_selects_window() {
        let c = Cli::try_parse_from(["media-analyzer", "/« dossier é »/l'essai 1.ts"]).unwrap();
        assert!(c.is_window());
        assert_eq!(
            c.window_path(),
            Some(Path::new("/« dossier é »/l'essai 1.ts"))
        );
        // Un nom qui commence par `-` passe après `--`.
        let c = Cli::try_parse_from(["media-analyzer", "--", "-x.ts"]).unwrap();
        assert_eq!(c.window_path(), Some(Path::new("-x.ts")));
    }

    #[test]
    fn browser_flag_keeps_0_6_options() {
        let c = Cli::try_parse_from([
            "media-analyzer",
            "--browser",
            "--no-browser",
            "--static",
            "d",
        ])
        .unwrap();
        assert!(!c.is_window());
        assert_eq!(c.window_path(), None);
        assert!(c.foreground.browser);
        assert!(c.foreground.no_browser);
        assert_eq!(c.foreground.static_dir.as_deref(), Some(Path::new("d")));
    }

    /// Sous-commandes et `--port` retirés : erreurs d'usage, jamais la fenêtre ; un fichier
    /// qui porte leur nom s'ouvre par un chemin explicite.
    #[test]
    fn removed_subcommands_and_port_are_rejected() {
        for args in [
            &["media-analyzer", "serve"][..],
            &["media-analyzer", "url"],
            &["media-analyzer", "serve", "--port", "1"],
            &["media-analyzer", "--browser", "--port", "1"],
            &["media-analyzer", "--port", "1"],
        ] {
            assert!(Cli::try_parse_from(args).is_err(), "{args:?}");
        }
        let e = Cli::try_parse_from(["media-analyzer", "serve"])
            .unwrap_err()
            .to_string();
        assert!(e.contains("sous-commande retirée"), "{e}");
        let c = Cli::try_parse_from(["media-analyzer", "./serve"]).unwrap();
        assert_eq!(c.window_path(), Some(Path::new("./serve")));
    }

    #[test]
    fn browser_options_need_browser() {
        for args in [
            &["media-analyzer", "--no-browser"][..],
            &["media-analyzer", "--browser", "f.ts"],
        ] {
            let e = Cli::try_parse_from(args).unwrap_err().to_string();
            assert!(e.contains("--browser"), "{args:?} : {e}");
        }
        // Avec un fichier, une option de `--browser` est refusée aussi.
        assert!(Cli::try_parse_from(["media-analyzer", "--no-browser", "f.ts"]).is_err());
    }

    #[test]
    fn a_display_needs_display_or_wayland_display() {
        let some = |v: &str| Some(OsString::from(v));
        assert!(has_display(some(":0"), None));
        assert!(has_display(None, some("wayland-0")));
        assert!(has_display(some(""), some("wayland-0")));
        assert!(!has_display(None, None));
        assert!(!has_display(some(""), some("")));
    }

    /// 2e commande : son fichier, relatif à son dossier courant, en chemin absolu ; rien pour
    /// une commande sans fichier, d'un autre mode ou illisible.
    #[test]
    fn forwarded_path_is_resolved_against_the_second_cwd() {
        let argv = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
        assert_eq!(
            forwarded_path(
                &argv(&["/usr/bin/media-analyzer", "l'essai 1.ts"]),
                "/« d é »"
            ),
            Some(PathBuf::from("/« d é »/l'essai 1.ts"))
        );
        assert_eq!(
            forwarded_path(&argv(&["media-analyzer", "/a/b.ts"]), "/ailleurs"),
            Some(PathBuf::from("/a/b.ts"))
        );
        for a in [
            &["media-analyzer"][..],
            &["media-analyzer", "--browser"],
            &["media-analyzer", "serve"],
            &["media-analyzer", "--inconnue"],
        ] {
            assert_eq!(forwarded_path(&argv(a), "/d"), None, "{a:?}");
        }
    }

    /// Fenêtre impossible (pas d'affichage) : code 1, message qui propose `--browser`,
    /// notifié hors terminal ; vérifié avant tout le reste (réglages, interface).
    #[test]
    fn window_without_display_suggests_browser_mode() {
        let rec = Recorder::default();
        let cli = Cli::try_parse_from(["media-analyzer", "f.ts"]).unwrap();
        let code = run_window_with(&cli, &Report::new(&rec, false), None, false);
        assert_eq!(code, ExitCode::FAILURE);
        let got = rec.messages();
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(
            got[0].contains("relancer avec media-analyzer --browser"),
            "{got:?}"
        );
    }

    /// Revue finale (I1) : `tao` panique quand l'affichage désigné est inutilisable ; la
    /// panique est attrapée et dite en français avec `--browser`, notifiée hors terminal.
    #[test]
    fn window_open_panic_suggests_browser_mode() {
        let rec = Recorder::default();
        let got: Option<()> =
            open_or_report(&Report::new(&rec, false), || -> Result<(), String> {
                panic!("Failed to initialize gtk backend!")
            });
        assert_eq!(got, None);
        assert_eq!(
            rec.messages(),
            [format!("{UNUSABLE_DISPLAY} ; {RETRY_BROWSER}")]
        );
        let rec = Recorder::default();
        let got: Option<()> = open_or_report(&Report::new(&rec, false), || Err("échec de Tauri"));
        assert_eq!(got, None);
        assert_eq!(
            rec.messages(),
            [format!("échec de Tauri ; {RETRY_BROWSER}")]
        );
        let rec = Recorder::default();
        assert_eq!(
            open_or_report(&Report::new(&rec, false), || Ok::<_, String>(7)),
            Some(7)
        );
        assert_eq!(rec.messages(), Vec::<String>::new());
    }

    #[test]
    fn quiet_catch_returns_the_value_or_none() {
        assert_eq!(quiet_catch(|| 3), Some(3));
        assert_eq!(quiet_catch(|| -> u8 { panic!("tue") }), None);
    }

    /// Fenêtre : réglages introuvables (code 1) ou interface absente (usage, code 2), dits
    /// avant d'ouvrir la fenêtre.
    #[test]
    fn window_launch_errors_come_before_the_window() {
        let rec = Recorder::default();
        let cli = Cli::try_parse_from(["media-analyzer"]).unwrap();
        let code = run_window_with(&cli, &Report::new(&rec, false), None, true);
        assert_eq!(code, ExitCode::FAILURE);
        assert_eq!(
            rec.messages(),
            ["dossier des réglages introuvable : ni XDG_CONFIG_HOME ni HOME"]
        );
        let config = tempfile::tempdir().unwrap();
        let dir = config.path().join("media-analyzer");
        let missing = dir.join("absent");
        let rec = Recorder::default();
        let cli =
            Cli::try_parse_from(["media-analyzer", "--static", missing.to_str().unwrap()]).unwrap();
        let code = run_window_with(&cli, &Report::new(&rec, false), Some(dir), true);
        assert_eq!(code, ExitCode::from(USAGE_EXIT));
        assert_eq!(
            rec.messages(),
            [format!(
                "dossier de l'interface introuvable : {}",
                missing.display()
            )]
        );
    }

    #[test]
    fn cli_parses_the_two_forms() {
        let c = Cli::try_parse_from(["media-analyzer", "--browser", "--no-browser"]).unwrap();
        assert!(c.foreground.browser && c.foreground.no_browser);
        let c = Cli::try_parse_from(["media-analyzer", "f.ts"]).unwrap();
        assert!(c.is_window());
    }
}
