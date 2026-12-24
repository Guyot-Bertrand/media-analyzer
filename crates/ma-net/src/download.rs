//! Téléchargement d'une ressource (`NET.DL.01`) : nom local, chemin sans écrasement, dossier
//! Téléchargements de l'utilisateur. Le transfert lui-même est [`crate::HttpClient::get_to`].
//!
//! Fonctions pures : aucune lecture de l'environnement ici (le moteur passe `HOME` et
//! `XDG_CONFIG_HOME`, lus à son démarrage).

use std::path::{Path, PathBuf};

use url::Url;

/// Longueur maximale d'un nom local, en octets (UTF-8).
pub const MAX_NAME_BYTES: usize = 200;

/// Nom par défaut, sans extension.
const FALLBACK_STEM: &str = "telechargement";
/// Extension gardée telle quelle à la coupe d'un nom trop long, au plus (octets).
const MAX_EXT_BYTES: usize = 16;

/// Nom local : `filename` de Content-Disposition (`filename*` UTF-8 d'abord), sinon dernier
/// segment du chemin de l'URL **demandée** (ni requête, ni identifiants), décodé ; sans
/// séparateur, sans « .. », sans caractère de contrôle, sans point de tête, borné à
/// [`MAX_NAME_BYTES`] (extension gardée) ; à défaut « `telechargement.<ext>` » (`ext` du type
/// détecté, sinon « bin »).
#[must_use]
pub fn local_name(
    url: &Url,
    content_disposition: Option<&str>,
    detected_ext: Option<&str>,
) -> String {
    let from_header = content_disposition
        .and_then(disposition_filename)
        .map(|n| sanitize(&n))
        .filter(|n| !n.is_empty());
    let name = from_header.or_else(|| {
        url.path_segments()
            .and_then(|mut s| s.next_back())
            .map(|seg| sanitize(&percent_decode(seg)))
            .filter(|n| !n.is_empty())
    });
    name.map_or_else(
        || {
            let ext = detected_ext
                .map(sanitize)
                .filter(|e| !e.is_empty() && e.len() <= MAX_EXT_BYTES)
                .unwrap_or_else(|| "bin".to_string());
            format!("{FALLBACK_STEM}.{ext}")
        },
        |n| bound(&n),
    )
}

/// `dir/name`, ou `dir/nom (1).ext`, `(2)`… : jamais un chemin existant (lien compris).
#[must_use]
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if std::fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let (stem, ext) = split_ext(name);
    let mut n = 1u64;
    loop {
        let candidate = match ext {
            Some(e) => dir.join(format!("{stem} ({n}).{e}")),
            None => dir.join(format!("{stem} ({n})")),
        };
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// Issue de [`link_new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linked {
    /// `part` porte désormais le nom cible (et n'existe plus sous son nom).
    Done,
    /// Le nom cible est pris (fichier, lien, dossier…) : rien n'est changé, `part` reste.
    Taken,
}

/// Donne à `part` le nom `target` sans jamais remplacer quoi que ce soit : lien dur exclusif
/// (`EEXIST` ⇒ [`Linked::Taken`]) puis suppression de `part`. Un système de fichiers sans liens
/// durs reçoit un renommage, après vérification que la cible est libre (fenêtre de course
/// minime). Partagé par le téléchargement d'une ressource (moteur) et la copie HLS
/// (`ma_open::ott::copy`).
///
/// # Errors
/// Celles du lien, du renommage ou de la suppression de `part` ; `part` est alors laissé à
/// l'appelant.
pub fn link_new(part: &Path, target: &Path) -> std::io::Result<Linked> {
    match std::fs::hard_link(part, target) {
        Ok(()) => std::fs::remove_file(part).map(|()| Linked::Done),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(Linked::Taken),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            if std::fs::symlink_metadata(target).is_ok() {
                Ok(Linked::Taken)
            } else {
                std::fs::rename(part, target).map(|()| Linked::Done)
            }
        }
        Err(e) => Err(e),
    }
}

/// Dossier Téléchargements : `XDG_DOWNLOAD_DIR` de `<xdg_config_home ou ~/.config>/user-dirs.dirs`
/// (`$HOME` développé ; rendu même s'il n'existe pas encore), sinon `~/Téléchargements`, sinon
/// `~/Downloads`, s'ils existent. Fonction pure : `home` et `xdg_config_home` sont passés.
#[must_use]
pub fn user_downloads_dir(home: &Path, xdg_config_home: Option<&Path>) -> Option<PathBuf> {
    let config = xdg_config_home.map_or_else(|| home.join(".config"), Path::to_path_buf);
    if let Ok(text) = std::fs::read_to_string(config.join("user-dirs.dirs"))
        && let Some(p) = xdg_download(&text, home)
    {
        return Some(p);
    }
    ["Téléchargements", "Downloads"]
        .iter()
        .map(|d| home.join(d))
        .find(|p| p.is_dir())
}

/// Valeur de `XDG_DOWNLOAD_DIR` (dernière affectation), `$HOME` développé ; `None` si
/// absente, vide, relative, ou égale à `$HOME` (dossier désactivé, spécification XDG).
fn xdg_download(text: &str, home: &Path) -> Option<PathBuf> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim();
        let Some(v) = line.strip_prefix("XDG_DOWNLOAD_DIR=") else {
            continue;
        };
        let v = v.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(v);
        let path = if v == "$HOME" || v == "$HOME/" {
            None
        } else if let Some(rest) = v.strip_prefix("$HOME/") {
            Some(home.join(rest))
        } else if v.starts_with('/') {
            Some(PathBuf::from(v))
        } else {
            None
        };
        found = path;
    }
    found
}

/// `filename*=UTF-8''…` (RFC 6266/5987) d'abord, sinon `filename="…"` ou `filename=…`.
fn disposition_filename(v: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for part in split_params(v) {
        let Some((k, val)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let val = val.trim();
        if k == "filename*" {
            // charset'langue'valeur-encodée
            let mut it = val.splitn(3, '\'');
            let (cs, _, enc) = (it.next(), it.next(), it.next());
            if let (Some(cs), Some(enc)) = (cs, enc)
                && (cs.eq_ignore_ascii_case("utf-8") || cs.eq_ignore_ascii_case("iso-8859-1"))
            {
                extended = Some(percent_decode(enc));
            }
        } else if k == "filename" {
            let unq = val
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .map_or_else(|| val.to_string(), |x| x.replace("\\\"", "\""));
            plain = Some(unq);
        }
    }
    extended.or(plain)
}

/// Paramètres séparés par `;`, hors guillemets.
fn split_params(v: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut prev = '\0';
    for (i, c) in v.char_indices() {
        match c {
            '"' if prev != '\\' => quoted = !quoted,
            ';' if !quoted => {
                out.push(&v[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        prev = c;
    }
    out.push(&v[start..]);
    out
}

/// Décodage `%xx` (UTF-8 avec remplacement des séquences invalides).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Dernier composant (après `/` ou `\`), sans caractère de contrôle, sans « .. », sans point
/// ni espace de tête ou de queue.
fn sanitize(s: &str) -> String {
    let last = s.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut n: String = last.chars().filter(|c| !c.is_control()).collect();
    while n.contains("..") {
        n = n.replace("..", ".");
    }
    n.trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string()
}

/// `(nom, Some(ext))` si `name` a une extension (point qui n'est pas le premier caractère).
fn split_ext(name: &str) -> (&str, Option<&str>) {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => (&name[..i], Some(&name[i + 1..])),
        _ => (name, None),
    }
}

/// Borne à [`MAX_NAME_BYTES`] sur une frontière de caractère, extension gardée.
fn bound(name: &str) -> String {
    if name.len() <= MAX_NAME_BYTES {
        return name.to_string();
    }
    let (stem, ext) = match split_ext(name) {
        (s, Some(e)) if e.len() <= MAX_EXT_BYTES => (s, Some(e)),
        _ => (name, None),
    };
    let room = MAX_NAME_BYTES - ext.map_or(0, |e| e.len() + 1);
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    match ext {
        Some(e) => format!("{}.{e}", &stem[..cut]),
        None => stem[..cut].to_string(),
    }
}
