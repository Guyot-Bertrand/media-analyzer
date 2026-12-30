//! Modèles d'URL de `SegmentTemplate` (ISO/IEC 23009-1 §5.3.9.4.4) : `$RepresentationID$`,
//! `$Number$`, `$Bandwidth$`, `$Time$`, `$$` et le format `%0Nd`.

use std::fmt::Write as _;

use ma_core::{Param, Severity};

use crate::messages::{DASH_TEMPLATE_INVALID, sub_family};
use crate::{Finding, MAX_PARAM_CHARS, MAX_TEMPLATE_IDENTIFIERS, MAX_URL_BYTES, Pos};

/// Largeur maximale d'un format `%0Nd`.
pub const MAX_FORMAT_WIDTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ident {
    RepresentationId,
    Number,
    Bandwidth,
    Time,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Lit(String),
    Id(Ident, usize),
}

/// Modèle lu : parties littérales et identifiants (avec largeur de format).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
}

pub(crate) fn invalid(raw: &str) -> Finding {
    Finding {
        pos: Pos::default(),
        def: &DASH_TEMPLATE_INVALID,
        severity: Severity::Error,
        sub_family: sub_family(&DASH_TEMPLATE_INVALID),
        params: vec![(
            "template",
            Param::Text(raw.chars().take(MAX_PARAM_CHARS).collect()),
        )],
    }
}

fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// Encodage en pourcentage d'une valeur substituée, comme segment de chemin (non réservés
/// seuls gardés).
fn encode(v: &str, out: &mut String) {
    for b in v.bytes() {
        if unreserved(b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}

/// Longueur de `v` encodé par [`encode`].
fn encoded_len(v: &str) -> usize {
    v.bytes().map(|b| if unreserved(b) { 1 } else { 3 }).sum()
}

impl Template {
    /// Lit un modèle.
    ///
    /// # Errors
    /// `dash-template-invalid` : identifiant inconnu, `$` non fermé, format autre que `%0Nd`
    /// (largeur de 1 à [`MAX_FORMAT_WIDTH`]), format sur `$RepresentationID$`, ou plus de
    /// [`MAX_TEMPLATE_IDENTIFIERS`] identifiants, ou modèle brut plus long que [`MAX_URL_BYTES`],
    /// refusé avant toute analyse (position par défaut, à situer par l'appelant).
    pub fn parse(raw: &str) -> Result<Template, Finding> {
        if raw.len() > MAX_URL_BYTES {
            return Err(invalid(raw));
        }
        let mut parts = Vec::new();
        let mut idents = 0usize;
        let mut lit = String::new();
        let mut rest = raw;
        while let Some(i) = rest.find('$') {
            lit.push_str(&rest[..i]);
            let after = &rest[i + 1..];
            let j = after.find('$').ok_or_else(|| invalid(raw))?;
            let tag = &after[..j];
            rest = &after[j + 1..];
            if tag.is_empty() {
                lit.push('$');
                continue;
            }
            let (name, fmt) = match tag.split_once('%') {
                Some((n, f)) => (n, Some(f)),
                None => (tag, None),
            };
            let ident = match name {
                "RepresentationID" => Ident::RepresentationId,
                "Number" => Ident::Number,
                "Bandwidth" => Ident::Bandwidth,
                "Time" => Ident::Time,
                _ => return Err(invalid(raw)),
            };
            let width = match fmt {
                None => 0,
                Some(_) if ident == Ident::RepresentationId => return Err(invalid(raw)),
                Some(f) => {
                    let digits = f
                        .strip_prefix('0')
                        .and_then(|f| f.strip_suffix('d'))
                        .ok_or_else(|| invalid(raw))?;
                    if digits.is_empty()
                        || digits.len() > 2
                        || !digits.bytes().all(|b| b.is_ascii_digit())
                    {
                        return Err(invalid(raw));
                    }
                    let w: usize = digits.parse().map_err(|_| invalid(raw))?;
                    if w == 0 || w > MAX_FORMAT_WIDTH {
                        return Err(invalid(raw));
                    }
                    w
                }
            };
            idents += 1;
            if idents > MAX_TEMPLATE_IDENTIFIERS {
                return Err(invalid(raw));
            }
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(&mut lit)));
            }
            parts.push(Part::Id(ident, width));
        }
        lit.push_str(rest);
        if !lit.is_empty() {
            parts.push(Part::Lit(lit));
        }
        Ok(Template { parts })
    }

    /// Longueur maximale d'un développement pour `rep_id` (valeurs numériques les plus longues),
    /// sans rien allouer.
    #[must_use]
    pub fn max_len(&self, rep_id: &str) -> usize {
        self.parts
            .iter()
            .map(|p| match p {
                Part::Lit(s) => s.len(),
                Part::Id(Ident::RepresentationId, _) => encoded_len(rep_id),
                Part::Id(_, w) => (*w).max(20),
            })
            .fold(0usize, usize::saturating_add)
    }

    /// Vrai si le modèle porte `ident` `$Time$`.
    #[must_use]
    pub fn uses_time(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Id(Ident::Time, _)))
    }

    /// Vrai si le modèle porte `$Number$`.
    #[must_use]
    pub fn uses_number(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Id(Ident::Number, _)))
    }

    /// Modèle des seuls segments d'une Representation : `$RepresentationID$` et `$Bandwidth$`
    /// remplacés comme par [`Self::expand`], `$Number$`, `$Time$` et `$$` laissés. `None` s'il
    /// dépasserait [`MAX_URL_BYTES`].
    #[must_use]
    pub fn of_representation(&self, rep_id: &str, bandwidth: u64) -> Option<String> {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                Part::Lit(s) => out.push_str(&s.replace('$', "$$")),
                Part::Id(Ident::RepresentationId, _) => encode(rep_id, &mut out),
                Part::Id(Ident::Bandwidth, w) => {
                    let _ = write!(out, "{bandwidth:0w$}");
                }
                Part::Id(id, w) => {
                    out.push_str(if *id == Ident::Time {
                        "$Time"
                    } else {
                        "$Number"
                    });
                    if *w > 0 {
                        let _ = write!(out, "%0{w}d");
                    }
                    out.push('$');
                }
            }
            if out.len() > MAX_URL_BYTES {
                return None;
            }
        }
        Some(out)
    }

    /// Identifiant qui change d'un segment à l'autre et sa largeur (`true` : `$Time$`), s'il n'y en a
    /// qu'un, écrit une fois.
    #[must_use]
    pub fn variable(&self) -> Option<(bool, usize)> {
        let mut all = self.parts.iter().filter_map(|p| match p {
            Part::Id(Ident::Time, w) => Some((true, *w)),
            Part::Id(Ident::Number, w) => Some((false, *w)),
            _ => None,
        });
        all.next().filter(|_| all.next().is_none())
    }

    /// Développe le modèle ; chaque valeur substituée est encodée en pourcentage comme segment de
    /// chemin, le reste (requête comprise) est gardé tel quel. `None` si l'URL dépasserait
    /// [`MAX_URL_BYTES`] (vérifié avant chaque ajout, rien n'est alloué au-delà).
    ///
    /// Les valeurs numériques les plus longues étant `u64::MAX`, `expand(id, u64::MAX, u64::MAX,
    /// u64::MAX)` borne la longueur de tout développement du modèle pour cet `id`.
    #[must_use]
    pub fn expand(&self, rep_id: &str, number: u64, bandwidth: u64, time: u64) -> Option<String> {
        let mut out = String::new();
        let fits = |out: &String, more: usize| out.len().saturating_add(more) <= MAX_URL_BYTES;
        for p in &self.parts {
            match p {
                Part::Lit(s) => {
                    if !fits(&out, s.len()) {
                        return None;
                    }
                    out.push_str(s);
                }
                Part::Id(Ident::RepresentationId, _) => {
                    if !fits(&out, encoded_len(rep_id)) {
                        return None;
                    }
                    encode(rep_id, &mut out);
                }
                Part::Id(id, w) => {
                    let v = match id {
                        Ident::Number => number,
                        Ident::Bandwidth => bandwidth,
                        _ => time,
                    };
                    // Au plus `MAX_FORMAT_WIDTH` (32) ou 20 chiffres.
                    if !fits(&out, (*w).max(20)) {
                        return None;
                    }
                    let _ = write!(out, "{v:0w$}");
                }
            }
        }
        Some(out)
    }

    /// Vrai si le développement dépend de la Representation (`$RepresentationID$`, `$Bandwidth$`).
    #[must_use]
    pub fn varies_by_representation(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Id(Ident::RepresentationId | Ident::Bandwidth, _)))
    }

    /// Vrai si le modèle porte `$RepresentationID$`.
    #[must_use]
    pub fn uses_representation_id(&self) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Id(Ident::RepresentationId, _)))
    }

    /// Vrai si une valeur substituée pourrait achever un encodage en pourcentage (`%$Number$E`
    /// donne `%2E` pour le numéro 2) : le texte développé change alors de sens selon la valeur.
    #[must_use]
    pub fn splits_escape(&self) -> bool {
        self.parts.windows(2).any(|w| match w {
            [Part::Lit(s), Part::Id(..)] => s.bytes().rev().take(2).any(|b| b == b'%'),
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn representation_values_and_split_escapes() {
        let t = Template::parse("$RepresentationID$/$Number%03d$").unwrap();
        assert_eq!(t.expand("a/..", 7, 0, 0).unwrap(), "a%2F../007");
        assert!(t.varies_by_representation() && t.uses_representation_id());
        let t = Template::parse("$Bandwidth$").unwrap();
        assert!(t.varies_by_representation() && !t.uses_representation_id());
        assert!(
            !Template::parse("$Time$")
                .unwrap()
                .varies_by_representation()
        );
        for (raw, split) in [
            ("%$Number$E", true),
            ("a%2$Number$", true),
            ("%2F$Number$", false),
            ("$Number$%2F", false),
            // Deux identifiants : le premier peut finir l'encodage, comme un texte.
            ("%$Time$$Number$", true),
        ] {
            assert_eq!(
                Template::parse(raw).unwrap().splits_escape(),
                split,
                "{raw}"
            );
        }
    }
}
