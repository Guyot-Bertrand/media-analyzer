//! URI d'un MPD et leur place dans le texte ([`mpd_uris`]), pour la copie locale (`NET.DL.03`) :
//! chaque valeur est rendue par sa plage d'octets exacte, avec ce qu'il faut pour la résoudre
//! (chaîne des `BaseURL`, Representations qui héritent d'un modèle). Lecture en événements sur le
//! texte d'origine, sans modèle ni réseau.
//!
//! - **Copiées** : texte de `BaseURL` ; `SegmentTemplate@media`, `@initialization`, `@index`,
//!   `@bitstreamSwitching` ; `SegmentURL@media`, `@index` ; `@sourceURL` d'`Initialization`,
//!   `RepresentationIndex` et `BitstreamSwitching` ; `InitializationSet@initialization`.
//! - **Distantes** : texte de `Location`, `PatchLocation`, `ContentSteering`, `ImportedMPD` et de tout
//!   élément en `…URL` (`dashif:Laurl`, `Certurl`) ; `@xlink:href`, `@xml:base` et tout attribut
//!   `href`, `src`, `uri` ou en `…URL` ; `Reporting@value` et `UTCTiming@value` quand la valeur est
//!   une URL (chaque URL de sa liste), `@value` d'un descripteur de chaînage ou de repli de MPD.
//! - **Autres lecteurs** : un lecteur sans espaces de noms (`FFmpeg`) ou indifférent à la casse lit
//!   aussi ce que le modèle ignore. Les noms d'URI sont donc rendus, **distants**, dans tout espace
//!   de noms, toute casse et sous un `Event` ; un modèle dont une `Representation` que le nôtre ne
//!   lit pas pourrait changer le chemin est marqué ([`MpdUri::doubtful`]). Toute autre valeur qui se
//!   lit comme `file:` est rendue aussi, distante : la copie la refuse.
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
use crate::xml::LATIN_1;
use crate::{DashError, MAX_MPD_BYTES, MAX_REP_ID_BYTES, MAX_XML_DEPTH, MAX_XML_ELEMENTS};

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
#[allow(clippy::struct_excessive_bools)] // quatre faits indépendants sur une place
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
    /// Modèle qu'un autre lecteur pourrait développer hors du dossier : il nomme `$RepresentationID$`
    /// ou `$Bandwidth$`, et le MPD porte une valeur dangereuse que `rep_scope` n'a pas (élément
    /// d'un autre espace ou mal placé, attribut répété ou préfixé, débit qui n'est pas un nombre).
    pub doubtful: bool,
    /// Modèle : (`@id`, rang à défaut ; `@bandwidth`) des Representations sous son niveau, celles qui
    /// le redéfinissent comprises.
    pub rep_scope: Vec<(String, Option<u64>)>,
    /// `BaseURL` : rangs, dans l'ordre du document, des Representations sous son niveau ; vide pour
    /// une autre URI.
    pub under: Range<usize>,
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
        tags: Vec::new(),
        cursor: 0,
        stray: false,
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

/// `@id` d'une Representation sans effet sur la structure d'un chemin, qu'un lecteur l'encode ou le
/// substitue tel quel : ni « . », ni « .. », ni séparateur, ni « : », ni « % », ni caractère de
/// contrôle, ni « $ » (inséré par une passe, il nommerait l'identifiant de la suivante).
#[must_use]
pub fn path_safe_id(id: &str) -> bool {
    id.len() <= MAX_REP_ID_BYTES
        && id != "."
        && id != ".."
        && !id.contains(['/', '\\', ':', '%', '$'])
        && !id.chars().any(char::is_control)
}

/// Encodages que [`crate::decode`] lit (un texte UTF-16 garde sa déclaration une fois décodé).
fn known_encoding(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    LATIN_1.contains(&&*name)
        || matches!(
            &*name,
            "utf-8" | "utf8" | "us-ascii" | "ascii" | "utf-16" | "utf-16le" | "utf-16be"
        )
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
    /// Autre élément. `uri` : son texte est une URI distante. `data` : dans un `Event`, dont le
    /// contenu n'est pas du DASH.
    Other {
        uri: Option<&'static str>,
        data: bool,
    },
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
    /// Octet du `<` de chaque élément ouvert.
    tags: Vec<usize>,
    /// Fin de la dernière balise ou instruction : début du texte courant.
    cursor: usize,
    /// Une valeur d'identifiant, ou de débit, dangereuse hors de `reps` ([`MpdUri::doubtful`]).
    stray: bool,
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

/// Attribut `name` de l'élément `local`, noms comparés sans la casse : le nom de [`copied_attrs`].
fn copied_like(local: &str, name: &str) -> Option<(&'static str, &'static str)> {
    let element = [
        "SegmentTemplate",
        "SegmentURL",
        "Initialization",
        "RepresentationIndex",
        "BitstreamSwitching",
        "InitializationSet",
    ]
    .into_iter()
    .find(|e| e.eq_ignore_ascii_case(local))?;
    let (element, names) = copied_attrs(element)?;
    let attr = names.iter().find(|n| n.eq_ignore_ascii_case(name))?;
    Some((element, attr))
}

/// Élément dont le texte est une URI, quels que soient son espace de noms et sa casse.
pub(crate) fn uri_element(local: &str) -> Option<&'static str> {
    [
        "BaseURL",
        "Location",
        "PatchLocation",
        "ContentSteering",
        "ImportedMPD",
    ]
    .into_iter()
    .find(|e| e.eq_ignore_ascii_case(local))
    .or_else(|| {
        // `SegmentURL` n'a que des attributs.
        (ends_with_url(local) && !local.eq_ignore_ascii_case("SegmentURL")).then_some("URL")
    })
}

fn ends_with_url(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() >= 3 && b[b.len() - 3..].eq_ignore_ascii_case(b"url")
}

/// Vrai si `v` se lit comme l'adresse d'un fichier local, seule ou dans une liste ou un protocole
/// imbriqué (`crypto:file:/…`).
#[must_use]
pub fn reads_as_file(v: &str) -> bool {
    // Un lecteur d'URL saute les tabulations et les fins de ligne.
    let v: String = v
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let v = v.trim().to_ascii_lowercase();
    v.starts_with("file:")
        || v.match_indices("file:/")
            .any(|(i, _)| !v[..i].ends_with(|c: char| c.is_alphanumeric()))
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
                // Un autre lecteur suivrait un encodage déclaré que [`crate::decode`] n'a pas lu.
                Event::Decl(d) => {
                    if let Some(name) = d.encoding() {
                        let known = name.is_ok_and(|n| known_encoding(&n));
                        if !known {
                            return Err(DashError::Encoding.into());
                        }
                    }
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
                Event::End(_) => {
                    self.close(start)?;
                    self.cursor = at(reader.buffer_position());
                }
                Event::PI(p) => {
                    let text: &str = &p;
                    if matches!(self.stack.last(), Some(Frame::Text { .. })) || reads_as_file(text)
                    {
                        return Err(self.xml(start));
                    }
                    self.loose_text(start)?;
                    self.cursor = at(reader.buffer_position());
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
        self.loose_text(tag)?;
        self.cursor = content;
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
            Some(Frame::Other { data: true, .. }) => Frame::Other {
                uri: uri_element(local),
                data: true,
            },
            Some(parent) => {
                let level = match parent {
                    Frame::Level(o) => Some(*o),
                    _ => None,
                };
                self.frame(local, dash, level, e, tag, content)
            }
        };
        let data = matches!(frame, Frame::Other { data: true, .. });
        let read = matches!(frame, Frame::Level(Owner::Rep(_)));
        if local.eq_ignore_ascii_case("Representation") {
            self.strays(e, read);
        }
        self.attributes(reader, e, local, dash && !data, tag)?;
        self.stack.push(frame);
        self.tags.push(tag);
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
        let other = Frame::Other {
            uri: uri_element(local),
            data: false,
        };
        if !dash {
            return other;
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
            ("Event", _) => Frame::Other {
                uri: None,
                data: true,
            },
            ("BaseURL", _) => text("BaseURL", true),
            ("Location", _) => text("Location", false),
            ("PatchLocation", _) => text("PatchLocation", false),
            ("ContentSteering", _) => text("ContentSteering", false),
            ("ImportedMPD", _) => text("ImportedMPD", false),
            _ => other,
        }
    }

    /// Identifiants et débits de l'élément `e`, nommé `Representation` à la casse près, que `reps`
    /// n'a pas (`read` : il y est, sous la première valeur de chacun).
    fn strays(&mut self, e: &BytesStart<'_>, read: bool) {
        let mut ids = 0;
        for a in e.attributes().with_checks(false).flatten() {
            if a.key.as_namespace_binding().is_some() {
                continue;
            }
            let name = a.key.local_name();
            let name: &str = name.as_ref();
            let v = a.normalized_value(XML_1_0).ok();
            if name.eq_ignore_ascii_case("id") {
                let known = read && ids == 0 && name == "id";
                ids += u32::from(name == "id");
                if !known && !v.is_some_and(|v| !v.is_empty() && path_safe_id(&v)) {
                    self.stray = true;
                }
            } else if name.eq_ignore_ascii_case("bandwidth") {
                let digits = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit());
                if !v.is_some_and(|v| digits(v.trim())) {
                    self.stray = true;
                }
            }
        }
    }

    /// Texte de l'élément ouvert le plus récent, de la dernière balise à l'octet `end` : une URI
    /// distante si l'élément en porte une, ou s'il se lit comme un fichier.
    fn loose_text(&mut self, end: usize) -> Result<(), Stop> {
        let uri = match self.stack.last() {
            None | Some(Frame::Text { .. }) => return Ok(()),
            Some(Frame::Other { uri, .. }) => *uri,
            Some(_) => None,
        };
        let Some(raw) = self.body.get(self.cursor..end) else {
            return Err(self.xml(end));
        };
        if raw.trim().is_empty() || uri.is_none() && !raw.contains([':', '&']) {
            return Ok(());
        }
        let v = uri_value(raw, false);
        // Entité inconnue : rendue, donc refusée par la copie.
        let keep = match (&v, uri) {
            (None, _) => true,
            (Some(v), Some(_)) => !v.trim().is_empty(),
            (Some(v), None) => reads_as_file(v),
        };
        if !keep {
            return Ok(());
        }
        let start = self.cursor + (raw.len() - raw.trim_start().len());
        let tag = self.tags.last().copied().unwrap_or(0);
        let range = start..start + raw.trim().len();
        self.add(range, tag, uri.unwrap_or("text"), None, Kind::Remote)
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
        // Descripteurs dont la valeur est une URL, relative comprise : `UTCTiming` à schéma HTTP,
        // chaînage et repli de MPD.
        let described = [
            "Reporting",
            "UTCTiming",
            "SupplementalProperty",
            "EssentialProperty",
        ]
        .into_iter()
        .find(|d| d.eq_ignore_ascii_case(local));
        let all = described.is_some()
            && e.attributes().with_checks(false).flatten().any(|a| {
                a.key
                    .local_name()
                    .as_ref()
                    .eq_ignore_ascii_case("schemeIdUri")
                    && a.normalized_value(XML_1_0).is_ok_and(|v| {
                        let v = v.to_ascii_lowercase();
                        [":utc:http-", ":mpd-chaining:", ":dash:fallback:"]
                            .iter()
                            .any(|s| v.contains(s))
                    })
            });
        for a in e.attributes().with_checks(false) {
            self.tick()?;
            // Attribut mal formé (sans guillemets, sans valeur) : un autre lecteur pourrait le lire.
            let Ok(a) = a else {
                return Err(self.xml(tag));
            };
            // Interdit en XML : un autre lecteur y verrait une balise.
            if a.value.contains('<') {
                return Err(self.xml(tag));
            }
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
            let xml_base = name == "base" && a.key.prefix().is_some_and(|p| p.as_ref() == "xml");
            let (element, attr, kind) = if xlink {
                ("xlink", "href", Kind::Remote)
            } else if xml_base {
                ("xml", "base", Kind::Remote)
            } else if let Some(element) = described
                && name.eq_ignore_ascii_case("value")
            {
                self.listed(element, range, tag, all)?;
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
            } else if let Some((element, attr)) = copied_like(local, name) {
                (element, attr, Kind::Remote)
            } else {
                // Autre attribut : une URL d'après son nom, ou une valeur qui se lit `file:`.
                let named = ends_with_url(name)
                    || ["href", "src", "uri"]
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(name));
                let raw: &str = &a.value;
                if raw.trim().is_empty() || !named && !raw.contains([':', '&']) {
                    continue;
                }
                let file = uri_value(raw, true).is_none_or(|v| reads_as_file(&v));
                if !named && !file {
                    continue;
                }
                (
                    "attribute",
                    if named { "url" } else { "file" },
                    Kind::Remote,
                )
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
        if hidden || uri_value(raw, true).is_none_or(|v| reads_as_file(&v)) {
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
        self.loose_text(end)?;
        self.cursor = end;
        self.tags.pop();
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

    /// Rangs des Representations sous le niveau `o` : ceux d'un niveau se suivent.
    fn under(&self, o: Owner) -> Range<usize> {
        match o {
            Owner::Mpd => 0..self.reps.len(),
            Owner::Period(p) => {
                let sets = &self.sets[self.periods[p].sets.clone()];
                match (sets.first(), sets.last()) {
                    (Some(a), Some(b)) => a.reps.start..b.reps.end,
                    _ => 0..0,
                }
            }
            Owner::Set(s) => self.sets[s].reps.clone(),
            Owner::Rep(r) => r..r + 1,
        }
    }

    /// Representations sous le niveau `o`, groupées par chaîne ; aucune : la chaîne du niveau.
    fn groups(&mut self, o: Owner) -> Result<Groups, Stop> {
        let sets = match o {
            Owner::Mpd => 0..0,
            Owner::Rep(r) => return Ok(vec![(self.chain(o, true), vec![r])]),
            Owner::Set(s) => s..s + 1,
            Owner::Period(p) => self.periods[p].sets.clone(),
        };
        let mut out: Groups = Vec::new();
        // Groupe des Representations dont ni l'`AdaptationSet` ni elles n'ont de `BaseURL`.
        let mut bare: Option<usize> = None;
        for s in sets {
            self.tick()?;
            let set = &self.sets[s];
            let (alone, reps) = (set.level.base.is_none(), set.reps.clone());
            let mut shared = bare.filter(|_| alone);
            for r in reps {
                self.tick()?;
                if self.reps[r].level.base.is_some() {
                    out.push((self.chain(Owner::Rep(r), true), vec![r]));
                } else if let Some(g) = shared {
                    out[g].1.push(r);
                } else {
                    shared = Some(out.len());
                    out.push((self.chain(Owner::Rep(r), true), vec![r]));
                    if alone {
                        bare = shared;
                    }
                }
            }
        }
        if out.is_empty() {
            out.push((self.chain(o, true), Vec::new()));
        }
        Ok(out)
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
            let doubtful = template
                && self.stray
                && uri_value(&self.body[f.range.clone()], f.attr.is_some()).is_some_and(|v| {
                    let v = v.to_ascii_lowercase();
                    // L'un peut faire entrer l'autre (`$$Band$RepresentationID$$$`, `id="width"`).
                    v.contains("representationid") || v.contains("bandwidth")
                });
            let uri = |chain: &[Range<usize>]| MpdUri {
                range: moved(&f.range),
                tag: f.tag + shift,
                element: f.element,
                attr: f.attr,
                remote,
                template,
                alternate,
                doubtful,
                base_chain: chain.iter().map(moved).collect(),
                rep_scope: Vec::new(),
                under: 0..0,
            };
            match f.kind {
                Kind::Remote => out.push(uri(&[])),
                Kind::Base { .. } => out.push(MpdUri {
                    under: self.under(f.owner),
                    ..uri(&self.chain(f.owner, false))
                }),
                Kind::Copied | Kind::Template => {
                    let shared = match groups.entry(f.owner) {
                        Entry::Occupied(e) => e.into_mut(),
                        Entry::Vacant(e) => e.insert(self.groups(f.owner)?),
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
