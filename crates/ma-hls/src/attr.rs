//! Listes d'attributs (`NOM=valeur,NOM="valeur"`, RFC 8216 §4.2) et valeurs typées. Lecture en
//! un seul passage : linéaire quelle que soit l'entrée.

/// Attribut lu : nom, valeur (sans les guillemets) et si elle était entre guillemets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attr<'a> {
    pub name: &'a str,
    pub value: &'a str,
    pub quoted: bool,
}

/// Morceau de liste illisible : nom (ou morceau sans `=`) et valeur telle qu'écrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AttrError<'a> {
    pub name: &'a str,
    pub value: &'a str,
}

/// Lit une liste d'attributs. Les morceaux illisibles (sans `=`, guillemet non fermé, texte
/// après la valeur entre guillemets) vont dans la 2e liste ; la lecture reprend à la virgule
/// suivante.
pub(crate) fn parse_list(s: &str) -> (Vec<Attr<'_>>, Vec<AttrError<'_>>) {
    let mut attrs = Vec::new();
    let mut errors = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        // Nom : jusqu'au `=` ou à la virgule.
        let start = i;
        while i < b.len() && b[i] != b'=' && b[i] != b',' {
            i += 1;
        }
        let name = s[start..i].trim();
        if i >= b.len() || b[i] == b',' {
            if !name.is_empty() {
                errors.push(AttrError { name, value: "" });
            }
            i += 1;
            continue;
        }
        i += 1; // `=`
        while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        if i < b.len() && b[i] == b'"' {
            let open = i + 1;
            let Some(close) = s[open..].find('"').map(|k| open + k) else {
                errors.push(AttrError {
                    name,
                    value: &s[i..],
                });
                break;
            };
            let value = &s[open..close];
            i = close + 1;
            let tail = i;
            while i < b.len() && b[i] != b',' {
                i += 1;
            }
            if s[tail..i].trim().is_empty() {
                attrs.push(Attr {
                    name,
                    value,
                    quoted: true,
                });
            } else {
                errors.push(AttrError {
                    name,
                    value: &s[open - 1..i],
                });
            }
        } else {
            let vstart = i;
            while i < b.len() && b[i] != b',' {
                i += 1;
            }
            let value = s[vstart..i].trim();
            if name.is_empty() {
                errors.push(AttrError { name, value });
            } else {
                attrs.push(Attr {
                    name,
                    value,
                    quoted: false,
                });
            }
        }
        i += 1; // virgule
    }
    (attrs, errors)
}

/// Valeur d'un attribut d'une ligne de balise, située dans la ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrSpan<'a> {
    /// Nom, tel que lu par [`crate::parse`] (espaces retirés).
    pub name: &'a str,
    /// Plage de la valeur dans la ligne, en octets, guillemets exclus ; pour un morceau illisible
    /// (texte après la valeur, guillemet non fermé), la valeur telle qu'écrite.
    pub value: std::ops::Range<usize>,
    /// Valeur entre guillemets lue comme telle.
    pub quoted: bool,
}

/// Attributs d'une ligne de playlist lus avec la grammaire de [`crate::parse`] (ligne rognée,
/// `#EXT…:` puis la liste, guillemets suivis, espaces tolérés autour du nom et après `=`),
/// morceaux illisibles compris. Vide pour une ligne qui n'est pas une balise. Linéaire.
#[must_use]
pub fn tag_attributes(line: &str) -> Vec<AttrSpan<'_>> {
    let Some(tag) = line.trim().strip_prefix('#') else {
        return Vec::new();
    };
    if !tag.starts_with("EXT") {
        return Vec::new();
    }
    let Some((_, list)) = tag.split_once(':') else {
        return Vec::new();
    };
    // Les morceaux lus sont des sous-chaînes de `line` : leur place s'en déduit.
    let at = |x: &str| x.as_ptr() as usize - line.as_ptr() as usize;
    let (attrs, errors) = parse_list(list);
    let mut out: Vec<AttrSpan<'_>> = attrs
        .iter()
        .map(|a| AttrSpan {
            name: a.name,
            value: at(a.value)..at(a.value) + a.value.len(),
            quoted: a.quoted,
        })
        .chain(
            errors
                .iter()
                .filter(|e| !e.value.is_empty())
                .map(|e| AttrSpan {
                    name: e.name,
                    value: at(e.value)..at(e.value) + e.value.len(),
                    quoted: false,
                }),
        )
        .collect();
    out.sort_by_key(|a| a.value.start);
    out
}

/// Entier décimal (`decimal-integer` : 1 à 20 chiffres, dans `u64`).
pub(crate) fn dec_int(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 20 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Décimal à virgule (`decimal-floating-point`, signé si `signed`) : chiffres et au plus un point.
pub(crate) fn dec_float(s: &str, signed: bool) -> Option<f64> {
    let digits = if signed {
        s.strip_prefix('-').unwrap_or(s)
    } else {
        s
    };
    let mut dots = 0;
    let mut any = false;
    for c in digits.bytes() {
        match c {
            b'.' => dots += 1,
            b'0'..=b'9' => any = true,
            _ => return None,
        }
    }
    if !any || dots > 1 {
        return None;
    }
    s.parse().ok().filter(|v: &f64| v.is_finite())
}

/// Résolution `<largeur>x<hauteur>`.
pub(crate) fn resolution(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let w = u32::try_from(dec_int(w)?).ok()?;
    let h = u32::try_from(dec_int(h)?).ok()?;
    Some((w, h))
}

/// Suite hexadécimale `0x…` en octets (un nombre impair de chiffres est complété à gauche).
pub(crate) fn hex(s: &str) -> Option<Vec<u8>> {
    let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let b = digits.as_bytes();
    let mut out = Vec::with_capacity(b.len().div_ceil(2));
    let nib = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => c - b'A' + 10,
    };
    let mut k = 0;
    if b.len() % 2 == 1 {
        out.push(nib(b[0]));
        k = 1;
    }
    while k < b.len() {
        out.push((nib(b[k]) << 4) | nib(b[k + 1]));
        k += 2;
    }
    Some(out)
}

/// Vecteur d'initialisation : 128 bits au plus, aligné à droite.
pub(crate) fn iv(s: &str) -> Option<[u8; 16]> {
    let bytes = hex(s)?;
    if bytes.len() > 16 {
        return None;
    }
    let mut out = [0u8; 16];
    out[16 - bytes.len()..].copy_from_slice(&bytes);
    Some(out)
}

/// Plage `<n>[@<o>]` : longueur, offset s'il est écrit.
pub(crate) fn byterange(s: &str) -> Option<(u64, Option<u64>)> {
    match s.split_once('@') {
        Some((n, o)) => Some((dec_int(n)?, Some(dec_int(o)?))),
        None => Some((dec_int(s)?, None)),
    }
}

/// `YES` ou `NO`.
pub(crate) fn yes_no(s: &str) -> Option<bool> {
    match s {
        "YES" => Some(true),
        "NO" => Some(false),
        _ => None,
    }
}

/// Date ISO 8601 de HLS (`YYYY-MM-DDThh:mm:ss[.fff][Z|±hh:mm|±hhmm|±hh]`) en secondes depuis
/// l'époque Unix (pour comparer `START-DATE` et `END-DATE`).
#[allow(clippy::many_single_char_names)]
pub fn date_seconds(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| part.iter().fold(0i64, |n, c| n * 10 + i64::from(c - b'0')))
    };
    let sep = |at: usize, c: &[u8]| b.get(at).is_some_and(|x| c.contains(x));
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, sec) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(sep(4, b"-") && sep(7, b"-") && sep(10, b"Tt") && sep(13, b":") && sep(16, b":")) {
        return None;
    }
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    let mut frac = 0.0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return None;
        }
        frac = format!("0.{}", &s[start..i]).parse().ok()?;
    }
    let offset = match b.get(i) {
        None => 0,
        Some(b'Z' | b'z') if i + 1 == b.len() => 0,
        Some(&c @ (b'+' | b'-')) => {
            let oh = num(i + 1, 2)?;
            let rest = &b[i + 3..];
            let om = match rest {
                [] => 0,
                [b':', ..] if rest.len() == 3 => num(i + 4, 2)?,
                _ if rest.len() == 2 => num(i + 3, 2)?,
                _ => return None,
            };
            let off = oh * 3600 + om * 60;
            if c == b'+' { off } else { -off }
        }
        _ => return None,
    };
    // Jours depuis l'époque (algorithme « days from civil »).
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset;
    #[allow(clippy::cast_precision_loss)]
    Some(secs as f64 + frac)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_are_read_with_quotes_and_errors() {
        let (a, e) = parse_list(r#"BANDWIDTH=1,CODECS="a,b", X = 2 ,Y,Z="q" junk,W="open"#);
        let got: Vec<(&str, &str, bool)> = a.iter().map(|a| (a.name, a.value, a.quoted)).collect();
        assert_eq!(
            got,
            [
                ("BANDWIDTH", "1", false),
                ("CODECS", "a,b", true),
                ("X", "2", false)
            ]
        );
        let errs: Vec<(&str, &str)> = e.iter().map(|e| (e.name, e.value)).collect();
        assert_eq!(errs, [("Y", ""), ("Z", "\"q\" junk"), ("W", "\"open")]);
        assert_eq!(parse_list(""), (vec![], vec![]));
        assert_eq!(parse_list(",,").1, vec![]);
    }

    #[test]
    fn tag_attributes_are_placed_in_the_line() {
        let line =
            r#"  #EXT-X-KEY:METHOD=AES-128, URI = "k,1",X-ASSET-URI="a",NAME="a,URI=",W="open"#;
        let got: Vec<(&str, &str, bool)> = tag_attributes(line)
            .iter()
            .map(|a| (a.name, &line[a.value.clone()], a.quoted))
            .collect();
        assert_eq!(
            got,
            [
                ("METHOD", "AES-128", false),
                ("URI", "k,1", true),
                ("X-ASSET-URI", "a", true),
                ("NAME", "a,URI=", true),
                ("W", "\"open", false)
            ]
        );
        assert_eq!(tag_attributes("seg.ts"), []);
        assert_eq!(tag_attributes("# URI=\"x\""), []);
        assert_eq!(tag_attributes("#EXT-X-ENDLIST"), []);
    }

    #[test]
    fn typed_values() {
        assert_eq!(dec_int("0012"), Some(12));
        assert_eq!(dec_int("-1"), None);
        assert_eq!(dec_int("99999999999999999999"), None);
        assert_eq!(dec_float("6.006", false), Some(6.006));
        assert_eq!(dec_float("-1.5", false), None);
        assert_eq!(dec_float("-1.5", true), Some(-1.5));
        for bad in ["", ".", "1.2.3", "inf", "NaN", "1e3", "+1"] {
            assert_eq!(dec_float(bad, true), None, "{bad}");
        }
        assert_eq!(resolution("1920x1080"), Some((1920, 1080)));
        assert_eq!(resolution("1920"), None);
        assert_eq!(hex("0xFC30"), Some(vec![0xFC, 0x30]));
        assert_eq!(hex("0xabc"), Some(vec![0x0A, 0xBC]));
        assert_eq!(hex("FC"), None);
        assert_eq!(hex("0x"), None);
        assert_eq!(iv("0x01").unwrap()[15], 1);
        assert_eq!(iv(&format!("0x{}", "0".repeat(34))), None);
        assert_eq!(byterange("10@5"), Some((10, Some(5))));
        assert_eq!(byterange("10"), Some((10, None)));
        assert_eq!(byterange("10@"), None);
        assert_eq!(yes_no("YES"), Some(true));
        assert_eq!(yes_no("yes"), None);
    }

    #[test]
    fn dates_compare_across_offsets() {
        assert_eq!(date_seconds("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(date_seconds("1970-01-02T00:00:00.5Z"), Some(86_400.5));
        assert_eq!(
            date_seconds("2026-12-19T10:00:00+01:00"),
            date_seconds("2026-12-19T09:00:00Z")
        );
        assert_eq!(
            date_seconds("2026-12-19T10:00:00-0130"),
            date_seconds("2026-12-19T11:30:00Z")
        );
        assert_eq!(date_seconds("2000-03-01T00:00:00Z"), Some(951_868_800.0));
        for bad in [
            "",
            "2026-12-19",
            "2026-13-19T10:00:00Z",
            "2026-12-19T10:00:00Zx",
            "2026-12-19T10:00:00.Z",
            "2026-12-19T10:00:00+1",
            "2026-12-19 10:00:00Z",
            "２026-12-19T10:00:00Z",
        ] {
            assert_eq!(date_seconds(bad), None, "{bad}");
        }
    }
}
