//! Lecture du MPD : un passage `quick-xml` qui construit le modèle directement (sans arbre XML
//! intermédiaire), avec une pile d'éléments ouverts.

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

use ma_core::{MsgDef, Param, Severity};
use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event as XEvent};
use quick_xml::name::ResolveResult;

pub(crate) const XML_1_0: quick_xml::XmlVersion = quick_xml::XmlVersion::Implicit1_0;

use crate::messages::{
    DASH_ATTRIBUTE_IGNORED, DASH_ELEMENT_MISPLACED, DASH_ESSENTIAL_PROPERTY, DASH_FINDINGS_CAPPED,
    DASH_MALFORMED_ATTRIBUTE, DASH_MISSING_ATTRIBUTE, DASH_NAMESPACE_LEGACY, DASH_UNKNOWN_ELEMENT,
    sub_family,
};
use crate::xml::{DASH_NS, Lines, decode};
use crate::{
    AdaptationSet, BaseUrl, ByteRange, ContentKind, ContentProtection, DashError, Descriptor,
    ElementPath, Event, EventStream, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_MPD_BYTES,
    MAX_PARAM_CHARS, MAX_PATH_BYTES, MAX_XML_DEPTH, MAX_XML_ELEMENTS, Mpd, MpdType, Nanos, Period,
    Pos, Representation, S, SegmentBaseDecl, SegmentInfoDecl, SegmentListDecl, SegmentTemplateDecl,
    SegmentUrl, Timeline, Url, UrlRange, Xlink, parse_datetime, parse_duration,
};

/// Espaces de noms connus dont les éléments non lus ne sont pas signalés.
const SILENT_NS: &[&str] = &[
    "urn:mpeg:cenc:2013",
    "http://www.w3.org/1999/xlink",
    "urn:microsoft:playready",
    "http://www.scte.org/schemas/35/2016",
    "urn:scte:scte35:2013:xml",
    "urn:scte:scte35:2014:xml+bin",
];

/// Ancien espace de noms des MPD (encodeurs anciens), accepté avec un avertissement (Ruling 9).
pub(crate) const DASH_NS_LEGACY: &str = "urn:mpeg:DASH:schema:MPD:2011";

/// Éléments DASH connus mais non modélisés (à tout niveau) : ni lus ni signalés, leurs enfants
/// non plus. `EssentialProperty` est à part (signalé, `dash-essential-property`).
/// `SubRepresentation` (sous une Representation) et `ContentComponent` (sous un
/// `AdaptationSet`) sont lus en partie à leur place ([`Kind::Sub`]) : leurs `ContentProtection`
/// et `InbandEventStream` sont rangés dans l'élément qui les porte (Ruling 13 O1) ; ailleurs, ils
/// sont sautés comme les autres.
const KNOWN_UNMODELLED: &[&str] = &[
    "ProgramInformation",
    "ServiceDescription",
    "UTCTiming",
    "Label",
    "GroupLabel",
    "Viewpoint",
    "Rating",
    "FramePacking",
    "Location",
    "PatchLocation",
    "Metrics",
    "LeapSecondInformation",
    "ContentComponent",
    "SubRepresentation",
    "ProducerReferenceTime",
    "Resync",
    "OutputProtection",
    "InitializationSet",
    "InitializationGroup",
    "InitializationPresentation",
    "ContentPopularityRate",
    "Switching",
    "RandomAccess",
    "Preselection",
    "Subset",
    "FailoverContent",
    "RepresentationIndex",
    "BitstreamSwitching",
];

/// Éléments modélisés : trouvés à un niveau qui ne les lit pas, ils lèvent
/// `dash-element-misplaced` (Ruling 12), sauf placement valide de [`VALID_UNREAD`].
const MODELLED: &[&str] = &[
    "Period",
    "AdaptationSet",
    "Representation",
    "SegmentTemplate",
    "SegmentList",
    "SegmentBase",
    "SegmentTimeline",
    "Initialization",
    "BaseURL",
    "Role",
    "Accessibility",
    "SupplementalProperty",
    "AssetIdentifier",
    "AudioChannelConfiguration",
    "InbandEventStream",
    "ContentProtection",
    "EventStream",
    "Event",
    "S",
    "SegmentURL",
];

/// Placements valides (ISO/IEC 23009-1) d'éléments modélisés ailleurs, non lus à ce niveau et
/// tolérés sans constat : leur valeur ne sert à aucun contrôle (`AudioChannelConfiguration`
/// commun d'un `AdaptationSet`, `SupplementalProperty` d'une Representation ou du MPD).
const VALID_UNREAD: &[(&str, Tag)] = &[
    ("AudioChannelConfiguration", Tag::As),
    ("SupplementalProperty", Tag::Rep),
    ("SupplementalProperty", Tag::Mpd),
];

/// Caractères gardés au plus d'un nom d'élément dans un chemin.
const MAX_NAME_CHARS: usize = 64;

/// Lit un MPD. `base` : emplacement du MPD (la résolution des `BaseURL` vient en Tâche 4).
///
/// # Errors
/// [`DashError`] : encodage, XML mal formé, racine autre que `MPD`, `DOCTYPE`, borne dépassée.
pub fn parse(bytes: &[u8], base: &Url) -> Result<(Mpd, Vec<Finding>), DashError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_MPD_BYTES {
        return Err(DashError::TooLarge {
            limit: "MAX_MPD_BYTES",
        });
    }
    parse_str(&decode(bytes)?, base)
}

/// Comme [`parse`], sur le texte déjà décodé par [`crate::decode`] (un seul décodage chez
/// l'appelant qui garde le texte). Borne : le texte d'un MPD de [`MAX_MPD_BYTES`] octets au plus,
/// soit au plus deux fois plus d'octets UTF-8 (ISO-8859-1) ; au-delà, `TooLarge`.
///
/// # Errors
/// Comme [`parse`], sauf l'encodage.
pub fn parse_str(text: &str, base: &Url) -> Result<(Mpd, Vec<Finding>), DashError> {
    // Jamais annulée : le repli ne sert pas.
    parse_str_cancellable(text, base, &mut || false).unwrap_or(Err(DashError::Xml { line: 1 }))
}

/// Éléments lus entre deux consultations de `cancelled`.
const CANCEL_EVENTS: u32 = 1 << 10;

/// [`parse_str`] annulable : `cancelled` est consulté au début puis à intervalle borné ; vrai, la
/// lecture s'arrête et rend `None`.
///
/// # Errors
/// Celles de [`parse_str`].
pub fn parse_str_cancellable(
    text: &str,
    base: &Url,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Result<(Mpd, Vec<Finding>), DashError>> {
    let _ = base;
    match read(text, cancelled) {
        Ok(None) => None,
        Ok(Some(v)) => Some(Ok(v)),
        Err(e) => Some(Err(e)),
    }
}

/// `None` : annulée.
fn read(
    text: &str,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<Option<(Mpd, Vec<Finding>)>, DashError> {
    // Les positions du lecteur XML ne comptent pas le BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if u64::try_from(text.len()).unwrap_or(u64::MAX) > 2 * MAX_MPD_BYTES {
        return Err(DashError::TooLarge {
            limit: "MAX_MPD_BYTES",
        });
    }
    let Some(mut b) = build(text, cancelled)? else {
        return Ok(None);
    };
    let Some(mut mpd) = b.root.take() else {
        return Err(DashError::Xml {
            line: b.lines.line(u64::try_from(text.len()).unwrap_or(0)),
        });
    };
    mpd.elements = std::mem::take(&mut b.elements);
    mpd.xlinks = std::mem::take(&mut b.xlinks);
    let mut findings = b.findings;
    for (id, n) in b.counts {
        if n > MAX_FINDINGS_PER_MESSAGE {
            findings.push(Finding {
                // Situé sur la racine (revue M5) : les lignes partent de 1.
                pos: Pos {
                    line: mpd.pos.line,
                    end_line: mpd.pos.end_line,
                    start: mpd.pos.start,
                    path: ElementPath("MPD".to_owned()),
                },
                def: &DASH_FINDINGS_CAPPED,
                severity: Severity::Info,
                sub_family: sub_family(&DASH_FINDINGS_CAPPED),
                params: vec![
                    ("message", Param::Text(id.to_owned())),
                    (
                        "omitted",
                        Param::UInt(u64::try_from(n - MAX_FINDINGS_PER_MESSAGE).unwrap_or(0)),
                    ),
                ],
            });
        }
    }
    Ok(Some((*mpd, findings)))
}

/// Lit le texte décodé ; `None` : annulée.
fn build<'t>(
    text: &'t str,
    cancelled: &mut dyn FnMut() -> bool,
) -> Result<Option<Builder<'t>>, DashError> {
    let mut b = Builder {
        text,
        lines: Lines::new(text),
        findings: Vec::new(),
        counts: Vec::new(),
        unknown_seen: HashSet::new(),
        cur_legacy: false,
        elements: Vec::new(),
        xlinks: Vec::new(),
        stack: Vec::new(),
        n_elements: 0,
        ignored_in: (0, [false; 2]),
        path_bytes: 0,
        root: None,
    };
    Ok(b.run(cancelled)?.then_some(b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ns {
    Dash,
    Silent,
    Unknown,
}

/// Valeurs d'un `AdaptationSet` héritées par ses `Representation`.
#[derive(Default, Clone, Copy)]
struct Inherit {
    frame_rate: Option<(u32, u32)>,
    sar: Option<(u32, u32)>,
    width: Option<u32>,
    height: Option<u32>,
    start_with_sap: Option<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DescKind {
    Role,
    Accessibility,
    Supplemental,
    AssetId,
    AudioChannels,
    Inband,
}

enum Kind {
    Mpd(Box<Mpd>),
    Period(Box<Period>),
    As(Box<AdaptationSet>, Inherit),
    Rep(Box<Representation>),
    Template(Box<SegmentTemplateDecl>),
    List(Box<SegmentListDecl>),
    Base(Box<SegmentBaseDecl>),
    Timeline(Timeline),
    Init(UrlRange),
    BaseUrl,
    Desc(DescKind, Descriptor),
    Cp(ContentProtection),
    Pssh,
    EventStream(EventStream),
    Event(Event, bool),
    Unknown,
    /// `SubRepresentation` d'une Representation ou `ContentComponent` d'un `AdaptationSet` :
    /// seuls leurs `ContentProtection` et `InbandEventStream` sont lus, rangés dans le parent.
    Sub,
    /// Contenu d'un `Event`, enfant d'un élément inconnu, élément d'un espace connu non lu.
    Skip,
    /// `S` ou `SegmentURL`, déjà rangé dans son parent.
    Leaf,
}

/// Nature d'un parent, sans emprunt.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Mpd,
    Period,
    As,
    Rep,
    Template,
    List,
    Base,
    EventStream,
    Cp,
    Sub,
    Other,
}

struct Frame {
    kind: Kind,
    path: String,
    line: u32,
    /// Octet du « < » de l'élément.
    start: u64,
    ranks: HashMap<String, u32>,
    content_start: usize,
}

/// Attributs d'un élément (nom local, valeur décodée ; ceux en échec ont été signalés).
struct Attrs {
    /// Nom d'un `S` ou d'un `SegmentURL` (chemin vide : formé à la demande).
    leaf: &'static str,
    list: Vec<(String, String)>,
    xlink_href: Option<String>,
    line: u32,
    path: String,
}

impl Attrs {
    fn get(&self, name: &str) -> Option<&str> {
        self.list
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn string(&self, name: &str) -> Option<String> {
        self.get(name).map(str::to_owned)
    }
}

struct Builder<'t> {
    text: &'t str,
    lines: Lines,
    findings: Vec<Finding>,
    counts: Vec<(&'static str, usize)>,
    /// Vrai si l'élément en cours de lecture est dans l'ancien espace de noms.
    cur_legacy: bool,
    /// Noms qualifiés inconnus déjà signalés (au plus `MAX_FINDINGS_PER_MESSAGE`).
    unknown_seen: HashSet<String>,
    /// Octets de chemins formés (borne `MAX_PATH_BYTES`).
    path_bytes: usize,
    elements: Vec<Pos>,
    xlinks: Vec<Xlink>,
    stack: Vec<Frame>,
    n_elements: u32,
    /// Dernière timeline (octet de son « < ») dont `S@n`, `S@k` sont signalés ignorés, et lesquels.
    ignored_in: (u64, [bool; 2]),
    root: Option<Box<Mpd>>,
}

fn truncate(s: &str) -> String {
    s.chars().take(MAX_PARAM_CHARS).collect()
}

impl Builder<'_> {
    /// Faux si la lecture est annulée.
    fn run(&mut self, cancelled: &mut dyn FnMut() -> bool) -> Result<bool, DashError> {
        let text = self.text;
        let mut reader = NsReader::from_str(text);
        for tick in (0..CANCEL_EVENTS).cycle() {
            if tick == 0 && cancelled() {
                return Ok(false);
            }
            let start = reader.buffer_position();
            let (ns, ev) = match reader.read_resolved_event() {
                Ok((ns, ev)) => {
                    self.cur_legacy = matches!(&ns, ResolveResult::Bound(n) if AsRef::<str>::as_ref(n) == DASH_NS_LEGACY);
                    (ns_kind(&ns), ev)
                }
                Err(_) => {
                    return Err(DashError::Xml {
                        line: self.lines.line(reader.error_position()),
                    });
                }
            };
            let end = reader.buffer_position();
            match ev {
                XEvent::DocType(_) => {
                    return Err(DashError::Doctype {
                        line: self.lines.line(start),
                    });
                }
                XEvent::Start(e) => self.open(ns, &e, start, end)?,
                XEvent::Empty(e) => {
                    self.open(ns, &e, start, end)?;
                    self.close(end, end);
                }
                XEvent::End(_) => self.close(start, end),
                XEvent::Eof => break,
                _ => {}
            }
        }
        if !self.stack.is_empty() || self.root.is_none() {
            return Err(DashError::Xml {
                line: self.lines.line(u64::try_from(text.len()).unwrap_or(0)),
            });
        }
        Ok(true)
    }

    fn emit(
        &mut self,
        pos: Pos,
        def: &'static MsgDef,
        severity: Severity,
        params: Vec<(&'static str, Param)>,
    ) {
        let n = if let Some((_, n)) = self.counts.iter_mut().find(|(id, _)| *id == def.id) {
            *n += 1;
            *n
        } else {
            self.counts.push((def.id, 1));
            1
        };
        if n <= MAX_FINDINGS_PER_MESSAGE {
            self.findings.push(Finding {
                pos,
                def,
                severity,
                sub_family: sub_family(def),
                params,
            });
        }
    }

    fn malformed(&mut self, a: &Attrs, name: &str, value: &str, reason: &str) {
        if self
            .counts
            .iter()
            .any(|(id, n)| *id == DASH_MALFORMED_ATTRIBUTE.id && *n >= MAX_FINDINGS_PER_MESSAGE)
        {
            // Plafond atteint : compté, sans former de chemin.
            self.emit(
                Pos::default(),
                &DASH_MALFORMED_ATTRIBUTE,
                Severity::Error,
                Vec::new(),
            );
            return;
        }
        let name = truncate(name);
        let path = if a.path.is_empty() {
            // S ou SegmentURL : son parent est le haut de la pile.
            let parent = self.stack.last().map_or("", |f| f.path.as_str());
            format!("{parent}/{}@{name}", a.leaf)
        } else {
            format!("{}@{name}", a.path)
        };
        let pos = Pos {
            line: a.line,
            end_line: a.line,
            start: 0,
            path: ElementPath(path),
        };
        self.emit(
            pos,
            &DASH_MALFORMED_ATTRIBUTE,
            Severity::Error,
            vec![
                ("attribute", Param::Text(name)),
                ("value", Param::Text(truncate(value))),
                ("reason", Param::Text(reason.to_owned())),
            ],
        );
    }

    /// `S` sans `@d` : `dash-missing-attribute` (`S@d`), au chemin du `S` (formé ici).
    fn missing_s_d(&mut self, a: &Attrs) {
        let parent = self.stack.last().map_or("", |f| f.path.as_str());
        let pos = Pos {
            line: a.line,
            end_line: a.line,
            start: 0,
            path: ElementPath(format!("{parent}/{}@d", a.leaf)),
        };
        self.emit(
            pos,
            &DASH_MISSING_ATTRIBUTE,
            Severity::Error,
            vec![("attribute", Param::Text("S@d".to_owned()))],
        );
    }

    /// `dash-attribute-ignored` pour l'attribut `name` de `element`, au chemin `path`.
    fn ignored(&mut self, line: u32, path: &str, element: &str, name: &str) {
        let pos = Pos {
            line,
            end_line: line,
            start: 0,
            path: ElementPath(format!("{path}@{name}")),
        };
        self.emit(
            pos,
            &DASH_ATTRIBUTE_IGNORED,
            Severity::Info,
            vec![("attribute", Param::Text(format!("{element}@{name}")))],
        );
    }

    /// `S@n` et `S@k`, non lus : dits une fois par timeline.
    fn ignored_in_s(&mut self, a: &Attrs) {
        let Some(timeline) = self.stack.last() else {
            return;
        };
        if self.ignored_in.0 != timeline.start {
            self.ignored_in = (timeline.start, [false; 2]);
        }
        let path = format!("{}/S", timeline.path);
        for (i, name) in ["n", "k"].into_iter().enumerate() {
            if a.get(name).is_some() && !self.ignored_in.1[i] {
                self.ignored_in.1[i] = true;
                self.ignored(a.line, &path, "S", name);
            }
        }
    }

    fn num<T: FromStr>(&mut self, a: &Attrs, name: &str) -> Option<T> {
        let v = a.get(name)?;
        let r = v.trim().parse::<T>().ok();
        if r.is_none() {
            let v = v.to_owned();
            self.malformed(a, name, &v, "syntax");
        }
        r
    }

    /// Booléen (`true`/`false`) ; `uint_ok` : `ConditionalUintType` (un entier vaut vrai).
    fn flag(&mut self, a: &Attrs, name: &str, uint_ok: bool) -> Option<bool> {
        let v = a.get(name)?.trim().to_owned();
        match v.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            n if uint_ok && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => Some(true),
            _ => {
                self.malformed(a, name, &v, "syntax");
                None
            }
        }
    }

    fn dur(&mut self, a: &Attrs, name: &str) -> Option<Nanos> {
        let v = a.get(name)?.to_owned();
        parse_duration(&v)
            .map_err(|reason| self.malformed(a, name, &v, reason))
            .ok()
    }

    fn date(&mut self, a: &Attrs, name: &str) -> Option<crate::DateTime> {
        let v = a.get(name)?.to_owned();
        parse_datetime(&v)
            .map_err(|reason| self.malformed(a, name, &v, reason))
            .ok()
    }

    /// `25`, `30000/1001` (`sep` = `/`, `alone_ok`) ou `16:9` (`sep` = `:`).
    fn ratio(&mut self, a: &Attrs, name: &str, sep: char, alone_ok: bool) -> Option<(u32, u32)> {
        let v = a.get(name)?.trim().to_owned();
        let r = match v.split_once(sep) {
            Some((n, d)) => n.parse().ok().zip(d.parse().ok()),
            None if alone_ok => v.parse().ok().map(|n| (n, 1)),
            None => None,
        };
        if r.is_none() {
            self.malformed(a, name, &v, "syntax");
        }
        r
    }

    /// Plage `name`, et si elle est déclarée mais inutilisable (constat émis).
    fn declared_range(&mut self, a: &Attrs, name: &str) -> (Option<ByteRange>, bool) {
        let r = self.range(a, name);
        (r, r.is_none() && a.get(name).is_some())
    }

    fn range(&mut self, a: &Attrs, name: &str) -> Option<ByteRange> {
        let v = a.get(name)?.trim().to_owned();
        let Some((s, e)) = v
            .split_once('-')
            .and_then(|(s, e)| s.parse::<u64>().ok().zip(e.parse::<u64>().ok()))
        else {
            self.malformed(a, name, &v, "syntax");
            return None;
        };
        if e < s {
            self.malformed(a, name, &v, "range");
            return None;
        }
        // Longueur, ou octet qui suit la plage, hors des entiers sur 64 bits.
        if e == u64::MAX {
            self.malformed(a, name, &v, "overflow");
            return None;
        }
        Some(ByteRange {
            start: s,
            end_incl: e,
        })
    }

    fn attrs(&mut self, e: &BytesStart<'_>, line: u32, path: String) -> Attrs {
        let mut a = Attrs {
            leaf: if e.local_name().as_ref() == "S" {
                "S"
            } else {
                "SegmentURL"
            },
            list: Vec::new(),
            xlink_href: None,
            line,
            path,
        };
        let mut bad = Vec::new();
        for attr in e.attributes().with_checks(false).flatten() {
            let key = attr.key;
            if key.as_namespace_binding().is_some() {
                continue;
            }
            let local = key.local_name().as_ref().to_owned();
            let is_xlink = key.prefix().is_some_and(|p| p.as_ref() == "xlink");
            match attr.normalized_value(XML_1_0) {
                Ok(v) if is_xlink && local == "href" => a.xlink_href = Some(v.into_owned()),
                Ok(v) => a.list.push((local, v.into_owned())),
                Err(_) => bad.push((local, attr.value.clone().into_owned())),
            }
        }
        for (name, raw) in bad {
            self.malformed(&a, &name, &raw, "entity");
        }
        a
    }

    #[allow(clippy::too_many_lines)]
    fn open(&mut self, ns: Ns, e: &BytesStart<'_>, start: u64, end: u64) -> Result<(), DashError> {
        self.n_elements += 1;
        if self.n_elements > MAX_XML_ELEMENTS {
            return Err(DashError::TooLarge {
                limit: "MAX_XML_ELEMENTS",
            });
        }
        if u32::try_from(self.stack.len()).unwrap_or(u32::MAX) >= MAX_XML_DEPTH {
            return Err(DashError::TooLarge {
                limit: "MAX_XML_DEPTH",
            });
        }
        let local = e.local_name().as_ref().to_owned();
        let line = self.lines.line(start);
        let content_start = usize::try_from(end).unwrap_or(usize::MAX);
        let Some(parent) = self.stack.last_mut() else {
            if self.root.is_some() {
                return Err(DashError::Xml { line });
            }
            if local != "MPD" || ns != Ns::Dash {
                return Err(DashError::NotMpd { root: local });
            }
            let a = self.attrs(e, line, "MPD".to_owned());
            if self.cur_legacy {
                self.emit(
                    Pos {
                        line,
                        end_line: line,
                        start: 0,
                        path: ElementPath("MPD".to_owned()),
                    },
                    &DASH_NAMESPACE_LEGACY,
                    Severity::Warning,
                    vec![("namespace", Param::Text(DASH_NS_LEGACY.to_owned()))],
                );
            }
            let mpd = self.mpd(&a);
            self.stack.push(Frame {
                kind: Kind::Mpd(Box::new(mpd)),
                path: "MPD".to_owned(),
                line,
                start,
                ranks: HashMap::new(),
                content_start,
            });
            return Ok(());
        };
        // Contenu d'un Event, enfants d'un inconnu ou d'un élément sauté : sautés.
        if matches!(
            parent.kind,
            Kind::Event(..) | Kind::Skip | Kind::Unknown | Kind::Leaf | Kind::Pssh
        ) {
            self.push_simple(Kind::Skip, line, content_start);
            return Ok(());
        }
        if matches!(parent.kind, Kind::Sub)
            && !(ns == Ns::Dash
                && matches!(local.as_str(), "ContentProtection" | "InbandEventStream"))
        {
            self.push_simple(Kind::Skip, line, content_start);
            return Ok(());
        }
        let pk = parent_tag(&parent.kind);
        if ns == Ns::Dash
            && matches!(
                (local.as_str(), pk),
                ("S", Tag::Other) | ("SegmentURL", Tag::List)
            )
            && (local != "S" || matches!(parent.kind, Kind::Timeline(_)))
        {
            // Chemin d'un S ou d'un SegmentURL : formé seulement pour un constat (`malformed`).
            let a = self.attrs(e, line, String::new());
            self.leaf(&local, &a);
            self.push_simple(Kind::Leaf, line, content_start);
            return Ok(());
        }
        // Chemin : par @id pour Representation et Event, par rang sinon.
        let rank = {
            // Rang parmi les frères de même nom **et** même espace (revue M2) : un élément
            // étranger homonyme ne décale pas `Period[k]`.
            let key = if ns == Ns::Dash {
                local.clone()
            } else {
                e.name().as_ref().to_owned()
            };
            let r = parent.ranks.entry(key).or_insert(0);
            *r += 1;
            *r - 1
        };
        let by_id = ns == Ns::Dash && matches!(local.as_str(), "Representation" | "Event");
        let id = if by_id {
            e.try_get_attribute("id").ok().flatten().and_then(|a| {
                a.normalized_value(XML_1_0)
                    .ok()
                    .map(std::borrow::Cow::into_owned)
            })
        } else {
            None
        };
        // Parties bornées (revue C2) : id trop long ou ambigu → rang ; nom local tronqué.
        let id = id.filter(|id| id.len() <= MAX_PARAM_CHARS && !id.contains(['/', '[', ']', '@']));
        let name: String = local.chars().take(MAX_NAME_CHARS).collect();
        let part = format!("{name}[{}]", id.unwrap_or_else(|| rank.to_string()));
        let path = if pk == Tag::Mpd {
            part
        } else {
            format!("{}/{part}", parent.path)
        };
        self.path_bytes += path.len();
        if self.path_bytes > MAX_PATH_BYTES {
            return Err(DashError::TooLarge {
                limit: "MAX_PATH_BYTES",
            });
        }
        let inherit = match &parent.kind {
            Kind::As(a, i) => Some((*i, a.codecs.clone(), a.mime_type.clone())),
            _ => None,
        };
        if ns == Ns::Silent && !(local == "pssh" && pk == Tag::Cp) {
            self.push_simple(Kind::Skip, line, content_start);
            return Ok(());
        }
        let a = self.attrs(e, line, path.clone());
        if let Some(href) = &a.xlink_href {
            self.xlinks.push(Xlink {
                pos: Pos {
                    line,
                    end_line: line,
                    start: 0,
                    path: ElementPath(path.clone()),
                },
                href: href.clone(),
            });
        }
        let kind = match ns {
            Ns::Silent => Kind::Pssh,
            Ns::Unknown => Kind::Unknown,
            Ns::Dash => match self.dash_kind(&local, pk, &a, inherit) {
                Kind::Unknown => self.unread(&local, pk, &a, &path, line),
                k => k,
            },
        };
        if matches!(kind, Kind::Unknown) {
            let qname = e.name().as_ref().to_owned();
            if !self.unknown_seen.contains(&qname) {
                let full = self.counts.iter().any(|(id, n)| {
                    *id == DASH_UNKNOWN_ELEMENT.id && *n >= MAX_FINDINGS_PER_MESSAGE
                });
                self.emit(
                    Pos {
                        line,
                        end_line: line,
                        start: 0,
                        path: ElementPath(path.clone()),
                    },
                    &DASH_UNKNOWN_ELEMENT,
                    Severity::Info,
                    vec![("element", Param::Text(truncate(&qname)))],
                );
                if !full {
                    self.unknown_seen.insert(qname);
                }
            }
        }
        self.stack.push(Frame {
            kind,
            path,
            line,
            start,
            ranks: HashMap::new(),
            content_start,
        });
        Ok(())
    }

    /// Élément de l'espace DASH que `dash_kind` ne lit pas à ce niveau : `EssentialProperty`
    /// (signalé avec son schéma), placement valide non lu, élément modélisé mal placé
    /// (`dash-element-misplaced`), élément connu non modélisé ; sinon inconnu.
    fn unread(&mut self, local: &str, parent: Tag, a: &Attrs, path: &str, line: u32) -> Kind {
        let pos = Pos {
            line,
            end_line: line,
            start: 0,
            path: ElementPath(path.to_owned()),
        };
        if local == "EssentialProperty" {
            let scheme = a.string("schemeIdUri").unwrap_or_else(|| "none".to_owned());
            let value = a.string("value").unwrap_or_else(|| "none".to_owned());
            self.emit(
                pos,
                &DASH_ESSENTIAL_PROPERTY,
                Severity::Info,
                vec![
                    ("scheme", Param::Text(truncate(&scheme))),
                    ("value", Param::Text(truncate(&value))),
                ],
            );
            return Kind::Skip;
        }
        if VALID_UNREAD.contains(&(local, parent)) || KNOWN_UNMODELLED.contains(&local) {
            return Kind::Skip;
        }
        if MODELLED.contains(&local) {
            // Nom du parent : dernière partie de son chemin, sans rang.
            let parent_name = path
                .rsplit_once('/')
                .map_or("MPD", |(p, _)| p.rsplit('/').next().unwrap_or(p));
            let parent_name = parent_name
                .split('[')
                .next()
                .unwrap_or(parent_name)
                .to_owned();
            self.emit(
                pos,
                &DASH_ELEMENT_MISPLACED,
                Severity::Warning,
                vec![
                    ("element", Param::Text(truncate(local))),
                    ("parent", Param::Text(truncate(&parent_name))),
                ],
            );
            return Kind::Skip;
        }
        Kind::Unknown
    }

    fn push_simple(&mut self, kind: Kind, line: u32, content_start: usize) {
        self.stack.push(Frame {
            kind,
            path: String::new(),
            line,
            start: 0,
            ranks: HashMap::new(),
            content_start,
        });
    }

    fn mpd(&mut self, a: &Attrs) -> Mpd {
        let kind = match a.get("type").map(str::trim) {
            None | Some("static") => MpdType::Static,
            Some("dynamic") => MpdType::Dynamic,
            Some(v) => {
                let v = v.to_owned();
                self.malformed(a, "type", &v, "syntax");
                MpdType::Static
            }
        };
        Mpd {
            pos: Pos::default(),
            kind,
            profiles: a
                .get("profiles")
                .map(|p| {
                    p.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            media_presentation_duration: self.dur(a, "mediaPresentationDuration"),
            min_buffer_time: self.dur(a, "minBufferTime"),
            max_segment_duration: self.dur(a, "maxSegmentDuration"),
            availability_start_time: self.date(a, "availabilityStartTime"),
            publish_time: self.date(a, "publishTime"),
            minimum_update_period: self.dur(a, "minimumUpdatePeriod"),
            time_shift_buffer_depth: self.dur(a, "timeShiftBufferDepth"),
            base_urls: Vec::new(),
            periods: Vec::new(),
            xlinks: Vec::new(),
            elements: Vec::new(),
        }
    }

    /// `S` (dans une `SegmentTimeline`) ou `SegmentURL` (dans une `SegmentList`).
    fn leaf(&mut self, local: &str, a: &Attrs) {
        if local == "S" {
            let d = self.num::<u64>(a, "d");
            if a.get("d").is_none() {
                self.missing_s_d(a);
            }
            if a.get("n").is_some() || a.get("k").is_some() {
                self.ignored_in_s(a);
            }
            let s = S {
                line: a.line,
                t: self.num(a, "t"),
                d: d.unwrap_or(0),
                r: self.num(a, "r").unwrap_or(0),
            };
            if let (Some(Kind::Timeline(t)), true) =
                (self.stack.last_mut().map(|f| &mut f.kind), d.is_some())
            {
                t.entries.push(s);
            }
        } else {
            let (media_range, bad_range) = self.declared_range(a, "mediaRange");
            let u = SegmentUrl {
                line: a.line,
                media: a.string("media"),
                media_range,
                bad_range,
            };
            if let Some(Kind::List(l)) = self.stack.last_mut().map(|f| &mut f.kind) {
                l.urls.push(u);
            }
        }
    }

    fn descriptor(a: &Attrs) -> Descriptor {
        Descriptor {
            pos: Pos {
                line: a.line,
                end_line: a.line,
                start: 0,
                path: ElementPath(a.path.clone()),
            },
            scheme: a.string("schemeIdUri").unwrap_or_default(),
            value: a.string("value"),
            id: a.string("id"),
        }
    }

    fn common(&mut self, a: &Attrs) -> crate::MultiCommon {
        crate::MultiCommon {
            timescale: self.num(a, "timescale"),
            duration: self.num(a, "duration"),
            start_number: self.num(a, "startNumber"),
            presentation_time_offset: self.num(a, "presentationTimeOffset"),
            timeline: None,
        }
    }

    fn adaptation_set(&mut self, a: &Attrs) -> Kind {
        let inherit = Inherit {
            frame_rate: self.ratio(a, "frameRate", '/', true),
            sar: self.ratio(a, "sar", ':', false),
            width: self.num(a, "width"),
            height: self.num(a, "height"),
            start_with_sap: self.num(a, "startWithSAP"),
        };
        let content_type = a.string("contentType");
        let mime_type = a.string("mimeType");
        let codecs = a.string("codecs");
        Kind::As(
            Box::new(AdaptationSet {
                pos: Pos::default(),
                id: self.num(a, "id"),
                kind: content_kind(
                    content_type.as_deref(),
                    mime_type.as_deref(),
                    codecs.as_deref(),
                ),
                content_type,
                mime_type,
                codecs,
                lang: a.string("lang"),
                par: self.ratio(a, "par", ':', false),
                segment_alignment: self.flag(a, "segmentAlignment", true),
                subsegment_alignment: self.flag(a, "subsegmentAlignment", true),
                start_with_sap: inherit.start_with_sap,
                subsegment_starts_with_sap: self.num(a, "subsegmentStartsWithSAP"),
                bitstream_switching: self.flag(a, "bitstreamSwitching", false),
                roles: Vec::new(),
                accessibility: Vec::new(),
                supplemental: Vec::new(),
                content_protection: Vec::new(),
                inband_event_streams: Vec::new(),
                event_streams: Vec::new(),
                base_urls: Vec::new(),
                segment_info: SegmentInfoDecl::default(),
                representations: Vec::new(),
            }),
            inherit,
        )
    }

    fn representation(
        &mut self,
        a: &Attrs,
        inherit: Option<(Inherit, Option<String>, Option<String>)>,
    ) -> Kind {
        let (i, codecs, mime) = inherit.unwrap_or_default();
        Kind::Rep(Box::new(Representation {
            pos: Pos::default(),
            id: a.string("id"),
            dependency_ids: a
                .get("dependencyId")
                .map(|v| v.split_whitespace().map(str::to_owned).collect())
                .unwrap_or_default(),
            bandwidth: self.num(a, "bandwidth"),
            width: self.num(a, "width").or(i.width),
            height: self.num(a, "height").or(i.height),
            frame_rate: self.ratio(a, "frameRate", '/', true).or(i.frame_rate),
            sar: self.ratio(a, "sar", ':', false).or(i.sar),
            start_with_sap: self.num(a, "startWithSAP").or(i.start_with_sap),
            scan_type: a.string("scanType"),
            codecs: a.string("codecs").or(codecs),
            mime_type: a.string("mimeType").or(mime),
            audio_sampling_rate: self.sampling_rate(a),
            audio_channels: None,
            content_protection: Vec::new(),
            inband_event_streams: Vec::new(),
            base_urls: Vec::new(),
            segment_info: SegmentInfoDecl::default(),
        }))
    }

    /// `@audioSamplingRate` : une fréquence, ou deux (minimum et maximum) ; la première est
    /// gardée, une valeur illisible est signalée (revue M7).
    fn sampling_rate(&mut self, a: &Attrs) -> Option<u32> {
        let v = a.get("audioSamplingRate")?.to_owned();
        let r = v.split_whitespace().next().and_then(|n| n.parse().ok());
        if r.is_none() {
            self.malformed(a, "audioSamplingRate", &v, "syntax");
        }
        r
    }

    fn content_protection(&mut self, a: &Attrs) -> Kind {
        let scheme = a.string("schemeIdUri").unwrap_or_default();
        let system_id = scheme
            .get(..9)
            .filter(|p| p.eq_ignore_ascii_case("urn:uuid:"))
            .and_then(|_| uuid(&scheme[9..]));
        // Liste d'UUID séparés par des blancs (ISO/IEC 23001-7) : un seul illisible la fait signaler,
        // les autres sont gardés.
        let mut default_kids = Vec::new();
        if let Some(v) = a.string("default_KID") {
            let all = v.split_whitespace();
            default_kids.extend(all.clone().filter_map(uuid));
            if default_kids.is_empty() || default_kids.len() < all.count() {
                self.malformed(a, "default_KID", &v, "syntax");
            }
        }
        Kind::Cp(ContentProtection {
            pos: Pos::default(),
            scheme,
            value: a.string("value"),
            default_kids,
            system_id,
            pssh_system_ids: Vec::new(),
        })
    }

    /// `SegmentTemplate`, ou `SegmentList`.
    fn segment_kind(&mut self, local: &str, a: &Attrs) -> Kind {
        if a.get("endNumber").is_some() {
            self.ignored(a.line, &a.path, local, "endNumber");
        }
        let (pos, common) = (Pos::default(), self.common(a));
        if local == "SegmentList" {
            return Kind::List(Box::new(SegmentListDecl {
                pos,
                common,
                urls: Vec::new(),
                initialization: None,
            }));
        }
        Kind::Template(Box::new(SegmentTemplateDecl {
            pos,
            common,
            media: a.string("media"),
            initialization: a.string("initialization"),
            init_element: None,
            index: a.string("index"),
            bitstream_switching: a.string("bitstreamSwitching"),
        }))
    }

    fn dash_kind(
        &mut self,
        local: &str,
        parent: Tag,
        a: &Attrs,
        inherit: Option<(Inherit, Option<String>, Option<String>)>,
    ) -> Kind {
        use Tag as T;
        let seg_parent = matches!(parent, T::Period | T::As | T::Rep);
        match (local, parent) {
            ("Period", T::Mpd) => Kind::Period(Box::new(Period {
                pos: Pos::default(),
                id: a.string("id"),
                start: self.dur(a, "start"),
                duration: self.dur(a, "duration"),
                resolved_start: Nanos(0),
                resolved_duration: None,
                base_urls: Vec::new(),
                segment_info: SegmentInfoDecl::default(),
                adaptation_sets: Vec::new(),
                event_streams: Vec::new(),
                asset_identifier: None,
                supplemental: Vec::new(),
            })),
            ("AdaptationSet", T::Period) => self.adaptation_set(a),
            ("Representation", T::As) => self.representation(a, inherit),
            ("SegmentTemplate" | "SegmentList", _) if seg_parent => self.segment_kind(local, a),
            ("SegmentBase", _) if seg_parent => Kind::Base(Box::new(SegmentBaseDecl {
                pos: Pos::default(),
                timescale: self.num(a, "timescale"),
                presentation_time_offset: self.num(a, "presentationTimeOffset"),
                index_range: self.range(a, "indexRange"),
                index_range_exact: self.flag(a, "indexRangeExact", false).unwrap_or(false),
                initialization: None,
            })),
            ("SegmentTimeline", T::Template | T::List) => Kind::Timeline(Timeline {
                pos: Pos::default(),
                entries: Vec::new(),
            }),
            ("Initialization", T::Template | T::List | T::Base) => {
                let (range, bad_range) = self.declared_range(a, "range");
                Kind::Init(UrlRange {
                    url: a.string("sourceURL"),
                    range,
                    bad_range,
                })
            }
            ("BaseURL", T::Mpd | T::Period | T::As | T::Rep) => Kind::BaseUrl,
            ("Role", T::As) => Kind::Desc(DescKind::Role, Self::descriptor(a)),
            ("Accessibility", T::As) => Kind::Desc(DescKind::Accessibility, Self::descriptor(a)),
            ("SupplementalProperty", T::As | T::Period) => {
                Kind::Desc(DescKind::Supplemental, Self::descriptor(a))
            }
            ("AssetIdentifier", T::Period) => Kind::Desc(DescKind::AssetId, Self::descriptor(a)),
            ("AudioChannelConfiguration", T::Rep) => {
                Kind::Desc(DescKind::AudioChannels, Self::descriptor(a))
            }
            ("SubRepresentation", T::Rep) | ("ContentComponent", T::As) => Kind::Sub,
            ("InbandEventStream", T::As | T::Rep | T::Sub) => {
                Kind::Desc(DescKind::Inband, Self::descriptor(a))
            }
            ("ContentProtection", T::As | T::Rep | T::Sub) => self.content_protection(a),
            ("EventStream", T::Period | T::As) => Kind::EventStream(EventStream {
                pos: Pos::default(),
                scheme: a.string("schemeIdUri"),
                value: a.string("value"),
                timescale: self.num(a, "timescale"),
                presentation_time_offset: self.num(a, "presentationTimeOffset").unwrap_or(0),
                events: Vec::new(),
            }),
            ("Event", T::EventStream) => {
                let md = a.get("messageData").map(|m| m.as_bytes().to_vec());
                let has_md = md.is_some();
                Kind::Event(
                    Event {
                        pos: Pos::default(),
                        presentation_time: self.num(a, "presentationTime").unwrap_or(0),
                        duration: self.num(a, "duration"),
                        id: a.string("id"),
                        data: md.unwrap_or_default(),
                    },
                    has_md,
                )
            }
            _ => Kind::Unknown,
        }
    }

    fn close(&mut self, content_end: u64, end: u64) {
        let Some(frame) = self.stack.pop() else {
            return;
        };
        let end_line = self.lines.line(end.saturating_sub(1));
        let pos = Pos {
            line: frame.line,
            end_line,
            start: u32::try_from(frame.start).unwrap_or(u32::MAX),
            path: ElementPath(frame.path),
        };
        let content_end = usize::try_from(content_end).unwrap_or(usize::MAX);
        let content = self
            .text
            .get(frame.content_start..content_end.max(frame.content_start))
            .unwrap_or("");
        match frame.kind {
            Kind::Mpd(mut m) => {
                m.pos = pos;
                resolve_periods(&mut m);
                self.root = Some(m);
            }
            Kind::Unknown => self.elements.push(pos),
            Kind::Skip | Kind::Leaf | Kind::Sub => {}
            kind => {
                // Enfant d'un `Kind::Sub` : rangé dans l'élément qui porte ce dernier.
                let n = self.stack.len();
                let at = match self.stack.last().map(|f| &f.kind) {
                    Some(Kind::Sub) => n.checked_sub(2),
                    _ => n.checked_sub(1),
                };
                let Some(parent) = at.and_then(|i| self.stack.get_mut(i)).map(|f| &mut f.kind)
                else {
                    return;
                };
                attach(parent, kind, pos, content);
            }
        }
    }
}

/// Range un élément fermé dans son parent.
#[allow(clippy::too_many_lines)]
fn attach(parent: &mut Kind, kind: Kind, pos: Pos, content: &str) {
    match (kind, parent) {
        (Kind::Period(mut p), Kind::Mpd(m)) => {
            p.pos = pos;
            m.periods.push(*p);
        }
        (Kind::As(mut a, _), Kind::Period(p)) => {
            a.pos = pos;
            if a.kind == ContentKind::Other {
                a.kind = a
                    .representations
                    .iter()
                    .map(|r| content_kind(None, r.mime_type.as_deref(), r.codecs.as_deref()))
                    .find(|k| *k != ContentKind::Other)
                    .unwrap_or(ContentKind::Other);
            }
            p.adaptation_sets.push(*a);
        }
        (Kind::Rep(mut r), Kind::As(a, _)) => {
            r.pos = pos;
            a.representations.push(*r);
        }
        (Kind::Template(mut t), parent) => {
            t.pos = pos;
            if let Some(si) = seg_info(parent) {
                si.template = Some(*t);
            }
        }
        (Kind::List(mut l), parent) => {
            l.pos = pos;
            if let Some(si) = seg_info(parent) {
                si.list = Some(*l);
            }
        }
        (Kind::Base(mut b), parent) => {
            b.pos = pos;
            if let Some(si) = seg_info(parent) {
                si.base = Some(*b);
            }
        }
        (Kind::Timeline(mut t), Kind::Template(x)) => {
            t.pos = pos;
            x.common.timeline = Some(Arc::new(t));
        }
        (Kind::Timeline(mut t), Kind::List(x)) => {
            t.pos = pos;
            x.common.timeline = Some(Arc::new(t));
        }
        (Kind::Init(u), Kind::Base(x)) => x.initialization = Some(u),
        (Kind::Init(u), Kind::List(x)) => x.initialization = Some(u),
        (Kind::Init(u), Kind::Template(x)) => {
            if u.url.is_some() || u.range.is_some() || u.bad_range {
                x.init_element = Some(u);
            }
        }
        (Kind::BaseUrl, parent) => {
            let b = BaseUrl {
                pos,
                url: element_text(content),
            };
            match parent {
                Kind::Mpd(x) => x.base_urls.push(b),
                Kind::Period(x) => x.base_urls.push(b),
                Kind::As(x, _) => x.base_urls.push(b),
                Kind::Rep(x) => x.base_urls.push(b),
                _ => {}
            }
        }
        (Kind::Desc(k, mut d), parent) => {
            d.pos = pos;
            match (k, parent) {
                (DescKind::Role, Kind::As(x, _)) => x.roles.push(d),
                (DescKind::Accessibility, Kind::As(x, _)) => x.accessibility.push(d),
                (DescKind::Supplemental, Kind::As(x, _)) => x.supplemental.push(d),
                (DescKind::Supplemental, Kind::Period(x)) => x.supplemental.push(d),
                (DescKind::AssetId, Kind::Period(x)) => x.asset_identifier = Some(d),
                (DescKind::AudioChannels, Kind::Rep(x)) => x.audio_channels = Some(d),
                (DescKind::Inband, Kind::As(x, _)) => x.inband_event_streams.push(d),
                (DescKind::Inband, Kind::Rep(x)) => x.inband_event_streams.push(d),
                _ => {}
            }
        }
        (Kind::Cp(mut c), parent) => {
            c.pos = pos;
            match parent {
                Kind::As(x, _) => x.content_protection.push(c),
                Kind::Rep(x) => x.content_protection.push(c),
                _ => {}
            }
        }
        (Kind::Pssh, Kind::Cp(c)) => {
            if let Some(id) = pssh_system_id(content) {
                c.pssh_system_ids.push(id);
            }
        }
        (Kind::EventStream(mut es), parent) => {
            es.pos = pos;
            match parent {
                Kind::Period(x) => x.event_streams.push(es),
                Kind::As(x, _) => x.event_streams.push(es),
                _ => {}
            }
        }
        (Kind::Event(mut ev, has_md), Kind::EventStream(es)) => {
            ev.pos = pos;
            if !has_md {
                ev.data = content.as_bytes().to_vec();
            }
            es.events.push(ev);
        }
        _ => {}
    }
}

/// Texte d'un élément à partir de son contenu brut (revue M3) : commentaires retirés, sections
/// CDATA gardées telles quelles, texte déséchappé (entités prédéfinies ; gardé tel quel si une autre
/// y figure), espaces de bord retirés.
fn element_text(raw: &str) -> String {
    let mut out = String::new();
    pieces(raw, |t, cdata| match unescaped(t, cdata) {
        Some(v) => out += &v,
        None => out += t,
    });
    out.trim().to_owned()
}

/// Comme [`element_text`] ; `None` si une entité n'est pas lisible.
pub(crate) fn text_value(raw: &str) -> Option<String> {
    let mut out = Some(String::new());
    pieces(raw, |t, cdata| match (unescaped(t, cdata), &mut out) {
        (Some(v), Some(o)) => *o += &v,
        _ => out = None,
    });
    out.map(|o| o.trim().to_owned())
}

fn unescaped(t: &str, cdata: bool) -> Option<std::borrow::Cow<'_, str>> {
    if cdata {
        return Some(t.into());
    }
    quick_xml::escape::unescape(t).ok()
}

/// Morceaux de texte d'un contenu brut, dans l'ordre (`true` : section CDATA) ; commentaires et
/// balises sautés.
fn pieces<'t>(raw: &'t str, mut each: impl FnMut(&'t str, bool)) {
    let mut rest = raw;
    while let Some(i) = rest.find('<') {
        each(&rest[..i], false);
        let tail = &rest[i..];
        if let Some(t) = tail.strip_prefix("<!--") {
            rest = t.find("-->").map_or("", |e| &t[e + 3..]);
        } else if let Some(t) = tail.strip_prefix("<![CDATA[") {
            let e = t.find("]]>").unwrap_or(t.len());
            each(&t[..e], true);
            rest = t.get(e + 3..).unwrap_or("");
        } else {
            // Élément enfant : ignoré jusqu'à son `>`.
            rest = tail.find('>').map_or("", |e| &tail[e + 1..]);
        }
    }
    each(rest, false);
}

fn parent_tag(k: &Kind) -> Tag {
    match k {
        Kind::Mpd(_) => Tag::Mpd,
        Kind::Period(_) => Tag::Period,
        Kind::As(..) => Tag::As,
        Kind::Rep(_) => Tag::Rep,
        Kind::Template(_) => Tag::Template,
        Kind::List(_) => Tag::List,
        Kind::Base(_) => Tag::Base,
        Kind::EventStream(_) => Tag::EventStream,
        Kind::Cp(_) => Tag::Cp,
        Kind::Sub => Tag::Sub,
        _ => Tag::Other,
    }
}

fn seg_info(k: &mut Kind) -> Option<&mut SegmentInfoDecl> {
    match k {
        Kind::Period(p) => Some(&mut p.segment_info),
        Kind::As(a, _) => Some(&mut a.segment_info),
        Kind::Rep(r) => Some(&mut r.segment_info),
        _ => None,
    }
}

pub(crate) fn ns_kind(ns: &ResolveResult<'_>) -> Ns {
    match ns {
        ResolveResult::Unbound => Ns::Dash,
        ResolveResult::Bound(n) => {
            let n: &str = n.as_ref();
            if n == DASH_NS || n == DASH_NS_LEGACY {
                Ns::Dash
            } else if SILENT_NS.contains(&n) {
                Ns::Silent
            } else {
                Ns::Unknown
            }
        }
        ResolveResult::Unknown(_) => Ns::Unknown,
    }
}

/// Nature d'un contenu : `@contentType`, sinon le type de `@mimeType` ; des sous-titres rangés dans
/// un MP4 (`application/mp4`) se reconnaissent à `@codecs` (`stpp`, `wvtt`).
#[must_use]
pub fn content_kind(
    content_type: Option<&str>,
    mime: Option<&str>,
    codecs: Option<&str>,
) -> ContentKind {
    let t = content_type
        .or_else(|| mime.and_then(|m| m.split('/').next()))
        .unwrap_or("");
    let subtitles = || {
        let mp4 = mime.and_then(|m| m.split(';').next());
        let codec = codecs.and_then(|c| c.trim().split(['.', ',']).next());
        mp4.is_some_and(|m| m.trim().eq_ignore_ascii_case("application/mp4"))
            && matches!(codec, Some("stpp" | "wvtt"))
    };
    match t {
        "video" => ContentKind::Video,
        "audio" => ContentKind::Audio,
        "text" => ContentKind::Text,
        "image" => ContentKind::Image,
        _ if mime.is_some_and(|m| m.starts_with("application/ttml")) => ContentKind::Text,
        _ if subtitles() => ContentKind::Text,
        _ => ContentKind::Other,
    }
}

/// Débuts et durées effectifs des Period (ISO/IEC 23009-1 §5.3.2.1).
fn resolve_periods(m: &mut Mpd) {
    let mut prev: Option<(Nanos, Option<Nanos>)> = None;
    for p in &mut m.periods {
        let start = p.start.unwrap_or(match prev {
            None => Nanos(0),
            Some((s, Some(d))) => Nanos(s.0.saturating_add(d.0)),
            Some((s, None)) => s,
        });
        p.resolved_start = start;
        prev = Some((start, p.duration));
    }
    let n = m.periods.len();
    for i in 0..n {
        let start = m.periods[i].resolved_start.0;
        let next = m.periods.get(i + 1).map(|p| p.resolved_start.0);
        m.periods[i].resolved_duration = m.periods[i].duration.or_else(|| match next {
            Some(next) => next.checked_sub(start).map(Nanos),
            None => m
                .media_presentation_duration
                .and_then(|d| d.0.checked_sub(start))
                .map(Nanos),
        });
    }
}

/// UUID (`9a04f079-9840-4286-ab92-e65be0885f95`, tirets facultatifs).
pub(crate) fn uuid(s: &str) -> Option<[u8; 16]> {
    let hex: Vec<u8> = s.trim().bytes().filter(|b| *b != b'-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        let h = std::str::from_utf8(&hex[2 * i..2 * i + 2]).ok()?;
        *o = u8::from_str_radix(h, 16).ok()?;
    }
    Some(out)
}

/// `SystemID` d'une boîte `pssh` en base64 (octets 12 à 27).
fn pssh_system_id(b64: &str) -> Option<[u8; 16]> {
    let bytes = base64(b64)?;
    if bytes.get(4..8)? != b"pssh" {
        return None;
    }
    bytes.get(12..28)?.try_into().ok()
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            c if c.is_ascii_whitespace() => continue,
            _ => return None,
        };
        acc = ((acc << 6) | u32::from(v)) & 0x00FF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xFF).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_is_cancellable() {
        let base = Url::parse("http://h.test/m.mpd").unwrap();
        let text = format!("<MPD>{}</MPD>", "<Period/>".repeat(5_000));
        let mut asked = 0;
        let all = parse_str_cancellable(&text, &base, &mut || {
            asked += 1;
            false
        });
        assert_eq!(all.unwrap(), parse_str(&text, &base));
        assert!(asked > 3);
        let mut left = 3;
        let stopped = parse_str_cancellable(&text, &base, &mut || {
            left -= 1;
            left == 0
        });
        assert!(stopped.is_none() && left == 0);
    }

    #[test]
    fn base_url_text() {
        assert_eq!(element_text(" a&amp;b "), "a&b");
        assert_eq!(
            element_text("<!-- x -->http://h/<![CDATA[p&q]]>/"),
            "http://h/p&q/"
        );
        assert_eq!(element_text("<![CDATA[x"), "x");
        assert_eq!(element_text("é<!--"), "é");
    }

    /// Revue I1 : les noms inconnus retenus ne dépassent pas le plafond des constats, quel que
    /// soit le nombre de noms distincts (coût linéaire, pas de liste qui croît avec l'entrée).
    #[test]
    fn unknown_names_bounded() {
        use std::fmt::Write as _;
        let n = 3 * MAX_FINDINGS_PER_MESSAGE;
        let mut text = String::from("<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"><Period>");
        for i in 0..n {
            write!(text, "<u{i}/>").unwrap();
        }
        text += "</Period></MPD>";
        let b = build(&text, &mut || false).unwrap().unwrap();
        assert_eq!(b.unknown_seen.len(), MAX_FINDINGS_PER_MESSAGE);
        assert_eq!(b.elements.len(), n);
        let unknown = b
            .findings
            .iter()
            .filter(|f| f.def.id == DASH_UNKNOWN_ELEMENT.id)
            .count();
        assert_eq!(unknown, MAX_FINDINGS_PER_MESSAGE);
    }

    #[test]
    fn pssh_and_uuid() {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        // Boîte pssh v0 de Widevine (edef8ba9-79d6-4ace-a3c8-27dcd51d21ed), sans données.
        let mut b = vec![0, 0, 0, 32];
        b.extend_from_slice(b"pssh");
        b.extend_from_slice(&[0; 4]);
        let id = uuid("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed").unwrap();
        b.extend_from_slice(&id);
        b.extend_from_slice(&[0; 4]);
        let mut s = String::new();
        for c in b.chunks(3) {
            let n = c.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x)) << (8 * (3 - c.len()));
            for k in 0..=c.len() {
                s.push(char::from(T[((n >> (18 - 6 * k)) & 63) as usize]));
            }
        }
        while !s.len().is_multiple_of(4) {
            s.push('=');
        }
        assert_eq!(pssh_system_id(&s), Some(id));
        assert_eq!(uuid("nope"), None);
    }
}
