//! Événements d'un MPD ([`mpd_events`], `DASH.EVENT.01`) et cohérence entre les
//! `InbandEventStream` déclarés et les `emsg` relevés dans la Representation analysée
//! ([`InbandCheck`], `DASH.EVENT.02`).
//!
//! - **`Event`** : tous ceux des `EventStream` de chaque Period et (DASH-IF IOP) de ses
//!   `AdaptationSet`, dans l'ordre du document. Instant : `(@presentationTime −
//!   @presentationTimeOffset) / @timescale` (absent : 1 ; nul : sans instant) après le début de la
//!   Period, dans le repère des débuts déclarés de la table. Segment : celui de la même Period,
//!   sur la chaîne analysée, dont la durée déclarée contient cet instant. Un `Event` hors de sa
//!   Period, d'une Period que la chaîne ne suit pas, ou d'un instant que la table ne décrit pas
//!   (fenêtre d'un direct, segments reconstitués : ils n'ont pas de début déclaré) est gardé, non
//!   placé. Données gardées telles quelles, jamais décodées.
//! - **`emsg`** : comptés au fil de la passe, avant la borne des événements gardés ; jugés à la fin
//!   de la passe ou à son arrêt. Le schéma seul est comparé, Period par Period : un segment
//!   appartient à la Period de sa ligne, jamais à celle que suggérerait son numéro. Fragments MP4
//!   seulement : les `emsg` d'une Representation TS (PID 0x0004) ne sont pas lus, rien n'y est jugé.
//! - **Bornes** (entrée hostile) : [`MAX_MANIFEST_EVENTS`] `Event` (`dash-events-capped`), textes et
//!   données coupés avant la copie ; [`MAX_FINDINGS_PER_MESSAGE`] schémas non déclarés gardés, les
//!   suivants comptés (`dash-findings-capped`) par une empreinte de 64 bits, au plus
//!   [`MAX_OMITTED`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use ma_bmff::Emsg;
use ma_core::{Message, Param, Severity};
use ma_dash::messages::{DASH_EMSG_UNDECLARED, DASH_FINDINGS_CAPPED, DASH_INBAND_UNUSED};
use ma_dash::{
    Event, EventStream, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_PARAM_CHARS, Period, Pos, RepRef,
    sub,
};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD};

use super::variant::{representation_chain, ticks_ns};
use super::{DashModel, situate};
use crate::bmff::bounded_text;
use crate::messages::DASH_EVENTS_CAPPED;
use crate::ott::events::MAX_MANIFEST_EVENTS;
use crate::ott::table::SegmentState;
use crate::ott::{OttManifest, OttMedia, SegmentTable, VariantRef};

/// Schémas non déclarés comptés au plus au-delà des messages gardés (8 octets chacun).
const MAX_OMITTED: usize = 100_000;

/// Écart admis après la fin déclarée d'un segment (s) : arrondi du MPD.
const END_TOLERANCE_S: f64 = 0.001;

/// Secondes d'un instant en nanosecondes : même calcul que les débuts déclarés de la table.
#[allow(clippy::cast_precision_loss)]
fn secs(ns: i128) -> f64 {
    ns as f64 / 1e9
}

/// Segments au début déclaré de la table, par Period : (début, fin, rang), triés par début.
struct Spans(HashMap<u32, Vec<(f64, f64, u32)>>);

impl Spans {
    fn new(table: &SegmentTable) -> Spans {
        let mut out: HashMap<u32, Vec<(f64, f64, u32)>> = HashMap::new();
        for k in 0..table.len() {
            let f = table.fixed(k);
            if let (Some(d), Some(start)) = (f.dash, f.declared_start) {
                let end = start + f.declared_duration.unwrap_or(f64::INFINITY);
                out.entry(d.period).or_default().push((start, end, k));
            }
        }
        for v in out.values_mut() {
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        Spans(out)
    }

    /// Segment de `period` qui porte l'instant `t`.
    fn at(&self, period: u32, t: f64) -> Option<u32> {
        let spans = self.0.get(&period)?;
        let i = spans.partition_point(|s| s.0 <= t).checked_sub(1)?;
        (t < spans[i].1 + END_TOLERANCE_S).then_some(spans[i].2)
    }
}

/// `EventStream` d'une Period : les siens, puis ceux de ses `AdaptationSet`.
fn streams(p: &Period) -> impl Iterator<Item = &EventStream> {
    let sets = p.adaptation_sets.iter().flat_map(|a| &a.event_streams);
    p.event_streams.iter().chain(sets)
}

fn rank(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

/// Événements du MPD `m` placés sur `table`, et le message de borne s'il y a lieu. La borne est
/// appliquée avant toute copie.
pub(super) fn mpd_events(m: &DashModel, table: &SegmentTable) -> (Vec<EventRow>, Option<Message>) {
    let mut all = m.mpd.periods.iter().enumerate().flat_map(|(pi, p)| {
        streams(p).enumerate().flat_map(move |(si, s)| {
            let events = s.events.iter().enumerate();
            events.map(move |(ei, e)| ((rank(pi), p), (rank(si), s), (rank(ei), e)))
        })
    });
    let kept: Vec<_> = all.by_ref().take(MAX_MANIFEST_EVENTS).collect();
    if kept.is_empty() {
        return (Vec::new(), None);
    }
    let capped = all.next().map(|(_, _, (_, e))| {
        Finding {
            pos: e.pos.clone(),
            def: &DASH_EVENTS_CAPPED,
            severity: Severity::Warning,
            sub_family: sub::EVENTS,
            params: vec![("max", Param::UInt(MAX_MANIFEST_EVENTS as u64))],
        }
        .to_message()
    });
    let spans = Spans::new(table);
    let rows = kept
        .into_iter()
        .map(|(p, s, e)| row(&spans, p, s, e))
        .collect();
    (rows, capped)
}

fn row(
    spans: &Spans,
    (period, p): (u32, &Period),
    (stream, s): (u32, &EventStream),
    (event, e): (u32, &Event),
) -> EventRow {
    let timescale = s.timescale.unwrap_or(1);
    // Moins de 2^64 × 10^9 : loin des bornes d'un i128.
    let ns = |ticks: u64| ticks_ns(ticks, timescale).cast_signed();
    let timed = timescale != 0;
    // Différence avant la division : un seul arrondi, à la nanoseconde.
    let offset = s.presentation_time_offset;
    let rel = timed.then(|| match e.presentation_time.checked_sub(offset) {
        Some(ticks) => ns(ticks),
        None => -ns(offset - e.presentation_time),
    });
    let time_s = rel.map(|r| secs(i128::from(p.resolved_start.0) + r));
    let inside =
        rel.is_some_and(|r| r >= 0 && p.resolved_duration.is_none_or(|d| r < i128::from(d.0)));
    let segment = time_s.filter(|_| inside).and_then(|t| spans.at(period, t));
    EventRow {
        seq: 0,
        kind: EventKind::DashEvent,
        source: EventSource::DashEvent {
            period,
            stream,
            event,
            line: e.pos.line,
        },
        segment,
        pts: None,
        time_s,
        duration_s: e.duration.filter(|_| timed).map(|d| secs(ns(d))),
        scheme: s.scheme.as_deref().map(bounded_text),
        value: s.value.as_deref().map(bounded_text),
        id: e.id.as_deref().map(bounded_text),
        payload: e.data[..e.data.len().min(MAX_EVENT_PAYLOAD)].to_vec(),
        payload_len: u32::try_from(e.data.len()).unwrap_or(u32::MAX),
        placed: segment.is_some(),
        timescale: Some(timescale),
        unit: None,
    }
}

/// Flux d'événements d'une Period de la chaîne analysée.
struct Flows {
    rep: RepRef,
    /// Schéma des `InbandEventStream` de l'`AdaptationSet` et de la Representation : 1re
    /// déclaration, et si un `emsg` de ce schéma a été lu.
    declared: HashMap<String, (Pos, bool)>,
}

/// `emsg` d'un schéma non déclaré dans une Period.
struct Undeclared {
    /// Position du 1er, et son segment.
    offset: u64,
    segment: u32,
    count: u64,
}

/// Cohérence `InbandEventStream`/`emsg` d'une Representation fMP4, au fil de sa passe (voir le
/// module).
pub(crate) struct InbandCheck {
    manifest: Arc<OttManifest>,
    table: Arc<SegmentTable>,
    periods: BTreeMap<u32, Flows>,
    undeclared: HashMap<(u32, String), Undeclared>,
    /// Empreintes des (Period, schéma) au-delà de [`MAX_FINDINGS_PER_MESSAGE`].
    omitted: HashSet<u64>,
}

impl InbandCheck {
    /// `None` hors d'une Representation d'un MPD.
    pub(crate) fn new(ott: &OttMedia) -> Option<InbandCheck> {
        let m = ott.manifest.dash()?;
        let Some(VariantRef::Variant(n)) = ott.variant else {
            return None;
        };
        let start = *m.variant_reps.get(n as usize)?;
        let mut periods = BTreeMap::new();
        for (rep, _) in representation_chain(m, start).0 {
            let mut declared = HashMap::new();
            let of_rep = &m.rep(rep).inband_event_streams;
            for d in m.set(rep).inband_event_streams.iter().chain(of_rep) {
                if !declared.contains_key(&d.scheme) {
                    declared.insert(d.scheme.clone(), (d.pos.clone(), false));
                }
            }
            periods.insert(rep.period, Flows { rep, declared });
        }
        Some(InbandCheck {
            table: Arc::clone(ott.table.as_ref()?),
            manifest: Arc::clone(&ott.manifest),
            periods,
            undeclared: HashMap::new(),
            omitted: HashSet::new(),
        })
    }

    /// Compte `e`. Une version inconnue ou un schéma illisible ne se comparent à rien.
    pub(crate) fn see(&mut self, e: &Emsg) {
        if e.version > 1 || e.scheme.is_empty() {
            return;
        }
        let Some(segment) = self.table.locate(e.offset) else {
            return;
        };
        let Some(period) = self.table.fixed(segment).dash.map(|d| d.period) else {
            return;
        };
        let Some(flows) = self.periods.get_mut(&period) else {
            return;
        };
        if let Some((_, seen)) = flows.declared.get_mut(&e.scheme) {
            *seen = true;
            return;
        }
        let key = (period, bounded_text(&e.scheme));
        if let Some(u) = self.undeclared.get_mut(&key) {
            u.count += 1;
        } else if self.undeclared.len() < MAX_FINDINGS_PER_MESSAGE {
            let first = Undeclared {
                offset: e.offset,
                segment,
                count: 1,
            };
            self.undeclared.insert(key, first);
        } else if self.omitted.len() < MAX_OMITTED {
            let mut h = DefaultHasher::new();
            key.hash(&mut h);
            self.omitted.insert(h.finish());
        }
    }

    /// Messages de la passe ; `complete` : elle est allée au bout. Un flux déclaré n'est dit sans
    /// `emsg` que si chaque segment de sa Period a été lu.
    pub(crate) fn finish(self, complete: bool) -> Vec<Message> {
        let Some(m) = self.manifest.dash() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut found: Vec<_> = self.undeclared.into_iter().collect();
        found.sort_by_key(|(_, u)| u.offset);
        for ((period, scheme), u) in found {
            let Some(flows) = self.periods.get(&period) else {
                continue;
            };
            let f = Finding {
                pos: m.set(flows.rep).pos.clone(),
                def: &DASH_EMSG_UNDECLARED,
                severity: Severity::Warning,
                sub_family: sub::EVENTS,
                params: vec![("scheme", shown(&scheme)), ("count", Param::UInt(u.count))],
            };
            out.push(
                situate(m, flows.rep, &f)
                    .param("segment", Param::UInt(u64::from(u.segment)))
                    .at(u.offset),
            );
        }
        capped(m, &mut out, DASH_EMSG_UNDECLARED.id, self.omitted.len());
        if !complete {
            return out;
        }
        let unread: HashSet<u32> = (0..self.table.len())
            .map(|k| self.table.row(k))
            .filter(|r| !matches!(r.state, SegmentState::Read | SegmentState::Cached))
            .filter_map(|r| r.dash.map(|d| d.period))
            .collect();
        let with_segments: HashSet<u32> = (0..self.table.len())
            .filter_map(|k| self.table.fixed(k).dash.map(|d| d.period))
            .collect();
        let mut unused: Vec<_> = self
            .periods
            .iter()
            .filter(|(p, _)| with_segments.contains(p) && !unread.contains(p))
            .flat_map(|(_, f)| {
                let silent = f.declared.iter().filter(|(_, (_, seen))| !seen);
                silent.map(move |(scheme, (pos, _))| (f.rep, pos, scheme))
            })
            .collect();
        unused.sort_by_key(|(r, pos, _)| (r.period, pos.line));
        let omitted = unused.len().saturating_sub(MAX_FINDINGS_PER_MESSAGE);
        for (rep, pos, scheme) in unused.into_iter().take(MAX_FINDINGS_PER_MESSAGE) {
            let f = Finding {
                pos: pos.clone(),
                def: &DASH_INBAND_UNUSED,
                severity: Severity::Info,
                sub_family: sub::EVENTS,
                params: vec![("scheme", shown(scheme))],
            };
            out.push(situate(m, rep, &f));
        }
        capped(m, &mut out, DASH_INBAND_UNUSED.id, omitted);
        out
    }
}

/// Schéma cité dans un message, au plus [`MAX_PARAM_CHARS`] caractères.
fn shown(scheme: &str) -> Param {
    Param::Text(scheme.chars().take(MAX_PARAM_CHARS).collect())
}

/// `dash-findings-capped` pour `omitted` messages `id` non gardés.
fn capped(m: &DashModel, out: &mut Vec<Message>, id: &str, omitted: usize) {
    if omitted > 0 {
        let f = Finding {
            pos: m.mpd.pos.clone(),
            def: &DASH_FINDINGS_CAPPED,
            severity: Severity::Info,
            sub_family: sub::EVENTS,
            params: vec![
                ("message", Param::Text(id.to_owned())),
                ("omitted", Param::UInt(omitted as u64)),
            ],
        };
        out.push(f.to_message());
    }
}
