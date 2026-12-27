//! Événements d'un MP4 (spec M8 §3.4, MP4.EVENT.01, MP4.EVENT.02) : `emsg` d'un film fragmenté
//! et `emib` des pistes d'événements (`evte`, ISO/IEC 23001-18), relevés par la passe
//! d'indexation ([`super::media`]) et écrits dans la table des événements (`EventRow`).
//!
//! # Unités et placement
//!
//! Les événements d'une image se trouvent par l'alignement (unités de piste, `PeriodPicker`) puis
//! `Store::events_of_units`, **jamais** par comparaison d'instants bruts : de part et d'autre
//! d'une discontinuité, les repères diffèrent.
//!
//! - **Pseudo-piste** [`EMSG_TRACK`] (`TrackKind::Data`, `UnitKind::Pes` ⇒ règle `StartsIn`) :
//!   chaque événement **placé** (`emsg` comme `emib`) y a sa propre unité, à son instant
//!   (`time`), dans la période de son fragment ou de son échantillon (`seg`), aux octets de sa
//!   boîte `emsg` ou de son échantillon `emib` ; la ligne la désigne par son rang
//!   (`EventRow::unit`), car plusieurs `emib` d'un échantillon partagent ses octets. Un
//!   événement non placé n'a pas d'unité : aucune image ne le montre. Une seule règle pour la
//!   liste d'une image et la vue Événements : l'instant (`emib` : échantillon + delta, positif
//!   ou négatif). Un segment de piste par période ([`TrackSegment`]) ; aucun horizon avant la
//!   fin de l'indexation (un événement à venir peut précéder tout instant déjà lu), puis
//!   `(dernière période, i64::MAX, u64::MAX)`. La pseudo-piste n'est déclarée (`put_tracks`)
//!   qu'au 1er événement placé.
//! - **Lignes** : `EventRow { kind: Emsg, source: Bytes { offset, track: EMSG_TRACK, seg } }` ou
//!   `EventRow { kind: Emib, source: Bytes { offset: échantillon, track, seg } }` ; `timescale`
//!   de l'événement (`emsg` : le sien ; `emib` : celui de la piste) ; `emeb` : aucun événement.
//! - **Instant** (horloge commune, 90 kHz) : une seule piste de référence par fragment pour les
//!   deux versions (`super::media`) : la piste qui porte l'`emsg` (celle du fragment, vidéo
//!   d'abord) si elle a une liste d'édition, sinon la 1re vidéo (à défaut la 1re autre piste).
//!   Version 1 ⇒ `presentation_time / timescale` sur sa ligne de temps média, passé par sa liste
//!   d'édition (`Timeline::common_at` ; ISO/IEC 23009-1 §5.10.3.3) ; version 0 ⇒ plus petit
//!   instant de présentation de ses échantillons du fragment + `presentation_time_delta /
//!   timescale` (instant du fragment, et non du segment : un segment CMAF à plusieurs
//!   fragments est l'objet de la Tâche 15). Sans instant (v0 après le dernier fragment ou d'un
//!   fragment sans échantillon de la piste de référence, `timescale` nul, aucune piste) : non
//!   placé.
//! - **`placed`** : vrai si l'instant tombe dans une image de la vidéo de référence de sa période
//!   (intervalle `[T, T + D)` de l'alignement). Un événement est placé dès que l'instant est
//!   dans `[min, max)` des PTS des échantillons de cette vidéo déjà traités dans sa période
//!   (bornes qui ne font que s'élargir : décision définitive) ; il est non placé dès qu'il
//!   précède `min` et `max − 10 s` (il ne sera plus couvert) ; sinon il attend, sans retenir
//!   les autres, et la fin de l'indexation tranche par l'index (`super::align::frame_at_time`).
//!   Sans vidéo de référence, il est non placé tout de suite. Au plus [`MAX_UNSETTLED`]
//!   événements attendent : au-delà, les plus anciens sont dits non placés
//!   (`mp4-events-unsettled`, avertissement, une fois : saturation réelle seulement).
//! - **Ordre** : la table reçoit les événements à mesure qu'ils sont tranchés (`seq` croissant
//!   dans cet ordre).
//!
//! # Bornes (entrée hostile)
//!
//! - au plus [`MAX_MP4_EVENTS`] événements par fichier (`mp4-events-capped`, une fois) ; au-delà,
//!   plus d'unité de la pseudo-piste non plus, et plus aucun échantillon d'événements lu ;
//! - au plus [`MAX_EVENT_BYTES`] octets d'échantillons d'événements lus par fichier
//!   (`mp4-event-bytes-capped`, une fois) ;
//! - textes coupés à `MAX_EVENT_TEXT` octets et données à `MAX_EVENT_PAYLOAD` octets **avant**
//!   l'attente (environ 5 Kio par événement en attente) ;
//! - écriture par lots ([`Mp4Events::take`]) : unités, segments et événements partent ensemble
//!   (`Store::put_units_with_events`), dès [`MAX_BATCH_ROWS`] lignes ou [`EVENT_BATCH_BYTES`]
//!   octets ([`Mp4Events::full`]), à la cadence des publications, ou à la fin.

use std::collections::{BTreeMap, HashMap, HashSet};

use ma_bmff::{Emib, Emsg, EmsgTime};
use ma_core::{TimeKind, TrackHorizon, TrackKind, TrackSegment, Unit, UnitKind};
use ma_store::{
    EVENT_BATCH_BYTES, EventKind, EventRow, EventSource, MAX_BATCH_ROWS, MAX_EVENT_PAYLOAD,
    MAX_EVENT_TEXT, TrackRow,
};

/// Pseudo-piste des emsg : `track_ID` 0 est réservé par ISO/IEC 14496-12 (jamais une vraie piste).
pub const EMSG_TRACK: u32 = 0;
/// Événements MP4 (`emsg`, `emib`) relevés au plus par fichier ; au-delà, les suivants sont
/// ignorés (`mp4-events-capped`, une fois).
pub const MAX_MP4_EVENTS: u64 = 100_000;
/// Événements au plus en attente de leur placement (voir le module).
pub(crate) const MAX_UNSETTLED: usize = 4096;
/// Octets au plus d'un échantillon d'une piste d'événements lu pour ses `emib`.
pub(crate) const MAX_EVENT_SAMPLE: u32 = 1 << 20;
/// Octets au plus lus par fichier dans les échantillons des pistes d'événements ; au-delà, les
/// suivants ne sont pas lus (`mp4-event-bytes-capped`, une fois).
pub(crate) const MAX_EVENT_BYTES: u64 = 64 << 20;
/// Un événement qui précède de plus de 10 s le plus grand PTS traité de sa période et n'est pas
/// couvert ne le sera plus (voir [`Mp4Events::settle`]).
const LATE_WINDOW: i64 = 10 * 90_000;
/// `event_duration` inconnue.
const DURATION_UNKNOWN: u32 = u32::MAX;

/// Ce que [`Mp4Events`] demande de signaler (une fois chacun) : la passe en fait le message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EventNotice {
    /// [`MAX_MP4_EVENTS`] atteint.
    Capped,
    /// [`MAX_UNSETTLED`] dépassé.
    Unsettled,
    /// [`MAX_EVENT_BYTES`] atteint.
    BytesCapped,
}

/// Texte coupé à `MAX_EVENT_TEXT` octets, à une frontière de caractère.
pub(crate) fn bounded_text(s: &str) -> String {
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
    timescale: u32,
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
        scheme: Some(bounded_text(f.scheme)),
        value: Some(bounded_text(f.value)),
        id: Some(f.id.to_string()),
        payload: f.data[..f.data.len().min(MAX_EVENT_PAYLOAD)].to_vec(),
        payload_len: f.data_len,
        placed: false,
        timescale: Some(f.timescale),
        unit: None,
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
/// son horizon final, les événements tranchés.
pub(crate) struct EventBatch {
    pub(crate) track: Option<TrackRow>,
    pub(crate) units: Vec<Unit>,
    pub(crate) segments: Vec<TrackSegment>,
    pub(crate) horizon: Option<(u32, TrackHorizon)>,
    pub(crate) events: Vec<EventRow>,
}

/// Événement en attente de son placement, et octets de l'unité qui le portera.
struct Waiting {
    row: EventRow,
    offset: u64,
    size: u32,
}

/// Octets retenus d'une ligne prête (charge, textes, part fixe).
fn row_bytes(r: &EventRow) -> usize {
    r.payload.len()
        + r.scheme.as_ref().map_or(0, String::len)
        + r.value.as_ref().map_or(0, String::len)
        + r.id.as_ref().map_or(0, String::len)
        + 64
}

/// Bornes atteintes ([`EventNotice`]).
#[derive(Default)]
struct Cuts {
    capped: bool,
    unsettled: bool,
    bytes: bool,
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
    /// d'arrivée (les plus anciens d'abord) : chaque événement n'est tranché qu'une fois.
    unsettled: BTreeMap<(u32, i64, u64), Waiting>,
    arrival: BTreeMap<u64, (u32, i64)>,
    next_arrival: u64,
    /// Événements tranchés à écrire, et leurs octets.
    ready: Vec<EventRow>,
    ready_bytes: usize,
    /// Événements relevés (bornés à [`MAX_MP4_EVENTS`]).
    count: u64,
    /// Octets d'échantillons d'événements lus (bornés à [`MAX_EVENT_BYTES`]).
    read: u64,
    /// Bornes atteintes (signalées une fois chacune).
    cut: Cuts,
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
            ready: Vec::new(),
            ready_bytes: 0,
            count: 0,
            read: 0,
            cut: Cuts::default(),
            declared: false,
            units: Vec::new(),
            next_seq: 0,
            period: 0,
            segs: HashMap::new(),
            changed: Vec::new(),
        }
    }

    /// Événements relevés jusqu'ici (lignes comptées par la borne de l'espace de travail).
    pub(crate) fn admitted(&self) -> u64 {
        self.count
    }

    /// Vidéo de référence.
    pub(crate) fn reference(&self) -> Option<u32> {
        self.reference
    }

    /// [`MAX_MP4_EVENTS`] atteint : plus aucun événement n'est relevé (ni lu).
    pub(crate) fn capped(&self) -> bool {
        self.cut.capped
    }

    /// Lecture de `n` octets d'un échantillon d'événements ; faux (et `BytesCapped` la 1re
    /// fois) si elle dépasserait [`MAX_EVENT_BYTES`] par fichier.
    pub(crate) fn spend(&mut self, n: u64, notices: &mut Vec<EventNotice>) -> bool {
        if self.read.saturating_add(n) > MAX_EVENT_BYTES {
            if !self.cut.bytes {
                self.cut.bytes = true;
                notices.push(EventNotice::BytesCapped);
            }
            return false;
        }
        self.read += n;
        true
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
            if !self.cut.capped {
                self.cut.capped = true;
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
            timescale: e.timescale,
            duration_s: duration_s(e.duration, e.timescale),
            scheme: &e.scheme,
            value: &e.value,
            id: e.id,
            data: &e.data,
            data_len: e.data_len,
        });
        let size = u32::try_from(e.size).unwrap_or(u32::MAX);
        self.add(r, (e.offset, size), period, time, notices);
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
            timescale,
            duration_s: duration_s(e.duration, timescale),
            scheme: &e.scheme,
            value: &e.value,
            id: e.id,
            data: &e.data,
            data_len: u32::try_from(e.data.len()).unwrap_or(u32::MAX),
        });
        self.add(r, (unit.offset, unit.size), period, time, notices);
    }

    /// Événement tranché : écrit tel quel.
    fn push(&mut self, r: EventRow) {
        self.ready_bytes += row_bytes(&r);
        self.ready.push(r);
    }

    /// Événement placé à `(période, instant)` : son unité de la pseudo-piste (octets `offset`,
    /// `size`), qui le désigne ([`EventRow::unit`]), et le segment de sa période.
    fn place(&mut self, mut r: EventRow, (offset, size): (u64, u32), period: u32, time: i64) {
        self.period = self.period.max(period);
        let seq = self.next_seq;
        self.next_seq += 1;
        self.units.push(Unit {
            pid: EMSG_TRACK,
            seq,
            offset,
            size,
            kind: UnitKind::Pes,
            time_kind: TimeKind::Pts,
            pts33: None,
            raw_time: Some(time),
            samples: None,
            duration: None,
            time: Some(time),
            seg: Some(period),
            seg_hint: period,
            damaged: false,
        });
        r.placed = true;
        r.unit = Some(seq);
        self.push(r);
        let changed = match self.segs.entry(period) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(TrackSegment {
                    pid: EMSG_TRACK,
                    seg: period,
                    anchor_raw33: 0,
                    anchor: time,
                    lo: time,
                    hi: time,
                    first_offset: offset,
                    end_offset: None,
                });
                true
            }
            std::collections::hash_map::Entry::Occupied(mut o) => {
                let seg = o.get_mut();
                let grow = time < seg.lo || time > seg.hi || offset < seg.first_offset;
                seg.lo = seg.lo.min(time);
                seg.hi = seg.hi.max(time);
                seg.first_offset = seg.first_offset.min(offset);
                grow
            }
        };
        if changed && !self.changed.contains(&period) {
            self.changed.push(period);
        }
    }

    fn add(
        &mut self,
        r: EventRow,
        at: (u64, u32),
        period: u32,
        time: Option<i64>,
        notices: &mut Vec<EventNotice>,
    ) {
        match time {
            // Sans instant ou sans vidéo de référence : non placé, tout de suite.
            None => self.push(r),
            Some(_) if self.reference.is_none() => self.push(r),
            Some(time) if self.covered(period, time) => self.place(r, at, period, time),
            Some(time) => {
                let k = self.next_arrival;
                self.next_arrival += 1;
                let (offset, size) = at;
                self.unsettled.insert(
                    (period, time, k),
                    Waiting {
                        row: r,
                        offset,
                        size,
                    },
                );
                self.arrival.insert(k, (period, time));
                self.bound(notices);
            }
        }
    }

    /// Au-delà de [`MAX_UNSETTLED`] événements en attente, les plus anciens sont dits non
    /// placés (signalé une fois).
    fn bound(&mut self, notices: &mut Vec<EventNotice>) {
        while self.unsettled.len() > MAX_UNSETTLED {
            let Some((k, (period, time))) = self.arrival.pop_first() else {
                break;
            };
            if !self.cut.unsettled {
                self.cut.unsettled = true;
                notices.push(EventNotice::Unsettled);
            }
            if let Some(w) = self.unsettled.remove(&(period, time, k)) {
                self.push(w.row);
            }
        }
    }

    /// Tranche les événements en attente des périodes dont la couverture a changé (chacun une
    /// fois, extraction par plage d'instants) : placés si elle les atteint ; non placés s'ils
    /// la précèdent de plus de [`LATE_WINDOW`] (le réordonnancement n'abaisse le minimum que
    /// de quelques images).
    pub(crate) fn settle(&mut self) {
        for period in std::mem::take(&mut self.widened) {
            let Some(&(lo, hi)) = self.coverage.get(&period) else {
                continue;
            };
            let late = lo.min(hi.saturating_sub(LATE_WINDOW));
            let past: Vec<(u32, i64, u64)> = self
                .unsettled
                .range((period, i64::MIN, 0)..(period, late, 0))
                .map(|(k, _)| *k)
                .collect();
            for k in past {
                if let Some(w) = self.unsettled.remove(&k) {
                    self.arrival.remove(&k.2);
                    self.push(w.row);
                }
            }
            let keys: Vec<(u32, i64, u64)> = self
                .unsettled
                .range((period, lo, 0)..(period, hi, 0))
                .map(|(k, _)| *k)
                .collect();
            for k in keys {
                if let Some(w) = self.unsettled.remove(&k) {
                    self.arrival.remove(&k.2);
                    self.place(w.row, (w.offset, w.size), k.0, k.1);
                }
            }
        }
    }

    /// Fin de l'indexation : chaque événement en attente est placé si `placed(période, instant)`,
    /// non placé sinon.
    pub(crate) fn finish(&mut self, mut placed: impl FnMut(u32, i64) -> bool) {
        self.settle();
        self.arrival.clear();
        while let Some(((period, time, _), w)) = self.unsettled.pop_first() {
            if placed(period, time) {
                self.place(w.row, (w.offset, w.size), period, time);
            } else {
                self.push(w.row);
            }
        }
    }

    /// Événements tranchés et unités à écrire (`last` : fin de l'indexation, horizon final) ;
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
        self.ready_bytes = 0;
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

    /// Un lot plein attend : [`MAX_BATCH_ROWS`] lignes (événements et unités) ou
    /// [`EVENT_BATCH_BYTES`] octets de charge.
    pub(crate) fn full(&self) -> bool {
        self.ready.len() + self.units.len() >= MAX_BATCH_ROWS
            || self.ready_bytes >= EVENT_BATCH_BYTES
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

    /// Placement : placé dès que couvert (avec son unité), attente sinon sans retenir les
    /// autres, non placé dès qu'il ne peut plus être couvert, fin tranchée par l'index ; textes
    /// et données coupés avant l'attente ; segment par période ; horizon final.
    #[test]
    fn settle_cover_and_finish() {
        let mut ev = Mp4Events::new(Some(1));
        let mut n = Vec::new();
        let e = emsg(1, 100, EmsgTime::Absolute(0));
        ev.emsg(&e, 0, Some(1000), &mut n);
        ev.emsg(&emsg(0, 200, EmsgTime::Delta(0)), 0, None, &mut n);
        ev.emsg(&emsg(2, 300, EmsgTime::Delta(0)), 0, Some(5), &mut n);
        // Sans instant : non placé, écrit tout de suite (pas retenu derrière le 1er) ; version
        // inconnue : ignorée.
        assert_eq!(ev.ready.len(), 1);
        assert!(!ev.ready[0].placed && ev.ready[0].pts.is_none() && ev.ready[0].unit.is_none());
        assert_eq!(ev.unsettled.len(), 1);
        ev.cover(0, 0);
        ev.cover(0, 1000);
        ev.settle();
        // `[0, 1000)` : 1000 pas encore couvert.
        assert_eq!(ev.unsettled.len(), 1);
        ev.cover(0, 1001);
        ev.settle();
        assert!(ev.arrival.is_empty() && ev.unsettled.is_empty());
        let r = &ev.ready[1];
        assert!(r.placed);
        assert_eq!((r.unit, r.timescale), (Some(0), Some(1000)));
        assert_eq!(r.scheme.as_ref().unwrap().len(), MAX_EVENT_TEXT);
        assert_eq!((r.payload.len(), r.payload_len), (MAX_EVENT_PAYLOAD, 9000));
        assert_eq!(
            (r.duration_s, r.pts, r.id.as_deref()),
            (None, Some(1000), Some("4"))
        );
        assert_eq!(
            ev.units
                .iter()
                .map(|u| (u.seq, u.time, u.offset))
                .collect::<Vec<_>>(),
            [(0, Some(1000), 100)]
        );
        // Déjà couvert : placé tout de suite.
        ev.emsg(&e, 0, Some(500), &mut n);
        assert!(ev.ready[2].placed && ev.ready[2].unit == Some(1));
        // Autre période : attente jusqu'à la fin ; un événement couvert arrivé après n'attend
        // pas.
        ev.emsg(&e, 1, Some(1000), &mut n);
        ev.emsg(&e, 0, Some(10), &mut n);
        assert_eq!(ev.ready.len(), 4);
        assert_eq!(ev.ready[3].pts, Some(10));
        // Trop ancien pour être couvert un jour : non placé dès l'élargissement suivant.
        ev.emsg(&e, 0, Some(-1_000_000), &mut n);
        ev.emsg(&e, 0, Some(-5), &mut n);
        assert_eq!(ev.unsettled.len(), 3);
        ev.cover(0, 2000);
        ev.settle();
        assert_eq!(ev.unsettled.len(), 2);
        assert_eq!(ev.ready[4].pts, Some(-1_000_000));
        assert!(!ev.ready[4].placed && ev.ready[4].unit.is_none());
        ev.finish(|p, t| p == 1 && t == 1000);
        // Fin : `-5` (période 0) non placé, `1000` (période 1) placé.
        assert_eq!(ev.ready.len(), 7);
        assert_eq!((ev.ready[5].pts, ev.ready[5].placed), (Some(-5), false));
        assert_eq!((ev.ready[6].pts, ev.ready[6].unit), (Some(1000), Some(3)));
        let b = ev.take(true).unwrap();
        assert_eq!(b.track.map(|t| t.pid), Some(EMSG_TRACK));
        assert_eq!(b.units.len(), 4);
        assert_eq!(b.segments.iter().map(|s| s.seg).collect::<Vec<_>>(), [0, 1]);
        assert_eq!(b.horizon.map(|h| (h.1.seg, h.1.time)), Some((1, i64::MAX)));
        assert_eq!(b.events.len(), 7);
        assert_eq!(n, []);
        assert!(ev.take(false).is_none());
    }

    /// Sans vidéo de référence : non placé tout de suite, sans attente ni avertissement.
    #[test]
    fn without_reference_nothing_waits() {
        let mut ev = Mp4Events::new(None);
        let mut n = Vec::new();
        let e = emsg(1, 0, EmsgTime::Absolute(0));
        for k in 0..=i64::try_from(MAX_UNSETTLED).unwrap() + 1 {
            ev.emsg(&e, 0, Some(k), &mut n);
        }
        assert_eq!(n, []);
        assert!(ev.unsettled.is_empty());
        assert_eq!(ev.ready.len(), MAX_UNSETTLED + 2);
        assert!(ev.ready.iter().all(|r| !r.placed && r.unit.is_none()));
        assert_eq!(ev.units.len(), 0);
        let b = ev.take(true).unwrap();
        assert!(b.track.is_none() && b.horizon.is_none());
    }

    /// Bornes : attente au plus `MAX_UNSETTLED` (les plus anciens non placés, signalé une
    /// fois), événements au plus `MAX_MP4_EVENTS` (signalé une fois), octets lus au plus
    /// `MAX_EVENT_BYTES` (signalé une fois), lot plein par les octets.
    #[test]
    fn bounds_are_reported_once() {
        let mut ev = Mp4Events::new(Some(1));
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
        assert!(!ev.capped());
        ev.count = MAX_MP4_EVENTS;
        ev.emsg(&e, 0, Some(0), &mut n);
        ev.emsg(&e, 0, Some(0), &mut n);
        assert!(ev.capped());
        assert_eq!(n, [EventNotice::Unsettled, EventNotice::Capped]);
        assert_eq!(ev.unsettled.len(), MAX_UNSETTLED);
        assert!(ev.spend(MAX_EVENT_BYTES - 1, &mut n));
        assert!(!ev.spend(2, &mut n));
        assert!(!ev.spend(2, &mut n));
        assert!(ev.spend(1, &mut n));
        assert_eq!(
            n,
            [
                EventNotice::Unsettled,
                EventNotice::Capped,
                EventNotice::BytesCapped
            ]
        );
        // Lot plein par les octets bien avant `MAX_BATCH_ROWS` lignes.
        let mut ev = Mp4Events::new(None);
        let mut k = 0;
        while !ev.full() {
            ev.emsg(&e, 0, None, &mut n);
            k += 1;
        }
        assert!(k <= EVENT_BATCH_BYTES / MAX_EVENT_PAYLOAD + 1);
        const { assert!(EVENT_BATCH_BYTES / MAX_EVENT_PAYLOAD < MAX_BATCH_ROWS) };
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
