//! Événements Tauri émis vers la fenêtre de l'application :
//! - `ma-engine` : événement du moteur (`Event` du contrat, `event_json`), relayé par le fil
//!   `ma-desktop-events` ; émis même si l'interface n'écoute pas encore (elle relit l'état à son
//!   abonnement, comme un client du pont à sa connexion) ;
//! - `ma-open-path` : `{ path }`, fichier reçu d'une 2e commande `media-analyzer <fichier>`
//!   ([`open_path`], appelé par le lancement) ;
//! - `ma-drop` : `{ paths }`, fichiers déposés sur la fenêtre (`WindowEvent::DragDrop`, état
//!   « déposé » seulement ; commande `test_drop` avec la feature `test-hooks`) ;
//! - `ma-drag` : `{ over }`, fichiers qui entrent dans la fenêtre ou en sortent (surlignage).
//!
//! Avec la feature `test-hooks`, chaque chemin reçu (fichier de la commande pris, `ma-open-path`
//! et `ma-drop` émis) et chaque événement du moteur relayé (`{ "event": "engine", "payload" }`)
//! est aussi écrit en une ligne JSON dans le fichier de `MA_TEST_LOG` (`test_log`, relu par
//! `read_test_log`).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use ma_engine::api::dispatch::event_json;
use ma_engine::events::EventReceiver;
use serde::Serialize;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, Runtime, WindowEvent};

use crate::{Desktop, MAIN_WINDOW};

/// Nom de l'événement Tauri d'un événement du moteur.
pub const ENGINE_EVENT: &str = "ma-engine";
/// Nom de l'événement Tauri d'un fichier reçu d'une 2e commande.
pub const OPEN_PATH_EVENT: &str = "ma-open-path";
/// Nom de l'événement Tauri d'un dépôt de fichiers.
pub const DROP_EVENT: &str = "ma-drop";
/// Nom de l'événement Tauri du survol de la fenêtre par des fichiers (surlignage de l'interface).
pub const DRAG_EVENT: &str = "ma-drag";

/// Attente d'un événement par le fil `ma-desktop-events` avant de relire le signal d'arrêt.
const EVENT_POLL: Duration = Duration::from_millis(100);

/// Charge de `ma-open-path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct OpenPathPayload {
    pub path: String,
}

/// Charge de `ma-drop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct DropPayload {
    pub paths: Vec<String>,
}

/// Charge de `ma-drag` : `over` vrai tant que des fichiers survolent la fenêtre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct DragPayload {
    pub over: bool,
}

/// Fil des événements du moteur, géré par l'application (arrêté par [`stop`]).
pub(crate) struct Pump {
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// Lance le fil `ma-desktop-events` : chaque événement de `events` est émis vers la fenêtre
/// sous [`ENGINE_EVENT`].
pub(crate) fn spawn<R: Runtime>(app: AppHandle<R>, events: EventReceiver) -> std::io::Result<Pump> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("ma-desktop-events".into())
        .spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                if let Some(event) = events.recv_timeout(EVENT_POLL) {
                    let payload = event_json(&event);
                    #[cfg(feature = "test-hooks")]
                    test_log("engine", &serde_json::json!({ "payload": payload }));
                    // Fenêtre déjà fermée : l'événement n'a plus de destinataire.
                    let _ = app.emit_to(MAIN_WINDOW, ENGINE_EVENT, payload);
                }
            }
        })?;
    Ok(Pump {
        stop,
        thread: Mutex::new(Some(thread)),
    })
}

#[cfg(test)]
impl Pump {
    /// Vrai si le fil a été arrêté et attendu.
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
            && self
                .thread
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
    }
}

/// Arrête le fil des événements et attend sa fin (sans effet s'il n'a pas été lancé ou s'il est
/// déjà arrêté) : il lâche alors le récepteur d'événements et sa copie de l'application.
pub(crate) fn stop<R: Runtime>(app: &AppHandle<R>) {
    let Some(pump) = app.try_state::<Pump>() else {
        return;
    };
    pump.stop.store(true, Ordering::Relaxed);
    let thread = pump
        .thread
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(thread) = thread {
        let _ = thread.join();
    }
}

/// Chemins d'un dépôt terminé (`DragDropEvent::Drop`) ; `None` pour tout autre événement
/// (survol, entrée, sortie de la zone).
pub(crate) fn dropped_paths(event: &WindowEvent) -> Option<Vec<String>> {
    match event {
        WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
            Some(paths.iter().map(|p| lossy(p)).collect())
        }
        _ => None,
    }
}

/// État du survol d'un glisser-déposer : `Some(true)` à l'entrée dans la fenêtre, `Some(false)` à
/// la sortie ou au dépôt, `None` pour le survol qui se poursuit.
pub(crate) fn drag_state(event: &WindowEvent) -> Option<bool> {
    match event {
        WindowEvent::DragDrop(DragDropEvent::Enter { .. }) => Some(true),
        WindowEvent::DragDrop(DragDropEvent::Leave | DragDropEvent::Drop { .. }) => Some(false),
        _ => None,
    }
}

/// Émet [`DRAG_EVENT`] vers la fenêtre.
pub(crate) fn emit_drag<R: Runtime>(app: &AppHandle<R>, over: bool) {
    let _ = app.emit_to(MAIN_WINDOW, DRAG_EVENT, DragPayload { over });
}

/// Émet [`DROP_EVENT`] vers la fenêtre.
pub(crate) fn emit_drop<R: Runtime>(app: &AppHandle<R>, paths: Vec<String>) {
    let payload = DropPayload { paths };
    #[cfg(feature = "test-hooks")]
    test_log("drop", &serde_json::json!({ "paths": payload.paths }));
    let _ = app.emit_to(MAIN_WINDOW, DROP_EVENT, payload);
}

/// Donne à la fenêtre le fichier `path` reçu d'une 2e commande ; à l'appelant de passer la
/// fenêtre au premier plan. Interface déjà prête (`take_initial_path` lue, donc abonnée) : émis
/// sous [`OPEN_PATH_EVENT`]. Sinon l'événement serait perdu : le dernier fichier reçu est gardé
/// et rendu par `take_initial_path`, une seule fois.
pub fn open_path<R: Runtime>(app: &AppHandle<R>, path: &Path) {
    let payload = OpenPathPayload { path: lossy(path) };
    #[cfg(feature = "test-hooks")]
    test_log("open_path", &serde_json::json!({ "path": payload.path }));
    if let Some(desktop) = app.try_state::<Desktop>() {
        let mut forwarded = desktop
            .forwarded
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !forwarded.ready {
            forwarded.pending = Some(path.to_path_buf());
            return;
        }
    }
    let _ = app.emit_to(MAIN_WINDOW, OPEN_PATH_EVENT, payload);
}

/// Chemin en texte (un nom qui n'est pas en UTF-8 est altéré : son ouverture échouera avec un
/// message, plutôt que d'être ignorée en silence).
fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Crochet de test : ajoute `{ "event": kind, ...fields }` en une ligne JSON au fichier de
/// `MA_TEST_LOG` (sans effet s'il n'est pas posé ; échec d'écriture ignoré).
#[cfg(feature = "test-hooks")]
pub fn test_log(kind: &str, fields: &serde_json::Value) {
    use std::io::Write;
    let Some(file) = std::env::var_os("MA_TEST_LOG") else {
        return;
    };
    let mut line = serde_json::json!({ "event": kind });
    if let (Some(line), Some(fields)) = (line.as_object_mut(), fields.as_object()) {
        line.extend(fields.clone());
    }
    // Ligne entière en une écriture (`writeln!` sur un `File` en fait plusieurs, une par
    // morceau formaté) : un lecteur voit au plus une ligne en cours, la dernière.
    let text = format!("{line}\n");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Lignes du journal de test `file` ([`test_log`]) ; fichier absent : aucune ligne ; ligne
/// illisible (écriture en cours) : ignorée.
#[cfg(feature = "test-hooks")]
#[must_use]
pub fn read_test_log(file: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}
