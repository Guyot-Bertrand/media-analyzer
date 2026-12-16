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
//! avec la feature `test-hooks` seulement, `test_drop`. Événements émis vers la fenêtre :
//! `ma-engine`, `ma-open-path`, `ma-drop`.

pub mod assets;
mod commands;
pub mod events;
pub mod frame;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ma_engine::Engine;
use ma_engine::events::EventReceiver;
use tauri::{App, Manager, RunEvent, Runtime};

pub use commands::{CallError, ErrorKind, HostInfo, TransportError};
pub use events::{DropPayload, OpenPathPayload, open_path};
#[cfg(feature = "test-hooks")]
pub use events::{read_test_log, test_log};

/// Étiquette de la fenêtre de l'application (`tauri.conf.json`, capacités).
pub const MAIN_WINDOW: &str = "main";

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
    pub engine: Arc<Engine>,
    pub version: String,
    /// Fichier passé à la commande, pris une seule fois (`take_initial_path`).
    pub initial_path: Mutex<Option<PathBuf>>,
}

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

/// Ouvre la fenêtre et bloque jusqu'à sa fermeture. Au retour, l'application ne tient plus le
/// moteur (fil des événements arrêté, état lâché), sauf un appel encore en cours d'exécution.
///
/// # Errors
/// [`DesktopError::Tauri`] si l'application ne se construit pas (pas d'affichage, `WebKitGTK`).
pub fn run(
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) -> Result<(), DesktopError> {
    let ctx = context(cfg.static_dir.clone());
    let app = build(engine, events, cfg)
        .build(ctx)
        .map_err(DesktopError::Tauri)?;
    run_app(app);
    Ok(())
}

/// Boucle de l'application jusqu'à sa sortie ; arrête alors le fil des événements.
fn run_app<R: Runtime>(app: App<R>) {
    app.run_return(|app, event| {
        if let RunEvent::Exit = event {
            events::stop(app);
        }
    });
}

/// Monte l'adaptateur sur `builder` (runtime réel ou simulé par `tauri::test`).
fn setup<R: Runtime>(
    builder: tauri::Builder<R>,
    engine: Arc<Engine>,
    events: EventReceiver,
    cfg: DesktopConfig,
) -> tauri::Builder<R> {
    builder
        .plugin(tauri_plugin_dialog::init())
        .manage(Desktop {
            engine,
            version: cfg.version,
            initial_path: Mutex::new(cfg.initial_path),
        })
        .setup(move |app| {
            let pump = events::spawn(app.handle().clone(), events)?;
            app.manage(pump);
            Ok(())
        })
        .register_asynchronous_uri_scheme_protocol("frame", |ctx, request, responder| {
            frame::serve_blocking(
                Arc::clone(&ctx.app_handle().state::<Desktop>().engine),
                ctx.webview_label().to_owned(),
                request.uri().to_string(),
                move |response| responder.respond(response),
            );
        })
        .on_window_event(on_window_event)
        .invoke_handler(commands::handler())
}

/// Événements de la fenêtre : un dépôt terminé est émis sous `ma-drop`.
fn on_window_event<R: Runtime>(window: &tauri::Window<R>, event: &tauri::WindowEvent) {
    if let Some(paths) = events::dropped_paths(event) {
        events::emit_drop(window.app_handle(), paths);
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests;
