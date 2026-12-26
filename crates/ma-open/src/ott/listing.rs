//! Listage du dossier des segments d'une variante (reconstitution, `HLS.RECON.02`) : dossier
//! local par `read_dir` (manifeste local seulement, décision 11), ou page d'index HTML d'un
//! serveur HTTP, lue d'un seul `GET` plafonné à [`MAX_TEXT_BYTES`].
//!
//! Une page d'index est une entrée hostile : seuls comptent les liens (`href`) qui se résolvent
//! dans le **même dossier de la même origine** que les segments listés, sans `..`, et dont le
//! nom suit le motif ; un numéro n'est gardé que dans la plage examinée. Le listage ne vaut que
//! s'il cite au moins un segment listé (sinon : sondage). Le `Content-Type` n'est pas lu
//! (décision de revue) : cette garde suffit à écarter une réponse qui n'est pas une page d'index.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use ma_io::{IoError, NetErrorKind};
use ma_net::MAX_TEXT_BYTES;
use url::Url;

use super::reconstruct::UriPattern;
use super::shown_url;
use crate::registry::{Location, Resolver};

/// Entrées d'un dossier local lues au plus.
const MAX_ENTRIES: usize = 1_000_000;
/// Entrées (ou liens) entre deux consultations du jeton d'annulation.
const CANCEL_EVERY: usize = 4_096;
/// Tranche d'attente de la page d'index (observation du jeton).
const SLICE: Duration = Duration::from_millis(50);

/// Numéros présents dans le dossier de `base` (1er segment listé) qui suivent `pattern` et que
/// `keep` retient ; `None` : pas de listage (dossier distant sans page d'index, page trop
/// grande, dossier local refusé ou illisible, listage qui ne cite aucun numéro de `listed`).
///
/// # Errors
/// `IoError::Net { kind: Cancelled }` si `cancel` est levé.
pub(crate) fn list(
    base: &Url,
    pattern: &UriPattern,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
    listed: &HashSet<u64>,
    keep: impl Fn(u64) -> bool,
) -> Result<Option<HashSet<u64>>, IoError> {
    let mut found = Found {
        listed,
        keep: &keep,
        present: HashSet::new(),
        saw_listed: false,
    };
    let done = match base.scheme() {
        "file" => list_local(base, pattern, resolver, cancel, &mut found)?,
        "http" | "https" => list_http(base, pattern, resolver, cancel, &mut found)?,
        _ => false,
    };
    Ok((done && found.saw_listed).then_some(found.present))
}

/// Numéros vus par un listage.
struct Found<'a> {
    listed: &'a HashSet<u64>,
    keep: &'a dyn Fn(u64) -> bool,
    present: HashSet<u64>,
    saw_listed: bool,
}

impl Found<'_> {
    fn see(&mut self, n: u64) {
        if self.listed.contains(&n) {
            self.saw_listed = true;
        } else if (self.keep)(n) {
            self.present.insert(n);
        }
    }
}

fn cancelled(url: &Url) -> IoError {
    IoError::Net {
        kind: NetErrorKind::Cancelled,
        url: shown_url(url),
    }
}

/// Dossier local : `read_dir` du dossier du 1er segment (au plus [`MAX_ENTRIES`] entrées).
fn list_local(
    base: &Url,
    pattern: &UriPattern,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
    found: &mut Found<'_>,
) -> Result<bool, IoError> {
    if !resolver.allows_local_files() || pattern.prefix.contains('?') {
        return Ok(false);
    }
    // Noms du système de fichiers comparés au motif décodé (le motif est écrit en URL).
    let suffix = pattern.suffix.split('?').next().unwrap_or_default();
    let (Some(prefix), Some(suffix)) = (percent_decode(&pattern.prefix), percent_decode(suffix))
    else {
        return Ok(false);
    };
    let local = UriPattern {
        prefix,
        width: pattern.width,
        suffix,
        offset: pattern.offset,
        step: pattern.step,
    };
    let Some(dir) = base
        .to_file_path()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
    else {
        return Ok(false);
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(false);
    };
    for (k, entry) in entries.take(MAX_ENTRIES).enumerate() {
        if k.is_multiple_of(CANCEL_EVERY) && cancel.load(Ordering::SeqCst) {
            return Err(cancelled(base));
        }
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if let Some(n) = name.to_str().and_then(|s| local.parse(s)) {
            found.see(n);
        }
    }
    Ok(true)
}

/// Page d'index HTTP du dossier du 1er segment.
fn list_http(
    base: &Url,
    pattern: &UriPattern,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
    found: &mut Found<'_>,
) -> Result<bool, IoError> {
    let mut dir = base.clone();
    dir.set_query(None);
    dir.set_fragment(None);
    let Ok(dir) = dir.join("./") else {
        return Ok(false);
    };
    // Lecture sur un fil à part : `cancel` (qui peut différer du jeton du résolveur) est observé
    // par tranches de 50 ms ; la requête abandonnée finit selon les délais du client.
    let (tx, rx) = mpsc::channel();
    let r = Arc::clone(resolver);
    let loc = Location::Url(dir.clone());
    let spawned = std::thread::Builder::new()
        .name("ma-hls-listing".into())
        .spawn(move || {
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                r.read_capped(&loc, MAX_TEXT_BYTES)
            }));
            let _ = tx.send(got.unwrap_or_else(|_| {
                Err(IoError::Net {
                    kind: NetErrorKind::Protocol,
                    url: String::new(),
                })
            }));
        });
    if spawned.is_err() {
        return Ok(false);
    }
    let read = loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(cancelled(base));
        }
        match rx.recv_timeout(SLICE) {
            Ok(r) => break r,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(false),
        }
    };
    let body = match read {
        Ok(b) => b,
        Err(IoError::Net {
            kind: NetErrorKind::Cancelled,
            ..
        }) => return Err(cancelled(base)),
        Err(_) => return Ok(false),
    };
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(base));
    }
    let text = String::from_utf8_lossy(&body);
    let mut k = 0usize;
    let mut stopped = false;
    for_each_href(&text, |href| {
        k += 1;
        if k.is_multiple_of(CANCEL_EVERY) && cancel.load(Ordering::SeqCst) {
            stopped = true;
            return false;
        }
        if let Some(url) = same_dir(&dir, href)
            && let Some(last) = url.path().rsplit('/').next()
            && let Some(n) = pattern.parse_leaf(last, url.query())
        {
            found.see(n);
        }
        true
    });
    if stopped {
        return Err(cancelled(base));
    }
    Ok(true)
}

/// Lien `href` résolu contre le dossier `dir`, s'il désigne un fichier de ce même dossier, de
/// la même origine (schéma, hôte, port), sans `..`.
pub(crate) fn same_dir(dir: &Url, href: &str) -> Option<Url> {
    let href = href.trim().replace("&amp;", "&").replace("&#38;", "&");
    let path = href.split(['?', '#']).next().unwrap_or_default();
    if path.is_empty() || path.split('/').any(|s| s == "..") {
        return None;
    }
    let url = dir.join(&href).ok()?;
    if url.origin() != dir.origin() || url.scheme() != dir.scheme() {
        return None;
    }
    let (d, last) = url.path().rsplit_once('/')?;
    (!last.is_empty() && format!("{d}/") == dir.path()).then_some(url)
}

/// Appelle `f` sur la valeur de chaque attribut `href` de `body` (guillemets doubles, simples,
/// ou valeur nue jusqu'à un blanc ou `>`), jusqu'à ce que `f` rende `false`.
pub(crate) fn for_each_href(body: &str, mut f: impl FnMut(&str) -> bool) {
    let b = body.as_bytes();
    let mut i = 0;
    while i + 4 <= b.len() {
        if !b[i..i + 4].eq_ignore_ascii_case(b"href") {
            i += 1;
            continue;
        }
        i += 4;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&c) = b.get(i) else { break };
        let (start, end) = if c == b'"' || c == b'\'' {
            let start = i + 1;
            let Some(len) = b[start..].iter().position(|&x| x == c) else {
                break;
            };
            (start, start + len)
        } else {
            let len = b[i..]
                .iter()
                .position(|&x| x.is_ascii_whitespace() || x == b'>')
                .unwrap_or(b.len() - i);
            (i, i + len)
        };
        i = end + 1;
        // Bornes posées sur des octets ASCII : toujours des limites de caractère.
        if let Some(v) = body.get(start..end)
            && !f(v)
        {
            return;
        }
    }
}

/// Décodage `%XX` d'un élément d'URL ; `None` s'il ne donne pas de l'UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(h) = b.get(i + 1..i + 3)
            && let Ok(h) = std::str::from_utf8(h)
            && let Ok(v) = u8::from_str_radix(h, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(body: &str) -> Vec<String> {
        let mut v = Vec::new();
        for_each_href(body, |h| {
            v.push(h.to_string());
            true
        });
        v
    }

    #[test]
    fn hrefs_in_double_single_or_no_quotes() {
        let body = r#"<a href="seg1.ts">1</a> <A HREF='seg2.ts'>2</A> <a href = seg3.ts>3</a>
            <a href=seg4.ts class=x>4</a> <link href="">"#;
        assert_eq!(all(body), ["seg1.ts", "seg2.ts", "seg3.ts", "seg4.ts", ""]);
    }

    #[test]
    fn unterminated_or_truncated_hrefs_stop_cleanly() {
        assert_eq!(all(r#"<a href="seg1.ts"#), Vec::<String>::new());
        assert_eq!(all("<a href"), Vec::<String>::new());
        assert_eq!(all("<a href="), Vec::<String>::new());
        assert_eq!(all("<a hrefx=\"s.ts\">"), Vec::<String>::new());
        assert_eq!(all("é href=s1.ts"), ["s1.ts"]);
    }

    #[test]
    fn only_links_into_the_same_directory_are_kept() {
        let dir = Url::parse("http://h:8080/live/v0/").unwrap();
        let ok = |h: &str| same_dir(&dir, h).map(|u| u.to_string());
        assert_eq!(
            ok("seg1.ts").as_deref(),
            Some("http://h:8080/live/v0/seg1.ts")
        );
        assert_eq!(
            ok("./seg1.ts?a=1&amp;b=2").as_deref(),
            Some("http://h:8080/live/v0/seg1.ts?a=1&b=2")
        );
        assert_eq!(
            ok("/live/v0/seg2.ts").as_deref(),
            Some("http://h:8080/live/v0/seg2.ts")
        );
        assert_eq!(
            ok("http://h:8080/live/v0/seg3.ts").as_deref(),
            Some("http://h:8080/live/v0/seg3.ts")
        );
        // `..`, même s'il revient au dossier ; autre dossier ; autre hôte, port ou schéma.
        assert_eq!(ok("../v0/seg1.ts"), None);
        assert_eq!(ok("sub/seg1.ts"), None);
        assert_eq!(ok("/live/seg1.ts"), None);
        assert_eq!(ok("http://evil/live/v0/seg1.ts"), None);
        assert_eq!(ok("http://h:9090/live/v0/seg1.ts"), None);
        assert_eq!(ok("https://h:8080/live/v0/seg1.ts"), None);
        assert_eq!(ok("file:///live/v0/seg1.ts"), None);
        assert_eq!(ok("javascript:alert(1)"), None);
        // Le dossier lui-même (tri de la page d'index), et l'ancre seule.
        assert_eq!(ok("?C=N;O=D"), None);
        assert_eq!(ok("#top"), None);
        assert_eq!(ok(""), None);
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("seg%20a_").as_deref(), Some("seg a_"));
        assert_eq!(percent_decode("x%2").as_deref(), Some("x%2"));
        assert_eq!(percent_decode("%FF"), None);
    }
}
