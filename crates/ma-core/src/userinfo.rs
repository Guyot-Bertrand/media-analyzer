//! Masquage des identifiants d'URL (`user:pass@`) dans un texte libre : paramètre de message,
//! détail d'erreur, ligne de playlist que l'analyseur d'URL ne sait pas lire. Lecture textuelle,
//! sans analyseur d'URL, qui suit les formes qu'un analyseur WHATWG lit comme une autorité :
//! `//`, `\\` (ou mélangés, tabulations et sauts de ligne ignorés), et `http:`, `https:`, `ws:`,
//! `wss:`, `ftp:` suivis directement de l'autorité ; `//` seulement en tête d'une référence.
//! Dans l'autorité (jusqu'à `/`, `\`, `?` ou `#`, guillemets et chevrons compris), tout ce qui
//! précède le dernier `@` est retiré. Prudente : un texte libre qui ressemble à une autorité perd
//! aussi ce qui précède son `@`.

use std::borrow::Cow;

use crate::{Message, Param};

/// Schémas « spéciaux » (WHATWG) dont l'autorité peut suivre `:` sans `//`. `file:` n'a pas
/// d'identifiants.
const SPECIAL: [&[u8]; 5] = [b"http", b"https", b"ws", b"wss", b"ftp"];

fn is_slash(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

/// Caractère ignoré par un analyseur WHATWG au milieu d'une URL.
fn is_stripped(c: u8) -> bool {
    matches!(c, b'\t' | b'\n' | b'\r')
}

fn is_scheme_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.')
}

/// Fin d'une autorité commencée en `a` : `/`, `\\`, `?` ou `#` seulement, comme un analyseur
/// d'URL (un guillemet ou un chevron peut faire partie de l'userinfo). Un `@` après un guillemet
/// (valeur d'attribut suivante) fait donc masquer plus que l'userinfo : trop masquer est
/// acceptable, laisser passer un mot de passe ne l'est pas.
fn authority_end(b: &[u8], a: usize) -> usize {
    b[a..]
        .iter()
        .position(|&c| matches!(c, b'/' | b'\\' | b'?' | b'#'))
        .map_or(b.len(), |k| a + k)
}

/// Début de l'autorité si `b[i]` ouvre une URL (marqueur `//`, ou `:` d'un schéma spécial) :
/// position après le marqueur et les barres qui le suivent.
fn authority_start(b: &[u8], i: usize) -> Option<usize> {
    let skip = |mut j: usize| {
        while j < b.len() && (is_slash(b[j]) || is_stripped(b[j])) {
            j += 1;
        }
        j
    };
    // `//` en tête d'une référence seulement (début, après `:` ou un séparateur), pas au milieu
    // d'un chemin (`seg//v@2.ts`).
    let opens = i == 0
        || matches!(
            b[i - 1],
            b':' | b' ' | b'"' | b'\'' | b'=' | b'(' | b'<' | b'[' | b',' | b';'
        )
        || is_stripped(b[i - 1]);
    if is_slash(b[i]) && opens {
        let mut j = i + 1;
        while j < b.len() && is_stripped(b[j]) {
            j += 1;
        }
        return (j < b.len() && is_slash(b[j])).then(|| skip(j + 1));
    }
    if b[i] == b':' {
        let mut s = i;
        while s > 0 && is_scheme_char(b[s - 1]) {
            s -= 1;
        }
        let scheme = &b[s..i];
        if SPECIAL.iter().any(|w| w.eq_ignore_ascii_case(scheme)) {
            return Some(skip(i + 1));
        }
    }
    None
}

/// `s` sans les identifiants des URL qu'il contient (voir le module) ; emprunté s'il n'y en a
/// pas.
#[must_use]
pub fn mask_userinfo(s: &str) -> Cow<'_, str> {
    if !s.contains('@') {
        return Cow::Borrowed(s);
    }
    let b = s.as_bytes();
    let mut out = String::new();
    let mut last = 0;
    let mut i = 0;
    while i < b.len() {
        let Some(a) = authority_start(b, i) else {
            i += 1;
            continue;
        };
        let end = authority_end(b, a);
        if let Some(at) = b[a..end].iter().rposition(|&c| c == b'@') {
            // Bornes sur des caractères ASCII : coupes valides en UTF-8.
            out.push_str(&s[last..a]);
            last = a + at + 1;
        }
        i = end.max(i + 1);
    }
    if last == 0 {
        Cow::Borrowed(s)
    } else {
        out.push_str(&s[last..]);
        Cow::Owned(out)
    }
}

impl Message {
    /// Le message, chaque paramètre texte passé par [`mask_userinfo`].
    #[must_use]
    pub fn without_userinfo(mut self) -> Message {
        for (_, p) in &mut self.params {
            if let Param::Text(t) = p
                && let Cow::Owned(m) = mask_userinfo(t)
            {
                *t = m;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::mask_userinfo;

    #[test]
    fn masks_every_authority_form() {
        for (input, want) in [
            (
                "https://user:s3cr3t@h.example/k.bin",
                "https://h.example/k.bin",
            ),
            ("http://user:s3cr3t@[bad/k.bin", "http://[bad/k.bin"),
            ("//user:s3cr3t@h/x", "//h/x"),
            ("\\\\user:s3cr3t@h/x", "\\\\h/x"),
            ("https:/\t/user:s3cr3t@h/x", "https:/\t/h/x"),
            ("http:user:s3cr3t@h/x", "http:h/x"),
            ("HTTPS:///user:s3cr3t@h", "HTTPS:///h"),
            ("https://us@er:s3cr3t@h/x", "https://h/x"),
            ("https://us er:s3 cr3t@h?q", "https://h?q"),
            (
                "URI=\"https://user:s3cr3t@h/a\",X=\"ftp://u:p@f\"",
                "URI=\"https://h/a\",X=\"ftp://f\"",
            ),
            ("ws://é:ü@hôte/x", "ws://hôte/x"),
            // Revue de sécurité : guillemets et chevrons ne terminent pas l'autorité.
            ("https://user:pa'ss@h/x", "https://h/x"),
            ("http://user:pa<ss@[bad/x", "http://[bad/x"),
            ("https://user:pa\"ss@h/x", "https://h/x"),
            (
                "#EXT-X-KEY:METHOD=AES-128,URI=\"https://u:p@h/k\",IV=0x01,KEYFORMAT=\"x\"",
                "#EXT-X-KEY:METHOD=AES-128,URI=\"https://h/k\",IV=0x01,KEYFORMAT=\"x\"",
            ),
        ] {
            assert_eq!(mask_userinfo(input), want, "{input}");
        }
    }

    #[test]
    fn leaves_other_text_intact() {
        for s in [
            "seg//v@2.ts",
            "mail me@example.org",
            "https://h.example/a@b",
            "https://h/x?u=a@b",
            "key.bin",
            "",
            "mailto:me@example.org",
        ] {
            assert!(
                matches!(mask_userinfo(s), std::borrow::Cow::Borrowed(_)),
                "{s}"
            );
        }
    }
}
