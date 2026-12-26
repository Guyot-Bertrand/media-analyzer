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
//!   seulement : les `emsg` d'une Representation TS (PID 0x0004) ne sont pas lus, ce que dit
//!   [`inband_not_checked`] quand un flux y est déclaré.
//! - **Image** ([`dash_event_frame`]) : celle affichée à l'instant de l'`Event`, cherchée dans le
//!   temps du média de sa Period (`@presentationTimeOffset` de la Representation ajouté).
//! - **Bornes** (entrée hostile) : [`MAX_MANIFEST_EVENTS`] `Event` (`dash-events-capped`), textes et
//!   données coupés avant la copie ; [`MAX_FINDINGS_PER_MESSAGE`] schémas non déclarés gardés, les
//!   suivants comptés (`dash-findings-capped`) par une empreinte de 64 bits, au plus
//!   [`MAX_OMITTED`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use ma_bmff::Emsg;
use ma_core::{Message, Param, Severity};
use ma_dash::messages::{
    DASH_EMSG_UNDECLARED, DASH_FINDINGS_CAPPED, DASH_INBAND_NOT_CHECKED, DASH_INBAND_UNUSED,
};
use ma_dash::{
    Event, EventStream, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_PARAM_CHARS, Period, Pos, RepRef,
    sub,
};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD, StoreError};

use super::variant::{representation_chain, ticks_ns};
use super::{DashModel, situate};
use crate::bmff::bounded_text;
use crate::messages::DASH_EVENTS_CAPPED;
use crate::ott::events::MAX_MANIFEST_EVENTS;
use crate::ott::table::SegmentState;
use crate::ott::{OttManifest, OttMedia, SegmentTable, VariantRef};
use crate::registry::{FormatKind, MediaFile};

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

/// Événements du MPD `m` placés sur `table`, celle de la chaîne de `start`, et le message de borne
/// s'il y a lieu. La borne est appliquée avant toute copie.
pub(super) fn mpd_events(
    m: &DashModel,
    start: RepRef,
    table: &SegmentTable,
) -> (Vec<EventRow>, Option<Message>) {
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
    // `presentationTimeOffset` et `timescale` de la Representation suivie, des seules Period qui
    // ont un événement.
    let with_events: HashSet<u32> = kept.iter().map(|((p, _), _, _)| *p).collect();
    let mut sg = m.segmenter();
    let offsets: HashMap<u32, (u64, u64)> = representation_chain(m, start)
        .0
        .into_iter()
        .filter(|(r, _)| with_events.contains(&r.period))
        .filter_map(|(r, _)| {
            Some((
                r.period,
                m.segments_in(&mut sg, r).ok()?.presentation_offset(),
            ))
        })
        .collect();
    let rows = kept
        .into_iter()
        .map(|(p, s, e)| {
            let mut out = row(&spans, p, s, e);
            let offset = offsets.get(&p.0).copied();
            out.pts = offset.and_then(|o| media_time(s.1, e.1, o));
            out
        })
        .collect();
    (rows, capped)
}

/// Décalage (s) du temps du média à la présentation, par Period de la chaîne analysée : début de la
/// Period moins `presentationTimeOffset`. `None` : pas une Representation d'un MPD.
#[must_use]
pub fn presentation_shifts(media: &dyn MediaFile) -> Option<HashMap<u32, f64>> {
    let ott = media.ott()?;
    let m = ott.manifest.dash()?;
    let start = match ott.variant? {
        VariantRef::Variant(n) => *m.variant_reps.get(n as usize)?,
        VariantRef::Rendition(n) => *m.rendition_reps.get(n as usize)?,
    };
    let mut sg = m.segmenter();
    let chain = representation_chain(m, start).0;
    let shifts = chain.into_iter().filter_map(|(r, _)| {
        let (offset, timescale) = m.segments_in(&mut sg, r).ok()?.presentation_offset();
        let begin = i128::from(m.mpd.periods.get(r.period as usize)?.resolved_start.0);
        // `offset` < 2^64 : loin des bornes d'un i128.
        let origin = i128::from(offset) * 1_000_000_000 / i128::from(timescale.max(1));
        Some((r.period, secs(begin - origin)))
    });
    Some(shifts.collect())
}

/// Instant de `e` dans le temps du média de la Representation, dont le `presentationTimeOffset` est
/// `offset / timescale` : 90 kHz, arrondi au-dessus (celui d'une image au plus égal à l'instant exact
/// l'est encore après arrondi). `None` sans instant ou hors des bornes.
fn media_time(s: &EventStream, e: &Event, (offset, timescale): (u64, u64)) -> Option<i64> {
    let ts = i128::from(s.timescale.unwrap_or(1));
    let rep = i128::from(timescale);
    let ticks = i128::from(e.presentation_time) - i128::from(s.presentation_time_offset);
    let of = |a: i128, b: i128| a.checked_mul(90_000)?.checked_mul(b);
    let num = of(ticks, rep)?.checked_add(of(i128::from(offset), ts)?)?;
    let den = ts.checked_mul(rep).filter(|d| *d > 0)?;
    let up = i128::from(num.rem_euclid(den) != 0);
    i64::try_from(num.div_euclid(den) + up).ok()
}

/// Image et sa place : Period et écart à l'instant cherché (90 kHz), segment, `decode_idx`.
struct Placed {
    key: (u32, i64),
    segment: u32,
    decode_idx: u32,
}

/// Image de `video` affichée à l'instant de l'`Event` `e` d'un MPD : la dernière de sa Period dont
/// le début est au plus égal à cet instant ; son `decode_idx`. `None` : événement non placé, segment
/// absent, image ni dans le segment de l'événement ni dans celui qui le précède, ou image pas encore
/// indexée (la dernière publiée n'est sûre qu'une fois l'index fini).
///
/// Recherche par dichotomie sur les rangs de présentation : ils suivent l'ordre des Period, puis
/// des instants.
///
/// # Errors
/// Celles de la lecture du détail en base (`Discarded`, `Sqlite`…).
pub fn dash_event_frame(
    media: &dyn MediaFile,
    video: u32,
    e: &EventRow,
) -> Result<Option<u32>, StoreError> {
    let EventSource::DashEvent { period, .. } = e.source else {
        return Ok(None);
    };
    let (Some(target), Some(segment)) = (e.pts, e.segment.filter(|_| e.placed)) else {
        return Ok(None);
    };
    let table = media.ott().and_then(|o| o.table.as_ref());
    let (Some(table), Some(src)) = (table, media.index_source(video)) else {
        return Ok(None);
    };
    if segment >= table.len() || matches!(table.row(segment).state, SegmentState::Missing { .. }) {
        return Ok(None);
    }
    let bmff = matches!(media.format(), FormatKind::Bmff(_));
    // Image de rang de présentation `p`.
    let at = |p: u32| -> Result<Option<Placed>, StoreError> {
        let Some(d) = src.decode_idx_of(p) else {
            return Ok(None);
        };
        let Some(f) = media.frame_info(video, d)? else {
            return Ok(None);
        };
        // Liste d'édition comprise (MP4) ; PTS du flux, sur 33 bits (TS).
        let from_target = if bmff {
            Some(f.entry.pts.saturating_sub(target))
        } else {
            f.pts.map(|t| {
                let d = (i128::from(t) - i128::from(target)).rem_euclid(1 << 33);
                let d = if d >= 1 << 32 { d - (1 << 33) } else { d };
                i64::try_from(d).unwrap_or(0)
            })
        };
        let place = table.locate(f.offset);
        let of = place.and_then(|k| Some((table.fixed(k).dash?.period, k)));
        Ok(of.zip(from_target).map(|((period, segment), t)| Placed {
            key: (period, t),
            segment,
            decode_idx: d,
        }))
    };
    // Fin lue avant le nombre d'images : complet, le nombre l'est aussi.
    let complete = media.progress().complete;
    let len = src.len();
    let (mut lo, mut hi) = (0u32, len);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if at(mid)?.is_some_and(|f| f.key <= (period, 0)) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    // L'image suivante doit être connue, ou l'index fini : publiée mais pas encore en base, elle
    // arrête la recherche trop tôt.
    let settled = if lo == len {
        complete
    } else {
        at(lo)?.is_some()
    };
    if !settled {
        return Ok(None);
    }
    let Some(p) = lo.checked_sub(1) else {
        return Ok(None);
    };
    Ok(at(p)?
        .filter(|f| {
            // Segment de l'événement, ou le précédent si sa 1re image commence après l'instant. Plus
            // loin, un segment manque entre les deux ou le média est mal calé sur le MPD.
            let near = f.segment == segment || f.segment.checked_add(1) == Some(segment);
            f.key.0 == period && near
        })
        .map(|f| f.decode_idx))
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

/// `dash-inband-not-checked` pour une Representation TS dont la chaîne déclare un
/// `InbandEventStream`, situé à la 1re déclaration.
pub(super) fn inband_not_checked(m: &DashModel, start: RepRef) -> Option<Message> {
    let chain = representation_chain(m, start).0;
    let (_, d) = chain.iter().find_map(|(r, _)| {
        let of_rep = &m.rep(*r).inband_event_streams;
        let first = m.set(*r).inband_event_streams.iter().chain(of_rep).next()?;
        Some((r, first))
    })?;
    let f = Finding {
        pos: d.pos.clone(),
        def: &DASH_INBAND_NOT_CHECKED,
        severity: Severity::Info,
        sub_family: sub::EVENTS,
        params: Vec::new(),
    };
    Some(situate(m, start, &f))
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
            let all = m.set(rep).inband_event_streams.iter().chain(of_rep);
            // Sans schéma, rien à comparer : `dash-missing-attribute` l'a dit.
            for d in all.filter(|d| !d.scheme.trim().is_empty()) {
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
