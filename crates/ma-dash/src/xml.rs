//! Décodage du texte (à la main, sans `encoding_rs`), index des lignes et reconnaissance d'un
//! MPD par sa racine.

use std::borrow::Cow;
use std::ops::Range;

use crate::DashError;

/// Espace de noms DASH.
pub(crate) const DASH_NS: &str = "urn:mpeg:dash:schema:mpd:2011";

/// Noms admis d'`ISO-8859-1`.
pub(crate) const LATIN_1: [&str; 6] = [
    "iso-8859-1",
    "iso8859-1",
    "iso_8859-1",
    "latin1",
    "latin-1",
    "l1",
];

/// Décode le MPD : UTF-8 (BOM ou non), UTF-16 LE/BE avec BOM, `ISO-8859-1` déclaré (texte du
/// MPD gardé par `ma-open` pour la vue Manifeste, décodé par la même règle que [`crate::parse`]).
///
/// # Errors
/// [`DashError::Encoding`] : autre encodage, ou octets invalides.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, DashError> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest)
            .map(Cow::Borrowed)
            .map_err(|_| DashError::Encoding);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true).map(Cow::Owned).ok_or(DashError::Encoding);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false)
            .map(Cow::Owned)
            .ok_or(DashError::Encoding);
    }
    let declared = declared_encoding(bytes).map(str::to_ascii_lowercase);
    match declared.as_deref() {
        None | Some("utf-8" | "utf8" | "us-ascii" | "ascii") => std::str::from_utf8(bytes)
            .map(Cow::Borrowed)
            .map_err(|_| DashError::Encoding),
        Some(name) if LATIN_1.contains(&name) => {
            Ok(Cow::Owned(bytes.iter().map(|&b| char::from(b)).collect()))
        }
        Some(_) => Err(DashError::Encoding),
    }
}

/// UTF-16 strict (longueur impaire ou surrogat isolé : `None`).
fn utf16(bytes: &[u8], le: bool) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            if le {
                u16::from_le_bytes(*c)
            } else {
                u16::from_be_bytes(*c)
            }
        })
        .collect();
    String::from_utf16(&units).ok()
}

/// Valeur de `encoding` de la déclaration XML, si elle est en tête.
fn declared_encoding(bytes: &[u8]) -> Option<&str> {
    if !bytes.starts_with(b"<?xml") {
        return None;
    }
    let end = bytes.windows(2).take(512).position(|w| w == b"?>")?;
    let decl = std::str::from_utf8(&bytes[..end]).ok()?;
    encoding_span(decl).map(|r| &decl[r])
}

/// Place de la valeur de `encoding` dans la déclaration XML `decl`.
fn encoding_span(decl: &str) -> Option<Range<usize>> {
    let at = decl.find("encoding")? + "encoding".len();
    let rest = decl[at..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let start = decl.len() - rest.len() + 1;
    let len = decl[start..].find(quote)?;
    Some(start..start + len)
}

/// `text`, décodé d'un autre encodage ([`decode`]), dont la déclaration XML annonce UTF-8, celui
/// dans lequel il sera écrit ; mêmes lignes. Sans déclaration, ou sans `encoding`, UTF-8 est la règle.
#[must_use]
pub fn declare_utf8(text: &str) -> String {
    let decl = text.split_once("?>").map(|(d, _)| d);
    let span = decl
        .filter(|d| d.starts_with("<?xml"))
        .and_then(encoding_span);
    let mut out = text.to_owned();
    if let Some(r) = span {
        out.replace_range(r, "UTF-8");
    }
    out
}

/// Index des fins de ligne : ligne (à partir de 1) d'une position en octets, par recherche
/// binaire.
pub(crate) struct Lines(Vec<u32>);

impl Lines {
    pub(crate) fn new(text: &str) -> Lines {
        Lines(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| u32::try_from(i).unwrap_or(u32::MAX))
                .collect(),
        )
    }

    pub(crate) fn line(&self, pos: u64) -> u32 {
        let pos = u32::try_from(pos).unwrap_or(u32::MAX);
        u32::try_from(self.0.partition_point(|&nl| nl < pos)).unwrap_or(u32::MAX - 1) + 1
    }
}

/// Vrai si `head` (début d'un fichier, éventuellement tronqué) a pour racine l'élément `MPD` de
/// l'espace `urn:mpeg:dash:schema:mpd:2011` (ou l'ancien `urn:mpeg:DASH:schema:MPD:2011`), après BOM, déclaration, commentaires et
/// instructions de traitement.
#[must_use]
pub fn is_mpd(head: &[u8]) -> bool {
    let text: Cow<'_, str> = if let Some(r) = head.strip_prefix(&[0xFF, 0xFE]) {
        Cow::Owned(lossy_utf16(r, true))
    } else if let Some(r) = head.strip_prefix(&[0xFE, 0xFF]) {
        Cow::Owned(lossy_utf16(r, false))
    } else {
        String::from_utf8_lossy(head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head))
    };
    let mut s = text.as_ref();
    loop {
        s = s.trim_start();
        if let Some(r) = s.strip_prefix("<?") {
            let Some(e) = r.find("?>") else { return false };
            s = &r[e + 2..];
        } else if let Some(r) = s.strip_prefix("<!--") {
            let Some(e) = r.find("-->") else { return false };
            s = &r[e + 3..];
        } else if s.starts_with("<!") {
            return false;
        } else {
            break;
        }
    }
    let Some(tag) = s.strip_prefix('<') else {
        return false;
    };
    let name_end = tag
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(tag.len());
    let (prefix, local) = match tag[..name_end].split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, &tag[..name_end]),
    };
    if local != "MPD" {
        return false;
    }
    let attrs = &tag[name_end..tag.find('>').unwrap_or(tag.len())];
    let attr = prefix.map_or_else(|| "xmlns".to_owned(), |p| format!("xmlns:{p}"));
    [
        format!("{attr}=\"{DASH_NS}\""),
        format!("{attr}='{DASH_NS}'"),
        format!("{attr}=\"{}\"", crate::parse::DASH_NS_LEGACY),
        format!("{attr}='{}'", crate::parse::DASH_NS_LEGACY),
    ]
    .iter()
    .any(|needle| {
        attrs
            .match_indices(needle.as_str())
            .any(|(i, _)| i == 0 || attrs[..i].ends_with(char::is_whitespace))
    })
}

fn lossy_utf16(bytes: &[u8], le: bool) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|c| {
        if le {
            u16::from_le_bytes(*c)
        } else {
            u16::from_be_bytes(*c)
        }
    });
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
