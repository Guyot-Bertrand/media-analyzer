//! Réécriture d'une playlist ou d'un MPD quelconque pour une copie locale (`ma_open::ott::copy`) : jamais de
//! panique, autant de lignes, et toute URI de la sortie est un nom fabriqué, une adresse absolue en
//! `http(s)` ou le refus ; en HLS, aussi une adresse déclarée en ligne (clé `skd:`…). Le MPD rendu se relit.
//!
//! 1er octet : bit 0, MPD ; les autres, le sort des ressources. Le reste : le manifeste.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_dash::{Url, mpd_uris, parse_str, uri_value};
use ma_open::ott::copy::{REFUSED_URI, rewrite_any};

/// URI d'une playlist, lues sans rien savoir des balises : lignes sans « # », et attributs dont le nom, réduit à
/// A-Z et « - » (ce que garde VLC), est `URI`,
/// `SERVER-URI` ou `X-ASSET-URI`. Sans « : » dans la balise, aucun lecteur n'y cherche d'attribut.
fn playlist_uris(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for line in text.trim_start_matches('\u{feff}').split('\n') {
        let line = line.trim();
        if !line.is_empty() && !line.starts_with('#') {
            out.push(line);
        } else if let Some((_, list)) = line.split_once(':').filter(|_| line.starts_with("#EXT-X-"))
        {
            for (at, _) in list.match_indices("URI=\"") {
                let before = &list[..at];
                // Dans une valeur entre guillemets, ce n'est pas un attribut.
                let quoted = !before.matches('"').count().is_multiple_of(2);
                let name = before.rsplit([',', ' ', '\t']).next().unwrap_or(before);
                let mut name = name.to_owned();
                name.retain(|c| c.is_ascii_uppercase() || c == '-');
                if quoted || !["", "SERVER-", "X-ASSET-"].contains(&&*name) {
                    continue;
                }
                let value = &list[at + 5..];
                out.push(value.split('"').next().unwrap_or(value));
            }
        }
    }
    out
}

/// Vrai si `v` a la forme d'un nom fabriqué dans un MPD : `./`, dossier (`v1/`), fichier, ou les deux ;
/// `$Number%05d$` et `$Time$` à la place d'un numéro.
fn fabricated(v: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let folder = |s: &str| {
        s.strip_prefix(['v', 'a', 'i', 't', 'm', 'o'])
            .is_some_and(digits)
    };
    let file = |s: &str| {
        let Some((stem, ext)) = s.split_once('.') else {
            return false;
        };
        let known = [
            "ts", "m4s", "mp4", "aac", "ac3", "eac3", "mp3", "vtt", "ttml", "webm", "jpg", "png",
            "bin",
        ];
        let numbered = |s: &str| ["$Number%05d$", "$Time$"].contains(&s) || digits(s);
        known.contains(&ext)
            && match stem.split_once('-') {
                None => ["init", "media", "absent"].contains(&stem),
                Some(("init" | "media", n)) => digits(n),
                Some(("seg", n)) => match n.split_once('-') {
                    None => numbered(n),
                    Some((n, twin)) => numbered(n) && digits(twin),
                },
                Some(_) => false,
            }
    };
    match v.split_once('/') {
        Some((".", "")) => true,
        Some((dir, "")) => folder(dir),
        Some((dir, name)) => folder(dir) && file(name),
        None => file(v),
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&head, body)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(body) else {
        return;
    };
    let dash = head & 1 == 1;
    let base = Url::parse("https://h.invalid/p/q/manifeste").expect("base constante");
    let Some(out) = rewrite_any(text, &base, dash, head >> 1) else {
        return;
    };
    let lines = |t: &str| t.matches('\n').count();
    assert_eq!(lines(&out.text), lines(text), "{}", out.text);
    let web = |v: &str| v.starts_with("https://") || v.starts_with("http://");
    if dash {
        parse_str(&out.text, &base).expect("MPD réécrit, donc lisible");
        for u in mpd_uris(&out.text).expect("MPD réécrit, donc lisible") {
            let raw = &out.text[u.range.clone()];
            let v = uri_value(raw, u.attr.is_some()).expect("URI lisible");
            let known = web(&v) || v.starts_with(REFUSED_URI) || fabricated(&v);
            assert!(known, "{v:?}\n{}", out.text);
        }
        return;
    }
    for v in playlist_uris(&out.text) {
        let known = web(v) || v == REFUSED_URI || out.names.contains(v) || out.kept.contains(v);
        assert!(known, "{v:?}\n{}", out.text);
    }
});
