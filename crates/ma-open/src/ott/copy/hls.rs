//! Playlist HLS copiée, telle que d'autres lecteurs la lisent (`NET.DL.02`) : ce que la copie garde
//! ne doit pas y désigner un fichier que notre lecture n'a pas vu. L'emplacement des playlists est
//! jugé à part ([`super::place`]).
//!
//! `FFmpeg` 6.1, fichiers ouverts relevés sous `strace`, sur une playlist locale :
//! - il finit une ligne à LF, mais aussi à CR et à NUL, et ne retire pas les blancs de tête : une
//!   balise ou un commentaire derrière un blanc y est une URI ([`line`]) ;
//! - dans une liste d'attributs, « \ » protège le caractère suivant (`\"` ne ferme pas la valeur) et
//!   un blanc finit une valeur sans guillemets : d'autres attributs `URI` apparaissent ([`line`]) ;
//! - il joint l'URI au dossier sans la décoder ni la réduire, « ? » et « # » compris, et laisse le
//!   noyau suivre les « .. » : « // » n'y compte pas pour un dossier, `x.ts#/..` en est un
//!   ([`plain`]) ;
//! - il ouvre un fichier à travers un protocole imbriqué (`crypto:/…`, [`stays_remote`]).

use super::{REFUSED_URI, percent_decode};
use std::ops::Range;
use url::Url;

/// Schémas qui en enveloppent un autre, ou désignent un fichier ou un descripteur de la machine.
const LOCAL_SCHEMES: &[&str] = &[
    "async", "bluray", "cache", "concat", "concatf", "crypto", "fd", "file", "hls", "pipe",
    "subfile", "tee", "unix",
];

/// Vrai si l'URI relative `v` désigne le même fichier pour tout lecteur, qu'il la décode ou non,
/// qu'il la coupe ou non à « ? » et « # », qu'il réduise « .. » sur le texte ou par le noyau.
pub(super) fn plain(v: &str) -> bool {
    let path = v.split(['?', '#']).next().unwrap_or_default();
    // `{$x}` : variable d'`EXT-X-DEFINE`, dont la valeur n'est pas contrôlée.
    if v.contains(['\\', '\0']) || v.contains("{$") || v[path.len()..].contains('/') {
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

/// Ce que deviendrait une ligne avant l'examen de ses URI.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Line {
    /// Lue de même par tous, URI à part.
    Same,
    /// Balise ou commentaire derrière `n` octets de blancs, à retirer.
    Blank(usize),
    /// Un lecteur y verrait une URI que nous n'y lisons pas : à remplacer en entier par ce texte.
    Refused(String),
}

/// Vrai si `v`, prise pour une URI, peut sortir du dossier de la playlist.
fn leaves(v: &str) -> bool {
    v.contains(['/', ':'])
}

/// Examine la ligne `body` (sans sa fin), dont notre lecture tire les URI `spans`.
pub(super) fn line(body: &str, spans: impl Iterator<Item = Range<usize>>) -> Line {
    let tag = body.trim_start();
    let is_tag = tag.starts_with('#');
    let mut pieces = body.split(['\r', '\0']);
    let first = pieces.next().unwrap_or_default();
    let cut = first.len() < body.len();
    let mut refused = pieces.any(leaves) || (cut && !is_tag && leaves(body));
    // Le reste d'une ligne coupée est déjà jugé : ses attributs sont lus dans le 1er morceau.
    if !refused && first.trim_start().starts_with("#EXT") && first.contains("URI=") {
        let known: Vec<&str> = spans.map(|r| &body[r]).collect();
        refused = lax_uris(first).any(|v| leaves(&v) && !known.contains(&&*v));
    }
    if refused {
        let mark = if is_tag { "#" } else { "" };
        return Line::Refused(format!("{mark}{REFUSED_URI}"));
    }
    if is_tag && tag.len() < body.len() && tag.contains('/') {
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
