//! Playlist HLS copiée, telle que d'autres lecteurs la lisent (`NET.DL.02`) : ce que la copie garde
//! ne doit pas y désigner un fichier que notre lecture n'a pas vu. L'emplacement des playlists est
//! jugé à part ([`super::place`]). Une URI que nous ne lisons pas est refusée quel que soit son nom :
//! le fichier voisin peut être l'original d'une playlist (`<nom>.orig`), gardé avec le texte du
//! serveur, que le lecteur suivrait hors de la destination.
//!
//! `FFmpeg` 6.1, fichiers ouverts relevés sous `strace`, sur une playlist locale :
//! - il finit une ligne à LF, mais aussi à CR et à NUL, et ne retire pas les blancs de tête : une
//!   balise ou un commentaire derrière un blanc y est une URI ([`line`]) ;
//! - dans une liste d'attributs, « \ » protège le caractère suivant (`\"` ne ferme pas la valeur) et
//!   un blanc finit une valeur sans guillemets : d'autres attributs `URI` apparaissent ([`line`]) ;
//! - il joint l'URI au dossier sans la décoder ni la réduire, « ? » et « # » compris, et laisse le
//!   noyau suivre les « .. » : « // » n'y compte pas pour un dossier, `x.ts#/..` en est un
//!   ([`plain`]) ;
//! - il ne lit que 4095 octets d'une ligne : `URI="v.m3u8.orig~"` peut y perdre son « ~ » ([`line`]) ;
//! - il ouvre un fichier à travers un protocole imbriqué (`crypto:/…`, [`stays_remote`]).
//!
//! [`localize`] (M8g, `COPY.PLAY.01`) ne laisse au serveur aucun nom de fichier : chaque URI de la
//! playlist réécrite est un nom fabriqué, une adresse absolue ou [`REFUSED_URI`].

use super::names::LocalName;
use super::{
    BudgetCause, CopyError, MAX_CONFINE_PASSES, MAX_URI_BYTES, REFUSED_URI, map_uris, over,
    percent_decode, refused_url, reserved, web,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use url::Url;

/// Schémas qui en enveloppent un autre, ou désignent un fichier ou un descripteur de la machine.
const LOCAL_SCHEMES: &[&str] = &[
    "async", "bluray", "cache", "concat", "concatf", "crypto", "fd", "file", "hls", "pipe",
    "subfile", "tee", "unix",
];

/// Octets d'une ligne que lit `FFmpeg` (`MAX_URL_SIZE`, NUL final compris) ; la suite est perdue.
const LINE_BYTES: usize = 4095;

/// Vrai si l'URI relative `v` désigne le même fichier pour tout lecteur, qu'il la décode ou non,
/// qu'il la coupe ou non à « ? » et « # », qu'il réduise « .. » sur le texte ou par le noyau, et si
/// ce fichier n'a pas un nom que la copie se réserve ([`reserved`]).
pub(super) fn plain(v: &str) -> bool {
    let path = v.split(['?', '#']).next().unwrap_or_default();
    // `{$x}` : variable d'`EXT-X-DEFINE`, dont la valeur n'est pas contrôlée.
    if v.contains(['\\', '\0']) || v.contains("{$") || v[path.len()..].contains('/') || reserved(v)
    {
        return false;
    }
    let mut segs = path.split('/').peekable();
    // Un 1er segment à « : » se lirait comme un schéma.
    if segs.peek().is_some_and(|s| s.contains(':')) {
        return false;
    }
    while let Some(s) = segs.next() {
        if s.is_empty() && segs.peek().is_some() {
            return false;
        }
        let Some(d) = percent_decode(s) else {
            return false;
        };
        if d.contains(['/', '\\'])
            || d.chars().any(char::is_control)
            || (d != s && matches!(&*d, "." | ".."))
            || reserved(&d)
        {
            return false;
        }
    }
    true
}

/// Sort d'une adresse absolue qui reste distante.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Remote {
    Keep,
    /// À écrire sous sa forme résolue : un blanc ou un caractère de contrôle cache son schéma.
    Resolved,
    /// Un lecteur y ouvrirait un fichier.
    Refused,
}

/// Sort de l'adresse absolue `v`, qui reste distante : seul ce qui ouvre un fichier est refusé (les
/// schémas des systèmes de protection sont ouverts à tous).
pub(super) fn stays_remote(v: &str) -> Remote {
    let local = Url::parse(v).is_ok_and(|u| {
        let outer = u.scheme().split('+').next().unwrap_or_default();
        LOCAL_SCHEMES.contains(&outer)
    });
    if local || ma_dash::reads_as_file(v) {
        Remote::Refused
    } else if v.trim() != v || v.contains(char::is_control) {
        Remote::Resolved
    } else {
        Remote::Keep
    }
}

/// Sort d'une ressource citée par une playlist copiée.
#[cfg_attr(not(test), expect(dead_code))] // employé avec le nouveau plan de copie
#[derive(Debug, Clone)]
pub(super) enum Fate {
    /// Rangée sous ce nom, reçue ou non.
    Local(LocalName),
    /// Laissée en ligne (variante non choisie).
    Remote,
    Refused,
}

/// Playlist réécrite par [`localize`]. Sans `Debug` : les adresses peuvent porter des identifiants.
#[cfg_attr(not(test), expect(dead_code))]
pub(super) struct Localized {
    pub text: String,
    /// Adresses que le texte laisse en ligne, chacune une fois, dans l'ordre du texte : clés et
    /// semblables, et ressources au sort [`Fate::Remote`].
    pub remote: Vec<Url>,
    /// Une entrée par URI ou ligne remplacée par [`REFUSED_URI`].
    pub refused: Vec<Url>,
}

/// Une adresse écrite par [`localize`].
struct Written {
    /// Adresse laissée en ligne ; `None` : nom local.
    remote: Option<Url>,
    /// Dernier passage qui l'a relue.
    pass: u32,
}

/// Réécrit la playlist `text`, rangée sous le nom `at` : aucune URI du serveur n'y reste telle
/// quelle. `fate` : sort d'une URI de ressource copiée, résolue contre `base` (URL finale) ; les
/// autres (clés, données de session, pilotage, intercalaires) restent en ligne sans lui être
/// soumises, quel que soit leur schéma (`skd:`…) s'il n'ouvre pas de fichier. Une ressource copiée
/// n'est jamais qu'en `http(s)`. Même nombre de lignes, mêmes fins de ligne.
///
/// Le texte est ensuite relu jusqu'à ne plus changer : seules y passent les adresses écrites ici, et
/// une ligne qu'un autre lecteur lirait autrement est refusée ([`line`]). Chaque passage, deux au
/// moins, est décompté de `room` ; au-delà, ou après [`MAX_CONFINE_PASSES`] relectures,
/// `ManifestBudget`.
#[cfg_attr(not(test), expect(dead_code))]
pub(super) fn localize(
    text: &str,
    base: &Url,
    at: &LocalName,
    fate: &dyn Fn(&Url) -> Fate,
    room: &mut u64,
    cancel: &AtomicBool,
) -> Result<Localized, CopyError> {
    let mut written: HashMap<String, Written> = HashMap::new();
    let mut refused = Vec::new();
    let first = map_uris(text, room, cancel, base, |uri, stays| {
        let (by, remote) = match target(uri, base, stays, fate) {
            Ok((_, Some(name))) => (name.from(at), None),
            Ok((url, None)) => (absolute(&url), Some(url)),
            Err(url) => {
                refused.push(url);
                return Some(REFUSED_URI.to_owned());
            }
        };
        let known = Written { remote, pass: 0 };
        written.entry(by.clone()).or_insert(known);
        Some(by)
    })?;
    refused.extend(first.refused);
    let mut text = first.text.unwrap_or_else(|| text.to_owned());
    for pass in 1..=MAX_CONFINE_PASSES {
        // Relevées au dernier passage : une adresse refusée entre-temps n'est plus en ligne.
        let mut remote = Vec::new();
        let check = map_uris(&text, room, cancel, base, |uri, stays| {
            if uri == REFUSED_URI {
                return None;
            }
            let known = written.get_mut(uri).filter(|w| match &w.remote {
                Some(url) => stays_remote(uri) == Remote::Keep && (stays || web(url)),
                None => !stays,
            });
            let Some(known) = known else {
                refused.push(refused_url(uri));
                return Some(REFUSED_URI.to_owned());
            };
            if known.pass != pass {
                known.pass = pass;
                remote.extend(known.remote.clone());
            }
            None
        })?;
        refused.extend(check.refused);
        match check.text {
            Some(changed) => text = changed,
            None => {
                return Ok(Localized {
                    text,
                    remote,
                    refused,
                });
            }
        }
    }
    Err(over(BudgetCause::Rewrite, false))
}

/// Ce que désigne l'URI `uri` lue avec la base `base` : son adresse et son nom local (`None` : elle
/// reste en ligne). `stays` : URI qui reste toujours en ligne. Erreur : l'adresse refusée.
fn target(
    uri: &str,
    base: &Url,
    stays: bool,
    fate: &dyn Fn(&Url) -> Fate,
) -> Result<(Url, Option<LocalName>), Url> {
    let url = match base.join(uri) {
        Ok(r) if uri.len() <= MAX_URI_BYTES && r.as_str().len() <= MAX_URI_BYTES => r,
        _ => return Err(refused_url(uri)),
    };
    if !stays {
        if !web(&url) {
            return Err(url);
        }
        match fate(&url) {
            Fate::Local(name) => return Ok((url, Some(name))),
            Fate::Remote => {}
            Fate::Refused => return Err(url),
        }
    }
    if stays_remote(&absolute(&url)) == Remote::Keep {
        Ok((url, None))
    } else {
        Err(url)
    }
}

/// Adresse `url` telle qu'elle s'écrit dans une playlist : sans guillemet ni « \ », qui y ferment ou
/// protègent (un schéma opaque et une requête les gardent).
fn absolute(url: &Url) -> String {
    url.as_str().replace('"', "%22").replace('\\', "%5C")
}

/// Ce que deviendrait une ligne avant l'examen de ses URI.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Line {
    /// Lue de même par tous, URI à part.
    Same,
    /// Balise, commentaire ou rien derrière `n` octets de blancs, à retirer.
    Blank(usize),
    /// Un lecteur y verrait une URI que nous n'y lisons pas : à remplacer en entier par ce texte.
    Refused(String),
}

/// Examine la ligne `body` (sans sa fin), dont notre lecture tire les URI `spans`.
pub(super) fn line(body: &str, spans: impl Iterator<Item = Range<usize>>) -> Line {
    let tag = body.trim_start();
    let is_tag = tag.starts_with('#');
    let mut pieces = body.split(['\r', '\0']);
    let first = pieces.next().unwrap_or_default();
    let cut = first.len() < body.len();
    // Une URI coupée à la fin d'une ligne trop longue : sans danger si elle reste distante.
    let long = first.len() > LINE_BYTES;
    let short = &first[..first.floor_char_boundary(LINE_BYTES)];
    let far = |v: &str| Url::parse(v).is_ok() && stays_remote(v) == Remote::Keep;
    // Seuls les blancs ASCII sont retirés par tous.
    let ascii = |c: char| c == '\x0b' || c.is_ascii_whitespace();
    let mut refused = pieces.any(|p| !p.trim_matches(ascii).is_empty())
        || (!is_tag && (cut || long && !far(short)));
    // Le reste d'une ligne coupée est déjà jugé : ses attributs sont lus dans le 1er morceau.
    if !refused && first.trim_start().starts_with("#EXT") && first.contains("URI=") {
        let known: Vec<&str> = spans.map(|r| &body[r]).collect();
        let hidden = |v: &String| !v.is_empty() && !known.contains(&&**v);
        refused = lax_uris(first).any(|v| hidden(&v))
            || long && lax_uris(short).any(|v| hidden(&v) && !far(&v));
    }
    if refused {
        let mark = if is_tag { "#" } else { "" };
        return Line::Refused(format!("{mark}{REFUSED_URI}"));
    }
    // Une ligne de blancs hors ASCII est vide pour nous, une URI pour qui ne les retire pas.
    if is_tag && tag.len() < body.len() || tag.is_empty() && !body.is_ascii() {
        return Line::Blank(body.len() - tag.len());
    }
    Line::Same
}

/// Valeurs des attributs `URI` de la balise `tag`, telles que les lit `ff_parse_key_value` : listes
/// séparées par des virgules ou des blancs ASCII, « \ » qui protège le caractère suivant entre
/// guillemets, guillemet non fermé admis.
fn lax_uris(tag: &str) -> impl Iterator<Item = String> {
    let gap = |c: char| c == ',' || c == '\x0b' || c.is_ascii_whitespace();
    let mut rest = tag.split_once(':').map_or("", |(_, list)| list);
    std::iter::from_fn(move || {
        loop {
            let (key, after) = rest.trim_start_matches(gap).split_once('=')?;
            let value;
            if let Some(quoted) = after.strip_prefix('"') {
                let mut v = String::new();
                let mut chars = quoted.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => v.extend(chars.next()),
                        c => v.push(c),
                    }
                }
                rest = chars.as_str();
                value = v;
            } else {
                let end = after.find(gap).unwrap_or(after.len());
                value = after[..end].to_owned();
                rest = &after[end..];
            }
            if key == "URI" {
                return Some(value);
            }
        }
    })
}

#[cfg(test)]
mod tests;
