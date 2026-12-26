//! Emplacement d'un manifeste copié, tel que d'autres lecteurs le lisent : règle des caractères
//! d'un chemin et destination résolue. Le MPD y ajoute ses identifiants (`super::mpd`) ; une
//! playlist HLS, jamais relue comme du XML, admet « & » dans les dossiers de l'adresse.
//!
//! Un lecteur qui prend un chemin pour une URL (`FFmpeg`) le coupe à « ? » ou « # » ; un lecteur qui
//! le range dans un nœud XML puis l'y relit y perd « &…; », et selon sa libxml2 un « & » seul
//! (`.&.` devient « .. ») ou tout le texte. Les URI relatives du manifeste remontent alors plus
//! haut que sur le disque, hors de la destination.
//!
//! Deux règles, selon qui choisit le texte :
//! - **le serveur** (dossiers de l'adresse, texte relatif d'un manifeste) : [`ambiguous`], où
//!   « & » n'est pas admis du tout ;
//! - **l'utilisateur** (destination) : « & » reste admis (« Tom & Jerry »), sauf suivi plus loin
//!   d'un « ; » dans le chemin complet, et sauf dans un dossier qui, ses « & » retirés, serait
//!   vide, « . » ou « .. ». Ailleurs, le lecteur qui retire le « & » cherche la copie sous un
//!   dossier voisin du même nom sans « & », que le serveur ne choisit pas.

use super::{CopyError, LocationCause, ManifestKind, PlaylistUrl, percent_decode};
use std::path::{Component, Path, PathBuf};
use url::Url;

/// Ponctuation ASCII qu'un chemin peut porter : liste fermée, chaque caractère essayé seul avec
/// `FFmpeg` 6.1 sans effet sur le dossier lu. Absents : « ? », « # », « \ » (séparateur pour
/// certains), « & » (relu comme du XML) et les caractères de contrôle.
const PUNCTUATION: &str = " !\"$%'()*+,-./:;<=>@[]^_`{|}~";

/// Vrai si `c` est de la liste admise : lettres, chiffres, [`PUNCTUATION`], et hors ASCII tout
/// sauf les caractères de contrôle.
fn admitted(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || PUNCTUATION.contains(c)
    } else {
        !c.is_control()
    }
}

/// Premier caractère de `text`, choisi par le serveur, que tous les lecteurs ne lisent pas comme
/// le disque : hors de la liste admise, « & » compris.
pub(super) fn ambiguous(text: &str) -> Option<char> {
    text.chars().find(|c| !admitted(*c))
}

/// Comme [`ambiguous`], pour un chemin où figure la destination choisie par l'utilisateur : « & »
/// n'y est refusé que suivi plus loin d'un « ; » (entité XML ; « Tom & Jerry » n'en est pas une).
fn ambiguous_chosen(path: &str) -> Option<char> {
    let entity_end = path.rfind(';').unwrap_or(0);
    path.char_indices()
        .find(|&(i, c)| {
            if c == '&' {
                i < entity_end
            } else {
                !admitted(c)
            }
        })
        .map(|(_, c)| c)
}

/// `path` tel que le lit un lecteur qui en retire les « & ».
pub(super) fn without_ampersands(path: &Path) -> String {
    path.to_string_lossy().replace('&', "")
}

/// Dossier du manifeste rangé en `rel` : son nom n'en fait pas partie, « \ » y compte comme un
/// séparateur.
fn dir(rel: &str) -> &str {
    rel.rsplit_once(['/', '\\']).map_or("", |(d, _)| d)
}

/// Destination `dest` résolue une fois, au départ : liens suivis et « .. » réduits par le noyau
/// pour la partie qui existe, puis sur le texte pour la suite (aucun lien n'y est à suivre). Tout
/// lecteur lit alors le même dossier, y compris celui qui réduit « .. » sur le texte (`file://`).
///
/// # Errors
/// Dossier courant introuvable (`dest` relatif), ou début de chemin illisible.
pub(super) fn resolved(dest: &Path) -> std::io::Result<PathBuf> {
    let literal = std::path::absolute(dest)?;
    let parts: Vec<Component<'_>> = literal.components().collect();
    for n in (1..=parts.len()).rev() {
        let head: PathBuf = parts[..n].iter().collect();
        match std::fs::canonicalize(&head) {
            Ok(mut real) => {
                for part in &parts[n..] {
                    match part {
                        Component::ParentDir => {
                            real.pop();
                        }
                        Component::Normal(name) => real.push(name),
                        _ => {}
                    }
                }
                return Ok(real);
            }
            Err(e) if n == 1 || e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
    }
    Ok(literal)
}

/// Refuse un manifeste `format` demandé en `url`, rangé en `rel` sous la destination `root`
/// (résolue, [`resolved`] ; `None` : pas encore connue) si des lecteurs liraient ce dossier autrement que le disque : caractère
/// [`ambiguous`], dossier qui se lit « . » ou « .. » une fois décodé, « & » de la destination suivi
/// d'un « ; » (le chemin complet compte : ils peuvent venir de deux parties) ou seul dans un
/// dossier qui, sans lui, serait vide, « . » ou « .. ». HLS : un « & » de `rel` est un caractère
/// ordinaire.
///
/// # Errors
/// [`CopyError::Location`] ; `destination` dit si un autre dossier de destination convient.
pub(super) fn check(
    format: ManifestKind,
    rel: &Path,
    root: Option<&Path>,
    url: &Url,
) -> Result<(), CopyError> {
    let mut rel = rel.to_string_lossy();
    if format == ManifestKind::Hls {
        rel = rel.replace('&', "_").into();
    }
    let rel = dir(&rel);
    let refused = |cause, destination| {
        Err(CopyError::Location {
            cause,
            destination,
            url: PlaylistUrl(url.clone()),
        })
    };
    if let Some(c) = ambiguous(rel) {
        return refused(LocationCause::Character(c), false);
    }
    let dots = |s: &str| matches!(percent_decode(s).as_deref(), Some("." | ".."));
    if rel.split('/').any(dots) {
        return refused(LocationCause::Dots, false);
    }
    let Some(root) = root else { return Ok(()) };
    let root = root.to_string_lossy();
    if let Some(c) = ambiguous_chosen(&format!("{root}/{rel}")) {
        return refused(LocationCause::Character(c), true);
    }
    for folder in root.split('/') {
        if folder.contains('%') && dots(folder) {
            return refused(LocationCause::Dots, true);
        }
        let left = folder.replace('&', "");
        if left.len() < folder.len() && matches!(&*left, "" | "." | "..") {
            return refused(LocationCause::Character('&'), true);
        }
    }
    Ok(())
}
