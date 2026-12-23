//! Événements d'un MP4 (spec M8 §3.4, MP4.EVENT.01, MP4.EVENT.02) : `emsg` d'un film fragmenté
//! et `emib` des pistes d'événements (`evte`, ISO/IEC 23001-18), relevés par la passe
//! d'indexation ([`super::media`]) et écrits dans la table des événements (`EventRow`).
//!
//! # Unités et placement
//!
//! Les événements d'une image se trouvent par l'alignement (unités de piste, `PeriodPicker`) puis
//! `Store::events_at`, **jamais** par comparaison d'instants bruts : de part et d'autre d'une
//! discontinuité, les repères diffèrent.
//!
//! - **`emsg`** : chaque boîte (versions 0 et 1 ; une version inconnue n'a aucun champ lisible et
//!   n'est pas relevée, `mp4-emsg-version-unknown` la signale) devient une unité de la
//!   pseudo-piste [`EMSG_TRACK`] (`TrackKind::Data`, `UnitKind::Pes` ⇒ règle `StartsIn` ;
//!   `offset` et `size` de la boîte, `time` = instant de l'événement, `seg` = période de son
//!   fragment) et un `EventRow { kind: Emsg, source: Bytes { offset, track: EMSG_TRACK, seg } }`.
//!   Un segment de piste par période ([`TrackSegment`], comme `super::tracks`) ; aucun horizon
//!   avant la fin de l'indexation (l'instant d'un `emsg` v1 est quelconque : un `emsg` à venir
//!   peut précéder tout instant déjà lu ; les images restent `Partial` pour cette piste tant que
//!   l'indexation court), puis `(dernière période, i64::MAX, u64::MAX)`. La pseudo-piste n'est
//!   déclarée (`put_tracks`) qu'au 1er `emsg` daté.
//! - **Instant** (horloge commune, 90 kHz) : version 1 ⇒ `presentation_time / timescale` sur la
//!   ligne de temps média de la piste de référence (1re vidéo lue, sinon 1re autre piste),
//!   passé par sa liste d'édition (`Timeline::common_at` ; ISO/IEC 23009-1 §5.10.3.3 : l'instant
//!   d'un `emsg` v1 est sur la ligne de temps média de la piste) ; version 0 ⇒ plus petit
//!   instant de présentation de la piste de référence du fragment (celui de sa ligne de la liste
//!   des fragments, liste d'édition comprise) + `presentation_time_delta / timescale`. Sans
//!   instant (v0 après le dernier fragment ou d'un fragment sans échantillon de référence,
//!   `timescale` nul, aucune piste) : ni unité ni instant, `placed = false`.
//! - **`emib`** : l'échantillon est déjà une unité de sa piste (`super::tracks`) ; chaque `emib`
//!   donne un `EventRow { kind: Emib, source: Bytes { offset: échantillon, track, seg } }` à
//!   l'instant de l'échantillon + `presentation_time_delta` ; `emeb` : aucun événement.
//! - **`placed`** : vrai si l'instant tombe dans une image de la vidéo de référence de sa période
//!   (intervalle `[T, T + D)` de l'alignement). Un événement est **situé** dès que l'instant est
//!   dans `[min, max)` des PTS des échantillons de cette vidéo déjà traités dans sa période
//!   (bornes qui ne font que s'élargir : décision définitive) ; sinon il attend, et la fin de
//!   l'indexation tranche par l'index (`super::align::frame_at_time`). Au plus
//!   [`MAX_UNSETTLED`] événements attendent : au-delà, les plus anciens sont dits non placés
//!   (`mp4-events-unsettled`, avertissement, une fois ; les événements situés retenus derrière
//!   un plus ancien en attente comptent aussi). Sans vidéo, aucun n'est placé.
//! - **Ordre** : la table reçoit les événements dans leur ordre d'arrivée (ordre des octets pour
//!   les `emsg`) : un événement situé attend que tous les plus anciens le soient.
//!
//! # Bornes (entrée hostile)
//!
//! - au plus [`MAX_MP4_EVENTS`] événements par fichier (`mp4-events-capped`, une fois) ; au-delà,
//!   plus d'unité de la pseudo-piste non plus ;
//! - textes coupés à `MAX_EVENT_TEXT` octets et données à `MAX_EVENT_PAYLOAD` octets **avant**
//!   l'attente (environ 5 Kio par événement en attente) ;
//! - écriture par lots ([`Mp4Events::take`]) : unités, segments et événements partent ensemble
//!   (`Store::put_units_with_events`).

use std::collections::{BTreeMap, HashMap, HashSet};

use ma_bmff::{Emib, Emsg, EmsgTime};
use ma_core::{TimeKind, TrackHorizon, TrackKind, TrackSegment, Unit, UnitKind};
use ma_store::{EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD, MAX_EVENT_TEXT, TrackRow};

/// Pseudo-piste des emsg : `track_ID` 0 est réservé par ISO/IEC 14496-12 (jamais une vraie piste).
pub const EMSG_TRACK: u32 = 0;
/// Événements MP4 (`emsg`, `emib`) relevés au plus par fichier ; au-delà, les suivants sont
/// ignorés (`mp4-events-capped`, une fois).
pub const MAX_MP4_EVENTS: u64 = 100_000;
/// Événements au plus en attente de leur placement (voir le module).
pub(crate) const MAX_UNSETTLED: usize = 4096;
/// Octets au plus d'un échantillon d'une piste d'événements lu pour ses `emib`.
pub(crate) const MAX_EVENT_SAMPLE: u32 = 1 << 20;
/// `event_duration` inconnue.
const DURATION_UNKNOWN: u32 = u32::MAX;

/// Ce que [`Mp4Events`] demande de signaler (une fois chacun) : la passe en fait le message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventNotice {
    /// [`MAX_MP4_EVENTS`] atteint.
    Capped,
    /// [`MAX_UNSETTLED`] dépassé.
    Unsettled,
}

/// Texte coupé à `MAX_EVENT_TEXT` octets, à une frontière de caractère.
fn bounded(s: &str) -> String {
    let mut at = s.len().min(MAX_EVENT_TEXT);
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    s[..at].to_owned()
}

/// Secondes d'un instant de 90 kHz (affichage : exact jusqu'à 2^53 ticks).
#[allow(clippy::cast_precision_loss)]
fn seconds(ticks: i64) -> f64 {
    ticks as f64 / 90_000.0
}

/// Durée en secondes ; `None` inconnue (0xFFFFFFFF) ou `timescale` nul.
fn duration_s(duration: u32, timescale: u32) -> Option<f64> {
    (duration != DURATION_UNKNOWN && timescale != 0)
        .then(|| f64::from(duration) / f64::from(timescale))
}

/// Champs d'un événement.
struct Fields<'a> {
    kind: EventKind,
    offset: u64,
    track: u32,
    period: u32,
    time: Option<i64>,
    duration_s: Option<f64>,
    scheme: &'a str,
    value: &'a str,
    id: u32,
    data: &'a [u8],
    data_len: u32,
}

fn row(f: &Fields<'_>) -> EventRow {
    EventRow {
        seq: 0,
        kind: f.kind,
        source: EventSource::Bytes {
            offset: f.offset,
            track: f.track,
            seg: f.period,
        },
        segment: None,
        pts: f.time,
        time_s: f.time.map(seconds),
        duration_s: f.duration_s,
        scheme: Some(bounded(f.scheme)),
        value: Some(bounded(f.value)),
        id: Some(f.id.to_string()),
        payload: f.data[..f.data.len().min(MAX_EVENT_PAYLOAD)].to_vec(),
        payload_len: f.data_len,
        placed: false,
    }
}

/// Instant d'un `emsg` (voir le module) : `v0_base` = plus petit instant de la piste de
/// référence de son fragment (`None` hors fragment) ; `v1` = passage d'un instant absolu
/// `(presentation_time, timescale)` à l'horloge commune par la piste de référence.
pub(crate) fn emsg_time(
    e: &Emsg,
    v0_base: Option<i64>,
    v1: impl Fn(u64, u32) -> Option<i64>,
) -> Option<i64> {
    if e.timescale == 0 {
        return None;
    }
    match e.time {
        EmsgTime::Delta(d) => v0_base
            .map(|b| b.saturating_add(ma_bmff::to_90k(i128::from(d), u64::from(e.timescale)))),
        EmsgTime::Absolute(t) => v1(t, e.timescale),
    }
}

/// Lot à écrire : déclaration de la pseudo-piste (une fois), ses unités, ses segments changés,
/// son horizon final, les événements situés.
pub(crate) struct EventBatch {
    pub(crate) track: Option<TrackRow>,
    pub(crate) units: Vec<Unit>,
    pub(crate) segments: Vec<TrackSegment>,
    pub(crate) horizon: Option<(u32, TrackHorizon)>,
    pub(crate) events: Vec<EventRow>,
}

/// Événements MP4 d'une passe d'indexation (voir le module).
pub(crate) struct Mp4Events {
    /// Vidéo de référence (1re vidéo lue).
    reference: Option<u32>,
    /// Par période : `[min, max)` des PTS des échantillons traités de la vidéo de référence, et
    /// périodes dont la couverture a changé depuis le dernier [`Self::settle`].
    coverage: HashMap<u32, (i64, i64)>,
    widened: HashSet<u32>,
    /// Événements en attente par `(période, instant, rang d'arrivée)`, et leurs clés par rang
    /// d'arrivée (les plus anciens d'abord) : chaque événement n'est situé qu'une fois.
    unsettled: BTreeMap<(u32, i64, u64), EventRow>,
    arrival: BTreeMap<u64, (u32, i64)>,
    next_arrival: u64,
    /// Événements situés retenus derrière un plus ancien en attente (rang d'arrivée) : la table
    /// les reçoit dans l'ordre d'arrivée (ordre des octets, `seq` croissant).
    decided: BTreeMap<u64, EventRow>,
    /// Événements à écrire, dans l'ordre d'arrivée.
    ready: Vec<EventRow>,
    /// Événements relevés (bornés à [`MAX_MP4_EVENTS`]).
    count: u64,
    capped: bool,
    unsettled_cut: bool,
    // Pseudo-piste `EMSG_TRACK`.
    declared: bool,
    units: Vec<Unit>,
    next_seq: u64,
    /// Dernière période vue (horizon final).
    period: u32,
    /// Segment de chaque période (une période ne se rouvre jamais avec d'autres bornes), et
    /// périodes dont le segment a changé depuis la dernière écriture.
    segs: HashMap<u32, TrackSegment>,
    changed: Vec<u32>,
}

impl Mp4Events {
    pub(crate) fn new(reference: Option<u32>) -> Mp4Events {
        Mp4Events {
            reference,
            coverage: HashMap::new(),
            widened: HashSet::new(),
            unsettled: BTreeMap::new(),
            arrival: BTreeMap::new(),
            next_arrival: 0,
            decided: BTreeMap::new(),
            ready: Vec::new(),
            count: 0,
            capped: false,
            unsettled_cut: false,
            declared: false,
            units: Vec::new(),
            next_seq: 0,
            period: 0,
            segs: HashMap::new(),
            changed: Vec::new(),
        }
    }

    /// Vidéo de référence.
    pub(crate) fn reference(&self) -> Option<u32> {
        self.reference
    }

    /// Échantillon traité de la vidéo de référence : PTS `pts` dans la période `period`.
    pub(crate) fn cover(&mut self, period: u32, pts: i64) {
        let c = self.coverage.entry(period).or_insert((pts, pts));
        if pts < c.0 || pts > c.1 {
            c.0 = c.0.min(pts);
            c.1 = c.1.max(pts);
            self.widened.insert(period);
        }
    }

    /// `time` est dans la couverture de `period`.
    fn covered(&self, period: u32, time: i64) -> bool {
        self.coverage
            .get(&period)
            .is_some_and(|&(lo, hi)| time >= lo && time < hi)
    }

    /// Un événement de plus ; faux (et `Capped` la 1re fois) au-delà de [`MAX_MP4_EVENTS`].
    fn admit(&mut self, notices: &mut Vec<EventNotice>) -> bool {
        if self.count >= MAX_MP4_EVENTS {
            if !self.capped {
                self.capped = true;
                notices.push(EventNotice::Capped);
            }
            return false;
        }
        self.count += 1;
        true
    }

    /// `emsg` `e` de la période `period`, d'instant `time` ([`emsg_time`]).
    pub(crate) fn emsg(
        &mut self,
        e: &Emsg,
        period: u32,
        time: Option<i64>,
        notices: &mut Vec<EventNotice>,
    ) {
        if e.version > 1 || !self.admit(notices) {
            return;
        }
        let time = time.filter(|_| e.timescale != 0);
        let r = row(&Fields {
            kind: EventKind::Emsg,
            offset: e.offset,
            track: EMSG_TRACK,
            period,
            time,
            duration_s: duration_s(e.duration, e.timescale),
            scheme: &e.scheme,
            value: &e.value,
            id: e.id,
            data: &e.data,
            data_len: e.data_len,
        });
        if let Some(t) = time {
            self.unit(e, period, t);
        }
        self.add(r, period, time, notices);
    }

    /// `emib` `e` de l'échantillon `unit` (piste d'événements de timescale `timescale`).
    pub(crate) fn emib(
        &mut self,
        unit: &Unit,
        timescale: u32,
        e: &Emib,
        notices: &mut Vec<EventNotice>,
    ) {
        if !self.admit(notices) {
            return;
        }
        let period = unit.seg.unwrap_or(unit.seg_hint);
        let time = unit.time.filter(|_| timescale != 0).map(|t| {
            t.saturating_add(ma_bmff::to_90k(
                i128::from(e.presentation_time_delta),
                u64::from(timescale),
            ))
        });
        let r = row(&Fields {
            kind: EventKind::Emib,
            offset: unit.offset,
            track: unit.pid,
            period,
            time,
            duration_s: duration_s(e.duration, timescale),
            scheme: &e.scheme,
            value: &e.value,
            id: e.id,
            data: &e.data,
            data_len: u32::try_from(e.data.len()).unwrap_or(u32::MAX),
        });
        self.add(r, period, time, notices);
    }

    /// Unité de la pseudo-piste pour l'`emsg` `e` ; segment de sa période.
    fn unit(&mut self, e: &Emsg, period: u32, time: i64) {
        self.period = self.period.max(period);
        self.units.push(Unit {
            pid: EMSG_TRACK,
            seq: self.next_seq,
            offset: e.offset,
            size: u32::try_from(e.size).unwrap_or(u32::MAX),
            kind: UnitKind::Pes,
            time_kind: TimeKind::Pts,
            pts33: None,
            raw_time: Some(time),
            duration: None,
            time: Some(time),
            seg: Some(period),
            seg_hint: period,
            damaged: false,
        });
        self.next_seq += 1;
        let changed = match self.segs.entry(period) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(TrackSegment {
                    pid: EMSG_TRACK,
                    seg: period,
                    anchor_raw33: 0,
                    anchor: time,
                    lo: time,
                    hi: time,
                    first_offset: e.offset,
                    end_offset: None,
                });
                true
            }
            std::collections::hash_map::Entry::Occupied(mut o) => {
                let seg = o.get_mut();
                let grow = time < seg.lo || time > seg.hi;
                seg.lo = seg.lo.min(time);
                seg.hi = seg.hi.max(time);
                grow
            }
        };
        if changed && !self.changed.contains(&period) {
            self.changed.push(period);
        }
    }

    fn add(
        &mut self,
        mut r: EventRow,
        period: u32,
        time: Option<i64>,
        notices: &mut Vec<EventNotice>,
    ) {
        let k = self.next_arrival;
        self.next_arrival += 1;
        match time {
            // Sans instant : non placé, tout de suite.
            None => self.decide(k, r),
            Some(time) if self.covered(period, time) => {
                r.placed = true;
                self.decide(k, r);
            }
            Some(time) => {
                self.unsettled.insert((period, time, k), r);
                self.arrival.insert(k, (period, time));
                self.bound(notices);
            }
        }
    }

    /// L'événement d'arrivée `k` est situé : écrit dès que tous les plus anciens le sont.
    fn decide(&mut self, k: u64, r: EventRow) {
        self.decided.insert(k, r);
        let first_waiting = self.arrival.first_key_value().map_or(u64::MAX, |(k, _)| *k);
        while let Some(e) = self.decided.first_entry() {
            if *e.key() > first_waiting {
                break;
            }
            self.ready.push(e.remove());
        }
    }

    /// Au-delà de [`MAX_UNSETTLED`] événements retenus (en attente ou derrière un plus ancien en
    /// attente), les plus anciens en attente sont dits non placés.
    fn bound(&mut self, notices: &mut Vec<EventNotice>) {
        while self.unsettled.len() + self.decided.len() > MAX_UNSETTLED {
            let Some((k, (period, time))) = self.arrival.pop_first() else {
                break;
            };
            if !self.unsettled_cut {
                self.unsettled_cut = true;
                notices.push(EventNotice::Unsettled);
            }
            if let Some(r) = self.unsettled.remove(&(period, time, k)) {
                self.decide(k, r);
            }
        }
    }

    /// Situe les événements en attente que la couverture de leur période atteint désormais
    /// (chacun une fois : extraction par plage d'instants des seules périodes élargies).
    pub(crate) fn settle(&mut self) {
        for period in std::mem::take(&mut self.widened) {
            let Some(&(lo, hi)) = self.coverage.get(&period) else {
                continue;
            };
            let keys: Vec<(u32, i64, u64)> = self
                .unsettled
                .range((period, lo, 0)..(period, hi, 0))
                .map(|(k, _)| *k)
                .collect();
            for k in keys {
                if let Some(mut r) = self.unsettled.remove(&k) {
                    self.arrival.remove(&k.2);
                    r.placed = true;
                    self.decide(k.2, r);
                }
            }
        }
    }

    /// Fin de l'indexation : chaque événement en attente est placé si `placed(période, instant)`.
    pub(crate) fn finish(&mut self, mut placed: impl FnMut(u32, i64) -> bool) {
        self.settle();
        self.arrival.clear();
        while let Some(((period, time, k), mut r)) = self.unsettled.pop_first() {
            r.placed = placed(period, time);
            self.decided.insert(k, r);
        }
        self.ready
            .extend(std::mem::take(&mut self.decided).into_values());
    }

    /// Événements situés et unités à écrire (`last` : fin de l'indexation, horizon final) ;
    /// `None` s'il n'y a rien.
    pub(crate) fn take(&mut self, last: bool) -> Option<EventBatch> {
        let segments: Vec<TrackSegment> = std::mem::take(&mut self.changed)
            .into_iter()
            .filter_map(|p| self.segs.get(&p).copied())
            .collect();
        let track = (!self.declared && !self.units.is_empty()).then(|| {
            self.declared = true;
            TrackRow {
                pid: EMSG_TRACK,
                program: 0,
                stream_type: 0,
                kind: TrackKind::Data,
                unit: UnitKind::Pes,
            }
        });
        let horizon = (last && self.declared).then_some((
            EMSG_TRACK,
            TrackHorizon {
                seg: self.period,
                time: i64::MAX,
                offset: u64::MAX,
            },
        ));
        let b = EventBatch {
            track,
            units: std::mem::take(&mut self.units),
            segments,
            horizon,
            events: std::mem::take(&mut self.ready),
        };
        (b.track.is_some()
            || !b.units.is_empty()
            || !b.segments.is_empty()
            || b.horizon.is_some()
            || !b.events.is_empty())
        .then_some(b)
    }

    /// Lignes prêtes à écrire (événements situés et unités).
    pub(crate) fn pending(&self) -> usize {
        self.ready.len() + self.units.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emsg(version: u8, offset: u64, time: EmsgTime) -> Emsg {
        Emsg {
            offset,
            size: 60,
            version,
            scheme: "é".repeat(400),
            value: "v".to_owned(),
            timescale: 1000,
            time,
            duration: DURATION_UNKNOWN,
            id: 4,
            data: vec![7; 5000],
            data_len: 9000,
        }
    }

    /// Placement : situé dès que couvert, attente sinon, fin tranchée par l'index ; textes et
    /// données coupés avant l'attente ; segment par période ; horizon final.
    #[test]
    fn settle_cover_and_finish() {
        let mut ev = Mp4Events::new(Some(1));
        let mut n = Vec::new();
        let e = emsg(1, 100, EmsgTime::Absolute(0));
        ev.emsg(&e, 0, Some(1000), &mut n);
        ev.emsg(&emsg(0, 200, EmsgTime::Delta(0)), 0, None, &mut n);
        ev.emsg(&emsg(2, 300, EmsgTime::Delta(0)), 0, Some(5), &mut n);
        // Sans instant : non placé, retenu derrière le 1er (ordre d'arrivée) ; version
        // inconnue : ignorée.
        assert_eq!((ev.ready.len(), ev.decided.len()), (0, 1));
        assert_eq!(ev.unsettled.len(), 1);
        ev.cover(0, 0);
        ev.cover(0, 1000);
        ev.settle();
        // `[0, 1000)` : 1000 pas encore couvert.
        assert_eq!(ev.unsettled.len(), 1);
        ev.cover(0, 1001);
        ev.settle();
        assert!(ev.arrival.is_empty() && ev.decided.is_empty());
        let r = &ev.ready[0];
        assert!(r.placed);
        assert_eq!(r.scheme.as_ref().unwrap().len(), MAX_EVENT_TEXT);
        assert_eq!((r.payload.len(), r.payload_len), (MAX_EVENT_PAYLOAD, 9000));
        assert_eq!(
            (r.duration_s, r.pts, r.id.as_deref()),
            (None, Some(1000), Some("4"))
        );
        assert!(!ev.ready[1].placed && ev.ready[1].pts.is_none());
        // Déjà couvert : situé tout de suite.
        ev.emsg(&e, 0, Some(500), &mut n);
        assert!(ev.ready[2].placed && ev.unsettled.is_empty());
        // Autre période : son segment, placement à la fin par l'index ; un événement situé
        // derrière lui attend son tour (ordre d'arrivée).
        ev.emsg(&e, 1, Some(1000), &mut n);
        ev.emsg(&e, 0, Some(10), &mut n);
        assert_eq!((ev.ready.len(), ev.decided.len()), (3, 1));
        ev.finish(|p, t| p == 1 && t == 1000);
        assert!(ev.ready[3].placed && ev.ready[4].placed);
        assert_eq!(ev.ready[4].pts, Some(10));
        let b = ev.take(true).unwrap();
        assert_eq!(b.track.map(|t| t.pid), Some(EMSG_TRACK));
        assert_eq!(b.units.len(), 4);
        assert_eq!(b.segments.iter().map(|s| s.seg).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(b.horizon.map(|h| (h.1.seg, h.1.time)), Some((1, i64::MAX)));
        assert_eq!(b.events.len(), 5);
        assert_eq!(n, []);
        assert!(ev.take(false).is_none());
    }

    /// Bornes : attente au plus `MAX_UNSETTLED` (les plus anciens non placés, signalé une
    /// fois), événements au plus `MAX_MP4_EVENTS` (signalé une fois).
    #[test]
    fn bounds_are_reported_once() {
        let mut ev = Mp4Events::new(None);
        let mut n = Vec::new();
        let e = emsg(1, 0, EmsgTime::Absolute(0));
        for k in 0..=i64::try_from(MAX_UNSETTLED).unwrap() + 1 {
            ev.emsg(&e, 0, Some(k), &mut n);
        }
        assert_eq!(n, [EventNotice::Unsettled]);
        assert_eq!(ev.unsettled.len(), MAX_UNSETTLED);
        assert_eq!(ev.arrival.len(), MAX_UNSETTLED);
        // Les plus anciens (instants 0 et 1), non placés.
        assert_eq!(
            ev.ready.iter().map(|r| r.pts).collect::<Vec<_>>(),
            [Some(0), Some(1)]
        );
        assert!(ev.ready.iter().all(|r| !r.placed));
        ev.count = MAX_MP4_EVENTS;
        ev.emsg(&e, 0, Some(0), &mut n);
        ev.emsg(&e, 0, Some(0), &mut n);
        assert_eq!(n, [EventNotice::Unsettled, EventNotice::Capped]);
        assert_eq!(ev.unsettled.len(), MAX_UNSETTLED);
    }

    #[test]
    fn emsg_times() {
        let mut e = emsg(0, 0, EmsgTime::Delta(200));
        assert_eq!(emsg_time(&e, Some(270_000), |_, _| None), Some(288_000));
        assert_eq!(emsg_time(&e, None, |_, _| Some(1)), None);
        e.time = EmsgTime::Absolute(5);
        assert_eq!(
            emsg_time(&e, None, |t, ts| Some(t.cast_signed() * 10 + i64::from(ts))),
            Some(1050)
        );
        e.timescale = 0;
        assert_eq!(emsg_time(&e, Some(0), |_, _| Some(1)), None);
    }
}
