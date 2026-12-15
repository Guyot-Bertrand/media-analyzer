//! Services d'hôte hors contrat (interface `Host` de l'application) : `GET /host/stat?path=`
//! (fichier récent disparu ?) et `GET /host/complete?prefix=` (autocomplétion de la saisie d'un
//! chemin). Ils ne touchent pas au moteur ; la coque Tauri les rendra en M6b. Seuls les chemins
//! absolus sont servis : un chemin relatif (qui dépendrait du dossier courant du pont) reçoit 400.

use std::path::Path;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::protocol::BridgeError;

/// Nombre maximal d'entrées rendues par l'autocomplétion.
pub const MAX_ENTRIES: usize = 200;

/// État d'un chemin (liens suivis).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileStat {
    pub is_file: bool,
    pub size: u64,
    /// Date de modification, en millisecondes depuis l'époque Unix (0 si inconnue).
    pub modified_ms: u64,
}

/// Entrée d'un dossier proposée à l'autocomplétion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PathEntry {
    pub name: String,
    pub is_dir: bool,
}

#[derive(Serialize)]
struct Entries {
    entries: Vec<PathEntry>,
}

#[derive(Deserialize)]
pub struct StatQuery {
    path: String,
}

#[derive(Deserialize)]
pub struct CompleteQuery {
    prefix: String,
}

/// État de `path`, `None` s'il n'existe pas (ou ne se lit pas).
#[must_use]
pub fn stat_path(path: &Path) -> Option<FileStat> {
    let md = std::fs::metadata(path).ok()?;
    let modified_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    Some(FileStat {
        is_file: md.is_file(),
        size: md.len(),
        modified_ms,
    })
}

/// Entrées du dossier de `prefix` (ce qui précède son dernier `/`, le dossier courant sans `/`)
/// dont le nom commence par la suite de `prefix`, triées par nom, [`MAX_ENTRIES`] au plus. Les
/// noms cachés (`.…`) ne sont proposés que si la saisie commence par un point ; les noms qui ne
/// sont pas en UTF-8 sont omis. Dossier illisible : aucune entrée.
#[must_use]
pub fn complete_path(prefix: &str) -> Vec<PathEntry> {
    let (dir, start) = match prefix.rfind('/') {
        Some(i) => (&prefix[..=i], &prefix[i + 1..]),
        None => (".", prefix),
    };
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathEntry> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let shown =
                name.starts_with(start) && (start.starts_with('.') || !name.starts_with('.'));
            shown.then(|| PathEntry {
                is_dir: e.path().is_dir(),
                name,
            })
        })
        .collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries.truncate(MAX_ENTRIES);
    entries
}

/// Réponse 400 à un chemin relatif.
fn relative(what: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(BridgeError::bad_message(format!("{what} relatif refusé"))),
    )
        .into_response()
}

/// `GET /host/stat?path=` : `FileStat` en JSON, 404 si le chemin n'existe pas, 400 s'il est
/// relatif.
pub async fn stat(Query(q): Query<StatQuery>) -> Response {
    if !Path::new(&q.path).is_absolute() {
        return relative("chemin");
    }
    let stat = tokio::task::spawn_blocking(move || stat_path(Path::new(&q.path)))
        .await
        .expect("lecture de l'état d'un chemin");
    match stat {
        Some(s) => Json(s).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `GET /host/complete?prefix=` : `{ entries: PathEntry[] }` ; 400 si le préfixe est relatif.
pub async fn complete(Query(q): Query<CompleteQuery>) -> Response {
    if !Path::new(&q.prefix).is_absolute() {
        return relative("préfixe");
    }
    let entries = tokio::task::spawn_blocking(move || complete_path(&q.prefix))
        .await
        .expect("lecture d'un dossier");
    Json(Entries { entries }).into_response()
}
