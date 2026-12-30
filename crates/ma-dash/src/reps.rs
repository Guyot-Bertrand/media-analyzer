//! Place des Representations d'un MPD dans son texte ([`mpd_reps`]), et de l'information de segment
//! qu'elles lisent : où la copie locale (`COPY.PLAY.01`) insère une `BaseURL`, un attribut, un
//! élément. Même lecture que [`crate::parse`] : mêmes rangs, dernier élément de chaque sorte d'un
//! niveau, enfants directs seuls.

use std::ops::Range;
use std::sync::Arc;

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};

use crate::parse::{Ns, ns_kind};
use crate::{DashError, MAX_MPD_BYTES, MAX_XML_DEPTH, MAX_XML_ELEMENTS, RepRef, uri_value};

/// Pas d'observation de l'annulation.
const CANCEL_EVERY: u32 = 1024;

/// `SegmentTemplate`, `SegmentList` ou `SegmentBase` à sa place dans le texte.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InfoPlace {
    /// Nom de l'élément tel qu'écrit, préfixe compris.
    pub name: String,
    /// Balise ouvrante, chevrons compris.
    pub open: Range<usize>,
    pub self_closing: bool,
    /// Place d'un attribut : juste après le nom.
    pub attrs: usize,
    /// Début de la balise fermante ; fin de la balise ouvrante si elle est seule.
    pub close: usize,
    /// Fin de l'élément.
    pub end: usize,
    /// `<` du dernier `Initialization`, celui que le modèle lit.
    pub init: Option<usize>,
    /// `<` de chaque `SegmentURL` d'une liste, dans l'ordre.
    pub urls: Vec<usize>,
}

/// Déclarations d'une sorte à chaque niveau : Period, `AdaptationSet`, Representation.
pub type Levels = [Option<Arc<InfoPlace>>; 3];

/// Representation à sa place dans le texte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepPlace {
    pub rep: RepRef,
    /// Préfixe d'espace de noms de l'élément, « : » compris ; vide s'il n'en a pas.
    pub prefix: String,
    /// Balise ouvrante, chevrons compris.
    pub open: Range<usize>,
    /// `<Representation …/>` : `insert` et `tail` sont devant son « / », à développer.
    pub self_closing: bool,
    /// Place d'une `BaseURL` lue avant toute autre, selon l'ordre du schéma.
    pub insert: usize,
    /// Place d'une information de segment : après le dernier enfant.
    pub tail: usize,
    /// Texte de sa première `BaseURL`, sans blancs de bord ; `None` : aucune, ou vide.
    pub base: Option<Range<usize>>,
    /// Place d'un attribut dans son propre `SegmentTemplate`.
    pub template_attrs: Option<usize>,
    pub template: Levels,
    pub list: Levels,
    /// `SegmentBase` de chaque niveau.
    pub base_info: Levels,
}

/// Representations du MPD décodé `text`, dans l'ordre du document. `cancelled` est consulté au début
/// puis à intervalle borné ; vrai, rend `None`.
///
/// # Errors
/// [`DashError`] : XML mal formé, racine autre que `MPD`, `DOCTYPE`, borne dépassée.
pub fn mpd_reps(
    text: &str,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Result<Vec<RepPlace>, DashError>> {
    if text.len() as u64 > 2 * MAX_MPD_BYTES {
        return Some(Err(too_large("MAX_MPD_BYTES")));
    }
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut s = Scan {
        body,
        shift: text.len() - body.len(),
        stack: Vec::new(),
        reps: Vec::new(),
        n_periods: 0,
        n_elements: 0,
        root_done: false,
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
            Err(_) => return Some(Err(s.xml(place(reader.error_position())))),
        };
        let range = start..place(reader.buffer_position());
        let r = match &ev {
            Event::DocType(_) => Err(DashError::Doctype {
                line: s.line(start),
            }),
            Event::Start(e) => s.open(ns, e, range, false),
            Event::Empty(e) => s.open(ns, e, range.clone(), true).map(|()| s.close(&range)),
            Event::End(_) => {
                s.close(&range);
                Ok(())
            }
            Event::Eof if s.stack.is_empty() && s.root_done => return Some(Ok(s.reps)),
            Event::Eof => Err(s.xml(body.len())),
            _ => Ok(()),
        };
        if let Err(e) = r {
            return Some(Err(e));
        }
    }
}

fn place(p: u64) -> usize {
    usize::try_from(p).unwrap_or(usize::MAX)
}

fn too_large(limit: &'static str) -> DashError {
    DashError::TooLarge { limit }
}

/// Information de segment d'un niveau : modèle, liste, `SegmentBase`.
#[derive(Default, Clone)]
struct Infos([Option<Arc<InfoPlace>>; 3]);

const KINDS: [&str; 3] = ["SegmentTemplate", "SegmentList", "SegmentBase"];
/// Enfants d'une Representation que le schéma place à partir de `BaseURL`.
const AFTER_BASE: [&str; 6] = [
    "BaseURL",
    "ExtendedBandwidth",
    "SubRepresentation",
    "SegmentBase",
    "SegmentList",
    "SegmentTemplate",
];

enum Frame {
    Mpd,
    /// Rang de sa première Representation dans `Scan::reps`.
    Period {
        rank: u32,
        sets: u32,
        infos: Infos,
        reps: usize,
    },
    Set {
        rep: RepRef,
        infos: Infos,
        reps: usize,
    },
    Rep {
        infos: Infos,
        at: Box<RepPlace>,
        /// Une `BaseURL` a déjà été lue.
        based: bool,
        placed: bool,
    },
    Info {
        kind: usize,
        at: InfoPlace,
    },
    /// Première `BaseURL` d'une Representation : début de son contenu.
    Base(usize),
    Other,
}

struct Scan<'t> {
    body: &'t str,
    /// Octets du BOM.
    shift: usize,
    stack: Vec<Frame>,
    reps: Vec<RepPlace>,
    n_periods: u32,
    n_elements: u32,
    root_done: bool,
}

impl Scan<'_> {
    fn line(&self, at: usize) -> u32 {
        let head = &self.body.as_bytes()[..at.min(self.body.len())];
        u32::try_from(head.split(|b| *b == b'\n').count()).unwrap_or(u32::MAX)
    }

    fn xml(&self, at: usize) -> DashError {
        DashError::Xml {
            line: self.line(at),
        }
    }

    #[allow(clippy::too_many_lines)] // une branche par niveau
    fn open(
        &mut self,
        ns: Ns,
        e: &BytesStart<'_>,
        range: Range<usize>,
        empty: bool,
    ) -> Result<(), DashError> {
        self.n_elements += 1;
        if self.n_elements > MAX_XML_ELEMENTS {
            return Err(too_large("MAX_XML_ELEMENTS"));
        }
        if self.stack.len() >= MAX_XML_DEPTH as usize {
            return Err(too_large("MAX_XML_DEPTH"));
        }
        let local = e.local_name();
        let local: &str = local.as_ref();
        let name = e.name();
        let name: &str = name.as_ref();
        let at = range.start + self.shift..range.end + self.shift;
        let dash = ns == Ns::Dash;
        let frame = match self.stack.last_mut() {
            None if self.root_done => return Err(self.xml(range.start)),
            None if local != "MPD" || !dash => {
                return Err(DashError::NotMpd {
                    root: local.to_owned(),
                });
            }
            None => {
                self.root_done = true;
                Frame::Mpd
            }
            _ if !dash => Frame::Other,
            Some(Frame::Mpd) if local == "Period" => {
                self.n_periods += 1;
                Frame::Period {
                    rank: self.n_periods - 1,
                    sets: 0,
                    infos: Infos::default(),
                    reps: self.reps.len(),
                }
            }
            Some(Frame::Period { rank, sets, .. }) if local == "AdaptationSet" => {
                *sets += 1;
                Frame::Set {
                    rep: RepRef {
                        period: *rank,
                        set: *sets - 1,
                        rep: 0,
                    },
                    infos: Infos::default(),
                    reps: self.reps.len(),
                }
            }
            Some(Frame::Set { rep, .. }) if local == "Representation" => {
                let here = *rep;
                rep.rep += 1;
                let inside = if empty { at.end - 2 } else { at.end };
                Frame::Rep {
                    infos: Infos::default(),
                    at: Box::new(RepPlace {
                        rep: here,
                        prefix: name[..name.len() - local.len()].to_owned(),
                        open: at,
                        self_closing: empty,
                        insert: inside,
                        tail: inside,
                        base: None,
                        template_attrs: None,
                        template: Levels::default(),
                        list: Levels::default(),
                        base_info: Levels::default(),
                    }),
                    based: false,
                    placed: false,
                }
            }
            Some(Frame::Info { kind, at: info }) => {
                if local == "Initialization" {
                    info.init = Some(at.start);
                } else if local == "SegmentURL" && KINDS[*kind] == "SegmentList" {
                    info.urls.push(at.start);
                }
                Frame::Other
            }
            Some(parent @ (Frame::Period { .. } | Frame::Set { .. } | Frame::Rep { .. })) => {
                let mut frame = Frame::Other;
                if let Some(kind) = KINDS.iter().position(|k| *k == local) {
                    frame = Frame::Info {
                        kind,
                        at: InfoPlace {
                            name: name.to_owned(),
                            attrs: at.start + 1 + name.len(),
                            close: at.end,
                            end: at.end,
                            open: at.clone(),
                            self_closing: empty,
                            init: None,
                            urls: Vec::new(),
                        },
                    };
                }
                if let Frame::Rep {
                    at: rep,
                    based,
                    placed,
                    ..
                } = parent
                {
                    if !*placed && AFTER_BASE.contains(&local) {
                        *placed = true;
                        rep.insert = at.start;
                    }
                    if local == "BaseURL" && !std::mem::replace(based, true) {
                        frame = Frame::Base(range.end);
                    }
                }
                frame
            }
            Some(_) => Frame::Other,
        };
        self.stack.push(frame);
        Ok(())
    }

    /// Ferme l'élément ouvert le plus récent ; `range` : sa balise fermante, ou sa seule balise.
    fn close(&mut self, range: &Range<usize>) {
        let end = range.end + self.shift;
        let Some(frame) = self.stack.pop() else {
            return;
        };
        let parent = self.stack.last_mut();
        match frame {
            Frame::Info { kind, at: mut info } => {
                if !info.self_closing {
                    info.close = range.start + self.shift;
                }
                info.end = end;
                if let Some(
                    Frame::Period { infos, .. }
                    | Frame::Set { infos, .. }
                    | Frame::Rep { infos, .. },
                ) = parent
                {
                    infos.0[kind] = Some(Arc::new(info));
                }
            }
            Frame::Base(content) => {
                let raw = self.body.get(content..range.start).unwrap_or_default();
                let blank = uri_value(raw, false).is_some_and(|v| v.trim().is_empty());
                if let Some(Frame::Rep { at, .. }) = parent
                    && !blank
                {
                    let start = content + (raw.len() - raw.trim_start().len()) + self.shift;
                    at.base = Some(start..start + raw.trim().len());
                }
            }
            Frame::Rep { infos, mut at, .. } => {
                at.template_attrs = infos.0[0].as_ref().map(|i| i.attrs);
                level(&mut at, 2, &infos);
                self.reps.push(*at);
                return;
            }
            // Une déclaration peut suivre les Representations qui en héritent.
            Frame::Set { infos, reps, .. } => {
                for r in &mut self.reps[reps..] {
                    level(r, 1, &infos);
                }
            }
            Frame::Period { infos, reps, .. } => {
                for r in &mut self.reps[reps..] {
                    level(r, 0, &infos);
                }
            }
            Frame::Mpd | Frame::Other => {}
        }
        if let Some(Frame::Rep { at, placed, .. }) = self.stack.last_mut() {
            at.tail = end;
            if !*placed {
                at.insert = end;
            }
        }
    }
}

/// Range les déclarations `infos` du niveau `i` dans `rep`.
fn level(rep: &mut RepPlace, i: usize, infos: &Infos) {
    let [template, list, base] = infos.0.clone();
    rep.template[i] = template;
    rep.list[i] = list;
    rep.base_info[i] = base;
}
