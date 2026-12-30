//! Services d'hôte hors contrat (interface `Host` de l'application) : `GET /host/stat?path=`
//! (fichier récent disparu ?), `GET /host/complete?prefix=` (autocomplétion de la saisie d'un
//! chemin), `GET /host/list?dir=` (contenu d'un dossier) et `GET /host/home` ; pour le lancement
//! (paquets 0.6), `GET /host/info` (version, mode, jeton exigé) et `POST /host/quit` (« Quitter
//! l'application », premier plan seulement). Ils ne touchent pas au moteur ; la coque Tauri les
//! rendra en M6b. Seuls les chemins absolus sont servis : un chemin relatif (qui dépendrait du
//! dossier courant du pont) reçoit 400.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::protocol::BridgeError;
use crate::server::{Mode, Shared};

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

/// Nombre maximal d'entrées rendues par `GET /host/list`.
pub const MAX_LIST: usize = 10_000;

/// Entrée d'un dossier listé (liens suivis ; lien cassé : ni taille ni date).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    /// Taille en octets, `None` pour un dossier ou un lien cassé.
    pub size: Option<u64>,
    /// Date de modification en millisecondes depuis l'époque Unix, `None` si inconnue.
    pub modified_ms: Option<u64>,
}

/// Contenu d'un dossier, au plus [`MAX_LIST`] entrées.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DirListing {
    pub entries: Vec<DirEntry>,
    /// Vrai s'il manque des entrées : retirées au-delà de [`MAX_LIST`], ou pas lues (erreur en cours de liste).
    pub truncated: bool,
}

/// Échec de [`list_dir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListError {
    /// Chemin absent, ou qui n'est pas un dossier.
    Missing,
    /// Dossier non lisible.
    Denied,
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

#[derive(Deserialize)]
pub struct ListQuery {
    dir: String,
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

/// Noms lus d'un dossier, triés, [`MAX_LIST`] au plus, et s'il en manque : liste trop longue, ou lecture en
/// erreur en cours de route.
fn listed(read: impl Iterator<Item = std::io::Result<OsString>>) -> (Vec<String>, bool) {
    let mut failed = false;
    let mut names: Vec<String> = read
        .filter_map(|n| n.inspect_err(|_| failed = true).ok())
        .filter_map(|n| n.into_string().ok())
        .collect();
    names.sort();
    let truncated = failed || names.len() > MAX_LIST;
    names.truncate(MAX_LIST);
    (names, truncated)
}

/// Contenu de `dir` : toutes les entrées (cachées comprises), liens suivis, noms non UTF-8
/// omis, triées par nom (ordre des octets) puis tronquées à [`MAX_LIST`].
///
/// # Errors
/// [`ListError::Denied`] si le dossier n'est pas lisible, [`ListError::Missing`] s'il est absent,
/// n'est pas un dossier ou ne se lit pas pour une autre raison.
pub fn list_dir(dir: &Path) -> Result<DirListing, ListError> {
    let read = std::fs::read_dir(dir).map_err(|e| match e.kind() {
        ErrorKind::PermissionDenied => ListError::Denied,
        _ => ListError::Missing,
    })?;
    // Noms d'abord : seules les entrées gardées après la troncature sont interrogées.
    let (names, truncated) = listed(read.map(|e| e.map(|e| e.file_name())));
    let entries = names
        .into_iter()
        .map(|name| {
            let md = std::fs::metadata(dir.join(&name)).ok();
            let is_dir = md.as_ref().is_some_and(std::fs::Metadata::is_dir);
            let size = md
                .as_ref()
                .filter(|m| !m.is_dir())
                .map(std::fs::Metadata::len);
            let modified_ms = md
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
            DirEntry {
                name,
                is_dir,
                size,
                modified_ms,
            }
        })
        .collect();
    Ok(DirListing { entries, truncated })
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

/// `GET /host/list?dir=` : `DirListing` en JSON ; 404 `{ kind: "missing" }`, 403
/// `{ kind: "denied" }`, 400 si le dossier est relatif.
pub async fn list(Query(q): Query<ListQuery>) -> Response {
    if !Path::new(&q.dir).is_absolute() {
        return relative("dossier");
    }
    let listing = tokio::task::spawn_blocking(move || list_dir(Path::new(&q.dir)))
        .await
        .expect("lecture d'un dossier");
    match listing {
        Ok(l) => Json(l).into_response(),
        Err(ListError::Missing) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "kind": "missing" })),
        )
            .into_response(),
        Err(ListError::Denied) => (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "kind": "denied" })),
        )
            .into_response(),
    }
}

/// Dossier personnel servi pour la valeur `home` de `$HOME` : seul un chemin absolu est rendu
/// (vide ou relatif : `None`, il dépendrait du dossier courant du pont).
fn home_path(home: Option<String>) -> Option<String> {
    home.filter(|p| Path::new(p).is_absolute())
}

/// Réponse de `GET /host/info`.
#[derive(Serialize)]
struct Info<'a> {
    version: &'a str,
    mode: Mode,
    /// Un jeton est-il exigé ?
    token: bool,
}

/// `GET /host/info` : `{ version, mode: "foreground" | "dev", token }` (mode lu par
/// l'interface).
pub async fn info(State(shared): State<Arc<Shared>>) -> Response {
    Json(Info {
        version: &shared.version,
        mode: shared.mode,
        token: shared.access.token.is_some(),
    })
    .into_response()
}

/// `POST /host/quit` : 202 au premier plan (`Bridge::quit_requested` se résout, l'appelant
/// arrête le pont et le moteur), 403 `{ kind: "not_foreground" }` sinon.
pub async fn quit(State(shared): State<Arc<Shared>>) -> Response {
    if shared.mode != Mode::Foreground {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "kind": "not_foreground" })),
        )
            .into_response();
    }
    shared.quit.send_replace(true);
    StatusCode::ACCEPTED.into_response()
}

/// `GET /host/home` : `{ path }` (`$HOME`), 404 s'il n'est pas défini, vide ou relatif.
pub async fn home() -> Response {
    match home_path(std::env::var("HOME").ok()) {
        Some(path) => Json(serde_json::json!({ "path": path })).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.ts"), b"0123").unwrap();
        std::fs::create_dir(dir.path().join("b")).unwrap();
        std::fs::write(dir.path().join(".hidden"), b"").unwrap();
        std::os::unix::fs::symlink(dir.path().join("a.ts"), dir.path().join("l")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("nulle-part"), dir.path().join("x")).unwrap();
        dir
    }

    #[ma_trace::covers("UI.OPEN.01")]
    #[test]
    fn list_dir_gives_every_entry_sorted_with_sizes() {
        let dir = sample();
        let l = list_dir(dir.path()).unwrap();
        assert!(!l.truncated);
        let names: Vec<&str> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, [".hidden", "a.ts", "b", "l", "x"]);
        let by = |n: &str| l.entries.iter().find(|e| e.name == n).unwrap();
        assert_eq!(by("a.ts").size, Some(4));
        assert!(!by("a.ts").is_dir);
        assert!(by("a.ts").modified_ms.is_some());
        assert!(by("b").is_dir);
        assert_eq!(by("b").size, None);
        assert_eq!(by("l").size, Some(4));
        assert!(!by("l").is_dir);
        assert!(!by("x").is_dir);
        assert_eq!(by("x").size, None);
        assert_eq!(by("x").modified_ms, None);
    }

    #[ma_trace::covers("UI.OPEN.01")]
    #[test]
    fn list_dir_truncates_at_max_list() {
        let dir = tempfile::tempdir().unwrap();
        for i in (0..MAX_LIST + 3).rev() {
            std::fs::write(dir.path().join(format!("f{i:05}")), b"").unwrap();
        }
        let l = list_dir(dir.path()).unwrap();
        assert_eq!(l.entries.len(), MAX_LIST);
        assert!(l.truncated);
        assert_eq!(l.entries[0].name, "f00000");
    }

    /// Un nom absent de la liste ne doit pas passer pour libre.
    #[ma_trace::covers("UI.OPEN.01", "DIAG.EXPORT.01")]
    #[test]
    fn a_read_error_in_the_middle_of_a_folder_is_a_truncated_list() {
        let name = |n: &str| Ok(OsString::from(n));
        let whole = listed([name("b"), name("a")].into_iter());
        assert_eq!(whole, (vec!["a".to_owned(), "b".to_owned()], false));
        let failed = Err(std::io::Error::other("partage coupé"));
        let part = listed([name("b"), failed, name("a")].into_iter());
        assert_eq!(part, (vec!["a".to_owned(), "b".to_owned()], true));
    }

    #[ma_trace::covers("UI.OPEN.01")]
    #[test]
    fn list_dir_of_a_missing_path_or_a_file_is_missing() {
        let dir = sample();
        assert!(matches!(
            list_dir(&dir.path().join("absent")),
            Err(ListError::Missing)
        ));
        assert!(matches!(
            list_dir(&dir.path().join("a.ts")),
            Err(ListError::Missing)
        ));
    }

    #[ma_trace::covers("UI.OPEN.01")]
    #[test]
    fn list_dir_of_an_unreadable_folder_is_denied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = sample();
        let locked = dir.path().join("b");
        // En root, les droits ne sont pas appliqués : rien à vérifier.
        if rustix::process::geteuid().is_root() {
            return;
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = list_dir(&locked);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(r, Err(ListError::Denied)));
    }

    #[ma_trace::covers("UI.OPEN.01")]
    #[test]
    fn home_is_served_only_when_absolute() {
        assert_eq!(home_path(Some("/home/u".into())), Some("/home/u".into()));
        assert_eq!(home_path(Some("home/u".into())), None);
        assert_eq!(home_path(Some(".".into())), None);
        assert_eq!(home_path(Some(String::new())), None);
        assert_eq!(home_path(None), None);
    }
}
