//! Emplacement d'un manifeste copié, tel que d'autres lecteurs le lisent : règle des caractères
//! d'un chemin, sans rien de propre à un format (le MPD y ajoute ses identifiants, `super::mpd`).
//!
//! Un lecteur qui prend un chemin pour une URL (`FFmpeg`) le coupe à « ? » ou « # » ; un lecteur qui
//! le range dans un nœud XML puis l'y relit y perd « &…; ». Les URI relatives du manifeste
//! remontent alors plus haut que sur le disque, hors de la destination.

use super::{CopyError, LocationCause, percent_decode};
use std::path::Path;

/// Ponctuation ASCII qu'un chemin peut porter : liste fermée, chaque caractère essayé seul avec
/// `FFmpeg` 6.1 sans effet sur le dossier lu. Absents : « ? », « # », « \ » (séparateur pour
/// certains) et les caractères de contrôle.
const PUNCTUATION: &str = " !\"$%&'()*+,-./:;<=>@[]^_`{|}~";

/// Premier caractère de `path` que tous les lecteurs ne lisent pas comme le disque : hors de la
/// liste admise (lettres, chiffres, [`PUNCTUATION`], hors ASCII tout sauf les contrôles), ou « & »
/// suivi plus loin d'un « ; » (entité XML ; « Tom & Jerry » n'en est pas une).
pub(super) fn ambiguous(path: &str) -> Option<char> {
    let entity_end = path.rfind(';').unwrap_or(0);
    path.char_indices()
        .find(|&(i, c)| {
            let admitted = if c.is_ascii() {
                c.is_ascii_alphanumeric() || PUNCTUATION.contains(c)
            } else {
                !c.is_control()
            };
            !admitted || c == '&' && i < entity_end
        })
        .map(|(_, c)| c)
}

/// Dossier du manifeste rangé en `rel` : son nom n'en fait pas partie, « \ » y compte comme un
/// séparateur.
fn dir(rel: &str) -> &str {
    rel.rsplit_once(['/', '\\']).map_or("", |(d, _)| d)
}

/// Refuse un manifeste rangé en `rel` sous la destination `root` (`None` : pas encore connue) si
/// des lecteurs liraient ce dossier autrement que le disque : caractère [`ambiguous`], ou dossier
/// qui se lit « . » ou « .. » une fois décodé. Le chemin complet compte : « & » et « ; » peuvent
/// venir de deux parties. Un « .. » écrit tel quel dans `root` se lit partout pareil.
///
/// # Errors
/// [`CopyError::MpdLocation`].
pub(super) fn check(rel: &Path, root: Option<&Path>) -> Result<(), CopyError> {
    let rel = rel.to_string_lossy();
    let rel = dir(&rel);
    let refused = |cause, destination| Err(CopyError::MpdLocation { cause, destination });
    if let Some(c) = ambiguous(rel) {
        return refused(LocationCause::Character(c), false);
    }
    let dots = |s: &str| matches!(percent_decode(s).as_deref(), Some("." | ".."));
    if rel.split('/').any(dots) {
        return refused(LocationCause::Dots, false);
    }
    let Some(root) = root else { return Ok(()) };
    let root = root.to_string_lossy();
    if let Some(c) = ambiguous(&format!("{root}/{rel}")) {
        return refused(LocationCause::Character(c), true);
    }
    if root.split('/').any(|s| s.contains('%') && dots(s)) {
        return refused(LocationCause::Dots, true);
    }
    Ok(())
}
