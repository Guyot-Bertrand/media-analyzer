//! Fenêtre de bureau de M6b : adaptateur Tauri 2 du répartiteur `ma_engine::api::dispatch`,
//! sans logique métier. Les appels du contrat passent par la commande `engine_call`
//! (`call_json`), les octets par le protocole `frame://` (`call_bytes`, voir [`frame`]), les
//! événements du moteur par l'événement Tauri `ma-engine` (`event_json`, voir [`events`]) ; les
//! services de l'hôte reprennent les fonctions publiques du pont (`stat_path`, `complete_path`,
//! `list_dir`). L'interface est lue sur le disque ([`assets::DiskAssets`]) : la compilation ne
//! dépend jamais de `app/dist`. Aucun port ouvert, aucun jeton : un seul client, la fenêtre.
//!
//! Commandes (noms appelés par l'interface) : `engine_call`, `host_stat`, `host_complete`,
//! `host_list`, `host_home`, `host_info`, `host_quit`, `open_dialog`, `take_initial_path` ;
//! avec la feature `test-hooks` seulement, `test_drop` et `test_frame_stats`. Événements émis vers la fenêtre :
//! `ma-engine`, `ma-open-path`, `ma-drop`, `ma-drag`. Avant les scripts de la page, la locale du
//! système lue dans l'environnement est posée dans `window.__MA_SYSTEM_LANG` (module `locale`).
//!
//! Lancement en deux temps ([`Window`]) : [`Window::open`] construit l'application, dont le
//! greffon `tauri-plugin-single-instance` ; une 2e instance y passe ses arguments à la première
//! et sort (code 0) **avant** que l'appelant ne démarre un moteur. [`Window::run`] monte ensuite
//! le moteur et bloque jusqu'à la fermeture. La fenêtre ne navigue que dans l'interface
//! ([`APP_ORIGIN`]).

pub mod assets;
mod commands;
pub mod events;
pub mod frame;
mod locale;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use ma_engine::Engine;
use ma_engine::events::EventReceiver;
use tauri::{App, AppHandle, Manager, RunEvent, Runtime};

pub use commands::{CallError, ErrorKind, HostInfo, TransportError};
pub use events::{DropPayload, OpenPathPayload, open_path};
#[cfg(feature = "test-hooks")]
pub use events::{read_test_log, test_log};

/// Étiquette de la fenêtre de l'application (`tauri.conf.json`, capacités).
pub const MAIN_WINDOW: &str = "main";

/// Origine de l'interface dans la fenêtre (Linux) : seule destination de navigation permise,
/// seule origine admise par les réponses de `frame://`.
pub const APP_ORIGIN: &str = "tauri://localhost";

/// Réglages de la fenêtre.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopConfig {
    /// Dossier de l'interface construite (`--static`, sinon `MA_APP_DIR`), lu par
    /// [`assets::DiskAssets`].
    pub static_dir: PathBuf,
    /// Fichier passé à la commande, rendu une fois par `take_initial_path`.
    pub initial_path: Option<PathBuf>,
    /// Version rendue par `host_info` (`env!("CARGO_PKG_VERSION")` de l'appelant).
    pub version: String,
}

/// Échec de la fenêtre.
#[derive(Debug)]
pub enum DesktopError {
    /// Tauri n'a pas pu construire l'application (`WebKitGTK`, affichage…).
    Tauri(tauri::Error),
}

impl std::fmt::Display for DesktopError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DesktopError::Tauri(e) => write!(f, "ouverture de la fenêtre : {e}"),
        }
    }
}

impl std::error::Error for DesktopError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            DesktopError::Tauri(e) => Some(e),
        }
    }
}

/// État de l'application partagé par les commandes et le protocole `frame://`.
pub(crate) struct Desktop {
    /// Moteur, lâché à la sortie de la boucle ([`release`]) : Tauri garde son état au-delà
    /// (vue détruite plus tard, copies de l'application), le moteur doit pouvoir s'arrêter.
    engine: RwLock<Option<Arc<Engine>>>,
    pub version: String,
    /// Fichier passé à la commande, pris une seule fois (`take_initial_path`) ; un fichier d'une
    /// 2e commande reçu avant prime sur lui (le dernier demandé gagne).
    pub initial_path: Mutex<Option<PathBuf>>,
    /// Fichier reçu d'une 2e commande, et si l'interface est prête à le recevoir.
    pub forwarded: Mutex<Forwarded>,
}

/// Fichier d'une 2e commande : gardé tant que l'interface n'a pas lu `take_initial_path` (elle
/// s'abonne à `ma-open-path` avant), émis ensuite.
#[derive(Debug, Default)]
pub(crate) struct Forwarded {
    /// `take_initial_path` a été appelée : l'interface écoute `ma-open-path`.
    pub ready: bool,
    /// Dernier fichier reçu avant ce moment, rendu par `take_initial_path` (une seule fois).
    pub pending: Option<PathBuf>,
}

impl Desktop {
    /// Le moteur, `None` après la sortie.
    pub fn engine(&self) -> Option<Arc<Engine>> {
        self.engine
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Erreur d'un appel arrivé après la sortie (moteur lâché).
pub(crate) fn stopped() -> TransportError {
    TransportError::new(ErrorKind::Other, "application arrêtée".into())
}

/// Lâche le moteur de l'application (sans effet si elle n'a pas d'état).
fn release<R: Runtime>(app: &AppHandle<R>) {
    if let Some(desktop) = app.try_state::<Desktop>() {
        desktop
            .engine
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

/// Récepteur des événements du moteur, en attente du démarrage de la boucle (le crochet
/// `setup` le prend pour lancer le fil des événements).
struct PendingEvents(Mutex<Option<EventReceiver>>);

/// Application prête pour `.build(context(…))` puis `.run(…)` : greffon du dialogue, état,
/// commandes, protocole `frame://`, relais des événements du moteur (fil lancé à la
/// construction) et du dépôt de fichiers.
#[must_use]
pub fn build(
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) -> tauri::Builder<tauri::Wry> {
    setup(tauri::Builder::default(), engine, events, cfg)
}

/// Contexte de l'application (`tauri.conf.json`, capacités, icône), l'interface lue dans
/// `static_dir` ([`assets::DiskAssets`]).
#[must_use]
pub fn context(static_dir: PathBuf) -> tauri::Context<tauri::Wry> {
    let mut context = tauri::generate_context!();
    context.set_assets(Box::new(assets::DiskAssets::new(static_dir)));
    context
}

/// Fichier d'une 2e commande `media-analyzer …`, d'après ses arguments (`argv`, programme
/// compris) et son dossier courant (`cwd`) ; `None` : rien à ouvrir (fenêtre seulement passée
/// au premier plan).
pub trait ForwardedPath:
    Fn(Vec<String>, String) -> Option<PathBuf> + Send + Sync + 'static
{
}

impl<F: Fn(Vec<String>, String) -> Option<PathBuf> + Send + Sync + 'static> ForwardedPath for F {}

/// Application construite, fenêtre pas encore ouverte (voir la documentation de la crate).
pub struct Window {
    app: App<tauri::Wry>,
    cfg: DesktopConfig,
    /// Fermeture demandée par un [`Closer`] (voir [`run_app`]).
    close_requested: Arc<AtomicBool>,
}

impl Window {
    /// Construit l'application (interface lue dans `cfg.static_dir`). Une 2e instance passe ici
    /// ses arguments à l'instance en cours et **sort du processus** (code 0) ; l'instance en
    /// cours lit le fichier qu'ils désignent par `forward`, l'émet sous `ma-open-path` et passe
    /// sa fenêtre au premier plan.
    ///
    /// # Errors
    /// [`DesktopError::Tauri`] si l'application ne se construit pas (`WebKitGTK`, affichage…).
    pub fn open(cfg: DesktopConfig, forward: impl ForwardedPath) -> Result<Window, DesktopError> {
        let ctx = context(cfg.static_dir.clone());
        // Greffon de l'instance unique en premier : la 2e instance sort avant tout le reste.
        let app = base(
            tauri::Builder::default().plugin(tauri_plugin_single_instance::init(
                move |app, argv, cwd| second_instance(app, forward(argv, cwd).as_deref()),
            )),
        )
        .build(ctx)
        .map_err(DesktopError::Tauri)?;
        Ok(Window {
            app,
            cfg,
            close_requested: Arc::default(),
        })
    }

    /// De quoi fermer la fenêtre depuis un autre fil (signal d'arrêt), à prendre avant
    /// [`Window::run`].
    #[must_use]
    pub fn closer(&self) -> Closer {
        Closer {
            app: self.app.handle().clone(),
            requested: Arc::clone(&self.close_requested),
        }
    }

    /// Monte le moteur, ouvre la fenêtre et bloque jusqu'à sa fermeture. Au retour,
    /// l'application ne tient plus le moteur (fil des événements arrêté, état lâché), sauf un
    /// appel encore en cours d'exécution.
    pub fn run(self, engine: Arc<Engine>, events: EventReceiver) {
        attach(&self.app, engine, events, self.cfg);
        run_app(self.app, self.close_requested);
    }
}

/// Ferme la fenêtre de l'application depuis n'importe quel fil, comme « Quitter
/// l'application » : la boucle de [`Window::run`] sort alors par le même chemin (fil des
/// événements arrêté, moteur lâché). Sans effet si la fenêtre est déjà fermée. Une demande
/// reçue avant que la fenêtre existe (signal d'arrêt au démarrage) est gardée : la fenêtre se
/// ferme dès sa création, au lancement de la boucle de [`Window::run`].
#[derive(Clone)]
pub struct Closer {
    app: AppHandle<tauri::Wry>,
    requested: Arc<AtomicBool>,
}

impl Closer {
    pub fn close(&self) {
        // Demande notée avant de chercher la fenêtre : ou bien la fenêtre existe ici, ou bien
        // `run_app` lira la demande après l'avoir créée (ordre `SeqCst` des deux côtés).
        self.requested.store(true, Ordering::SeqCst);
        close_main(&self.app);
    }
}

/// Ferme la fenêtre principale si elle existe encore (jamais `AppHandle::exit`, qui termine le
/// processus si la boucle est déjà finie, en plein nettoyage).
pub(crate) fn close_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.close();
    }
}

/// Instance en cours, à l'arrivée d'une 2e commande : émet `path` sous `ma-open-path` s'il y en
/// a un, puis passe la fenêtre au premier plan.
pub(crate) fn second_instance<R: Runtime>(app: &AppHandle<R>, path: Option<&Path>) {
    if let Some(path) = path {
        events::open_path(app, path);
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        // Au mieux : un gestionnaire de fenêtres peut refuser le premier plan.
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Vrai si `url` est dans l'interface de l'application ([`APP_ORIGIN`]).
pub(crate) fn is_app_origin(url: &tauri::Url) -> bool {
    url.scheme() == "tauri" && url.host_str() == Some("localhost") && url.port().is_none()
}

/// Boucle de l'application jusqu'à sa sortie ; arrête alors le fil des événements et lâche le
/// moteur. Fermeture demandée (`close_requested`) avant la création de la fenêtre, qui a lieu
/// au lancement de la boucle : la fenêtre est fermée dès qu'elle existe (`Ready`).
fn run_app<R: Runtime>(app: App<R>, close_requested: Arc<AtomicBool>) {
    app.run_return(move |app, event| match event {
        RunEvent::Ready if close_requested.load(Ordering::SeqCst) => close_main(app),
        RunEvent::Exit => {
            events::stop(app);
            release(app);
        }
        _ => {}
    });
}

/// Monte l'adaptateur sur `builder` (runtime réel ou simulé par `tauri::test`).
fn setup<R: Runtime>(
    builder: tauri::Builder<R>,
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) -> tauri::Builder<R> {
    let (desktop, pending) = state(engine, events, cfg);
    base(builder).manage(desktop).manage(pending)
}

/// État de l'application sur une application déjà construite ([`Window::run`]).
fn attach<R: Runtime>(
    app: &App<R>,
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) {
    let (desktop, pending) = state(engine, events, cfg);
    app.manage(desktop);
    app.manage(pending);
}

fn state(
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) -> (Desktop, PendingEvents) {
    let desktop = Desktop {
        engine: RwLock::new(Some(engine)),
        version: cfg.version,
        initial_path: Mutex::new(cfg.initial_path),
        forwarded: Mutex::new(Forwarded::default()),
    };
    (desktop, PendingEvents(Mutex::new(Some(events))))
}

/// L'adaptateur sans son état : greffons, relais des événements du moteur (lancé au démarrage
/// de la boucle), protocole `frame://`, dépôt de fichiers, commandes.
fn base<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    // Crochet des tests bout en bout : appels de `console.error` de la page relevés dès avant ses
    // scripts (`window.__maConsoleErrors`), lus par les tests, qui échouent s'il y en a.
    #[cfg(feature = "test-hooks")]
    let builder = builder.plugin(
        tauri::plugin::Builder::<R>::new("ma-test-console")
            .js_init_script(CONSOLE_GUARD.to_owned())
            .build(),
    );
    // Locale du système lue dans l'environnement, posée avant les scripts de la page (voir
    // [`locale`]) : la langue de l'interface est juste dès le premier rendu.
    let system = locale::system_locale(|name| std::env::var(name).ok());
    builder
        .plugin(
            tauri::plugin::Builder::<R>::new("ma-system-locale")
                .js_init_script(locale::init_script(&system))
                .build(),
        )
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri::plugin::Builder::<R>::new("ma-navigation")
                .on_navigation(|_, url| is_app_origin(url))
                .build(),
        )
        .setup(|app| {
            let events = app
                .state::<PendingEvents>()
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(events) = events {
                let pump = events::spawn(app.handle().clone(), events)?;
                app.manage(pump);
            }
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("frame", |ctx, request, responder| {
            frame::serve_blocking(
                ctx.app_handle().state::<Desktop>().engine(),
                ctx.webview_label().to_owned(),
                request.uri().to_string(),
                move |response| responder.respond(response),
            );
        })
        .on_window_event(on_window_event)
        .invoke_handler(commands::handler())
}

/// Script injecté sous `test-hooks` avant ceux de la page : chaque appel de `console.error` est
/// gardé (texte des arguments) dans `window.__maConsoleErrors`, puis transmis à l'original.
#[cfg(feature = "test-hooks")]
const CONSOLE_GUARD: &str = "(() => {\n\
  const seen = [];\n\
  Object.defineProperty(window, '__maConsoleErrors', { value: seen });\n\
  const original = console.error.bind(console);\n\
  console.error = (...args) => {\n\
    seen.push(args.map((a) => (a instanceof Error ? `${a.name}: ${a.message}` : String(a))).join(' '));\n\
    original(...args);\n\
  };\n\
})();\n";

/// Événements de la fenêtre : un dépôt terminé est émis sous `ma-drop`, l'entrée et la sortie des
/// fichiers sous `ma-drag`.
fn on_window_event<R: Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    if let Some(over) = events::drag_state(event) {
        events::emit_drag(window.app_handle(), over);
    }
    if let Some(paths) = events::dropped_paths(event) {
        events::emit_drop(window.app_handle(), paths);
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests;
