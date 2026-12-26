//! URI d'un MPD et leur place dans le texte ([`mpd_uris`]), pour la copie locale (`NET.DL.03`) :
//! chaque valeur est rendue par sa plage d'octets exacte, avec ce qu'il faut pour la résoudre
//! (chaîne des `BaseURL`, Representations qui héritent d'un modèle). Lecture en événements sur le
//! texte d'origine, sans modèle ni réseau.
//!
//! - **Copiées** : texte de `BaseURL` ; `SegmentTemplate@media`, `@initialization`, `@index`,
//!   `@bitstreamSwitching` ; `SegmentURL@media`, `@index` ; `@sourceURL` d'`Initialization`,
//!   `RepresentationIndex` et `BitstreamSwitching` ; `InitializationSet@initialization`.
//! - **Distantes** : texte de `Location`, `PatchLocation`, `ContentSteering` et d'une URL de licence
//!   (`dashif:Laurl`, `ms:laurl`, `@licenseUrl`) ; `@xlink:href` de tout élément ;
//!   `@reportingUrl` ; `Reporting@value` et `UTCTiming@value` quand la valeur est une URL (chaque
//!   URL de sa liste). Le contenu d'un `Event` est une donnée : ignoré.
//! - **Même lecture que [`crate::parse`]** : nom local des attributs, mêmes espaces de noms, rang à
//!   défaut de `Representation@id`, première `BaseURL` de chaque niveau. Un élément placé là où le
//!   modèle ne le lit pas est rendu quand même.
//! - **Plage exacte ou refus** : une plage vient de la place de la valeur dans le texte, vérifiée ;
//!   XML mal formé, attribut sans guillemets, élément ou instruction dans le texte d'une URI :
//!   [`DashError::Xml`]. Une valeur dont une entité est inconnue est rendue, sans valeur lisible
//!   ([`uri_value`]) : à l'appelant de la refuser.
//! - **Bornes** : celles de la lecture, [`MAX_MPD_URIS`] places rendues et [`MAX_URI_SCOPE_BYTES`]
//!   octets de Representations héritières ; au-delà, [`DashError::TooLarge`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;

use quick_xml::NsReader;
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::{QName, ResolveResult};
use url::Url;

use crate::parse::{Ns, XML_1_0, ns_kind, text_value};
use crate::{DashError, MAX_MPD_BYTES, MAX_XML_DEPTH, MAX_XML_ELEMENTS};

/// Attributs URI au plus sur un élément (un élément légitime en a quatre) ; [`mpd_uris`] les rend
/// tous, la copie refuse au-delà.
pub const MAX_URIS_PER_ELEMENT: usize = 64;
/// Places d'URI rendues au plus pour un MPD (une valeur héritée sous plusieurs chaînes de
/// `BaseURL` en compte une par chaîne) ; au-delà, [`DashError::TooLarge`].
pub const MAX_MPD_URIS: usize = 1_000_000;
/// Mémoire au plus des Representations héritières rendues ([`MpdUri::rep_scope`]) ; au-delà,
/// [`DashError::TooLarge`].
pub const MAX_URI_SCOPE_BYTES: usize = 64 << 20;

const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
/// Pas d'observation de l'annulation (événements, attributs, places rendues).
const CANCEL_EVERY: u32 = 1024;

/// URI d'un MPD, à sa place dans le texte.
///
/// Une valeur héritée par des Representations dont les chaînes de `BaseURL` diffèrent est rendue
/// une fois par chaîne, à la suite, avec la même `range`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MpdUri {
    /// Octets de la valeur dans le texte, telle qu'écrite ([`uri_value`] la lit).
    pub range: Range<usize>,
    /// Octet du `<` de l'élément qui la porte.
    pub tag: usize,
    /// Nom local de l'élément ; `xlink` pour un `@xlink:href`, `Laurl` pour une URL de licence.
    pub element: &'static str,
    /// Attribut (nom local) ; `None` : texte de l'élément.
    pub attr: Option<&'static str>,
    /// URI qui reste distante dans une copie ; résolue contre l'emplacement du MPD, sans chaîne.
    pub remote: bool,
    /// Modèle de `SegmentTemplate`, à développer ([`crate::Template`]).
    pub template: bool,
    /// `BaseURL` qui n'entre dans aucune chaîne : seconde de son niveau, ou mal placée.
    pub alternate: bool,
    /// Places des `BaseURL` qui la précèdent, du MPD à la Representation.
    pub base_chain: Vec<Range<usize>>,
    /// Modèle : (`@id`, rang à défaut ; `@bandwidth`) des Representations sous son niveau, celles qui
    /// le redéfinissent comprises.
    pub rep_scope: Vec<(String, Option<u64>)>,
}

/// URI de `text` (MPD décodé), dans l'ordre du texte.
///
/// # Errors
/// [`DashError`] : XML mal formé, racine autre que `MPD`, `DOCTYPE`, borne dépassée.
pub fn mpd_uris(text: &str) -> Result<Vec<MpdUri>, DashError> {
    mpd_uris_cancellable(text, &mut || false).unwrap_or_else(|| Ok(Vec::new()))
}

/// [`mpd_uris`] annulable : `cancelled` est consulté au début puis à intervalle borné ; vrai, la
/// lecture s'arrête et rend `None`.
///
/// # Errors
/// Celles de [`mpd_uris`].
pub fn mpd_uris_cancellable(
    text: &str,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Result<Vec<MpdUri>, DashError>> {
    // BOM gardé dans le texte : lu sans lui, plages décalées d'autant.
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut s = Scan {
        body,
        ticks: 0,
        cancelled,
        stack: Vec::new(),
        n_elements: 0,
        root_done: false,
        mpd: Level::default(),
        periods: Vec::new(),
        sets: Vec::new(),
        reps: Vec::new(),
        found: Vec::new(),
    };
    let r = s.run().and_then(|()| s.finish(text.len() - body.len()));
    match r {
        Ok(v) => Some(Ok(v)),
        Err(Stop::Cancelled) => None,
        Err(Stop::Refused(e)) => Some(Err(e)),
    }
}

/// Valeur d'une URI telle qu'écrite (`raw` : le texte de [`MpdUri::range`]), lue comme le lecteur
/// de MPD : attribut normalisé, ou texte sans commentaire et CDATA compris ; entités prédéfinies et
/// numériques seules, `None` si une autre y figure.
#[must_use]
pub fn uri_value(raw: &str, attribute: bool) -> Option<String> {
    if attribute {
        let a = Attribute {
            key: QName("uri"),
            value: raw.into(),
        };
        a.normalized_value(XML_1_0).ok().map(Cow::into_owned)
    } else {
        text_value(raw)
    }
}

enum Stop {
    Cancelled,
    Refused(DashError),
}

impl From<DashError> for Stop {
    fn from(e: DashError) -> Stop {
        Stop::Refused(e)
    }
}

fn too_large(limit: &'static str) -> Stop {
    Stop::Refused(DashError::TooLarge { limit })
}

/// `BaseURL` d'un niveau : la première seule entre dans la chaîne.
#[derive(Default)]
struct Level {
    seen: bool,
    /// Sa place ; `None` : aucune, ou vide (elle désigne alors le niveau du dessus).
    base: Option<Range<usize>>,
}

struct Period {
    level: Level,
    /// Ses `AdaptationSet`, rangs dans `Scan::sets`.
    sets: Range<usize>,
}

struct Set {
    level: Level,
    period: usize,
    /// Ses Representations, rangs dans `Scan::reps`.
    reps: Range<usize>,
}

struct Rep {
    level: Level,
    set: usize,
    id: String,
    bandwidth: Option<u64>,
}

/// Niveau du MPD qui porte une URI (rang du niveau).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Owner {
    Mpd,
    Period(usize),
    Set(usize),
    Rep(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Remote,
    Base { alternate: bool },
    Copied,
    Template,
}

/// URI lue, sans sa chaîne : les `BaseURL` d'un niveau peuvent la suivre.
struct Found {
    range: Range<usize>,
    tag: usize,
    element: &'static str,
    attr: Option<&'static str>,
    kind: Kind,
    owner: Owner,
}

/// Élément ouvert.
enum Frame {
    /// `MPD`, `Period`, `AdaptationSet` ou `Representation`, là où le modèle les lit.
    Level(Owner),
    Template,
    Other,
    /// `Event` : son contenu est une donnée.
    Data,
    /// Élément dont le texte est une URI : début de son contenu.
    Text {
        tag: usize,
        element: &'static str,
        content: usize,
        /// `BaseURL` ; sinon URI distante.
        base: bool,
    },
}

/// Chaînes d'un niveau : (`BaseURL` de haut en bas, rangs des Representations qui la partagent).
type Groups = Vec<(Vec<Range<usize>>, Vec<usize>)>;

struct Scan<'t, 'c> {
    body: &'t str,
    ticks: u32,
    cancelled: &'c mut dyn FnMut() -> bool,
    stack: Vec<Frame>,
    n_elements: u32,
    root_done: bool,
    mpd: Level,
    periods: Vec<Period>,
    sets: Vec<Set>,
    reps: Vec<Rep>,
    found: Vec<Found>,
}

/// Attributs URI des éléments DASH copiés.
fn copied_attrs(element: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match element {
        "SegmentTemplate" => (
            "SegmentTemplate",
            &["media", "initialization", "index", "bitstreamSwitching"],
        ),
        "SegmentURL" => ("SegmentURL", &["media", "index"]),
        "Initialization" => ("Initialization", &["sourceURL"]),
        "RepresentationIndex" => ("RepresentationIndex", &["sourceURL"]),
        "BitstreamSwitching" => ("BitstreamSwitching", &["sourceURL"]),
        "InitializationSet" => ("InitializationSet", &["initialization"]),
        _ => return None,
    })
}

/// Vrai si `v` est une URL que la copie doit contrôler : `http(s)`, ou un fichier local.
fn is_url(v: &str) -> bool {
    Url::parse(v).is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "file"))
}

impl Scan<'_, '_> {
    fn tick(&mut self) -> Result<(), Stop> {
        let ask = self.ticks.is_multiple_of(CANCEL_EVERY);
        self.ticks = self.ticks.wrapping_add(1);
        if ask && (self.cancelled)() {
            return Err(Stop::Cancelled);
        }
        Ok(())
    }

    /// Ligne de l'octet `at` (un seul refus par lecture : comptée à la demande).
    fn line(&self, at: usize) -> u32 {
        let bytes = self.body.as_bytes();
        let head = &bytes[..at.min(bytes.len())];
        let lines = head.split(|b| *b == b'\n').count();
        u32::try_from(lines).unwrap_or(u32::MAX)
    }

    /// XML refusé à l'octet `at`.
    fn xml(&self, at: usize) -> Stop {
        Stop::Refused(DashError::Xml {
            line: self.line(at),
        })
    }

    /// Place de `part`, sous-chaîne du texte lu ; `None` si elle n'en vient pas.
    fn place(&self, part: &str) -> Option<Range<usize>> {
        let start = (part.as_ptr() as usize).checked_sub(self.body.as_ptr() as usize)?;
        let range = start..start.checked_add(part.len())?;
        (self.body.get(range.clone()) == Some(part)).then_some(range)
    }

    fn run(&mut self) -> Result<(), Stop> {
        // Texte décodé d'un MPD de `MAX_MPD_BYTES` octets au plus, comme `parse_str`.
        if u64::try_from(self.body.len()).unwrap_or(u64::MAX) > 2 * MAX_MPD_BYTES {
            return Err(too_large("MAX_MPD_BYTES"));
        }
        let mut reader = NsReader::from_str(self.body);
        loop {
            self.tick()?;
            let at = |p: u64| usize::try_from(p).unwrap_or(usize::MAX);
            let start = at(reader.buffer_position());
            let (ns, ev) = match reader.read_resolved_event() {
                Ok((ns, ev)) => (ns_kind(&ns), ev),
                Err(_) => return Err(self.xml(at(reader.error_position()))),
            };
            match ev {
                Event::DocType(_) => {
                    let line = self.line(start);
                    return Err(DashError::Doctype { line }.into());
                }
                Event::Start(e) => {
                    let end = at(reader.buffer_position());
                    self.open(&reader, ns, &e, end)?;
                }
                Event::Empty(e) => {
                    let end = at(reader.buffer_position());
                    self.open(&reader, ns, &e, end)?;
                    // Aucun contenu : rien à lire, ni à réécrire.
                    self.close(end)?;
                }
                Event::End(_) => self.close(start)?,
                Event::PI(_) if matches!(self.stack.last(), Some(Frame::Text { .. })) => {
                    return Err(self.xml(start));
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if !self.stack.is_empty() || !self.root_done {
            return Err(self.xml(self.body.len()));
        }
        Ok(())
    }

    /// Niveau du MPD le plus proche.
    fn owner(&self) -> Owner {
        self.stack
            .iter()
            .rev()
            .find_map(|f| match f {
                Frame::Level(o) => Some(*o),
                _ => None,
            })
            .unwrap_or(Owner::Mpd)
    }

    fn open(
        &mut self,
        reader: &NsReader<&[u8]>,
        ns: Ns,
        e: &BytesStart<'_>,
        content: usize,
    ) -> Result<(), Stop> {
        // `e` : le contenu de la balise, sans ses chevrons.
        let inside: &str = e;
        let Some(tag) = self.place(inside).and_then(|r| r.start.checked_sub(1)) else {
            return Err(self.xml(content));
        };
        self.n_elements += 1;
        if self.n_elements > MAX_XML_ELEMENTS {
            return Err(too_large("MAX_XML_ELEMENTS"));
        }
        if u32::try_from(self.stack.len()).unwrap_or(u32::MAX) >= MAX_XML_DEPTH {
            return Err(too_large("MAX_XML_DEPTH"));
        }
        let name = e.local_name();
        let local: &str = name.as_ref();
        let dash = ns == Ns::Dash;
        let frame = match self.stack.last() {
            None if self.root_done => return Err(self.xml(tag)),
            None if local != "MPD" || !dash => {
                let root = local.to_owned();
                return Err(DashError::NotMpd { root }.into());
            }
            None => {
                self.root_done = true;
                Frame::Level(Owner::Mpd)
            }
            Some(Frame::Text { .. }) => return Err(self.xml(tag)),
            Some(Frame::Data) => {
                self.stack.push(Frame::Data);
                return Ok(());
            }
            Some(parent) => {
                let level = match parent {
                    Frame::Level(o) => Some(*o),
                    _ => None,
                };
                self.frame(local, dash, level, e, tag, content)
            }
        };
        self.attributes(reader, e, local, dash, tag)?;
        self.stack.push(frame);
        Ok(())
    }

    /// Élément `local` sous un niveau `level` du MPD (`None` : sous un autre élément).
    fn frame(
        &mut self,
        local: &str,
        dash: bool,
        level: Option<Owner>,
        e: &BytesStart<'_>,
        tag: usize,
        content: usize,
    ) -> Frame {
        let text = |element, base| Frame::Text {
            tag,
            element,
            content,
            base,
        };
        if local.eq_ignore_ascii_case("laurl") {
            return text("Laurl", false);
        }
        if !dash {
            return Frame::Other;
        }
        match (local, level) {
            ("Period", Some(Owner::Mpd)) => {
                let n = self.sets.len();
                self.periods.push(Period {
                    level: Level::default(),
                    sets: n..n,
                });
                Frame::Level(Owner::Period(self.periods.len() - 1))
            }
            ("AdaptationSet", Some(Owner::Period(period))) => {
                let n = self.reps.len();
                self.sets.push(Set {
                    level: Level::default(),
                    period,
                    reps: n..n,
                });
                self.periods[period].sets.end = self.sets.len();
                Frame::Level(Owner::Set(self.sets.len() - 1))
            }
            ("Representation", Some(Owner::Set(set))) => {
                let get = |name: &str| {
                    e.attributes()
                        .with_checks(false)
                        .flatten()
                        .find(|a| {
                            a.key.as_namespace_binding().is_none()
                                && a.key.local_name().as_ref() == name
                        })
                        .and_then(|a| a.normalized_value(XML_1_0).ok().map(Cow::into_owned))
                };
                let rank = self.sets[set].reps.len();
                self.reps.push(Rep {
                    level: Level::default(),
                    set,
                    id: get("id").unwrap_or_else(|| rank.to_string()),
                    bandwidth: get("bandwidth").and_then(|v| v.trim().parse().ok()),
                });
                self.sets[set].reps.end = self.reps.len();
                Frame::Level(Owner::Rep(self.reps.len() - 1))
            }
            ("SegmentTemplate", _) => Frame::Template,
            ("Event", _) => Frame::Data,
            ("BaseURL", _) => text("BaseURL", true),
            ("Location", _) => text("Location", false),
            ("PatchLocation", _) => text("PatchLocation", false),
            ("ContentSteering", _) => text("ContentSteering", false),
            _ => Frame::Other,
        }
    }

    /// Attributs URI de la balise `e`, chacun à sa place, répétitions comprises.
    fn attributes(
        &mut self,
        reader: &NsReader<&[u8]>,
        e: &BytesStart<'_>,
        local: &str,
        dash: bool,
        tag: usize,
    ) -> Result<(), Stop> {
        let copied = copied_attrs(local).filter(|_| dash);
        let in_template =
            local == "SegmentTemplate" || matches!(self.stack.last(), Some(Frame::Template));
        // `UTCTiming` à schéma HTTP : toute valeur est une URL, relative comprise.
        let mut http_timing = false;
        if dash && local == "UTCTiming" {
            http_timing = e.attributes().with_checks(false).flatten().any(|a| {
                a.key.local_name().as_ref() == "schemeIdUri"
                    && a.normalized_value(XML_1_0)
                        .is_ok_and(|v| v.to_ascii_lowercase().contains(":utc:http-"))
            });
        }
        for a in e.attributes().with_checks(false) {
            self.tick()?;
            // Attribut mal formé (sans guillemets, sans valeur) : un autre lecteur pourrait le lire.
            let Ok(a) = a else {
                return Err(self.xml(tag));
            };
            if a.key.as_namespace_binding().is_some() {
                continue;
            }
            let name = a.key.local_name();
            let name: &str = name.as_ref();
            let xlink = name == "href"
                && a.key.prefix().is_some_and(|p| {
                    let bound = reader.resolver().resolve_attribute(a.key).0;
                    p.as_ref() == "xlink"
                        || matches!(bound, ResolveResult::Bound(n) if AsRef::<str>::as_ref(&n) == XLINK_NS)
                });
            let Some(range) = self.place(&a.value) else {
                return Err(self.xml(tag));
            };
            let (element, attr, kind) = if xlink {
                ("xlink", "href", Kind::Remote)
            } else if name == "reportingUrl" {
                ("Reporting", "reportingUrl", Kind::Remote)
            } else if local.eq_ignore_ascii_case("laurl") && name.eq_ignore_ascii_case("licenseurl")
            {
                ("Laurl", "licenseUrl", Kind::Remote)
            } else if dash && name == "value" && matches!(local, "Reporting" | "UTCTiming") {
                let element = if local == "Reporting" {
                    "Reporting"
                } else {
                    "UTCTiming"
                };
                self.listed(element, range, tag, http_timing)?;
                continue;
            } else if let Some((element, names)) = copied
                && let Some(attr) = names.iter().find(|n| **n == name)
            {
                let kind = if in_template {
                    Kind::Template
                } else {
                    Kind::Copied
                };
                (element, *attr, kind)
            } else {
                continue;
            };
            self.add(range, tag, element, Some(attr), kind)?;
        }
        Ok(())
    }

    /// Valeur `range` de `@value`, liste d'URL séparées par des blancs : chacune est rendue ; les
    /// autres valeurs (date, serveur NTP) ne sont pas des URI, sauf si `all`.
    fn listed(
        &mut self,
        element: &'static str,
        range: Range<usize>,
        tag: usize,
        all: bool,
    ) -> Result<(), Stop> {
        let raw = &self.body[range.clone()];
        // Blanc écrit par une référence (`&#32;`) : la liste ne se découpe pas dans le texte.
        let hidden = uri_value(raw, true)
            .is_none_or(|v| v.split_whitespace().count() != raw.split_ascii_whitespace().count());
        if hidden {
            return self.add(range, tag, element, Some("value"), Kind::Remote);
        }
        for part in raw.split_ascii_whitespace() {
            self.tick()?;
            if (all || uri_value(part, true).is_none_or(|v| is_url(&v)))
                && let Some(r) = self.place(part)
            {
                self.add(r, tag, element, Some("value"), Kind::Remote)?;
            }
        }
        Ok(())
    }

    fn add(
        &mut self,
        range: Range<usize>,
        tag: usize,
        element: &'static str,
        attr: Option<&'static str>,
        kind: Kind,
    ) -> Result<(), Stop> {
        if self.found.len() >= MAX_MPD_URIS {
            return Err(too_large("MAX_MPD_URIS"));
        }
        self.found.push(Found {
            range,
            tag,
            element,
            attr,
            kind,
            owner: self.owner(),
        });
        Ok(())
    }

    fn level_mut(&mut self, o: Owner) -> &mut Level {
        match o {
            Owner::Mpd => &mut self.mpd,
            Owner::Period(i) => &mut self.periods[i].level,
            Owner::Set(i) => &mut self.sets[i].level,
            Owner::Rep(i) => &mut self.reps[i].level,
        }
    }

    /// Ferme l'élément ouvert le plus récent, dont le contenu finit à l'octet `end`.
    fn close(&mut self, end: usize) -> Result<(), Stop> {
        let Some(frame) = self.stack.pop() else {
            return Err(self.xml(end));
        };
        let Frame::Text {
            tag,
            element,
            content,
            base,
        } = frame
        else {
            return Ok(());
        };
        let Some(raw) = self.body.get(content..end) else {
            return Err(self.xml(end));
        };
        let start = content + (raw.len() - raw.trim_start().len());
        let range = start..start + raw.trim().len();
        // Vide une fois lue (commentaire seul…) : ne désigne rien de plus que son niveau.
        let blank = uri_value(raw, false).is_some_and(|v| v.trim().is_empty());
        let mut kind = Kind::Remote;
        if base {
            let mut alternate = true;
            if let Some(Frame::Level(o)) = self.stack.last() {
                let level = self.level_mut(*o);
                alternate = std::mem::replace(&mut level.seen, true);
                if !alternate && !blank {
                    level.base = Some(range.clone());
                }
            }
            kind = Kind::Base { alternate };
        }
        if blank {
            return Ok(());
        }
        self.add(range, tag, element, None, kind)
    }

    /// Chaîne du niveau `o`, lui compris si `own`.
    fn chain(&self, o: Owner, own: bool) -> Vec<Range<usize>> {
        let (rep, set, period) = match o {
            Owner::Mpd => (None, None, None),
            Owner::Period(p) => (None, None, Some(p)),
            Owner::Set(s) => (None, Some(s), Some(self.sets[s].period)),
            Owner::Rep(r) => {
                let s = self.reps[r].set;
                (Some(r), Some(s), Some(self.sets[s].period))
            }
        };
        let levels = [
            (Owner::Mpd, Some(&self.mpd)),
            (
                period.map_or(o, Owner::Period),
                period.map(|p| &self.periods[p].level),
            ),
            (set.map_or(o, Owner::Set), set.map(|s| &self.sets[s].level)),
            (rep.map_or(o, Owner::Rep), rep.map(|r| &self.reps[r].level)),
        ];
        levels
            .into_iter()
            .filter(|(at, _)| own || *at != o)
            .filter_map(|(_, l)| l?.base.clone())
            .collect()
    }

    /// Representations sous le niveau `o`, groupées par chaîne ; aucune : la chaîne du niveau.
    fn groups(&self, o: Owner) -> Groups {
        let sets = match o {
            Owner::Mpd => 0..0,
            Owner::Rep(r) => return vec![(self.chain(o, true), vec![r])],
            Owner::Set(s) => s..s + 1,
            Owner::Period(p) => self.periods[p].sets.clone(),
        };
        let mut out: Groups = Vec::new();
        // Groupe des Representations dont ni l'`AdaptationSet` ni elles n'ont de `BaseURL`.
        let mut bare: Option<usize> = None;
        for s in sets {
            let set = &self.sets[s];
            let mut shared = bare.filter(|_| set.level.base.is_none());
            for r in set.reps.clone() {
                if self.reps[r].level.base.is_some() {
                    out.push((self.chain(Owner::Rep(r), true), vec![r]));
                } else if let Some(g) = shared {
                    out[g].1.push(r);
                } else {
                    shared = Some(out.len());
                    out.push((self.chain(Owner::Rep(r), true), vec![r]));
                    if set.level.base.is_none() {
                        bare = shared;
                    }
                }
            }
        }
        if out.is_empty() {
            out.push((self.chain(o, true), Vec::new()));
        }
        out
    }

    /// Chaque URI lue, sous chacune de ses chaînes ; plages décalées de `shift`.
    fn finish(&mut self, shift: usize) -> Result<Vec<MpdUri>, Stop> {
        let mut found = std::mem::take(&mut self.found);
        found.sort_by_key(|f| f.range.start);
        let moved = |r: &Range<usize>| r.start + shift..r.end + shift;
        let mut out: Vec<MpdUri> = Vec::with_capacity(found.len());
        let mut scope_bytes = 0usize;
        // Une fois par niveau, quel que soit le nombre d'URI qu'il porte.
        let mut groups: HashMap<Owner, Groups> = HashMap::new();
        for f in found {
            self.tick()?;
            let (remote, template, alternate) = match f.kind {
                Kind::Remote => (true, false, false),
                Kind::Base { alternate } => (false, false, alternate),
                Kind::Copied => (false, false, false),
                Kind::Template => (false, true, false),
            };
            let uri = |chain: &[Range<usize>]| MpdUri {
                range: moved(&f.range),
                tag: f.tag + shift,
                element: f.element,
                attr: f.attr,
                remote,
                template,
                alternate,
                base_chain: chain.iter().map(moved).collect(),
                rep_scope: Vec::new(),
            };
            match f.kind {
                Kind::Remote => out.push(uri(&[])),
                Kind::Base { .. } => out.push(uri(&self.chain(f.owner, false))),
                Kind::Copied | Kind::Template => {
                    let shared = match groups.entry(f.owner) {
                        Entry::Occupied(e) => e.into_mut(),
                        Entry::Vacant(e) => e.insert(self.groups(f.owner)),
                    };
                    for (chain, reps) in shared.iter() {
                        self.tick()?;
                        if out.len() >= MAX_MPD_URIS {
                            return Err(too_large("MAX_MPD_URIS"));
                        }
                        let mut u = uri(chain);
                        if template {
                            for &r in reps {
                                let rep = &self.reps[r];
                                scope_bytes = scope_bytes.saturating_add(
                                    rep.id.len() + size_of::<(String, Option<u64>)>(),
                                );
                                if scope_bytes > MAX_URI_SCOPE_BYTES {
                                    return Err(too_large("MAX_URI_SCOPE_BYTES"));
                                }
                                u.rep_scope.push((rep.id.clone(), rep.bandwidth));
                            }
                        }
                        out.push(u);
                    }
                }
            }
        }
        Ok(out)
    }
}
