//! Point d'extension par paquet (spec M3 §6) : observateurs branchés dans la passe d'indexation,
//! passe d'observation seule (réanalyse), image courante d'une position (`TsIndex::frame_at`).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Message, MessageSink, VecSink};
use ma_io::testing::{MemSource, TruncatingSource};
use ma_io::{IoError, ReadAt};
use ma_store::{ReadLane, RunStatus, StoreError, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_ts::testutil::{packet, pat, pmt, psi_packets};
use ma_ts::{
    FrameLookup, IndexError, IndexOptions, PUBLISH_CHECK_PACKETS, PacketFormat, PacketObserver,
    PacketScanner, ScanEvent, TsFile, TsIndex, index, observe, probe, spawn_index_observed,
};

// ------------------------------------------------------------------ observateur d'enregistrement

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Packet,
    BadSync,
    BadAdaptation,
    Resync,
}

/// Événement vu : genre, numéro de créneau, offset, PID, arrivée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    kind: Kind,
    index: u64,
    offset: u64,
    pid: Option<u16>,
    arrival: Option<i64>,
}

fn seen(ev: &ScanEvent<'_>, arrival: Option<i64>) -> Seen {
    let (kind, index, offset, pid) = match ev {
        ScanEvent::Packet(p) => (Kind::Packet, p.index, p.offset, Some(p.packet.header.pid)),
        ScanEvent::BadSync { offset, index, .. } => (Kind::BadSync, *index, *offset, None),
        ScanEvent::BadAdaptation {
            offset,
            index,
            header,
        } => (Kind::BadAdaptation, *index, *offset, Some(header.pid)),
        ScanEvent::Resync { lost, index, .. } => (Kind::Resync, *index, *lost, None),
    };
    Seen {
        kind,
        index,
        offset,
        pid,
        arrival,
    }
}

#[derive(Debug, Default)]
struct Log {
    events: Vec<Seen>,
    publishes: Vec<(Instant, u64)>,
    /// `done` de chaque `checkpoint`.
    checkpoints: Vec<u64>,
    /// `checkpoint` (`'c'`) et `publish` (`'p'`) dans l'ordre des appels, avec leur `done`.
    calls: Vec<(char, u64)>,
    finish: Option<(Instant, u64)>,
    abort: Option<RunStatus>,
    /// Résultats de `on_publish`.
    notes: Vec<String>,
}

type Shared = Arc<Mutex<Log>>;
type EventHook = Box<dyn FnMut(&ScanEvent<'_>) + Send>;
type PublishHook = Box<dyn FnMut(&TsIndex, &mut Vec<String>) + Send>;

struct Recorder {
    log: Shared,
    on_event: Option<EventHook>,
    on_publish: Option<PublishHook>,
}

impl Recorder {
    fn new() -> (Recorder, Shared) {
        let log = Shared::default();
        (
            Recorder {
                log: Arc::clone(&log),
                on_event: None,
                on_publish: None,
            },
            log,
        )
    }
}

fn lock(log: &Shared) -> std::sync::MutexGuard<'_, Log> {
    log.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PacketObserver for Recorder {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        lock(&self.log).events.push(seen(ev, arrival));
        if let Some(h) = &mut self.on_event {
            h(ev);
        }
    }

    fn checkpoint(&mut self, _index: &TsIndex, done: u64) -> Result<(), StoreError> {
        let mut log = lock(&self.log);
        log.checkpoints.push(done);
        log.calls.push(('c', done));
        Ok(())
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        let mut notes = Vec::new();
        if let Some(h) = &mut self.on_publish {
            h(index, &mut notes);
        }
        let mut log = lock(&self.log);
        log.publishes.push((Instant::now(), done));
        log.calls.push(('p', done));
        log.notes.extend(notes);
        Ok(())
    }

    fn finish(&mut self, _index: &TsIndex, end: u64) -> Result<(), StoreError> {
        lock(&self.log).finish = Some((Instant::now(), end));
        Ok(())
    }

    fn abort(&mut self, status: RunStatus) {
        lock(&self.log).abort = Some(status);
    }
}

/// Puits partagé avec le test.
#[derive(Clone, Default)]
struct SharedSink(Arc<Mutex<VecSink>>);

impl MessageSink for SharedSink {
    fn push(&mut self, m: Message) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(m);
    }
}

impl SharedSink {
    fn messages(&self) -> Vec<Message> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .messages
            .clone()
    }
}

// ------------------------------------------------------------------ sources

/// Fichier du corpus : octets, format, offset de la 1re synchronisation.
fn load(name: &str) -> (Vec<u8>, PacketFormat, u64) {
    let path = corpus_file(name);
    let (_, format, start) = probe(&path).unwrap();
    (std::fs::read(&path).unwrap(), format, start)
}

/// `h264_720p_closed` abîmé : octets de synchro faux aux créneaux 1000 et 3000, champ
/// d'adaptation invalide au créneau 5000, 37 octets parasites avant le créneau 7000.
fn damaged() -> Vec<u8> {
    let (mut data, format, start) = load("h264_720p_closed");
    assert_eq!((format, start), (PacketFormat::Ts188, 0));
    data[1000 * 188] = 0x00;
    data[3000 * 188] = 0x00;
    let p = 5000 * 188;
    data[p + 3] |= 0x20;
    data[p + 4] = 200;
    let at = 7000 * 188;
    data.splice(at..at, [0u8; 37]);
    data
}

/// Indexation observée de `data` (en mémoire), attendue jusqu'au bout.
fn index_observed(
    src: Arc<dyn ReadAt>,
    format: PacketFormat,
    start: u64,
    opts: IndexOptions,
    observers: Vec<Box<dyn PacketObserver>>,
) -> (Arc<TsIndex>, Result<(), IndexError>, SharedSink) {
    let out = Arc::new(TsIndex::for_test(format, src.len()));
    let sink = SharedSink::default();
    let handle = spawn_index_observed(
        src,
        start,
        Arc::clone(&out),
        opts,
        Box::new(sink.clone()),
        observers,
    );
    let r = handle.join();
    (out, r, sink)
}

fn mem(data: Vec<u8>) -> Arc<dyn ReadAt> {
    Arc::new(MemSource::new(data))
}

/// Source bridée à `bytes_per_s` (attente proportionnelle à chaque lecture).
struct Throttled {
    inner: MemSource,
    bytes_per_s: u64,
}

impl ReadAt for Throttled {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let n = self.inner.read_at(offset, buf)?;
        std::thread::sleep(Duration::from_nanos(
            n as u64 * 1_000_000_000 / self.bytes_per_s,
        ));
        Ok(n)
    }
}

// ------------------------------------------------------------------ passe d'indexation

/// Chaque créneau et chaque reprise arrivent aux observateurs, dans l'ordre du fichier, tels
/// que le scanner les rend (un `Packet` par paquet rendu par `next()`).
#[test]
fn observer_sees_every_slot() {
    let data = damaged();
    let mut packets = 0;
    {
        let src = MemSource::new(data.clone());
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        while sc.next(&mut VecSink::default()).unwrap().is_some() {
            packets += 1;
        }
    }
    let (rec, log) = Recorder::new();
    let (_, r, _) = index_observed(
        mem(data),
        PacketFormat::Ts188,
        0,
        IndexOptions::default(),
        vec![Box::new(rec)],
    );
    r.unwrap();
    let log = lock(&log);
    let count = |k: Kind| log.events.iter().filter(|e| e.kind == k).count();
    assert_eq!(count(Kind::Packet), packets);
    assert_eq!(count(Kind::BadSync), 2);
    assert_eq!(count(Kind::BadAdaptation), 1);
    assert_eq!(count(Kind::Resync), 1);
    assert!(
        log.events.windows(2).all(|w| w[0].offset < w[1].offset),
        "offsets non croissants"
    );
    let bad: Vec<u64> = log
        .events
        .iter()
        .filter(|e| e.kind != Kind::Packet)
        .map(|e| e.offset)
        .collect();
    assert_eq!(bad, [1000 * 188, 3000 * 188, 5000 * 188, 7000 * 188]);
    // Le corpus porte des PCR : l'horloge d'arrivée s'établit.
    assert!(log.events.iter().any(|e| e.arrival.is_some()));
    assert!(log.finish.is_some());
    assert_eq!(log.abort, None);
}

/// Les deux passes appellent le même code : même suite d'événements (genre, créneau, offset,
/// PID, arrivée) pendant l'indexation et pendant `observe` sur l'index complet.
#[test]
fn both_passes_feed_identical_events() {
    let data = damaged();
    let src = mem(data);
    let (rec, during) = Recorder::new();
    let (index, r, _) = index_observed(
        Arc::clone(&src),
        PacketFormat::Ts188,
        0,
        IndexOptions::default(),
        vec![Box::new(rec)],
    );
    r.unwrap();
    assert!(index.progress().complete);
    let (rec, after) = Recorder::new();
    let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(rec)];
    let mut last = 0;
    observe(
        &*src,
        0,
        &index,
        &mut observers,
        &IndexOptions::default(),
        &AtomicBool::new(false),
        &mut |done| last = done,
    )
    .unwrap();
    let (during, after) = (lock(&during), lock(&after));
    assert!(!during.events.is_empty());
    assert_eq!(during.events, after.events);
    assert_eq!(after.finish.map(|f| f.1), Some(src.len()));
    assert_eq!(last, src.len());
    assert_eq!(after.abort, None);
}

/// Ce que l'indexation publie (entrées, structure, pistes, unités, PCR, messages) ne dépend pas
/// des observateurs.
#[test]
fn indexing_is_unchanged_by_observers() {
    for name in ["ts_ref", "mpts_tracks"] {
        let (data, format, start) = load(name);
        let plain = TsIndex::for_test(format, data.len() as u64);
        let mut plain_sink = VecSink::default();
        index(
            &MemSource::new(data.clone()),
            start,
            &plain,
            &IndexOptions::default(),
            &mut plain_sink,
            &AtomicBool::new(false),
        )
        .unwrap();
        let (rec, log) = Recorder::new();
        let (observed, r, sink) = index_observed(
            mem(data),
            format,
            start,
            IndexOptions::default(),
            vec![Box::new(rec)],
        );
        r.unwrap();
        assert!(!lock(&log).events.is_empty(), "{name}");
        assert_eq!(observed.structure(), plain.structure(), "{name}");
        assert_eq!(observed.videos(), plain.videos(), "{name}");
        for (pid, _) in plain.videos() {
            let n = plain.with_video(pid, ma_ts::VideoIndex::published).unwrap();
            assert_eq!(
                observed.with_video(pid, ma_ts::VideoIndex::published),
                Some(n),
                "{name}"
            );
            for d in 0..n {
                assert_eq!(
                    observed.with_video(pid, |v| v.entry(d)),
                    plain.with_video(pid, |v| v.entry(d)),
                    "{name} {pid} {d}"
                );
                assert_eq!(
                    observed.au(pid, d).unwrap(),
                    plain.au(pid, d).unwrap(),
                    "{name}"
                );
            }
            assert_eq!(observed.segments(pid), plain.segments(pid), "{name}");
        }
        let tracks = plain.tracks().unwrap();
        assert!(!tracks.is_empty(), "{name}");
        assert_eq!(observed.tracks().unwrap(), tracks, "{name}");
        for t in &tracks {
            assert_eq!(
                observed.store().units(t.pid, 0..u64::MAX).unwrap(),
                plain.store().units(t.pid, 0..u64::MAX).unwrap(),
                "{name} {}",
                t.pid
            );
        }
        for prog in plain.structure().programs {
            if let Some(pcr) = prog.pcr_pid {
                assert_eq!(
                    observed.store().pcrs(pcr, 0, u64::MAX).unwrap(),
                    plain.store().pcrs(pcr, 0, u64::MAX).unwrap()
                );
            }
        }
        assert_eq!(sink.messages(), plain_sink.messages, "{name}");
    }
}

/// Une source lente (8 Mio/s) ne retarde pas les publications : deux publications consécutives
/// (début de la passe et fin comprises) ne sont jamais à plus d'1 s d'écart.
#[test]
fn publication_reaches_observers_every_second_on_slow_source() {
    let (data, format, start) = load("hevc_720p_main10");
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        inner: MemSource::new(data),
        bytes_per_s: 8 << 20,
    });
    let (rec, log) = Recorder::new();
    let t0 = Instant::now();
    let (_, r, _) = index_observed(
        src,
        format,
        start,
        IndexOptions::default(),
        vec![Box::new(rec)],
    );
    r.unwrap();
    let log = lock(&log);
    let mut times = vec![t0];
    times.extend(log.publishes.iter().map(|p| p.0));
    times.push(log.finish.expect("fin de passe").0);
    let worst = times.windows(2).map(|w| w[1] - w[0]).max().unwrap();
    assert!(worst < Duration::from_secs(1), "{worst:?}");
}

/// Le test de publication a lieu aussi tous les `PUBLISH_CHECK_PACKETS` créneaux, pas seulement
/// à chaque bloc lu.
#[test]
fn publish_is_checked_every_publish_check_packets() {
    let (data, format, start) = load("h264_720p_closed");
    let slots = data.len() as u64 / 188;
    let (rec, log) = Recorder::new();
    let opts = IndexOptions {
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let (_, r, _) = index_observed(mem(data), format, start, opts, vec![Box::new(rec)]);
    r.unwrap();
    let n = lock(&log).publishes.len() as u64;
    assert!(n >= slots / PUBLISH_CHECK_PACKETS, "{n} publications");
}

/// Points de contrôle (`checkpoint`) : à cadence de données, au plus tous les
/// `PUBLISH_CHECK_PACKETS` créneaux, les mêmes dans les deux passes et quelle que soit l'horloge
/// des publications ; chaque publication suit un point de contrôle au même avancement.
#[test]
fn checkpoints_follow_the_data_before_each_publish() {
    let (data, format, start) = load("h264_720p_closed");
    let len = data.len() as u64;
    let src = mem(data);
    let mut seen = Vec::new();
    for publish_every in [Duration::ZERO, Duration::from_secs(3_600)] {
        let opts = IndexOptions {
            publish_every,
            ..IndexOptions::default()
        };
        let (rec, during) = Recorder::new();
        let (index, r, _) = index_observed(
            Arc::clone(&src),
            format,
            start,
            opts.clone(),
            vec![Box::new(rec)],
        );
        r.unwrap();
        let (rec, after) = Recorder::new();
        let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(rec)];
        observe(
            &*src,
            start,
            &index,
            &mut observers,
            &opts,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        for log in [lock(&during), lock(&after)] {
            let c = &log.checkpoints;
            assert!(
                c.len() as u64 >= (len - start) / 188 / PUBLISH_CHECK_PACKETS,
                "{c:?}"
            );
            assert!(c.is_sorted(), "{c:?}");
            for w in c.windows(2) {
                assert!(w[1] - w[0] <= PUBLISH_CHECK_PACKETS * 188, "{w:?}");
            }
            for (i, &(call, done)) in log.calls.iter().enumerate() {
                if call == 'p' {
                    assert_eq!(log.calls[..i].last(), Some(&('c', done)), "publication {i}");
                }
            }
            seen.push(c.clone());
        }
    }
    assert!(
        seen.windows(2).all(|w| w[0] == w[1]),
        "points de contrôle différents"
    );
}

/// Une passe d'indexation interrompue prévient les observateurs (C10) : `Failed` sur une erreur
/// de lecture, `Cancelled` sur une annulation ; jamais `finish`.
#[test]
fn indexing_error_fails_the_run() {
    let (data, format, start) = load("h264_720p_closed");
    let cut = data.len() as u64 / 2;
    let src: Arc<dyn ReadAt> = Arc::new(TruncatingSource::new(MemSource::new(data.clone()), cut));
    let (rec, log) = Recorder::new();
    let (_, r, _) = index_observed(
        src,
        format,
        start,
        IndexOptions::default(),
        vec![Box::new(rec)],
    );
    assert!(matches!(r, Err(IndexError::Io(_))), "{r:?}");
    {
        let log = lock(&log);
        assert_eq!(log.abort, Some(RunStatus::Failed));
        assert!(log.finish.is_none());
        assert!(!log.publishes.is_empty(), "préfixe publié au mieux");
    }

    // Annulation : l'observateur la demande lui-même à mi-chemin ; la source bridée (8 Mio/s,
    // blocs de 64 Kio) laisse toujours le temps au relais d'annuler avant la fin.
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        inner: MemSource::new(data),
        bytes_per_s: 8 << 20,
    });
    let out = Arc::new(TsIndex::for_test(format, src.len()));
    let (mut rec, log) = Recorder::new();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = Arc::clone(&cancel);
    rec.on_event = Some(Box::new(move |ev| {
        if let ScanEvent::Packet(p) = ev
            && p.offset >= cut
        {
            c.store(true, Ordering::Relaxed);
        }
    }));
    let handle = spawn_index_observed(
        src,
        start,
        Arc::clone(&out),
        IndexOptions {
            chunk_size: 64 << 10,
            ..IndexOptions::default()
        },
        Box::new(VecSink::default()),
        vec![Box::new(rec)],
    );
    // Relais du drapeau de l'observateur vers le handle.
    while !handle.is_finished() {
        if cancel.load(Ordering::Relaxed) {
            handle.cancel();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = handle.join();
    assert!(matches!(r, Err(IndexError::Cancelled)), "{r:?}");
    let log = lock(&log);
    assert_eq!(log.abort, Some(RunStatus::Cancelled));
    assert!(log.finish.is_none());
}

/// Observateur qui échoue à sa 1re publication ou, `at_checkpoint`, à son 1er point de contrôle.
struct Failing {
    log: Shared,
    at_checkpoint: bool,
}

impl PacketObserver for Failing {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        lock(&self.log).events.push(seen(ev, arrival));
    }

    fn checkpoint(&mut self, _: &TsIndex, done: u64) -> Result<(), StoreError> {
        lock(&self.log).checkpoints.push(done);
        if self.at_checkpoint {
            Err(StoreError::Discarded)
        } else {
            Ok(())
        }
    }

    fn publish(&mut self, _: &TsIndex, done: u64) -> Result<(), StoreError> {
        lock(&self.log).publishes.push((Instant::now(), done));
        Err(StoreError::Discarded)
    }

    fn finish(&mut self, _: &TsIndex, end: u64) -> Result<(), StoreError> {
        lock(&self.log).finish = Some((Instant::now(), end));
        Ok(())
    }

    fn abort(&mut self, status: RunStatus) {
        lock(&self.log).abort = Some(status);
    }
}

/// L'échec d'un observateur, à une publication ou à un point de contrôle, l'isole
/// (`abort(Failed)`, plus aucun appel) sans arrêter l'indexation : l'index est complet et les
/// autres observateurs vont jusqu'à `finish`.
#[test]
fn failing_observer_is_isolated() {
    for at_checkpoint in [false, true] {
        let (data, format, start) = load("h264_720p_closed");
        let failing = Shared::default();
        let (rec, log) = Recorder::new();
        let opts = IndexOptions {
            publish_every: Duration::ZERO,
            ..IndexOptions::default()
        };
        let (index, r, _) = index_observed(
            mem(data),
            format,
            start,
            opts,
            vec![
                Box::new(Failing {
                    log: Arc::clone(&failing),
                    at_checkpoint,
                }),
                Box::new(rec),
            ],
        );
        r.unwrap();
        assert!(index.progress().complete);
        let (failing, log) = (lock(&failing), lock(&log));
        assert_eq!(failing.abort, Some(RunStatus::Failed));
        assert!(failing.finish.is_none());
        // Le 1er point de contrôle précède la 1re publication.
        assert_eq!(failing.checkpoints.len(), 1, "plus rien après l'échec");
        assert_eq!(failing.publishes.len(), usize::from(!at_checkpoint));
        assert!(failing.events.len() < log.events.len());
        assert!(log.finish.is_some());
        assert_eq!(log.abort, None);
        assert!(log.publishes.len() > 1);
        assert!(log.checkpoints.len() > 1);
    }
}

/// Observateur qui panique au 100e créneau.
struct Panicking;

impl PacketObserver for Panicking {
    fn event(&mut self, ev: &ScanEvent<'_>, _: Option<i64>) {
        if let ScanEvent::Packet(p) = ev {
            assert!(p.index < 100, "panique voulue du test");
        }
    }

    fn publish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
        Ok(())
    }

    fn finish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
        Ok(())
    }

    fn abort(&mut self, _: RunStatus) {}
}

/// Panique du fil d'indexation : les observateurs encore ouverts reçoivent `abort(Failed)`.
#[test]
fn panicking_observer_fails_the_run() {
    let (data, format, start) = load("ts_ref");
    let (rec, log) = Recorder::new();
    let (_, r, _) = index_observed(
        mem(data),
        format,
        start,
        IndexOptions::default(),
        vec![Box::new(rec), Box::new(Panicking)],
    );
    assert!(
        matches!(
            r,
            Err(IndexError::Io(IoError::InvalidData(IoError::INDEX_PANIC)))
        ),
        "{r:?}"
    );
    let log = lock(&log);
    assert_eq!(log.abort, Some(RunStatus::Failed));
    assert!(log.finish.is_none());
}

// ------------------------------------------------------------------ passe d'observation seule

/// `observe` consulte l'annulation à chaque bloc et tous les `PUBLISH_CHECK_PACKETS` créneaux :
/// annulée à mi-chemin, elle rend `Cancelled` en moins de 500 ms et prévient les observateurs.
#[test]
fn observe_honours_cancel() {
    let (data, format, start) = load("h264_720p_closed");
    let half = data.len() as u64 / 2;
    let src = MemSource::new(data.clone());
    let ix = TsIndex::for_test(format, src.len());
    index(
        &src,
        start,
        &ix,
        &IndexOptions::default(),
        &mut VecSink::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let when: Arc<Mutex<Option<Instant>>> = Arc::default();
    let (mut rec, log) = Recorder::new();
    let (c, w) = (Arc::clone(&cancel), Arc::clone(&when));
    rec.on_event = Some(Box::new(move |ev| {
        if let ScanEvent::Packet(p) = ev
            && p.offset >= half
            && !c.swap(true, Ordering::Relaxed)
        {
            *w.lock().unwrap() = Some(Instant::now());
        }
    }));
    let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(rec)];
    let r = observe(
        &src,
        start,
        &ix,
        &mut observers,
        &IndexOptions::default(),
        &cancel,
        &mut |_| {},
    );
    let took = when.lock().unwrap().expect("annulation demandée").elapsed();
    assert!(matches!(r, Err(IndexError::Cancelled)), "{r:?}");
    assert!(took < Duration::from_millis(500), "{took:?}");
    let log = lock(&log);
    assert_eq!(log.abort, Some(RunStatus::Cancelled));
    assert!(log.finish.is_none());
    // Annulation vue au plus `PUBLISH_CHECK_PACKETS` créneaux après la demande.
    let last = log.events.last().unwrap().offset;
    assert!(
        last <= half + (PUBLISH_CHECK_PACKETS + 2) * 188,
        "{last} pour une annulation à {half}"
    );
}

/// `observe` exige un index complet.
#[test]
fn observe_refuses_an_incomplete_index() {
    let (data, format, start) = load("h264_720p_closed");
    let src = MemSource::new(data);
    let index = TsIndex::for_test(format, src.len());
    let (rec, log) = Recorder::new();
    let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(rec)];
    let r = observe(
        &src,
        start,
        &index,
        &mut observers,
        &IndexOptions::default(),
        &AtomicBool::new(false),
        &mut |_| {},
    );
    assert!(
        matches!(r, Err(IndexError::Io(IoError::InvalidData(_)))),
        "{r:?}"
    );
    assert_eq!(lock(&log).abort, Some(RunStatus::Failed));
}

// ------------------------------------------------------------------ image courante

/// Offsets de début (paquet) des images publiées de `pid`, en ordre de décodage.
fn starts(index: &TsIndex, pid: u16) -> Vec<u64> {
    let n = index.with_video(pid, ma_ts::VideoIndex::published).unwrap();
    (0..n)
        .map(|d| index.au(pid, d).unwrap().unwrap().start.packet_offset)
        .collect()
}

/// Dernière image dont le début est ≤ `offset` (règle de `frame_at`, par force brute).
fn expected(starts: &[u64], offset: u64) -> FrameLookup {
    match starts.partition_point(|&s| s <= offset) {
        0 => FrameLookup::BeforeFirst,
        k => FrameLookup::Frame(k as u32 - 1),
    }
}

/// Image courante = dernière image dont le paquet de début est ≤ offset, avec ou sans curseur
/// utile (parcours croissant, puis ordre aléatoire à graine fixe). Deux AU qui commencent dans le
/// même paquet (C20) : la position de ce paquet mène à la dernière des deux.
#[test]
fn frame_at_is_the_last_started_frame() {
    let (data, format, start) = load("h264_720p_closed");
    let src = MemSource::new(data);
    let ix = TsIndex::for_test(format, src.len());
    index(
        &src,
        start,
        &ix,
        &IndexOptions::default(),
        &mut VecSink::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(ix.structure().programs[0].number, 1);
    let pid = ix.reference_video(1).unwrap();
    let s = starts(&ix, pid);
    assert!(s.windows(2).all(|w| w[0] <= w[1]));
    let mut probes = Vec::new();
    let mut unique = 0;
    for (k, &at) in s.iter().enumerate() {
        let shares = s.get(k + 1) == Some(&at);
        if !shares {
            unique += 1;
            assert_eq!(
                ix.frame_at(ReadLane::Query, 1, at, true).unwrap(),
                FrameLookup::Frame(k as u32)
            );
        }
        let before = if k == 0 || s[k - 1] < at {
            k.checked_sub(1)
                .map_or(FrameLookup::BeforeFirst, |p| FrameLookup::Frame(p as u32))
        } else {
            expected(&s, at - 1)
        };
        if at > 0 {
            assert_eq!(
                ix.frame_at(ReadLane::Query, 1, at - 1, true).unwrap(),
                before,
                "{k}"
            );
        }
        probes.extend([at, at.saturating_sub(1), at + 100]);
    }
    assert!(unique > s.len() / 2);
    // Ordre aléatoire (graine fixe) : le curseur ne sert presque jamais.
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in (1..probes.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        probes.swap(i, (x % (i as u64 + 1)) as usize);
    }
    for &o in &probes {
        assert_eq!(
            ix.frame_at(ReadLane::Query, 1, o, true).unwrap(),
            expected(&s, o),
            "{o}"
        );
    }
    assert_eq!(
        ix.frame_at(ReadLane::Query, 1, u64::MAX, true).unwrap(),
        FrameLookup::Frame(s.len() as u32 - 1)
    );
}

/// Pendant l'indexation, `Pending` au-delà de la dernière image publiée ; `Frame` une fois tout
/// publié. Déterministe : contrôlé depuis chaque `publish` d'un observateur, la publication étant
/// testée tous les `PUBLISH_CHECK_PACKETS` créneaux (`publish_every` nul).
#[test]
fn frame_at_is_pending_until_published() {
    let (data, format, start) = load("h264_720p_closed");
    let (mut rec, log) = Recorder::new();
    rec.on_publish = Some(Box::new(move |index, notes| {
        let Some(pid) = index.reference_video(1) else {
            return;
        };
        let s = starts(index, pid);
        let Some(&last) = s.last() else {
            return;
        };
        let lookup = |o| index.frame_at(ReadLane::Query, 1, o, false).unwrap();
        if lookup(last) != FrameLookup::Pending || lookup(last + 1_000_000) != FrameLookup::Pending
        {
            notes.push(format!("pas Pending au-delà de {last}"));
        }
        if let Some(&before) = s.iter().rev().find(|&&o| o < last)
            && lookup(before) != expected(&s, before)
        {
            notes.push(format!("{before} : {:?}", lookup(before)));
        }
        notes.push(format!("ok {last}"));
    }));
    let opts = IndexOptions {
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let (index, r, _) = index_observed(mem(data), format, start, opts, vec![Box::new(rec)]);
    r.unwrap();
    assert!(index.progress().complete);
    let log = lock(&log);
    let checked: Vec<&String> = log.notes.iter().filter(|n| n.starts_with("ok")).collect();
    assert!(checked.len() >= 2, "{:?}", log.notes);
    assert!(
        log.notes.iter().all(|n| n.starts_with("ok")),
        "{:?}",
        log.notes
    );
    let pid = index.reference_video(1).unwrap();
    let s = starts(&index, pid);
    for n in checked {
        let last: u64 = n[3..].parse().unwrap();
        assert_eq!(
            index.frame_at(ReadLane::Query, 1, last, true).unwrap(),
            expected(&s, last)
        );
        assert_ne!(
            index.frame_at(ReadLane::Query, 1, last, false).unwrap(),
            FrameLookup::Pending
        );
    }
    // C11 : avant la PMT, la vidéo du programme est inconnue, pas absente.
    let empty = TsIndex::for_test(format, 0);
    assert_eq!(
        empty.frame_at(ReadLane::Query, 1, 0, false).unwrap(),
        FrameLookup::Pending
    );
    assert_eq!(
        empty.frame_at(ReadLane::Query, 1, 0, true).unwrap(),
        FrameLookup::NoVideo
    );
    assert!(empty.structure().programs.is_empty());
}

/// C11 : PMT vue qui déclare une vidéo analysée, pas (encore) référencée ⇒ `Pending`, jamais
/// `NoVideo` avant la fin. Flux synthétique : la PMT v1 change le codec du PID vidéo (H.264 puis
/// HEVC), que l'index n'indexe donc plus ; la vidéo déclarée reste sans référence.
#[test]
fn frame_at_is_pending_while_declared_video_is_unreferenced() {
    let mut data = Vec::new();
    for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0) {
        data.extend_from_slice(&p);
    }
    for p in psi_packets(0x1000, &pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[])]), 0) {
        data.extend_from_slice(&p);
    }
    for p in psi_packets(0x1000, &pmt(1, 1, 0x100, &[], &[(0x24, 0x100, &[])]), 1) {
        data.extend_from_slice(&p);
    }
    for k in 0..3 * PUBLISH_CHECK_PACKETS {
        data.extend_from_slice(&packet(0x1FFF, false, k as u8, None, &[]));
    }
    let (mut rec, log) = Recorder::new();
    rec.on_publish = Some(Box::new(|index, notes| {
        notes.push(format!(
            "{:?}",
            index.frame_at(ReadLane::Query, 1, 0, false).unwrap()
        ));
    }));
    let opts = IndexOptions {
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let (index, r, _) =
        index_observed(mem(data), PacketFormat::Ts188, 0, opts, vec![Box::new(rec)]);
    r.unwrap();
    let program = index.structure().programs[0].clone();
    assert!(program.streams.iter().any(|e| e.analysed), "{program:?}");
    assert_eq!(index.reference_video(1), None);
    let log = lock(&log);
    assert!(log.notes.len() >= 2, "{:?}", log.notes);
    assert!(log.notes.iter().all(|n| n == "Pending"), "{:?}", log.notes);
    assert_eq!(
        index.frame_at(ReadLane::Query, 1, 0, false).unwrap(),
        FrameLookup::Pending
    );
    assert_eq!(
        index.frame_at(ReadLane::Query, 1, 0, true).unwrap(),
        FrameLookup::NoVideo
    );
}

/// Programme radio (PMT sans vidéo) : `NoVideo`, dès que la PMT est connue.
#[test]
fn frame_at_without_video_is_no_video() {
    let mut data = Vec::new();
    for cc in 0..8u8 {
        for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), cc) {
            data.extend_from_slice(&p);
        }
        for p in psi_packets(0x1000, &pmt(1, 0, 0x101, &[], &[(0x0F, 0x101, &[])]), cc) {
            data.extend_from_slice(&p);
        }
        data.extend_from_slice(&packet(0x101, false, cc, None, &[0u8; 184]));
    }
    let src = MemSource::new(data);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    index(
        &src,
        0,
        &out,
        &IndexOptions::default(),
        &mut VecSink::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(out.structure().programs[0].number, 1);
    for all in [false, true] {
        assert_eq!(
            out.frame_at(ReadLane::Query, 1, 0, all).unwrap(),
            FrameLookup::NoVideo
        );
        assert_eq!(
            out.frame_at(ReadLane::Query, 1, 5 * 188, all).unwrap(),
            FrameLookup::NoVideo
        );
    }
    // Programme absent de la PAT : inconnu tant que tout n'est pas publié.
    assert_eq!(
        out.frame_at(ReadLane::Query, 7, 0, false).unwrap(),
        FrameLookup::Pending
    );
    assert_eq!(
        out.frame_at(ReadLane::Query, 7, 0, true).unwrap(),
        FrameLookup::NoVideo
    );
}

// ------------------------------------------------------------------ fichier observé

/// `TsFile::reader` lit la source directement (lectures comptées, hors cache de navigation).
#[test]
fn reader_reads_the_file_directly() {
    let path = corpus_file("ts_ref");
    let bytes = std::fs::read(&path).unwrap();
    let (file, format, start) = probe(&path).unwrap();
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    let mut f = TsFile::start_observed(file, format, start, store, Vec::new());
    f.join().unwrap();
    let reader = f.reader();
    assert_eq!(reader.len(), bytes.len() as u64);
    let mut buf = vec![0u8; 4096];
    let n = reader.read_at(188 * 3, &mut buf).unwrap();
    assert_eq!(&buf[..n], &bytes[188 * 3..188 * 3 + n]);
    assert_eq!(f.io().stats().hits, 0);
}

/// Générations et marques de l'index (N1 de la Tâche 10) : elles avancent avec la structure et
/// les images publiées ; un relevé à jour ne rend rien ; `frame_reads` compte les lectures en
/// base de `frame_at`.
#[test]
fn generations_and_marks_follow_publication() {
    let (data, format, start) = load("h264_720p_closed");
    let fresh = TsIndex::for_test(format, data.len() as u64);
    assert_eq!(
        fresh.marks_since(None).unwrap().generations,
        ma_ts::IndexGenerations::default()
    );
    let (index, r, _) = index_observed(mem(data), format, start, IndexOptions::default(), vec![]);
    r.unwrap();
    let m = index.marks_since(None).unwrap();
    let g = m.generations;
    assert!(g.structure >= 1 && g.frames >= 1, "{g:?}");
    assert_eq!(index.marks_since(Some(g)), None);
    let refs = m.references.unwrap();
    let program = index.structure().programs[0].number;
    let video = index.reference_video(program).unwrap();
    assert!(refs.contains(&(program, video)), "{refs:?}");
    let published = index
        .with_video(video, ma_ts::VideoIndex::published)
        .unwrap();
    assert!(m.published.contains(&(video, published)));
    // Structure inchangée : pas de vidéos de référence dans le relevé.
    let only_frames = index
        .marks_since(Some(ma_ts::IndexGenerations {
            frames: g.frames - 1,
            ..g
        }))
        .unwrap();
    assert_eq!(only_frames.references, None);
    // Lectures en base : une position du milieu, hors curseur, lue depuis la base validée.
    index.store().flush().unwrap();
    let before = index.frame_reads();
    let mid = index
        .au(video, published / 2)
        .unwrap()
        .unwrap()
        .start
        .packet_offset;
    assert!(matches!(
        index.frame_at(ReadLane::Query, program, mid, true).unwrap(),
        FrameLookup::Frame(_)
    ));
    assert!(index.frame_reads() > before);
}

/// Observateur des seuls points de contrôle et fins de passe (`wants_events` faux).
struct Quiet(Recorder);

impl PacketObserver for Quiet {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        self.0.event(ev, arrival);
    }

    fn wants_events(&self) -> bool {
        false
    }

    fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.0.checkpoint(index, done)
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.0.publish(index, done)
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        self.0.finish(index, end)
    }

    fn abort(&mut self, status: RunStatus) {
        self.0.abort(status);
    }
}

/// Un observateur qui ne veut pas les événements (garde de `ma-open`, M8a Tâche 11) n'en reçoit
/// aucun, mais garde ses points de contrôle et sa fin de passe ; un observateur voisin qui les
/// veut les reçoit tous.
#[test]
fn observer_without_events_keeps_checkpoints() {
    let (data, format, start) = load("ts_ref");
    let (quiet, quiet_log) = Recorder::new();
    let (loud, loud_log) = Recorder::new();
    let (_, r, _) = index_observed(
        mem(data.clone()),
        format,
        start,
        IndexOptions::default(),
        vec![Box::new(Quiet(quiet))],
    );
    r.unwrap();
    let q = lock(&quiet_log);
    assert!(q.events.is_empty());
    assert!(!q.checkpoints.is_empty());
    assert!(q.finish.is_some());
    drop(q);
    let (_, r, _) = index_observed(
        mem(data),
        format,
        start,
        IndexOptions::default(),
        vec![Box::new(Quiet(Recorder::new().0)), Box::new(loud)],
    );
    r.unwrap();
    assert!(lock(&loud_log).events.len() > 7_000);
}
