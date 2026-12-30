//! MPD resérialisé ([`plain_mpd`]) : le même document, écrit d'une seule façon, pour qu'une copie
//! soit lue de même par tous les lecteurs (`COPY.PLAY.01`).
//!
//! - **Retirés** : commentaires, instructions, BOM, attributs répétés ou illisibles (le modèle ne les
//!   lit pas), `xml:base`, `xsi:schemaLocation` ; élément qui porte le nom d'un élément d'adressage
//!   dans un autre espace de noms ou une autre casse (`FFmpeg` ignore les deux), avec son contenu.
//! - **Réécrits** : CDATA en texte échappé, références en caractères, attributs entre guillemets,
//!   caractère interdit en XML en U+FFFD, texte d'une URI sans blanc de bord ; déclaration UTF-8.
//! - **Lignes** : autant qu'avant chaque balise ; un saut retiré d'une balise la suit.
//! - **Refus** ([`DashError::Xml`]) : nom hors de la grammaire, attribut sans guillemets.

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};

use crate::parse::{Ns, XML_1_0, ns_kind};
use crate::uris::uri_element;
use crate::{DashError, MAX_MPD_BYTES};

/// Éléments que des lecteurs reconnaissent sans leur espace de noms ni leur casse.
const ADDRESSING: &[&str] = &[
    "Period",
    "AdaptationSet",
    "Representation",
    "BaseURL",
    "SegmentTemplate",
    "SegmentList",
    "SegmentBase",
    "SegmentURL",
    "SegmentTimeline",
    "Initialization",
    "RepresentationIndex",
    "BitstreamSwitching",
];

/// Pas d'observation de l'annulation.
const CANCEL_EVERY: u32 = 1024;

/// Resérialise le MPD décodé `text`. `cancelled` est consulté au début puis à intervalle borné ; vrai,
/// rend `None`.
///
/// # Errors
/// [`DashError`] : XML mal formé, `DOCTYPE`, résultat de plus de deux fois [`MAX_MPD_BYTES`].
pub fn plain_mpd(
    text: &str,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Result<String, DashError>> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut w = Writer {
        body,
        out: String::with_capacity(body.len() + 64),
        open: Vec::new(),
        owed: 0,
        dropped: 0,
        event: None,
    };
    let mut reader = NsReader::from_str(body);
    let mut ticks = 0u32;
    loop {
        if ticks.is_multiple_of(CANCEL_EVERY) && cancelled() {
            return None;
        }
        ticks = ticks.wrapping_add(1);
        let start = place(reader.buffer_position());
        let (ns, ev) = match reader.read_resolved_event() {
            Ok((ns, ev)) => (ns_kind(&ns), ev),
            Err(_) => return Some(Err(w.xml(place(reader.error_position())))),
        };
        let raw = &body[start.min(body.len())..place(reader.buffer_position()).min(body.len())];
        match w.event(ns, &ev, raw, start) {
            Ok(true) => {}
            Ok(false) => break,
            Err(e) => return Some(Err(e)),
        }
    }
    if w.open.is_empty() && !w.out.is_empty() {
        Some(Ok(w.out))
    } else {
        Some(Err(w.xml(body.len())))
    }
}

fn place(p: u64) -> usize {
    usize::try_from(p).unwrap_or(usize::MAX)
}

/// Élément ouvert et écrit : début de son contenu dans la sortie, si c'est le texte d'une URI.
struct Open {
    uri: Option<usize>,
}

struct Writer<'t> {
    body: &'t str,
    out: String,
    open: Vec<Open>,
    /// Sauts de ligne retirés du texte d'une URI, dus après sa balise fermante.
    owed: usize,
    /// Profondeur dans un élément retiré (0 : aucun).
    dropped: usize,
    /// Rang de l'`Event` ouvert, dont le contenu n'est pas du DASH.
    event: Option<usize>,
}

impl Writer<'_> {
    fn xml(&self, at: usize) -> DashError {
        let head = &self.body.as_bytes()[..at.min(self.body.len())];
        let line = head.split(|b| *b == b'\n').count();
        DashError::Xml {
            line: u32::try_from(line).unwrap_or(u32::MAX),
        }
    }

    /// Faux : fin du texte.
    fn event(
        &mut self,
        ns: Ns,
        ev: &Event<'_>,
        raw: &str,
        start: usize,
    ) -> Result<bool, DashError> {
        match ev {
            Event::Eof => return Ok(false),
            Event::DocType(_) => {
                let DashError::Xml { line } = self.xml(start) else {
                    return Ok(false);
                };
                return Err(DashError::Doctype { line });
            }
            Event::Start(e) => self.start(ns, e, false, start)?,
            Event::Empty(e) => self.start(ns, e, true, start)?,
            Event::End(e) => {
                if self.dropped > 0 {
                    self.dropped -= 1;
                    self.lines(raw);
                } else {
                    self.end(e.name().as_ref(), raw);
                }
            }
            Event::Decl(_) => {
                if self.out.is_empty() {
                    self.out
                        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
                }
                self.lines(raw);
            }
            _ if self.dropped > 0 || self.open.is_empty() => self.lines(raw),
            Event::CData(c) => self.text(c, true),
            Event::Text(_) | Event::GeneralRef(_) => self.text(raw, false),
            // Commentaire ou instruction.
            _ => self.lines(raw),
        }
        if self.out.len() as u64 > 2 * MAX_MPD_BYTES {
            return Err(DashError::TooLarge {
                limit: "MAX_MPD_BYTES",
            });
        }
        Ok(true)
    }

    /// Écrit les sauts de ligne de `raw`, et rien d'autre.
    fn lines(&mut self, raw: &str) {
        let n = raw.matches('\n').count();
        if self.open.last().is_some_and(|o| o.uri.is_some()) {
            self.owed += n;
        } else {
            self.out.extend(std::iter::repeat_n('\n', n));
        }
    }

    fn text(&mut self, raw: &str, cdata: bool) {
        let uri = self.open.last().is_some_and(|o| o.uri.is_some());
        let mut rest = raw;
        while let Some(c) = rest.chars().next() {
            rest = &rest[c.len_utf8()..];
            match c {
                // Un lecteur d'URL les saute, `FFmpeg` non.
                '\n' | '\r' | '\t' if uri => self.owed += usize::from(c == '\n'),
                '\n' | '\r' | '\t' => self.out.push(c),
                '&' if !cdata => {
                    // Entité inconnue : gardée comme un texte, telle que le modèle la lit.
                    let known = rest.find(';').and_then(|e| {
                        let whole = &raw[raw.len() - rest.len() - 1..][..=e + 1];
                        let v = quick_xml::escape::unescape(whole).ok()?;
                        Some((v.chars().next()?, e + 1))
                    });
                    if let Some((c, n)) = known {
                        self.escaped(c);
                        rest = &rest[n..];
                    } else {
                        self.escaped('&');
                    }
                }
                c => self.escaped(c),
            }
        }
    }

    /// Caractère d'une valeur, tel que tous le relisent.
    fn escaped(&mut self, c: char) {
        match c {
            '&' => self.out.push_str("&amp;"),
            '<' => self.out.push_str("&lt;"),
            '>' => self.out.push_str("&gt;"),
            '"' => self.out.push_str("&quot;"),
            '\t' => self.out.push_str("&#9;"),
            '\n' => self.out.push_str("&#10;"),
            '\r' => self.out.push_str("&#13;"),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => self.out.push('\u{fffd}'),
            c => self.out.push(c),
        }
    }

    fn start(
        &mut self,
        ns: Ns,
        e: &BytesStart<'_>,
        empty: bool,
        at: usize,
    ) -> Result<(), DashError> {
        let inside: &str = e;
        if self.dropped > 0 {
            self.dropped += usize::from(!empty);
            self.lines(inside);
            return Ok(());
        }
        // Un élément dans celui d'une URI : son texte n'en est pas une.
        if let Some(o) = self.open.last_mut()
            && o.uri.take().is_some()
        {
            let owed = std::mem::take(&mut self.owed);
            self.out.extend(std::iter::repeat_n('\n', owed));
        }
        let local = e.local_name();
        let local: &str = local.as_ref();
        let known = ADDRESSING.iter().find(|n| n.eq_ignore_ascii_case(local));
        if self.event.is_none() && known.is_some_and(|n| *n != local || ns != Ns::Dash) {
            self.dropped = usize::from(!empty);
            self.lines(inside);
            return Ok(());
        }
        let name = e.name();
        let name: &str = name.as_ref();
        if !is_name(name) {
            return Err(self.xml(at));
        }
        self.out.push('<');
        self.out.push_str(name);
        self.attributes(e, inside, name.len(), at)?;
        if empty {
            self.out.push_str("/>");
            return Ok(());
        }
        self.out.push('>');
        if self.event.is_none() && local == "Event" && ns == Ns::Dash {
            self.event = Some(self.open.len());
        }
        let uri = uri_element(local).is_some() || local.eq_ignore_ascii_case("laurl");
        self.open.push(Open {
            uri: uri.then_some(self.out.len()),
        });
        Ok(())
    }

    /// Attributs lisibles de `e`, chacun une fois, avec les blancs qui les séparent.
    fn attributes(
        &mut self,
        e: &BytesStart<'_>,
        inside: &str,
        name: usize,
        at: usize,
    ) -> Result<(), DashError> {
        let mut seen: Vec<String> = Vec::new();
        let mut from = name;
        for a in e.attributes().with_checks(false) {
            let Ok(a) = a else { return Err(self.xml(at)) };
            let key: &str = a.key.as_ref();
            let offset = |part: &str| {
                (part.as_ptr() as usize)
                    .checked_sub(inside.as_ptr() as usize)
                    .filter(|i| i + part.len() <= inside.len())
            };
            let (Some(k), Some(v)) = (offset(key), offset(&a.value)) else {
                return Err(self.xml(at));
            };
            let gap = inside.get(from..k).unwrap_or_default();
            // Autour du « = ».
            let equals = inside.get(k + key.len()..v).unwrap_or_default();
            from = v + a.value.len() + 1;
            if !is_name(key) || !gap.chars().all(|c| c.is_ascii_whitespace()) {
                return Err(self.xml(at));
            }
            let value = a.normalized_value(XML_1_0).ok();
            let local = a.key.local_name();
            let local: &str = local.as_ref();
            let ornament = matches!(local, "schemaLocation" | "noNamespaceSchemaLocation")
                || key == "xml:base";
            let kept = value.filter(|_| !ornament && !seen.iter().any(|s| s == key));
            let Some(value) = kept else {
                self.lines(gap);
                self.lines(equals);
                self.lines(&a.value);
                continue;
            };
            // Un MPD hostile répète des attributs sans borne : la liste des vus en a une.
            if seen.len() >= MAX_ATTRIBUTES {
                return Err(self.xml(at));
            }
            seen.push(key.to_owned());
            self.out.push_str(if gap.is_empty() { " " } else { gap });
            self.out.push_str(key);
            self.out.push_str("=\"");
            for c in value.chars() {
                self.escaped(c);
            }
            self.out.push('"');
            self.lines(equals);
            self.lines(&a.value);
        }
        self.lines(inside.get(from..).unwrap_or_default());
        Ok(())
    }

    fn end(&mut self, name: &str, raw: &str) {
        let Some(o) = self.open.pop() else { return };
        if self.event == Some(self.open.len()) {
            self.event = None;
        }
        if let Some(content) = o.uri {
            let kept = self.out[content..].trim();
            if kept.len() < self.out.len() - content {
                let kept = kept.to_owned();
                self.out.truncate(content);
                self.out.push_str(&kept);
            }
        }
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
        let owed = std::mem::take(&mut self.owed) + raw.matches('\n').count();
        self.out.extend(std::iter::repeat_n('\n', owed));
    }
}

/// Attributs différents au plus sur un élément.
const MAX_ATTRIBUTES: usize = 256;

/// Nom d'élément ou d'attribut admis par XML, à très peu près.
fn is_name(s: &str) -> bool {
    let start = |c: char| c.is_alphabetic() || c == '_';
    let part = |p: &str| {
        p.starts_with(start)
            && p.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '\u{b7}'))
    };
    match s.split_once(':') {
        Some((prefix, local)) => part(prefix) && part(local),
        None => part(s),
    }
}
