//! MPD d'une copie locale (`NET.DL.03`, `COPY.PLAY.01`) : [`localize`], et ce qu'il partage avec le
//! reste. Le MPD vient d'un serveur : rien n'y est cru.
//!
//! - **Adresse absolue** : sous sa forme canonique ([`canonical`]), que tous les lecteurs prennent pour
//!   une adresse `http(s)` ; sinon, refusée.
//! - **Bornes** : celles de l'extracteur, et [`MAX_WORK_BYTES`] octets d'URI examinés ; annulable. Un
//!   attribut répété n'est gardé qu'une fois : rien à borner par élément.

use super::{
    BudgetCause, CopyError, MAX_URI_BYTES, Output, REFUSED_URI, cancelled, net_error, over,
    percent_decode, refused_url, web,
};
use std::sync::atomic::{AtomicBool, Ordering};

use url::Url;

mod localize;

pub(super) use localize::{RepFate, Uncopiable, localize, pattern};

/// Octets d'URI (résolues, développées, comparées) examinés au plus pour un MPD, chaque examen en
/// comptant [`WORK_STEP`] de plus ; au-delà, `ManifestBudget`.
const MAX_WORK_BYTES: u64 = 4 << 30;
const WORK_STEP: u64 = 64;
/// Travail entre deux lectures du jeton d'annulation.
const CANCEL_WORK: u64 = 64 << 10;

/// Valeurs de `$Number$` et `$Time$` d'un développement d'essai.
const NUMBER: u64 = 1_111_111_111_111_111_111;
const TIME: u64 = 2_222_222_222_222_222_222;

/// Travail fait, borné et annulable.
struct Work<'a> {
    left: u64,
    /// Travail depuis la dernière lecture du jeton.
    unread: u64,
    cancel: &'a AtomicBool,
    on: &'a Url,
}

impl<'a> Work<'a> {
    fn new(cancel: &'a AtomicBool, on: &'a Url) -> Work<'a> {
        Work {
            left: MAX_WORK_BYTES,
            unread: 0,
            cancel,
            on,
        }
    }

    fn spend(&mut self, bytes: usize) -> Result<(), CopyError> {
        let spent = WORK_STEP + bytes as u64;
        self.unread += spent;
        if self.unread >= CANCEL_WORK {
            self.unread = 0;
            if self.cancel.load(Ordering::Relaxed) {
                return Err(cancelled(self.on));
            }
        }
        self.left = self
            .left
            .checked_sub(spent)
            .ok_or_else(|| over(BudgetCause::Rewrite, false))?;
        Ok(())
    }
}

/// `by` à écrire à la place du texte `raw` : échappé une fois, pour un attribut (entre guillemets ou
/// apostrophes) comme pour un texte ; autant de fins de ligne que `raw`, à la fin (blancs de bord
/// d'une URI), pour qu'aucun élément ne change de ligne.
fn written(raw: &str, by: &str) -> String {
    let mut out = String::with_capacity(by.len() + 8);
    for c in by.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out.extend(raw.matches('\n'));
    out
}

/// `v` joint à `base` ; `None` s'il ne se résout pas, ou est plus long que [`MAX_URI_BYTES`].
fn join(base: &Url, v: &str) -> Option<Url> {
    if v.len() > MAX_URI_BYTES {
        return None;
    }
    base.join(v)
        .ok()
        .filter(|u| u.as_str().len() <= MAX_URI_BYTES)
}

/// Vrai si `v`, décodé, nomme un identifiant de modèle (`$RepresentationID$`…, à la casse près) :
/// hors d'un modèle, un autre lecteur le substituerait dans le chemin.
pub(super) fn names_identifier(v: &str) -> bool {
    if !v.contains(['$', '%']) {
        return false;
    }
    // `%05d` d'un format se décoderait : lu tel quel aussi.
    [Some(v.to_owned()), percent_decode(v)]
        .into_iter()
        .flatten()
        .any(|v| {
            let v = v.to_ascii_lowercase();
            [
                "representationid",
                "bandwidth",
                "number",
                "subnumber",
                "time",
            ]
            .iter()
            .any(|n| {
                let mark = format!("${n}");
                v.match_indices(&mark)
                    .any(|(i, _)| v[i + mark.len()..].starts_with(['$', '%']))
            })
        })
}

/// Vrai si l'adresse absolue `v` se lit partout comme une adresse `http(s)` : schéma en minuscules,
/// ni « .. », ni « \ », ni blanc.
fn canonical(v: &str) -> bool {
    let Some(rest) = v.strip_prefix("http://").or(v.strip_prefix("https://")) else {
        return false;
    };
    !rest.contains('\\')
        && !rest.contains(|c: char| c.is_whitespace() || c.is_control())
        && !rest
            .split(['/', '?', '#'])
            .any(|s| s.to_ascii_lowercase().replace("%2e", ".") == "..")
}

/// Vrai si `v` peut rester comme URI distante : adresse canonique, ou identifiant d'un schéma
/// qu'aucun lecteur n'ouvre comme un fichier (`concat:`, `crypto:`… en ouvrent un).
fn stays_remote(v: &str) -> bool {
    let Ok(u) = Url::parse(v) else { return false };
    if web(&u) {
        return canonical(v);
    }
    matches!(u.scheme(), "urn" | "data" | "skd" | "tag" | "ws" | "wss")
        && !v.contains("..")
        && !ma_dash::reads_as_file(v)
}

/// `$` doublé : texte littéral d'un modèle.
fn literal(s: &str) -> String {
    s.replace('$', "$$")
}

#[cfg(test)]
mod tests;
