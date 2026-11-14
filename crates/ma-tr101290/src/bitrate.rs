//! Débits par PID (spec M3 §3.4) : un compteur pur ([`BitrateMeter`]) et son observateur de passe
//! ([`BitrateObserver`]), qui écrit en base sous l'identifiant de son analyse.
//!
//! - **Paquets comptés** : chaque créneau analysé selon l'hystérésis de synchronisation de
//!   l'analyseur TR (même machine, `sync.rs`) — `Packet`, `BadAdaptation`, et `BadSync` tant que
//!   la synchro tient ; le créneau de la perte (1.1) et les suivants ne le sont pas, jusqu'au 5e
//!   créneau correct. Le PID nul est compté (part du bourrage).
//! - **Tranches** : `arrivée / SLICE_TICKS` (100 ms d'arrivée). Un paquet sans arrivée entre dans
//!   les totaux, pas dans les tranches. Une seule tranche ouverte par PID ; elle est close quand
//!   un paquet du PID arrive dans une autre tranche, ou au relevé quand l'arrivée courante l'a
//!   dépassée. Les tranches closes partent en base à chaque lot.
//! - **Positions** : premier paquet (offset, numéro) de chaque tranche non vide, pour la série du
//!   graphe.
//! - **Base de temps** ([`BrTiming`], C6 du pre-flight M3) : premier et dernier paquet compté qui
//!   ont une arrivée, `ticks` = écart de leurs arrivées. Le débit moyen du multiplex en découle
//!   (ramené à 188 octets par paquet, C27), puis celui de chaque PID par sa part en paquets.
//!   Rien n'est tiré des valeurs de PCR : elles sont faussées par les sauts et par un changement
//!   de PID de référence de l'horloge.
//!
//! État borné quelle que soit la durée : tableaux de 8 192 PID, une tranche ouverte par PID ; ce
//! qui attend le prochain lot (tranches closes, positions, totaux modifiés) est proportionnel au
//! travail fait depuis le précédent. Le coût d'un relevé suit les PID actifs et les lignes
//! produites, pas l'historique.

use std::sync::Arc;

use ma_store::{
    BrBatch, BrSlicePos, BrSliceRow, BrTiming, RunId, RunKind, RunReporter, RunStatus, SLICE_TICKS,
    Store, StoreError,
};
use ma_ts::{PacketFormat, PacketObserver, ScanEvent, TsIndex, parse_header};

use crate::continuity::PIDS;
use crate::sync::SyncState;

const SYNC: u8 = 0x47;

/// Compteur de débits d'un flux (voir la documentation du module).
pub struct BitrateMeter {
    sync: SyncState,
    packet_size: u16,
    /// Paquets par PID, avec ou sans arrivée.
    totals: Vec<u64>,
    /// PID dont le total a changé depuis le dernier relevé (`changed` : marque par PID).
    changed: Vec<bool>,
    dirty: Vec<u16>,
    /// Tranche ouverte de chaque PID : (tranche, paquets).
    open: Vec<Option<(i64, u32)>>,
    /// PID qui ont une tranche ouverte.
    active: Vec<u16>,
    /// Tranches closes depuis le dernier relevé.
    closed: Vec<BrSliceRow>,
    /// Premiers paquets des tranches entamées depuis le dernier relevé.
    positions: Vec<BrSlicePos>,
    /// Tranche de la dernière position relevée.
    last_slice: Option<i64>,
    /// Premier et dernier paquet compté avec arrivée : (offset, arrivée).
    first: Option<(u64, i64)>,
    last: Option<(u64, i64)>,
    timing_changed: bool,
}

impl std::fmt::Debug for BitrateMeter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BitrateMeter")
            .field("packet_size", &self.packet_size)
            .field("active", &self.active.len())
            .field("first", &self.first)
            .field("last", &self.last)
            .finish_non_exhaustive()
    }
}

impl BitrateMeter {
    /// Compteur d'un flux au format `format` (taille de paquet de la base de temps, C27).
    #[must_use]
    pub fn new(format: PacketFormat) -> BitrateMeter {
        BitrateMeter {
            sync: SyncState::new(),
            packet_size: u16::try_from(format.size()).unwrap_or(u16::MAX),
            totals: vec![0; PIDS],
            changed: vec![false; PIDS],
            dirty: Vec::new(),
            open: vec![None; PIDS],
            active: Vec::new(),
            closed: Vec::new(),
            positions: Vec::new(),
            last_slice: None,
            first: None,
            last: None,
            timing_changed: false,
        }
    }

    /// Un événement du scanner, avec l'instant d'arrivée de son créneau (ticks de 27 MHz).
    pub fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        let (ok, pid, offset, index) = match ev {
            ScanEvent::Packet(p) => (true, p.packet.header.pid, p.offset, p.index),
            ScanEvent::BadSync { offset, index, raw } => {
                (raw[0] == SYNC, parse_header(raw).pid, *offset, *index)
            }
            ScanEvent::BadAdaptation {
                offset,
                index,
                header,
            } => (true, header.pid, *offset, *index),
            ScanEvent::Resync { .. } => {
                self.sync.resync();
                return;
            }
        };
        if self.sync.slot(ok).analyzed {
            self.count(pid, offset, index, arrival);
        }
    }

    fn count(&mut self, pid: u16, offset: u64, index: u64, arrival: Option<i64>) {
        let pid = pid & 0x1FFF;
        let i = usize::from(pid);
        self.totals[i] = self.totals[i].saturating_add(1);
        if !self.changed[i] {
            self.changed[i] = true;
            self.dirty.push(pid);
        }
        let Some(a) = arrival else { return };
        let slice = a.div_euclid(SLICE_TICKS);
        match self.open[i] {
            Some((s, n)) if s == slice => self.open[i] = Some((s, n.saturating_add(1))),
            Some((s, n)) => {
                self.closed.push(BrSliceRow {
                    pid,
                    slice: s,
                    packets: n,
                });
                self.open[i] = Some((slice, 1));
            }
            None => {
                self.open[i] = Some((slice, 1));
                self.active.push(pid);
            }
        }
        if self.last_slice != Some(slice) {
            self.last_slice = Some(slice);
            self.positions.push(BrSlicePos {
                slice,
                offset,
                packet: index,
            });
        }
        if self.first.is_none() {
            self.first = Some((offset, a));
        }
        self.last = Some((offset, a));
        self.timing_changed = true;
    }

    /// Lot de ce qui a changé depuis le relevé précédent : tranches closes avant l'arrivée
    /// `closed_before` (toutes si `None`, en fin de flux), positions, totaux modifiés, et la base
    /// de temps si elle a bougé (absente tant que le dernier paquet n'est pas après le premier).
    pub fn take_batch(&mut self, closed_before: Option<i64>) -> BrBatch {
        let limit = closed_before.map(|a| a.div_euclid(SLICE_TICKS));
        let (open, closed) = (&mut self.open, &mut self.closed);
        self.active.retain(|&pid| {
            let i = usize::from(pid);
            match open[i] {
                Some((s, n)) if limit.is_none_or(|l| s < l) => {
                    closed.push(BrSliceRow {
                        pid,
                        slice: s,
                        packets: n,
                    });
                    open[i] = None;
                    false
                }
                Some(_) => true,
                None => false,
            }
        });
        let totals = self
            .dirty
            .drain(..)
            .map(|pid| {
                let i = usize::from(pid);
                self.changed[i] = false;
                (pid, self.totals[i])
            })
            .collect();
        let timing = match (self.timing_changed, self.first, self.last) {
            (true, Some(first), Some(last)) if last.0 > first.0 => {
                self.timing_changed = false;
                Some(BrTiming {
                    first_offset: first.0,
                    last_offset: last.0,
                    ticks: last.1.saturating_sub(first.1),
                    packet_size: self.packet_size,
                })
            }
            _ => None,
        };
        BrBatch {
            slices: std::mem::take(&mut self.closed),
            positions: std::mem::take(&mut self.positions),
            totals,
            timing,
        }
    }
}

/// Débits d'une passe, écrits en base sous l'analyse `run` (genre [`RunKind::Bitrate`]).
///
/// Comme `TrObserver` : détachement définitif dès qu'une autre analyse du genre est lancée,
/// avancement à chaque `publish`, une seule fin ; `abort` écrit le dernier lot (sauf pendant une
/// panique, où seule la fin de l'analyse est écrite).
pub struct BitrateObserver {
    /// `None` une fois l'observateur détaché ou clos.
    meter: Option<BitrateMeter>,
    reporter: RunReporter,
    /// Dernière arrivée vue.
    arrival: Option<i64>,
}

impl std::fmt::Debug for BitrateObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BitrateObserver")
            .field("reporter", &self.reporter)
            .field("meter", &self.meter)
            .finish_non_exhaustive()
    }
}

impl BitrateObserver {
    /// Observateur de l'analyse `run` (déjà lancée par [`Store::begin_run`]) d'un flux au format
    /// `format`.
    #[must_use]
    pub fn new(store: Arc<Store>, run: RunId, format: PacketFormat) -> BitrateObserver {
        BitrateObserver {
            meter: Some(BitrateMeter::new(format)),
            reporter: RunReporter::new(store, RunKind::Bitrate, run),
            arrival: None,
        }
    }

    /// Envoie le lot des tranches closes avant `closed_before` (toutes si `None`).
    fn send(&mut self, closed_before: Option<i64>) -> Result<(), StoreError> {
        let Some(meter) = self.meter.as_mut() else {
            return Ok(());
        };
        let b = meter.take_batch(closed_before);
        if b == BrBatch::default() {
            return Ok(());
        }
        self.reporter.store().put_bitrate(self.reporter.run(), b)
    }
}

impl PacketObserver for BitrateObserver {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        let Some(meter) = self.meter.as_mut() else {
            return;
        };
        meter.event(ev, arrival);
        if arrival.is_some() {
            self.arrival = arrival;
        }
    }

    fn publish(&mut self, _index: &TsIndex, done: u64) -> Result<(), StoreError> {
        if self.meter.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.meter = None;
            return Ok(());
        }
        // Sans arrivée, aucune tranche n'existe encore : rien à clore.
        self.send(Some(self.arrival.unwrap_or(i64::MIN)))?;
        self.reporter.progress(done)
    }

    fn finish(&mut self, _index: &TsIndex, end: u64) -> Result<(), StoreError> {
        if self.meter.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.meter = None;
            return Ok(());
        }
        self.send(None)?;
        self.meter = None;
        self.reporter.complete(end)
    }

    fn abort(&mut self, status: RunStatus) {
        if std::thread::panicking() {
            // Déroulement d'une panique : l'état de l'analyse seul.
            self.reporter.abort(status);
            return;
        }
        if self.meter.is_some() && self.reporter.check() {
            // Résultats partiels : toutes les tranches ouvertes partent.
            let _ = self.send(None);
        }
        self.meter = None;
        self.reporter.abort(status);
    }
}

// `PacketObserver` exige `Send`.
const _: fn() = || {
    fn send<T: Send>() {}
    send::<BitrateObserver>();
};

#[cfg(test)]
#[allow(clippy::assert_is_empty)]
mod tests {
    use ma_store::{StoreOptions, Workspace};
    use ma_ts::testutil::packet;
    use ma_ts::{PacketHeader, ScannedPacket, TS_PACKET_SIZE, parse_packet};

    use super::*;

    fn raw(pid: u16) -> [u8; TS_PACKET_SIZE] {
        packet(pid, false, 0, None, &[])
    }

    /// Paquet `index` (offset `index × 188`) de `pid`, arrivé à `arrival`.
    fn feed(m: &mut BitrateMeter, pid: u16, index: u64, arrival: Option<i64>) {
        let r = raw(pid);
        let ev = ScanEvent::Packet(ScannedPacket {
            offset: index * 188,
            index,
            packet: parse_packet(&r).unwrap(),
        });
        m.event(&ev, arrival);
    }

    fn bad_sync(m: &mut BitrateMeter, pid: u16, index: u64, byte: u8) {
        let mut r = raw(pid);
        r[0] = byte;
        m.event(
            &ScanEvent::BadSync {
                offset: index * 188,
                index,
                raw: &r,
            },
            Some(0),
        );
    }

    fn total(b: &BrBatch, pid: u16) -> Option<u64> {
        b.totals.iter().find(|t| t.0 == pid).map(|t| t.1)
    }

    #[test]
    fn packets_without_arrival_count_in_totals_only() {
        let mut m = BitrateMeter::new(PacketFormat::Ts188);
        feed(&mut m, 0x100, 0, None);
        feed(&mut m, 0x100, 1, None);
        let b = m.take_batch(None);
        assert_eq!(b.totals, vec![(0x100, 2)]);
        assert!(b.slices.is_empty() && b.positions.is_empty());
        assert_eq!(b.timing, None);
        // Rien n'a changé : lot vide.
        assert_eq!(m.take_batch(None), BrBatch::default());
    }

    #[test]
    fn slices_close_when_passed_and_keep_one_open_per_pid() {
        let mut m = BitrateMeter::new(PacketFormat::Ts188);
        let s = SLICE_TICKS;
        feed(&mut m, 0x100, 0, Some(0));
        feed(&mut m, 0x1FFF, 1, Some(10));
        feed(&mut m, 0x100, 2, Some(s - 1));
        feed(&mut m, 0x100, 3, Some(s)); // clôt (0x100, 0)
        assert_eq!(m.active.len(), 2);
        let b = m.take_batch(Some(s + 5));
        assert_eq!(
            b.slices,
            vec![
                BrSliceRow {
                    pid: 0x100,
                    slice: 0,
                    packets: 2
                },
                BrSliceRow {
                    pid: 0x1FFF,
                    slice: 0,
                    packets: 1
                }
            ]
        );
        assert_eq!(
            b.positions,
            vec![
                BrSlicePos {
                    slice: 0,
                    offset: 0,
                    packet: 0
                },
                BrSlicePos {
                    slice: 1,
                    offset: 3 * 188,
                    packet: 3
                }
            ]
        );
        assert_eq!(m.active, vec![0x100]);
        assert_eq!(
            b.timing,
            Some(BrTiming {
                first_offset: 0,
                last_offset: 3 * 188,
                ticks: s,
                packet_size: 188
            })
        );
        // La tranche courante (1) reste ouverte ; elle part en fin de flux.
        let b = m.take_batch(Some(2 * s - 1));
        assert!(b.slices.is_empty() && b.timing.is_none() && b.totals.is_empty());
        let b = m.take_batch(None);
        assert_eq!(
            b.slices,
            vec![BrSliceRow {
                pid: 0x100,
                slice: 1,
                packets: 1
            }]
        );
        assert!(m.active.is_empty());
    }

    #[test]
    fn timing_needs_a_later_packet_and_records_the_packet_size() {
        let mut m = BitrateMeter::new(PacketFormat::Rs204);
        feed(&mut m, 0x100, 0, Some(100));
        assert_eq!(m.take_batch(None).timing, None, "un seul paquet");
        feed(&mut m, 0x100, 1, Some(200));
        let t = m.take_batch(None).timing.unwrap();
        assert_eq!((t.ticks, t.packet_size), (100, 204));
    }

    #[test]
    fn negative_arrivals_use_floor_slices() {
        let mut m = BitrateMeter::new(PacketFormat::Ts188);
        feed(&mut m, 0x100, 0, Some(-1));
        let b = m.take_batch(None);
        assert_eq!(b.slices[0].slice, -1);
    }

    /// Hystérésis de l'analyseur : octets faux comptés tant que la synchro tient ; perte au 3e,
    /// plus rien jusqu'au 5e créneau correct (compté) ; une reprise hors grille perd la synchro.
    #[test]
    fn counts_follow_the_sync_hysteresis() {
        let mut m = BitrateMeter::new(PacketFormat::Ts188);
        feed(&mut m, 0x100, 0, Some(0));
        bad_sync(&mut m, 0x101, 1, 0x00); // compté (1.2)
        bad_sync(&mut m, 0x101, 2, 0x00); // compté (1.2)
        bad_sync(&mut m, 0x101, 3, 0x00); // perte (1.1) : non compté
        for k in 4..8 {
            feed(&mut m, 0x100, k, Some(0)); // 4 corrects : hors synchro
        }
        feed(&mut m, 0x100, 8, Some(0)); // 5e : synchro retrouvée, compté
        m.event(
            &ScanEvent::BadAdaptation {
                offset: 9 * 188,
                index: 9,
                header: PacketHeader {
                    pid: 0x102,
                    ..parse_header(&raw(0x102))
                },
            },
            Some(0),
        );
        m.event(
            &ScanEvent::Resync {
                lost: 10 * 188,
                resumed: 10 * 188 + 7,
                index: 10,
            },
            Some(0),
        );
        feed(&mut m, 0x100, 10, Some(0)); // hors synchro
        let b = m.take_batch(None);
        assert_eq!(total(&b, 0x100), Some(2));
        assert_eq!(total(&b, 0x101), Some(2));
        assert_eq!(total(&b, 0x102), Some(1));
        let in_slices: u32 = b.slices.iter().map(|s| s.packets).sum();
        assert_eq!(in_slices, 5);
    }

    #[test]
    fn totals_are_sent_only_when_changed() {
        let mut m = BitrateMeter::new(PacketFormat::Ts188);
        for pid in 0..=0x1FFF_u16 {
            feed(&mut m, pid, u64::from(pid), None);
        }
        assert_eq!(m.take_batch(None).totals.len(), PIDS);
        feed(&mut m, 7, 9_000, None);
        assert_eq!(m.take_batch(None).totals, vec![(7, 2)]);
    }

    fn observer() -> (BitrateObserver, Arc<Store>, RunId) {
        let store = Arc::new(Workspace::temporary().unwrap())
            .create_store(StoreOptions::default())
            .unwrap();
        let run = store.begin_run(RunKind::Bitrate, String::new(), 1).unwrap();
        let o = BitrateObserver::new(Arc::clone(&store), run, PacketFormat::Ts188);
        (o, store, run)
    }

    fn feed_obs(o: &mut BitrateObserver, pid: u16, index: u64, arrival: Option<i64>) {
        let r = raw(pid);
        let ev = ScanEvent::Packet(ScannedPacket {
            offset: index * 188,
            index,
            packet: parse_packet(&r).unwrap(),
        });
        o.event(&ev, arrival);
    }

    /// `abort` hors panique : le dernier lot est écrit, tranches ouvertes comprises.
    #[test]
    fn abort_writes_the_last_batch() {
        let (mut o, store, run) = observer();
        feed_obs(&mut o, 0x100, 0, Some(0));
        feed_obs(&mut o, 0x100, 1, Some(SLICE_TICKS));
        o.abort(RunStatus::Cancelled);
        assert!(o.meter.is_none());
        let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
        assert_eq!((info.run, info.status), (run, RunStatus::Cancelled));
        let s = store.bitrate_stats(run, 10).unwrap();
        assert_eq!(s.total_packets, 2);
        assert!(s.mux_bps.is_some());
        assert_eq!(store.bitrate_series(run, &[], 10).unwrap().len(), 2);
        // Une seule fin.
        o.abort(RunStatus::Failed);
        let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
        assert_eq!(info.status, RunStatus::Cancelled);
    }

    /// Publication : tranches closes, totaux et avancement ; une analyse remplacée détache
    /// l'observateur pour de bon (plus aucune ligne, pas même la fin).
    #[test]
    fn publish_writes_closed_slices_then_detaches_from_a_replaced_run() {
        let (mut o, store, run) = observer();
        let index = TsIndex::new(PacketFormat::Ts188, 1, Arc::clone(&store));
        feed_obs(&mut o, 0x100, 0, Some(0));
        feed_obs(&mut o, 0x100, 1, Some(SLICE_TICKS));
        o.publish(&index, 2 * 188).unwrap();
        store.flush().unwrap();
        let s = store.bitrate_stats(run, 10).unwrap();
        assert_eq!(s.total_packets, 2);
        // Tranche 0 close et écrite, tranche 1 encore ouverte.
        assert_eq!(store.bitrate_series(run, &[], 10).unwrap().len(), 2);
        assert_eq!(o.meter.as_ref().unwrap().active, vec![0x100]);
        let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
        assert_eq!(info.bytes_done, 2 * 188);
        let next = store.begin_run(RunKind::Bitrate, String::new(), 1).unwrap();
        feed_obs(&mut o, 0x100, 2, Some(2 * SLICE_TICKS));
        o.publish(&index, 3 * 188).unwrap();
        assert!(o.meter.is_none());
        feed_obs(&mut o, 0x100, 3, Some(3 * SLICE_TICKS));
        o.finish(&index, 4 * 188).unwrap();
        o.abort(RunStatus::Failed);
        store.flush().unwrap();
        let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
        assert_eq!(info.run, next);
        assert_eq!(info.status, RunStatus::Running);
        assert_eq!(store.bitrate_stats(next, 10).unwrap().total_packets, 0);
    }

    /// `abort` pendant le déroulement d'une panique : seule la fin de l'analyse est écrite.
    #[test]
    fn abort_while_panicking_only_ends_the_run() {
        struct Guard(BitrateObserver);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.abort(RunStatus::Failed);
                assert!(self.0.meter.is_some());
            }
        }
        let (mut o, store, run) = observer();
        feed_obs(&mut o, 0x100, 0, Some(0));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _g = Guard(o);
            panic!("panique voulue");
        }));
        assert!(r.is_err());
        store.flush().unwrap();
        let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
        assert_eq!((info.run, info.status), (run, RunStatus::Failed));
        assert_eq!(store.bitrate_stats(run, 10).unwrap().total_packets, 0);
    }
}
