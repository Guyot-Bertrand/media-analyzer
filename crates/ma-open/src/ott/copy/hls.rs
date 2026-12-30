//! Playlist HLS copiée, telle que d'autres lecteurs la lisent (`NET.DL.02`, `COPY.PLAY.01`) :
//! [`localize`] n'y laisse au serveur aucun nom de fichier ; chaque URI est un nom fabriqué, une
//! adresse absolue ou [`REFUSED_URI`]. Une URI que nous ne lisons pas est refusée : un autre lecteur la
//! suivrait hors de la copie.
//!
//! `FFmpeg` 6.1, fichiers ouverts relevés sous `strace`, sur une playlist locale :
//! - il finit une ligne à LF, mais aussi à CR et à NUL, et ne retire pas les blancs de tête : une
//!   balise ou un commentaire derrière un blanc y est une URI ([`line`]) ;
//! - dans une liste d'attributs, « \ » protège le caractère suivant (`\"` ne ferme pas la valeur) et
//!   un blanc finit une valeur sans guillemets : d'autres attributs `URI` apparaissent ([`line`]) ;
//! - il ne lit que 4095 octets d'une ligne ([`line`]) ;
//! - il ouvre un fichier à travers un protocole imbriqué (`crypto:/…`, [`stays_remote`]).

use super::names::LocalName;
use super::{
    BudgetCause, CopyError, MAX_CONFINE_PASSES, MAX_URI_BYTES, REFUSED_URI, REMOTE_URI_ATTRS,
    Ticker, cancelled, map_uris, over, refused_url, web,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use url::Url;

/// Schémas qui en enveloppent un autre, ou désignent un fichier, un descripteur, une archive ou un
/// périphérique de la machine (`FFmpeg`, VLC, mpv).
const LOCAL_SCHEMES: &[&str] = &[
    "7z",
    "alsa",
    "appending",
    "archive",
    "async",
    "attachment",
    "av",
    "avdevice",
    "avfoundation",
    "bd",
    "bluray",
    "br",
    "bzip2",
    "cache",
    "cdda",
    "chrome",
    "concat",
    "concatf",
    "content",
    "crypto",
    "dir",
    "directory",
    "dshow",
    "dv",
    "dvb",
    "dvb-c",
    "dvb-s",
    "dvb-t",
    "dvb-t2",
    "dvd",
    "dvdnav",
    "dvdread",
    "dvdsimple",
    "edl",
    "fbdev",
    "fd",
    "fdclose",
    "fifo",
    "file",
    "folder",
    "gdigrab",
    "gzip",
    "hls",
    "imem",
    "inflate",
    "jack",
    "jar",
    "lavf",
    "lzma",
    "memory",
    "mf",
    "oss",
    "pipe",
    "pulse",
    "qtcapture",
    "rar",
    "res",
    "resource",
    "saf",
    "screen",
    "shm",
    "slice",
    "subfile",
    "svcd",
    "tar",
    "tee",
    "unix",
    "unrar",
    "unzip",
    "v4l",
    "v4l2",
    "vcd",
    "vlc",
    "window",
    "x11grab",
    "xz",
    "zip",
];

/// Octets d'une ligne que lit `FFmpeg` (`MAX_URL_SIZE`, NUL final compris) ; la suite est perdue.
const LINE_BYTES: usize = 4095;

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
        // Une lettre seule : un lecteur de Windows.
        outer.len() == 1 || LOCAL_SCHEMES.contains(&outer)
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
#[derive(Debug, Clone)]
pub(super) enum Fate {
    /// Rangée sous ce nom, reçue ou non.
    Local(LocalName),
    /// Laissée en ligne (variante non choisie).
    Remote,
    #[cfg_attr(not(test), expect(dead_code))] // les essais tirent tous les sorts
    Refused,
}

/// Playlist réécrite par [`localize`]. Sans `Debug` : les adresses peuvent porter des identifiants.
pub(super) struct Localized {
    pub text: String,
    /// Adresses toujours en ligne (clés, données de session, pilotage, intercalaires), chacune une
    /// fois, fragment à part, dans l'ordre du texte.
    pub kept: Vec<Url>,
    /// De même, celles des ressources au sort [`Fate::Remote`] : une adresse peut être des deux.
    #[cfg_attr(not(test), expect(dead_code))] // la table ne cite pas ce qui n'est pas choisi
    pub unchosen: Vec<Url>,
    /// Une entrée par URI ou ligne remplacée par [`REFUSED_URI`].
    pub refused: Vec<Url>,
}

/// Réécrit la playlist `text`, rangée sous le nom `at` : aucune URI du serveur n'y reste telle
/// quelle. `fate` : sort d'une URI de ressource copiée, résolue contre `base` (URL finale) ; les
/// autres (clés, données de session, pilotage, intercalaires) restent en ligne sans lui être
/// soumises, quel que soit leur schéma (`skd:`…) s'il n'ouvre pas de fichier. Une ressource copiée
/// n'est jamais qu'en `http(s)`. Même nombre de lignes, mêmes fins de ligne.
///
/// Les lignes sans URI sont d'abord débarrassées de ce que d'autres lecteurs y prendraient pour une
/// adresse ([`plainly`]). Le texte est ensuite relu jusqu'à ne plus changer : seules y passent les adresses écrites ici, et
/// une ligne qu'un autre lecteur lirait autrement est refusée ([`line`]). Chaque passage, deux au
/// moins, est décompté de `room` ; au-delà, ou après [`MAX_CONFINE_PASSES`] relectures,
/// `ManifestBudget`.
pub(super) fn localize(
    text: &str,
    base: &Url,
    at: &LocalName,
    fate: &dyn Fn(&Url) -> Fate,
    room: &mut u64,
    cancel: &AtomicBool,
) -> Result<Localized, CopyError> {
    // Textes écrits, et l'adresse de ceux qui restent en ligne.
    let mut written: HashMap<String, Option<Url>> = HashMap::new();
    let mut refused = Vec::new();
    let text = plainly(text, base, cancel, &mut refused)?;
    let first = map_uris(&text, room, cancel, base, |uri, stays, bare| {
        let by = match target(uri, base, stays, fate) {
            Ok((url, name)) => {
                let (by, remote) = match name {
                    Some(name) => (name.from(at), None),
                    None => (absolute(&url), Some(url)),
                };
                written.entry(by.clone()).or_insert(remote);
                by
            }
            Err(url) => {
                refused.push(url);
                REFUSED_URI.to_owned()
            }
        };
        // Hors guillemets, une virgule finirait la valeur, et VLC y saute des caractères
        // (`fi+le:` ⇒ `file:`).
        Some(if bare { format!("\"{by}\"") } else { by })
    })?;
    refused.extend(first.refused);
    let mut text = first.text.unwrap_or(text);
    for _ in 0..MAX_CONFINE_PASSES {
        // Relevées au dernier passage : une adresse refusée entre-temps n'est plus en ligne.
        let (mut kept, mut unchosen, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
        let check = map_uris(&text, room, cancel, base, |uri, stays, _| {
            if uri == REFUSED_URI {
                return None;
            }
            match written.get(uri) {
                Some(None) if !stays => {}
                Some(Some(url)) if stays_remote(uri) == Remote::Keep && (stays || web(url)) => {
                    let mut address = url.clone();
                    address.set_fragment(None);
                    if seen.insert((stays, address)) {
                        if stays { &mut kept } else { &mut unchosen }.push(url.clone());
                    }
                }
                _ => {
                    refused.push(refused_url(uri));
                    return Some(REFUSED_URI.to_owned());
                }
            }
            None
        })?;
        refused.extend(check.refused);
        match check.text {
            Some(changed) => text = changed,
            None => {
                return Ok(Localized {
                    text,
                    kept,
                    unchosen,
                    refused,
                });
            }
        }
    }
    Err(over(BudgetCause::Rewrite, false))
}

/// Playlist réécrite `text` d'un direct, finie : la copie n'en aura pas la suite, qu'un lecteur attendrait.
/// `EXT-X-ENDLIST` s'ajoute à la fin s'il manque, le type `EVENT` devient `VOD` ; aucune ligne ne bouge.
pub(super) fn ended(mut text: String) -> String {
    const KIND: &str = "#EXT-X-PLAYLIST-TYPE:";
    let mut done = false;
    let mut events = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        done |= line.trim_end() == "#EXT-X-ENDLIST";
        if let Some(kind) = line.strip_prefix(KIND)
            && kind.trim() == "EVENT"
        {
            let from = at + line.len() - kind.trim_start().len();
            events.push(from..from + "EVENT".len());
        }
        at += line.len();
    }
    for event in events.into_iter().rev() {
        text.replace_range(event, "VOD");
    }
    if !done {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("#EXT-X-ENDLIST\n");
    }
    text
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
/// protègent (un schéma opaque et une requête les gardent), ni « #EXT », que `hls.js` lit au milieu
/// d'une ligne.
pub(super) fn absolute(url: &Url) -> String {
    url.as_str()
        .replace('"', "%22")
        .replace('\\', "%5C")
        .replace("#EXT", "#%45XT")
}

/// Attributs dont la valeur est une URI, pour un lecteur ou un autre.
const URI_NAMES: [&str; 4] = ["URI", "SERVER-URI", "X-ASSET-URI", "X-ASSET-LIST"];

/// Fins d'attribut après lesquelles `ExoPlayer` lit une adresse dans une balise `name` : il cherche `URI="…"` dans la
/// ligne entière, sans la découper (`#EXT-X-KEY:XURI="/etc/…"`, `A="URI=",…`). Il ne cherche rien dans
/// `EXT-X-STREAM-INF`, et dans `EXT-X-DATERANGE` que les adresses d'intercalaires : les attributs d'un tiers
/// (`X-COM-…-URI`) y sont permis.
fn searched(name: &str) -> &'static [&'static str] {
    match name {
        "EXT-X-STREAM-INF" => &[],
        "EXT-X-DATERANGE" => &["X-ASSET-URI", "X-ASSET-LIST"],
        _ => &["URI", "X-ASSET-LIST"],
    }
}

/// Ce que devient une balise ou un commentaire avant la recherche de ses URI.
enum Plain {
    Text(String),
    /// Ambiguë : une URI que nous n'y lisons pas pourrait y être lue.
    Refused,
}

/// `text`, dont les balises et les commentaires sont écrits sans rien que d'autres lecteurs
/// (`hls.js` 1.6, VLC, `ExoPlayer`) prendraient pour une adresse ([`plain_tag`]) ; mêmes lignes, à peine plus
/// longues. Un `EXT-X-STREAM-INF` sans adresse après lui, et les commentaires qui le suivent,
/// deviennent « # » : `hls.js` prendrait pour elle le dernier caractère du texte. Nos analyses lisent la playlist reçue : l'ornement ôté ici ne leur manque pas. Seules les
/// balises refusées vont dans `refused`.
fn plainly(
    text: &str,
    base: &Url,
    cancel: &AtomicBool,
    refused: &mut Vec<Url>,
) -> Result<String, CopyError> {
    let mut ticker = Ticker { n: 0, cancel };
    let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut out = String::with_capacity(text.len() + 64);
    out.push_str(&text[..bom]);
    let lines = || text[bom..].split_inclusive('\n').enumerate();
    let is_uri = |l: &str| !unspaced(l).is_empty() && !unspaced(l).starts_with('#');
    let last_uri = lines().filter(|(_, l)| is_uri(l)).last().map(|(i, _)| i);
    let mut dangling = false;
    for (i, line) in lines() {
        if ticker.tick() {
            return Err(cancelled(base));
        }
        let body = line.trim_end_matches(['\n', '\r']);
        let end = &line[body.len()..];
        let tag = unspaced(body);
        let inf = last_uri < Some(i) && tag.starts_with("#EXT-X-STREAM-INF:");
        dangling |= inf;
        if inf || dangling && tag.starts_with('#') && !tag.starts_with("#EXT") {
            out.push('#');
        } else if tag.starts_with('#') {
            match plain_tag(tag, !end.is_empty()) {
                Plain::Text(s) => out.push_str(&s),
                Plain::Refused => {
                    refused.push(refused_url(tag));
                    out.push('#');
                    out.push_str(REFUSED_URI);
                }
            }
        } else {
            out.push_str(body);
        }
        out.push_str(end);
    }
    Ok(out)
}

/// `line` sans les blancs qui l'entourent, ni les NUL : en fin de ligne, un NUL en ferait une de plus.
fn unspaced(line: &str) -> &str {
    line.trim_matches(|c: char| c.is_whitespace() || c == '\0')
}

/// Balises qui annoncent la suite d'un direct, ou la servent par morceaux : une copie est finie, et ses
/// segments sont entiers. Leurs adresses y feraient revenir au serveur.
const UPCOMING: &[&str] = &[
    "EXT-X-PREFETCH",
    "EXT-X-PART",
    "EXT-X-PART-INF",
    "EXT-X-PRELOAD-HINT",
    "EXT-X-RENDITION-REPORT",
    "EXT-X-SERVER-CONTROL",
];

/// La balise ou le commentaire `tag` (sans blanc autour), lu de même par tous ; `ended` : sa ligne a
/// une fin.
///
/// - Fins de ligne d'Unicode (U+2028…) et de Python (VT, FF, U+0085…) : un blanc.
/// - Commentaire où « ext », un CR ou un NUL apparaît, balise hors `#EXT-X-`, `EXTINF` et `EXTM3U`,
///   suite d'un direct ([`UPCOMING`]) : « # ». `hls.js` cherche ses balises partout, VLC après des blancs et sans
///   casse (`#EXTALBUMARTURL:file:…`).
/// - « #EXT » au milieu d'une balise : « _EXT ».
/// - `EXTINF` : [`plain_extinf`]. Listes d'attributs : [`ambiguous`].
fn plain_tag(tag: &str, ended: bool) -> Plain {
    let breaks = |c: char| {
        matches!(
            c,
            '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let tag = tag.replace(breaks, " ");
    let (name, list) = tag[1..].split_once(':').unwrap_or((&tag[1..], ""));
    let gone = Plain::Text("#".to_owned());
    if !name.starts_with("EXT") {
        return if tag.to_ascii_uppercase().contains("EXT") || tag.contains(['\r', '\0']) {
            gone
        } else {
            Plain::Text(tag)
        };
    }
    let inner = |s: &str| s.replace("#EXT", "_EXT");
    if name == "EXTINF" {
        Plain::Text(plain_extinf(&inner(list), ended))
    } else if name.starts_with("EXTM3U") {
        Plain::Text("#EXTM3U".to_owned())
    } else if !name.starts_with("EXT-X-") || UPCOMING.contains(&name) {
        gone
    } else if name.contains('"') || ambiguous(name, list) {
        Plain::Refused
    } else {
        Plain::Text(format!("#{}", inner(&tag[1..])))
    }
}

/// `EXTINF` de valeur `list` : une durée décimale, puis rien ou une virgule et le titre. `hls.js`
/// prend pour une adresse ce qui suit une durée mal formée, ou le titre d'une dernière ligne sans fin.
fn plain_extinf(list: &str, ended: bool) -> String {
    let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let list = list.trim_start();
    let mut n = digits(list);
    if list[n..].starts_with('.') {
        let frac = digits(&list[n + 1..]);
        n += if frac > 0 { 1 + frac } else { 0 };
    }
    let (secs, rest) = list.split_at(n);
    let secs = if secs.is_empty() { "0" } else { secs };
    let rest = rest.trim_start_matches([' ', '\t']);
    // Un CR ou un NUL finit la ligne pour d'autres.
    let title = if rest.is_empty() || rest.starts_with(',') && !rest.contains(['\r', '\0']) {
        rest
    } else {
        ","
    };
    format!("#EXTINF:{secs}{}", if ended { title } else { "" })
}

/// Vrai si la liste d'attributs `list` de la balise `tag` ne se lit pas de même partout alors qu'une URI peut y être
/// citée : « \ » (VLC y protège un guillemet), morceau sans « = », valeur précédée ou suivie d'un blanc ou d'autre chose, guillemet dans
/// une valeur qui n'en a pas, ou nom à guillemet, ou qui se lit `URI` une fois réduit à A-Z et « - » (VLC), ou
/// nom ou valeur qui finit comme un attribut d'adresse ([`searched`]) sans en être un que nous réécrivons.
/// Un guillemet non fermé suffit, même sans URI.
fn ambiguous(tag: &str, list: &str) -> bool {
    let rewritten = |name: &str| {
        let others = REMOTE_URI_ATTRS.iter().find(|(t, _)| *t == tag);
        name == "URI" || others.is_some_and(|(_, names)| names.contains(&name))
    };
    let reduced = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_uppercase() || *c == '-')
            .collect()
    };
    if !list.matches('"').count().is_multiple_of(2) {
        return true;
    }
    let all = reduced(list);
    if !URI_NAMES.iter().any(|n| all.contains(n)) {
        return false;
    }
    if list.contains('\\') {
        return true;
    }
    let mut rest = list;
    while !rest.is_empty() {
        let (piece, after) = rest.split_once(',').unwrap_or((rest, ""));
        let Some((name, value)) = piece.split_once('=') else {
            if !piece.trim().is_empty() {
                return true;
            }
            rest = after;
            continue;
        };
        let name = name.trim();
        let disguised = !rewritten(name)
            && (URI_NAMES.contains(&&*reduced(name))
                || searched(tag).iter().any(|n| name.ends_with(n)));
        if disguised || name.contains('"') {
            return true;
        }
        if value.starts_with('"') {
            let open = rest.find('"').map_or(0, |i| i + 1);
            let Some((value, after)) = rest[open..].split_once('"') else {
                return true;
            };
            // Blancs et contrôles à part : la résolution d'une adresse les retire.
            let value = value.replace(|c: char| c.is_whitespace() || c.is_control(), "");
            let head = value.strip_suffix('=');
            if head.is_some_and(|h| searched(tag).iter().any(|n| h.ends_with(n))) {
                return true;
            }
            rest = match after.strip_prefix(',') {
                Some(next) => next,
                None if after.is_empty() => after,
                None => return true,
            };
        } else if piece.contains('"') || value.trim() != value {
            return true;
        } else {
            rest = after;
        }
    }
    false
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
