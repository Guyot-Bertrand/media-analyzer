//! Commandes Tauri appelées par l'interface (`invoke`) : le contrat par `engine_call`
//! (`call_json`, sur un fil bloquant), les services de l'hôte (fonctions publiques du pont),
//! le dialogue d'ouverture natif et le fichier passé à la commande.
//!
//! Erreurs : celles de `engine_call` ont les formes du WebSocket du pont ([`CallError`],
//! `{ error: ApiError }` ou `{ bridge_error: { kind, detail } }`) ; celles des services de l'hôte
//! sont des [`TransportError`] (`{ kind, detail }`, `missing` et `denied` pour `host_list`, comme
//! les réponses 404 et 403 de `/host/list`).

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use ma_bridge::{DirListing, FileStat, ListError, PathEntry, complete_path, list_dir, stat_path};
use ma_engine::api::dispatch::{DispatchError, call_json};
use serde::Serialize;
use serde_json::Value;
use tauri::ipc::Invoke;
use tauri::{AppHandle, Runtime, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::Desktop;

// Les arguments des commandes (`State`, `AppHandle`, `WebviewWindow`) sont pris par valeur :
// c'est ce que les extracteurs de `#[tauri::command]` fournissent.

/// Nature d'une [`TransportError`] (`TransportFailureKind` côté interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Méthode absente de `EngineMethods` (ou de `EngineByteMethods` pour `frame://`).
    UnknownMethod,
    /// Requête qui ne se relit pas, chemin relatif.
    BadRequest,
    /// Méthode de `EngineByteMethods` appelée par `engine_call` (elle se lit par `frame://`).
    BytesMethod,
    /// Dossier absent, ou qui n'en est pas un (`host_list`).
    Missing,
    /// Dossier non lisible (`host_list`).
    Denied,
    /// Appel interrompu (panique du moteur pendant la méthode).
    Other,
}

/// Erreur hors contrat : l'appel n'a pas atteint de méthode du moteur, ou un service de l'hôte
/// a échoué. Même forme que `BridgeError` du pont.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransportError {
    pub kind: ErrorKind,
    /// Phrase courte en français, pour le journal du développeur (jamais montrée telle quelle).
    pub detail: String,
}

impl TransportError {
    #[must_use]
    pub fn new(kind: ErrorKind, detail: String) -> TransportError {
        TransportError { kind, detail }
    }

    /// Erreur pour un échec du répartiteur autre qu'une erreur de la méthode (même nature et
    /// même texte que `BridgeError::from_dispatch` du pont).
    #[must_use]
    pub fn from_dispatch(e: &DispatchError) -> TransportError {
        let kind = match e {
            DispatchError::UnknownMethod(_) => ErrorKind::UnknownMethod,
            DispatchError::BytesMethod(_) => ErrorKind::BytesMethod,
            DispatchError::BadRequest { .. } | DispatchError::Api(_) => ErrorKind::BadRequest,
        };
        TransportError::new(kind, e.to_string())
    }

    /// Requête illisible (même texte que `BridgeError::bad_message` du pont).
    #[must_use]
    pub fn bad_message(detail: impl std::fmt::Display) -> TransportError {
        TransportError::new(
            ErrorKind::BadRequest,
            format!("message mal formé : {detail}"),
        )
    }
}

/// Échec de `engine_call`, aux formes du WebSocket du pont.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum CallError {
    /// Erreur de la méthode : l'`ApiError` du contrat, structurée.
    Engine { error: Value },
    /// Appel qui n'a pas atteint de méthode du moteur.
    Transport { bridge_error: TransportError },
}

impl From<DispatchError> for CallError {
    fn from(e: DispatchError) -> CallError {
        match e {
            DispatchError::Api(e) => CallError::Engine {
                error: serde_json::to_value(e).expect("ApiError sérialisable en JSON"),
            },
            e => CallError::Transport {
                bridge_error: TransportError::from_dispatch(&e),
            },
        }
    }
}

/// Réponse de `host_info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostInfo {
    pub version: String,
    /// Toujours `window` (le pont rend `foreground`, `serve` ou `dev`).
    pub mode: &'static str,
    /// Toujours faux : la fenêtre n'a pas de jeton.
    pub token: bool,
}

/// Extensions proposées par le filtre du dialogue d'ouverture (celles de `OPENABLE_EXTENSIONS`
/// de l'interface), en minuscules et en majuscules (les motifs de GTK tiennent compte de la
/// casse).
const OPENABLE: [&str; 23] = [
    "ts", "m2ts", "mts", "tts", "trp", "h264", "264", "avc", "h265", "265", "hevc", "m2v", "mpv",
    "es", "mp4", "mov", "m4a", "m4v", "m4s", "cmfv", "cmfa", "m3u8", "mpd",
];

/// Gestionnaire des commandes.
pub(crate) fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    #[cfg(not(feature = "test-hooks"))]
    {
        tauri::generate_handler![
            engine_call,
            host_stat,
            host_complete,
            host_list,
            host_home,
            host_info,
            host_quit,
            open_dialog,
            take_initial_path,
        ]
    }
    #[cfg(feature = "test-hooks")]
    {
        tauri::generate_handler![
            engine_call,
            host_stat,
            host_complete,
            host_list,
            host_home,
            host_info,
            host_quit,
            open_dialog,
            take_initial_path,
            test_drop,
            test_frame_stats,
        ]
    }
}

/// Exécute `f` sur un fil bloquant ; panique de `f` : erreur `other`.
async fn blocking<T: Send + 'static>(
    what: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, TransportError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| TransportError::new(ErrorKind::Other, format!("{what} interrompu : {e}")))
}

/// Appel de la méthode `method` du contrat (`EngineMethods`) avec `request`.
#[tauri::command]
async fn engine_call(
    state: State<'_, Desktop>,
    method: String,
    request: Value,
) -> Result<Value, CallError> {
    let engine = state.engine().ok_or_else(|| CallError::Transport {
        bridge_error: crate::stopped(),
    })?;
    blocking("appel du moteur", move || {
        call_json(&engine, &method, request)
    })
    .await
    .map_err(|bridge_error| CallError::Transport { bridge_error })?
    .map_err(CallError::from)
}

/// Refus d'un chemin relatif (il dépendrait du dossier courant du processus).
fn absolute(what: &str, path: &str) -> Result<PathBuf, TransportError> {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        Ok(p)
    } else {
        Err(TransportError::bad_message(format!(
            "{what} relatif refusé"
        )))
    }
}

/// État d'un fichier (`null` s'il n'existe pas).
#[tauri::command]
async fn host_stat(path: String) -> Result<Option<FileStat>, TransportError> {
    let path = absolute("chemin", &path)?;
    blocking("lecture de l'état d'un chemin", move || stat_path(&path)).await
}

/// Entrées proposées à l'autocomplétion de `prefix`.
#[tauri::command]
async fn host_complete(prefix: String) -> Result<Vec<PathEntry>, TransportError> {
    absolute("préfixe", &prefix)?;
    blocking("lecture d'un dossier", move || complete_path(&prefix)).await
}

/// Contenu du dossier `dir`.
#[tauri::command]
async fn host_list(dir: String) -> Result<DirListing, TransportError> {
    let dir = absolute("dossier", &dir)?;
    blocking("lecture d'un dossier", move || list_dir(&dir))
        .await?
        .map_err(|e| match e {
            ListError::Missing => TransportError::new(ErrorKind::Missing, "dossier absent".into()),
            ListError::Denied => TransportError::new(ErrorKind::Denied, "dossier illisible".into()),
        })
}

/// Dossier personnel (`$HOME`), `null` s'il n'est pas défini, vide ou relatif.
#[tauri::command]
fn host_home() -> Option<String> {
    home_path(std::env::var("HOME").ok())
}

fn home_path(home: Option<String>) -> Option<String> {
    home.filter(|p| Path::new(p).is_absolute())
}

/// Version et mode de lancement (`window`, sans jeton).
#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
fn host_info(state: State<'_, Desktop>) -> HostInfo {
    HostInfo {
        version: state.version.clone(),
        mode: "window",
        token: false,
    }
}

/// « Quitter l'application » : ferme la fenêtre (la dernière : l'application s'arrête).
#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
fn host_quit<R: Runtime>(window: WebviewWindow<R>) -> Result<(), TransportError> {
    window
        .close()
        .map_err(|e| TransportError::new(ErrorKind::Other, format!("fermeture : {e}")))
}

/// Extensions du filtre des flux connus, en minuscules et en majuscules.
fn dialog_patterns() -> Vec<String> {
    OPENABLE
        .iter()
        .flat_map(|e| [(*e).to_owned(), e.to_uppercase()])
        .collect()
}

/// Dialogue d'ouverture natif (filtre des flux connus, puis tous les fichiers) ; `null` s'il
/// est annulé. `known` et `all` : noms des deux filtres, dans la langue de l'interface. Avec la
/// feature `test-hooks`, `MA_TEST_DIALOG` (s'il est posé) est rendu sans dialogue.
#[tauri::command]
async fn open_dialog<R: Runtime>(
    app: AppHandle<R>,
    known: Option<String>,
    all: Option<String>,
) -> Result<Option<String>, TransportError> {
    #[cfg(feature = "test-hooks")]
    if let Some(path) = std::env::var_os("MA_TEST_DIALOG") {
        return Ok(Some(path.to_string_lossy().into_owned()));
    }
    let patterns = dialog_patterns();
    let patterns: Vec<&str> = patterns.iter().map(String::as_str).collect();
    let (tx, rx) = tauri::async_runtime::channel(1);
    app.dialog()
        .file()
        .add_filter(known.as_deref().unwrap_or("Flux vidéo"), &patterns)
        // `*` tel quel : rfd 0.18 le passe à GTK (et au portail) en motif `*`, pas `*.*` ; les
        // fichiers sans extension restent donc visibles (`rfd/src/backend/gtk3/file_dialog`).
        .add_filter(all.as_deref().unwrap_or("Tous les fichiers"), &["*"])
        .pick_file(move |path| {
            let _ = tx.blocking_send(path);
        });
    let mut rx = rx;
    let picked = rx.recv().await.flatten();
    Ok(picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

/// Fichier à ouvrir au démarrage, rendu une seule fois (`null` ensuite, ou s'il n'y en a pas) :
/// le dernier demandé gagne. Un fichier reçu d'une 2e commande avant cet appel (le dernier, s'il
/// y en a plusieurs) prime sur celui passé à la commande, donné avant lui ; sinon, celui de la
/// commande. L'interface s'abonne à `ma-open-path` avant de l'appeler : dès lors, les fichiers
/// suivants sont émis.
#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
fn take_initial_path(state: State<'_, Desktop>) -> Option<String> {
    let initial = state
        .initial_path
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let mut forwarded = state
        .forwarded
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    forwarded.ready = true;
    // Interface abonnée aux fichiers (elle s'abonne avant cet appel) : les tests bout en bout
    // attendent cette ligne avant d'injecter un dépôt, sans quoi l'événement pourrait précéder
    // l'abonnement.
    #[cfg(feature = "test-hooks")]
    crate::events::test_log("files_ready", &serde_json::json!({}));
    // Le dernier demandé gagne : un fichier d'une 2e commande, reçu avant que l'interface soit
    // prête, est venu après celui de la commande (donné au lancement) et prime sur lui. Les deux
    // sont vidés, aucun ne peut être rendu deux fois.
    let pending = forwarded.pending.take();
    let path = pending.or(initial)?.to_string_lossy().into_owned();
    #[cfg(feature = "test-hooks")]
    crate::events::test_log("initial_path", &serde_json::json!({ "path": path }));
    Some(path)
}

/// Crochet de test : dépôt simulé de `paths` sur la fenêtre (`WebDriver` ne sait pas déposer).
#[cfg(feature = "test-hooks")]
#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
fn test_drop<R: Runtime>(app: AppHandle<R>, paths: Vec<String>) {
    crate::events::emit_drop(&app, paths);
}

/// Crochet de test (banc de mesure, PERF.XFER.01) : compteurs du service d'images de la session
/// `session` au dernier relevé du moteur ; `null` pour une session inconnue ou sans image
/// demandée.
#[cfg(feature = "test-hooks")]
#[tauri::command]
#[allow(clippy::needless_pass_by_value)]
fn test_frame_stats(state: State<'_, Desktop>, session: u64) -> Option<Value> {
    let engine = state.engine()?;
    let (nav, _) = engine.test_frame_stats(ma_engine::api::SessionId(session))?;
    Some(serde_json::json!({
        "full_res_transfers": nav.decoder.full_res_transfers,
        "software_reopens": nav.software_reopens,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_errors_have_the_bridge_shapes() {
        use ma_engine::api::ApiError;
        use serde_json::json;
        let api = CallError::from(DispatchError::Api(ApiError::NoSession));
        assert_eq!(
            serde_json::to_value(&api).unwrap(),
            json!({ "error": { "type": "no_session" } })
        );
        for (e, kind) in [
            (DispatchError::UnknownMethod("x".into()), "unknown_method"),
            (DispatchError::BytesMethod("frame_pixels"), "bytes_method"),
        ] {
            let bridge = ma_bridge::protocol::BridgeError::from_dispatch(&e);
            let v = serde_json::to_value(CallError::from(e)).unwrap();
            assert_eq!(
                v,
                json!({ "bridge_error": { "kind": kind, "detail": bridge.detail } })
            );
        }
        assert_eq!(
            TransportError::from_dispatch(&DispatchError::Api(ApiError::NoSession)).kind,
            ErrorKind::BadRequest
        );
        assert_eq!(
            TransportError::bad_message("eof"),
            TransportError {
                kind: ErrorKind::BadRequest,
                detail: ma_bridge::protocol::BridgeError::bad_message("eof").detail,
            }
        );
    }

    #[test]
    fn dialog_filter_ignores_case() {
        let p = dialog_patterns();
        assert_eq!(p.len(), 2 * OPENABLE.len());
        for e in [
            "ts", "TS", "m2ts", "M2TS", "hevc", "HEVC", "264", "mpd", "MPD",
        ] {
            assert!(p.iter().any(|x| x == e), "{e}");
        }
    }

    #[test]
    fn home_must_be_absolute() {
        assert_eq!(
            home_path(Some("/home/u".into())).as_deref(),
            Some("/home/u")
        );
        assert_eq!(home_path(Some("rel".into())), None);
        assert_eq!(home_path(Some(String::new())), None);
        assert_eq!(home_path(None), None);
    }
}
