//! Destination d'une copie, telle que d'autres lecteurs la lisent (`COPY.PATH.01`) : seule partie du
//! chemin que l'application ne choisit pas.
//!
//! Un lecteur qui prend un chemin pour une URL (`FFmpeg`) le coupe à « ? » ou « # » ; un lecteur qui
//! le range dans un nœud XML puis l'y relit y perd « &…; », et selon sa libxml2 un « & » seul
//! (`.&.` devient « .. ») ou tout le texte ; un identifiant de modèle DASH y est substitué. Les URI
//! relatives du manifeste mènent alors ailleurs que sur le disque.
//!
//! « & » reste admis (« Tom & Jerry »), sauf suivi plus loin d'un « ; », et sauf dans un dossier
//! qui, ses « & » retirés, serait vide, « . » ou « .. ». Pour un MPD, c'est un risque dit
//! ([`PathRisk`]) : le lecteur qui retire le « & » cherche la copie sous un dossier voisin du même
//! nom sans « & ». De même « $$ », qu'un modèle lit « $ ».

use super::{CopyError, LocationCause, ManifestKind, mpd, percent_decode};
use std::path::{Component, Path, PathBuf};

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

/// Premier caractère du chemin `path` que tous les lecteurs ne lisent pas comme le disque : hors de la
/// liste admise, ou « & » suivi plus loin d'un « ; » (entité XML ; « Tom & Jerry » n'en est pas une).
fn ambiguous(path: &str) -> Option<char> {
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

/// Ce qu'un autre lecteur peut faire du chemin d'une copie DASH, admis mais à dire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathRisk {
    /// « & » : `FFmpeg` peut lire un dossier voisin, du même nom sans lui.
    Ampersand,
    /// « $$ » : `FFmpeg` peut le lire « $ ».
    Dollars,
}

/// Juge la destination `dest` d'une copie `format`, résolue ([`super::resolve_destination`]) : à
/// appeler avant toute requête ; [`super::run_copy`] le refait avant d'écrire. Rend les risques admis,
/// pour un MPD seulement.
///
/// # Errors
/// [`CopyError::Location`] ; [`CopyError::Io`] si `dest` ne peut pas être résolu.
pub fn check_destination(format: ManifestKind, dest: &Path) -> Result<Vec<PathRisk>, CopyError> {
    check(format, &resolved(dest).map_err(CopyError::Io)?)
}

/// [`check_destination`] de `root`, déjà résolue. Le reste du chemin est fabriqué : aucun de ses
/// caractères n'entre dans ces règles.
pub(super) fn check(format: ManifestKind, root: &Path) -> Result<Vec<PathRisk>, CopyError> {
    let refused = |cause| Err(CopyError::Location { cause });
    let root = root.to_string_lossy();
    if let Some(c) = ambiguous(&root) {
        return refused(LocationCause::Character(c));
    }
    for folder in root.split('/') {
        let decoded = percent_decode(folder);
        if folder.contains('%') && matches!(decoded.as_deref(), Some("." | "..")) {
            return refused(LocationCause::Dots);
        }
        let left = folder.replace('&', "");
        if left.len() < folder.len() && matches!(&*left, "" | "." | "..") {
            return refused(LocationCause::Character('&'));
        }
    }
    if format == ManifestKind::Hls {
        return Ok(Vec::new());
    }
    if mpd::names_identifier(&root) || mpd::names_identifier(&root.replace('&', "")) {
        return refused(LocationCause::Identifier);
    }
    let risks = [("&", PathRisk::Ampersand), ("$$", PathRisk::Dollars)];
    let risks = risks.into_iter().filter(|(mark, _)| root.contains(mark));
    Ok(risks.map(|(_, risk)| risk).collect())
}
