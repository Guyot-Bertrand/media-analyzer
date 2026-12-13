//! `TrObserver` (Tâche 10) : l'analyseur TR 101 290 branché sur les passes de `ma-ts`, ses
//! occurrences en base avec position, programme, arrivée, image courante et cause ; le résumé et
//! l'histogramme hors sourdine ; les états publiés pendant la passe ; le détachement d'une analyse
//! remplacée ; la fin de l'analyse (complète, annulée).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Cause, CauseKind, Family, Indicator, IndicatorState};
use ma_io::testing::MemSource;
use ma_io::{IoError, ReadAt};
use ma_store::{
    HIST_BUCKETS, MessageFilter, PageFrom, ReadLane, RunId, RunKind, RunStatus, Store, StoreError,
    StoreOptions, StoredMessage, Workspace,
};
use ma_testkit::{corpus_file, manifest};
use ma_tr101290::{
    MAX_HELD_OUTPUTS, MAX_PENDING_OCCURRENCES, TrConfig, TrObserver, TrObserverStats,
};
use ma_ts::testutil::{packet, pat, pmt, psi_packets};
use ma_ts::{
    FrameLookup, IndexError, IndexHandle, IndexOptions, PUBLISH_CHECK_PACKETS, PacketFormat,
    PacketObserver, ScanEvent, TsFile, TsIndex, observe, probe, spawn_index_observed,
};

// ------------------------------------------------------------------ outils

/// Code de la cause : indicateur ou « loss ».
fn cause_code(c: Cause) -> &'static str {
    match c.kind {
        CauseKind::Indicator(i) => i.code(),
        CauseKind::TransportLoss => "loss",
    }
}

fn temp_store(opts: StoreOptions) -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(opts)
        .unwrap()
}

fn begin(store: &Store, total: u64) -> RunId {
    store.begin_run(RunKind::Tr, String::new(), total).unwrap()
}

fn observer(store: &Arc<Store>, run: RunId, format: PacketFormat, len: u64) -> TrObserver {
    TrObserver::new(Arc::clone(store), run, TrConfig::default(), format, 0..len)
}

/// Fichier du corpus indexé avec un `TrObserver` d'une nouvelle analyse.
fn index_corpus(name: &str) -> (Arc<Store>, RunId, TsFile) {
    let path = corpus_file(name);
    let (file, format, start) = probe(&path).unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let obs = TrObserver::new(
        Arc::clone(&store),
        run,
        TrConfig::default(),
        format,
        start..len,
    );
    let mut f =
        TsFile::start_observed(file, format, start, Arc::clone(&store), vec![Box::new(obs)]);
    f.join().unwrap();
    (store, run, f)
}

/// Messages TR 101 290 enregistrés de l'analyse `run`.
fn tr_messages(store: &Store, run: RunId) -> Vec<StoredMessage> {
    let f = MessageFilter {
        families: vec![Family::Tr101290],
        ..MessageFilter::default()
    };
    let mut out = Vec::new();
    let mut from = PageFrom::Start;
    loop {
        let page = store.messages(&f, from, 1_000).unwrap();
        let Some(last) = page.last() else { break };
        from = PageFrom::After(last.seq);
        out.extend(page.into_iter().filter(|m| m.run == run));
    }
    out
}

/// Identifiants des occurrences d'un indicateur (ceux des tests).
fn ids_of(ind: &str) -> &'static [&'static str] {
    match ind {
        "1.1" => &["tr-sync-loss"],
        "1.4" => &["tr-cc-error", "tr-cc-duplicate"],
        "2.1" => &["tr-transport-error"],
        other => panic!("indicateur non prévu par les tests : {other}"),
    }
}

/// Message de l'indicateur `ind` au paquet `packet` sur `pid`.
fn find<'a>(
    msgs: &'a [StoredMessage],
    ind: &str,
    pid: Option<u16>,
    packet: u64,
) -> &'a StoredMessage {
    msgs.iter()
        .find(|m| ids_of(ind).contains(&m.id.as_str()) && m.pid == pid && m.packet == Some(packet))
        .unwrap_or_else(|| panic!("{ind} au paquet {packet} (PID {pid:?}) absent"))
}

fn image(l: FrameLookup) -> Option<u32> {
    match l {
        FrameLookup::Frame(k) => Some(k),
        _ => None,
    }
}

type PublishHook = Box<dyn FnMut(&TsIndex, u64, &TrObserver) + Send>;
/// Statistiques de l'observateur à sa fin, et l'état de son `abort` s'il y en a eu un.
type End = Arc<Mutex<Option<(TrObserverStats, Option<RunStatus>)>>>;

/// `TrObserver` enveloppé : crochet après chaque `publish`, statistiques gardées à la fin.
struct Probe {
    inner: TrObserver,
    on_publish: Option<PublishHook>,
    end: End,
}

impl Probe {
    fn new(inner: TrObserver) -> (Probe, End) {
        let end = Arc::default();
        (
            Probe {
                inner,
                on_publish: None,
                end: Arc::clone(&end),
            },
            end,
        )
    }
}

impl PacketObserver for Probe {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        self.inner.event(ev, arrival);
    }

    fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.inner.reference_time(time);
    }

    fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.inner.checkpoint(index, done)
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.inner.publish(index, done)?;
        if let Some(h) = &mut self.on_publish {
            h(index, done, &self.inner);
        }
        Ok(())
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        let r = self.inner.finish(index, end);
        *lock(&self.end) = Some((self.inner.stats(), None));
        r
    }

    fn abort(&mut self, status: RunStatus) {
        self.inner.abort(status);
        *lock(&self.end) = Some((self.inner.stats(), Some(status)));
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Indexation en mémoire (ou bridée) sur la base `store`, avec des observateurs.
fn spawn(
    src: Arc<dyn ReadAt>,
    store: &Arc<Store>,
    opts: IndexOptions,
    observers: Vec<Box<dyn PacketObserver>>,
) -> (Arc<TsIndex>, IndexHandle) {
    let index = Arc::new(TsIndex::new(
        PacketFormat::Ts188,
        src.len(),
        Arc::clone(store),
    ));
    let handle = spawn_index_observed(
        src,
        0,
        Arc::clone(&index),
        opts,
        Box::new(store.message_sink()),
        observers,
    );
    (index, handle)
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

/// Déluge synthétique, fabriqué à la lecture (rien en mémoire) : `head` puis `packets` paquets
/// du PID `pid` dont le compteur saute de 2 (une rupture 1.4 par paquet, sauf le premier).
struct Flood {
    head: Vec<u8>,
    pid: u16,
    packets: u64,
}

impl ReadAt for Flood {
    fn len(&self) -> u64 {
        self.head.len() as u64 + self.packets * 188
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let len = self.len();
        let mut n = 0;
        while n < buf.len() {
            let pos = offset + n as u64;
            if pos >= len {
                break;
            }
            let head = self.head.len() as u64;
            let (src, at): (Vec<u8>, usize) = if pos < head {
                (self.head.clone(), pos as usize)
            } else {
                let i = (pos - head) / 188;
                let p = packet(self.pid, false, ((i * 2) & 0x0F) as u8, None, &[0xFF; 184]);
                (p.to_vec(), ((pos - head) % 188) as usize)
            };
            let k = (src.len() - at).min(buf.len() - n);
            buf[n..n + k].copy_from_slice(&src[at..at + k]);
            n += k;
        }
        Ok(n)
    }
}

/// `VmHWM` du processus, en octets.
fn vm_hwm() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM:")).unwrap();
    let kib: u64 = line
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse().ok())
        .unwrap();
    kib << 10
}

// ------------------------------------------------------------------ occurrences

/// Chaque 1.4 attendu de `tr_cc` est en base avec son paquet, son offset, son PID, son programme,
/// son arrivée et l'image courante de l'index complet.
#[test]
fn occurrence_carries_packet_offset_pid_program_arrival_and_frame() {
    let (store, run, f) = index_corpus("tr_cc");
    let msgs = tr_messages(&store, run);
    let index = f.index();
    let expected: Vec<_> = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|x| x.ind == "1.4")
        .cloned()
        .collect();
    assert!(expected.len() >= 5, "{expected:?}");
    for x in &expected {
        let m = find(&msgs, "1.4", x.pid, x.packet);
        let offset = x.packet * 188;
        assert_eq!(m.offset, Some(offset), "{m:?}");
        assert_eq!(m.program, Some(1), "{m:?}");
        assert!(m.arrival.is_some(), "{m:?}");
        let want = image(index.frame_at(ReadLane::Query, 1, offset, true).unwrap());
        assert!(want.is_some(), "paquet {} : pas d'image", x.packet);
        assert_eq!(m.decode_idx, want, "paquet {}", x.packet);
    }
}

/// `mpts_3prog` privé, pour chaque PID de `pids`, d'un paquet sans champ d'adaptation (et sans
/// début d'unité hors PSI) pris au milieu des paquets de ce PID : une rupture 1.4 sur le paquet
/// suivant du même PID. Rend le fichier et, par PID, l'offset de la rupture.
fn mpts_with_gaps(pids: &[u16]) -> (Vec<u8>, Vec<u64>) {
    let data = std::fs::read(corpus_file("mpts_3prog")).unwrap();
    let pid_of = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let mut gone = Vec::new();
    for &pid in pids {
        let plain: Vec<usize> = data
            .as_chunks::<188>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                pid_of(*p) == pid && p[3] & 0x30 == 0x10 && (pid < 0x20 || p[1] & 0x40 == 0)
            })
            .map(|(i, _)| i)
            .collect();
        assert!(plain.len() >= 3, "{pid:#x} : {plain:?}");
        gone.push(plain[plain.len() / 2]);
    }
    let kept: Vec<u8> = data
        .as_chunks::<188>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    let breaks = pids
        .iter()
        .zip(&gone)
        .map(|(&pid, &k)| {
            // Paquet suivant du même PID, compté dans le fichier modifié.
            let next = (k + 1..data.len() / 188)
                .find(|&i| pid_of(&data[i * 188..]) == pid)
                .unwrap();
            (next - gone.iter().filter(|&&g| g < next).count()) as u64 * 188
        })
        .collect();
    (kept, breaks)
}

/// MPTS : l'image d'une occurrence est cherchée dans le programme de son message (celui du PID,
/// 2 pour la vidéo du programme 2), à défaut dans le programme de repli (le 1er de la PAT, pour
/// la SDT hors programme). Le résumé enregistre ce programme à côté de l'image, pour qu'elle
/// soit relue sur la bonne vidéo.
#[test]
fn summary_records_the_program_its_frame_was_searched_in() {
    let (data, breaks) = mpts_with_gaps(&[0x101, 0x11]);
    let len = data.len() as u64;
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let (index, handle) = spawn(
        Arc::new(MemSource::new(data)),
        &store,
        IndexOptions::default(),
        vec![Box::new(observer(&store, run, PacketFormat::Ts188, len))],
    );
    handle.join().unwrap();
    for ((pid, program), at) in [(0x101, 2), (0x11, 1)].into_iter().zip(breaks) {
        let s = store.tr_summary(run, &[pid]).unwrap();
        let cc = s
            .iter()
            .find(|r| r.indicator == Indicator::Continuity)
            .unwrap_or_else(|| panic!("1.4 de {pid:#x} absent : {s:?}"));
        assert_eq!((cc.total, cc.first.offset), (1, at), "{cc:?}");
        let want = image(index.frame_at(ReadLane::Query, program, at, true).unwrap());
        assert!(want.is_some(), "{pid:#x}");
        assert_eq!(
            (cc.first.program, cc.first.decode_idx),
            (Some(program), want),
            "{cc:?}"
        );
    }
    // Sans image, pas de programme.
    let all = store.tr_summary(run, &[]).unwrap();
    assert!(
        all.iter()
            .flat_map(|r| [r.first, r.last])
            .all(|o| o.decode_idx.is_some() || o.program.is_none()),
        "{all:?}"
    );
}

/// Toute occurrence a l'image de sa position sur l'index complet, quel que soit l'ordre de
/// sortie : `tr_pcr` (2.4 donnés huit PCR après leur PCR, à la position de ce PCR) et
/// `tr_sync` (perte de synchro).
#[test]
fn every_occurrence_has_the_frame_of_its_position() {
    for name in ["tr_pcr", "tr_sync"] {
        let (store, run, f) = index_corpus(name);
        let msgs: Vec<_> = tr_messages(&store, run)
            .into_iter()
            .filter(|m| m.severity != ma_core::Severity::Info)
            .collect();
        assert!(msgs.len() >= 5, "{name} : {msgs:?}");
        if name == "tr_pcr" {
            assert!(msgs.iter().any(|m| m.id == "tr-pcr-accuracy"), "{msgs:?}");
        }
        for m in &msgs {
            // C25 : le programme de la recherche d'image est celui du message.
            let Some(program) = m.program else {
                assert_eq!(m.decode_idx, None, "{name} : {m:?}");
                continue;
            };
            let want = image(
                f.index()
                    .frame_at(ReadLane::Query, program, m.offset.unwrap(), true)
                    .unwrap(),
            );
            assert_eq!(m.decode_idx, want, "{name} : {m:?}");
        }
        // 1.1 et 1.2 (multiplex, sans PID) : programme de repli, le premier de la PAT.
        if name == "tr_sync" {
            let sync: Vec<_> = msgs
                .iter()
                .filter(|m| m.id.starts_with("tr-sync"))
                .collect();
            assert!(!sync.is_empty());
            assert!(
                sync.iter()
                    .all(|m| m.program == Some(1) && m.decode_idx.is_some()),
                "{sync:?}"
            );
        }
    }
}

/// L'image de chaque occurrence est la même dans la passe d'indexation et dans une passe
/// `observe` lancée ensuite (nouvelle analyse) : une seule règle, servie par les deux passes.
#[test]
fn frames_match_between_passes() {
    let (store, run, f) = index_corpus("tr_cc");
    let key = |m: &StoredMessage| {
        let cause = m.cause.map(|c| (cause_code(c), c.packet));
        (m.id.clone(), m.pid, m.packet, m.decode_idx, cause)
    };
    // C32 : relevé avant le lancement de la seconde analyse, qui supprime la première.
    let mut during: Vec<_> = tr_messages(&store, run).iter().map(key).collect();
    during.sort();
    assert!(
        during.iter().filter(|k| k.3.is_some()).count() >= 5,
        "{during:?}"
    );
    let len = f.reader().len();
    let run2 = begin(&store, len);
    let mut observers: Vec<Box<dyn PacketObserver>> =
        vec![Box::new(observer(&store, run2, PacketFormat::Ts188, len))];
    observe(
        &*f.reader(),
        0,
        f.index(),
        &mut observers,
        &IndexOptions::default(),
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let mut after: Vec<_> = tr_messages(&store, run2).iter().map(key).collect();
    after.sort();
    assert_eq!(during, after);
    let info = store.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!((info.run, info.status), (run2, RunStatus::Complete));
}

/// Les liens de cause des attendus sont en base : `tr_sync` (1.4 causé par le 1.1 de 1 002),
/// `tr_tei` (1.4 causés par le 2.1).
#[test]
fn causes_are_recorded() {
    for (name, cause) in [("tr_sync", "1.1"), ("tr_tei", "2.1")] {
        let (store, run, _f) = index_corpus(name);
        let msgs = tr_messages(&store, run);
        let with_cause: Vec<_> = manifest(name)
            .expect()
            .iter()
            .filter(|x| x.cause.is_some())
            .cloned()
            .collect();
        assert!(!with_cause.is_empty(), "{name}");
        for x in &with_cause {
            let (ind, at) = x.cause_parts().unwrap();
            assert_eq!(ind, cause, "{name}");
            let m = find(&msgs, &x.ind, x.pid, x.packet);
            assert_eq!(
                m.cause,
                Some(Cause::indicator(Indicator::from_code(ind).unwrap(), at)),
                "{name} : {m:?}"
            );
        }
    }
}

/// Review Focus 4 : 200 000 paquets de 0x101 à compteur cassé, sourdine par défaut ⇒ résumé
/// exact (199 999, premier au paquet 1, dernier au 199 999), 1 000 messages enregistrés,
/// histogramme complet, mémoire bornée.
#[test]
fn flood_keeps_exact_summary_under_default_mute() {
    const PID: u16 = 0x101;
    const PACKETS: u64 = 200_000;
    let before = vm_hwm();
    let src: Arc<dyn ReadAt> = Arc::new(Flood {
        head: Vec::new(),
        pid: PID,
        packets: PACKETS,
    });
    let len = src.len();
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let obs = observer(&store, run, PacketFormat::Ts188, len);
    let (_index, handle) = spawn(src, &store, IndexOptions::default(), vec![Box::new(obs)]);
    handle.join().unwrap();
    let summary = store.tr_summary(run, &[PID]).unwrap();
    let cc: Vec<_> = summary
        .iter()
        .filter(|s| s.indicator == Indicator::Continuity)
        .collect();
    assert_eq!(cc.len(), 1, "{summary:?}");
    let s = cc[0];
    assert_eq!(
        (s.total, s.first.packet, s.last.packet),
        (PACKETS - 1, 1, PACKETS - 1)
    );
    assert_eq!((s.first.offset, s.last.offset), (188, (PACKETS - 1) * 188));
    let groups = store
        .message_groups(&MessageFilter {
            ids: vec!["tr-cc-error".to_owned()],
            ..MessageFilter::default()
        })
        .unwrap();
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!((groups[0].stored, groups[0].total), (1_000, PACKETS - 1));
    let hist = store
        .tr_histogram(run, Indicator::Continuity, Some(PID), HIST_BUCKETS)
        .unwrap();
    assert_eq!(hist.iter().sum::<u64>(), PACKETS - 1);
    let after = vm_hwm();
    eprintln!("déluge : VmHWM {} → {} Mio", before >> 20, after >> 20);
    assert!(after - before < 64 << 20, "+{} Mio", (after - before) >> 20);
}

/// File d'attente bornée : vidéo déclarée sans aucune image publiée et déluge de 1.4 ⇒ la file
/// ne dépasse jamais `MAX_PENDING_OCCURRENCES`, les plus anciennes partent sans image
/// (`unresolved`), toutes sont écrites.
#[test]
fn pending_queue_is_bounded() {
    const PACKETS: u64 = 100_000;
    let mut head = Vec::new();
    for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0) {
        head.extend_from_slice(&p);
    }
    let streams: [(u8, u16, &[u8]); 2] = [(0x1B, 0x100, &[]), (0x0F, 0x101, &[])];
    for p in psi_packets(0x1000, &pmt(1, 0, 0x100, &[], &streams), 0) {
        head.extend_from_slice(&p);
    }
    let src: Arc<dyn ReadAt> = Arc::new(Flood {
        head,
        pid: 0x101,
        packets: PACKETS,
    });
    let len = src.len();
    let store = temp_store(StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    });
    let run = begin(&store, len);
    let (probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let (_index, handle) = spawn(src, &store, IndexOptions::default(), vec![Box::new(probe)]);
    handle.join().unwrap();
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    assert!(stats.pending_peak <= MAX_PENDING_OCCURRENCES, "{stats:?}");
    assert!(stats.unresolved > 0, "{stats:?}");
    assert_eq!(stats.occurrences, PACKETS - 1, "{stats:?}");
    let cc: Vec<_> = tr_messages(&store, run)
        .into_iter()
        .filter(|m| m.id == "tr-cc-error")
        .collect();
    assert_eq!(cc.len() as u64, PACKETS - 1);
    assert!(cc.iter().all(|m| m.decode_idx.is_none()));
    let s = store.tr_summary(run, &[0x101]).unwrap();
    assert_eq!(s[0].total, PACKETS - 1);
}

/// Plafond mémoire de la file d'écriture pendant l'indexation (`WithIndex`, que le produit
/// n'utilise pas) : vidéo déclarée sans aucune image publiée et déluge de plus de
/// `MAX_HELD_OUTPUTS` occurrences ⇒ la file d'écriture ne dépasse le plafond que d'un intervalle
/// de points de contrôle au plus, les plus anciennes partent sans image (`unresolved`), et
/// chaque occurrence est écrite une fois, dans l'ordre des paquets.
#[test]
fn held_outputs_are_capped_during_indexing() {
    const PACKETS: u64 = MAX_HELD_OUTPUTS as u64 + 20_000;
    let mut head = Vec::new();
    for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0) {
        head.extend_from_slice(&p);
    }
    let streams: [(u8, u16, &[u8]); 2] = [(0x1B, 0x100, &[]), (0x0F, 0x101, &[])];
    for p in psi_packets(0x1000, &pmt(1, 0, 0x100, &[], &streams), 0) {
        head.extend_from_slice(&p);
    }
    let src: Arc<dyn ReadAt> = Arc::new(Flood {
        head,
        pid: 0x101,
        packets: PACKETS,
    });
    let len = src.len();
    let store = temp_store(StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    });
    let run = begin(&store, len);
    let (probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let (_index, handle) = spawn(src, &store, IndexOptions::default(), vec![Box::new(probe)]);
    handle.join().unwrap();
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    let interval = usize::try_from(PUBLISH_CHECK_PACKETS).unwrap();
    assert!(
        stats.held_peak > MAX_HELD_OUTPUTS,
        "plafond jamais atteint : {stats:?}"
    );
    assert!(stats.held_peak <= MAX_HELD_OUTPUTS + interval, "{stats:?}");
    assert!(
        stats.evicted > 0,
        "filet de la mémoire jamais exercé : {stats:?}"
    );
    assert!(stats.unresolved >= stats.evicted, "{stats:?}");
    assert_eq!(stats.occurrences, PACKETS - 1, "{stats:?}");
    let packets: Vec<u64> = tr_messages(&store, run)
        .into_iter()
        .filter(|m| m.id == "tr-cc-error")
        .map(|m| m.packet.unwrap())
        .collect();
    assert_eq!(packets.len() as u64, PACKETS - 1);
    assert!(packets.is_sorted_by(|a, b| a < b), "ordre ou doublon");
}

/// Copie de `tr_cc` suivie de `flood` paquets de 0x101 à compteur cassé, indexée puis observée
/// en réanalyse (passe `observe`, index complet) sans aucune publication pendant la passe.
fn observe_flood(flood: u64) -> (TrObserverStats, Arc<Store>, RunId) {
    let mut data = std::fs::read(corpus_file("tr_cc")).unwrap();
    for i in 0..flood {
        data.extend_from_slice(&packet(
            0x101,
            false,
            ((i * 2) & 0x0F) as u8,
            None,
            &[0xFF; 184],
        ));
    }
    let len = data.len() as u64;
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data));
    let store = temp_store(StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    });
    let (index, handle) = spawn(
        Arc::clone(&src),
        &store,
        IndexOptions::default(),
        Vec::new(),
    );
    handle.join().unwrap();
    let run = begin(&store, len);
    let (probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(probe)];
    let opts = IndexOptions {
        publish_every: Duration::from_secs(3_600),
        ..IndexOptions::default()
    };
    observe(
        &*src,
        0,
        &index,
        &mut observers,
        &opts,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    (stats, store, run)
}

/// Revue finale (I4), puis gel du contrat (ronde 2) : en réanalyse (index complet), un déluge
/// de plus de `MAX_HELD_OUTPUTS` occurrences sans aucune publication ne prive pas les premières
/// de leur image : la file est résolue, définitivement, à chaque point de contrôle (cadence de
/// données), si bien que rien n'attend, que la file d'écriture ne garde qu'un intervalle de
/// points de contrôle et qu'aucune occurrence ne part sans image. Toutes sont écrites une fois,
/// dans l'ordre de génération.
#[test]
fn flood_in_observe_pass_keeps_frames_of_first_occurrences() {
    const PID: u16 = 0x101;
    const FLOOD: u64 = MAX_HELD_OUTPUTS as u64 + 9_000;
    let (stats, store, run) = observe_flood(FLOOD);
    assert_eq!(stats.unresolved, 0, "{stats:?}");
    assert_eq!(stats.evicted, 0, "{stats:?}");
    // La file d'écriture, vidée à chaque point de contrôle, ne garde que ce qu'un intervalle
    // de points de contrôle a produit (à quelques occurrences de `tr_cc` près) : loin du
    // plafond mémoire `MAX_HELD_OUTPUTS`, que ce test n'atteint pas.
    let interval = usize::try_from(PUBLISH_CHECK_PACKETS).unwrap();
    assert!(stats.held_peak <= interval + 64, "{stats:?}");
    assert!(stats.pending_peak <= interval + 64, "{stats:?}");
    let summary = store.tr_summary(run, &[PID]).unwrap();
    let cc = summary
        .iter()
        .find(|s| s.indicator == Indicator::Continuity)
        .expect("1.4 sur 0x101");
    assert!(cc.total > FLOOD, "{cc:?}");
    let want = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|x| x.ind == "1.4" && x.pid == Some(PID))
        .map(|x| x.packet)
        .min()
        .unwrap();
    assert_eq!(cc.first.packet, want);
    assert!(cc.first.decode_idx.is_some(), "{cc:?}");
    // Chaque occurrence écrite une fois, dans l'ordre de génération (celui des paquets ici).
    let packets: Vec<u64> = tr_messages(&store, run)
        .into_iter()
        .filter(|m| ids_of("1.4").contains(&m.id.as_str()) && m.pid == Some(PID))
        .map(|m| m.packet.unwrap())
        .collect();
    assert_eq!(packets.len() as u64, cc.total);
    assert!(packets.is_sorted_by(|a, b| a < b), "ordre ou doublon");
}

/// MPTS à deux programmes : le programme 1 déclare une vidéo absente du fichier et a une
/// occurrence tôt, qui ne peut pas être résolue avant la fin de l'indexation ; le programme 2
/// (sans vidéo) a des occurrences plus loin. En réanalyse (index complet), rien n'attend : à
/// la publication qui suit les occurrences du programme 2, la file d'écriture est vide.
#[test]
fn an_unresolvable_occurrence_does_not_hold_back_the_reanalysis() {
    const FILL: u64 = 20_000;
    let mut data = Vec::new();
    let mut put = |pkts: Vec<[u8; 188]>| {
        for p in pkts {
            data.extend_from_slice(&p);
        }
    };
    put(psi_packets(0, &pat(1, 0, &[(1, 0x1000), (2, 0x1001)]), 0));
    put(psi_packets(
        0x1000,
        &pmt(1, 0, 0x101, &[], &[(0x1B, 0x100, &[]), (0x06, 0x101, &[])]),
        0,
    ));
    put(psi_packets(
        0x1001,
        &pmt(2, 0, 0x201, &[], &[(0x06, 0x201, &[])]),
        0,
    ));
    // Programme 1 : une rupture 1.4 sur 0x101, tôt.
    put(vec![
        packet(0x101, false, 0, None, &[0xFF; 184]),
        packet(0x101, false, 2, None, &[0xFF; 184]),
    ]);
    // Programme 2 : remplissage continu, des ruptures sur 0x201 au milieu.
    let mut cc = 0_u8;
    for i in 0..FILL {
        cc = if (FILL / 2..FILL / 2 + 50).contains(&i) && i % 5 == 0 {
            (cc + 2) & 0x0F
        } else {
            (cc + 1) & 0x0F
        };
        put(vec![packet(0x201, false, cc, None, &[0xFF; 184])]);
    }
    let len = data.len() as u64;
    let src: Arc<dyn ReadAt> = Arc::new(MemSource::new(data));
    let store = temp_store(StoreOptions::default());
    let (index, handle) = spawn(
        Arc::clone(&src),
        &store,
        IndexOptions::default(),
        Vec::new(),
    );
    handle.join().unwrap();
    assert!(matches!(
        index
            .frame_at(ReadLane::Analysis, 1, 188 * 4, false)
            .unwrap(),
        FrameLookup::Pending
    ));
    let run = begin(&store, len);
    let (mut probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = Arc::clone(&seen);
    probe.on_publish = Some(Box::new(move |_, done, o: &TrObserver| {
        lock(&s).push((done, o.stats()));
    }));
    let mut observers: Vec<Box<dyn PacketObserver>> = vec![Box::new(probe)];
    let opts = IndexOptions {
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    observe(
        &*src,
        0,
        &index,
        &mut observers,
        &opts,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    let seen = lock(&seen).clone();
    let late = seen
        .iter()
        .rfind(|(done, st)| *done < len && st.occurrences > 1)
        .unwrap_or_else(|| {
            panic!("aucune publication après les ruptures du programme 2 : {seen:?}")
        });
    assert_eq!(
        late.1.held, 0,
        "retenues derrière le programme 1 : {late:?}"
    );
    assert!(stats.occurrences > 1, "{stats:?}");
    let msgs = tr_messages(&store, run);
    assert!(
        msgs.iter()
            .any(|m| m.pid == Some(0x201) && m.id == "tr-cc-error")
    );
    assert!(
        msgs.iter()
            .any(|m| m.pid == Some(0x101) && m.id == "tr-cc-error")
    );
}

// ------------------------------------------------------------------ états et analyse

/// Source bridée : pendant la passe, les états sont en base et l'avancement de l'analyse croît
/// à chaque relevé (au moins 1 s entre deux relevés ; conditions observées, pas de délai serré).
#[test]
fn states_are_published_while_indexing() {
    let data = std::fs::read(corpus_file("tr_cc")).unwrap();
    let len = data.len() as u64;
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        inner: MemSource::new(data),
        bytes_per_s: 1 << 20,
    });
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let obs = observer(&store, run, PacketFormat::Ts188, len);
    let (_index, handle) = spawn(
        src,
        &store,
        IndexOptions {
            chunk_size: 64 << 10,
            ..IndexOptions::default()
        },
        vec![Box::new(obs)],
    );
    let mut samples: Vec<(usize, u64)> = Vec::new();
    let mut last = 0;
    let mut next = Instant::now() + Duration::from_secs(1);
    while !handle.is_finished() {
        std::thread::sleep(Duration::from_millis(20));
        if Instant::now() < next {
            continue;
        }
        let states = store.tr_states(run).unwrap().len();
        let done = store
            .run_info(RunKind::Tr)
            .unwrap()
            .map_or(0, |i| i.bytes_done);
        if done > last && done < len && !handle.is_finished() {
            samples.push((states, done));
            last = done;
            next = Instant::now() + Duration::from_secs(1);
        }
    }
    handle.join().unwrap();
    assert!(samples.len() >= 3, "{samples:?}");
    assert!(samples.iter().all(|s| s.0 > 0), "{samples:?}");
    assert!(samples.windows(2).all(|w| w[0].1 < w[1].1), "{samples:?}");
    let info = store.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!((info.status, info.bytes_done), (RunStatus::Complete, len));
}

/// Relevé d'un `publish` : position et état de 1.3.
type Early = (u64, Option<IndicatorState>);

/// Relevé avant la 1re PAT : 1.3 est `Pending` (pas absent, pas `Correct`).
#[test]
fn pending_indicators_are_pending_early() {
    let mut data = Vec::new();
    for _ in 0..5_000 {
        data.extend_from_slice(&packet(0x1FFF, false, 0, None, &[]));
    }
    for k in 0..10u8 {
        for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), k) {
            data.extend_from_slice(&p);
        }
    }
    let len = data.len() as u64;
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let (mut probe, _end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let early: Arc<Mutex<Vec<Early>>> = Arc::default();
    let seen = Arc::clone(&early);
    let st = Arc::clone(&store);
    probe.on_publish = Some(Box::new(move |_, done, _| {
        st.flush().unwrap();
        let pat = st
            .tr_states(run)
            .unwrap()
            .into_iter()
            .find(|r| r.indicator == Indicator::Pat)
            .map(|r| r.state);
        lock(&seen).push((done, pat));
    }));
    let (_index, handle) = spawn(
        Arc::new(MemSource::new(data)),
        &store,
        IndexOptions {
            chunk_size: 16 << 10,
            publish_every: Duration::ZERO,
            ..IndexOptions::default()
        },
        vec![Box::new(probe)],
    );
    handle.join().unwrap();
    let early = lock(&early);
    let before_pat: Vec<_> = early.iter().filter(|e| e.0 <= 5_000 * 188).collect();
    assert!(!before_pat.is_empty(), "{early:?}");
    assert!(
        before_pat
            .iter()
            .all(|e| e.1 == Some(IndicatorState::Pending)),
        "{early:?}"
    );
    let end = store.tr_states(run).unwrap();
    let pat = end.iter().find(|r| r.indicator == Indicator::Pat).unwrap();
    assert!(pat.checks > 0, "{pat:?}");
}

/// I1 : des occurrences arrivées entre la PAT et la PMT attendent leur image ; la PMT (audio
/// seul) rend `NoVideo`, définitif, sans que l'index publie d'image. Elles sont écrites pendant
/// la passe, ainsi que les suivantes, sans attendre `finish` ni l'éviction.
#[test]
fn audio_only_program_is_resolved_during_the_pass() {
    const PACKETS: u64 = 20_000;
    const BEFORE: u64 = 5_000;
    let mut data = Vec::new();
    for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0) {
        data.extend_from_slice(&p);
    }
    // Avant la PMT, sur plus d'un bloc lu (donc examinées au moins une fois en attente) :
    // 4 999 ruptures sur 0x101 (programme de repli : le 1er de la PAT).
    let broken = |i: u64| packet(0x101, false, ((i * 2) & 0x0F) as u8, None, &[0xFF; 184]);
    for i in 0..BEFORE {
        data.extend_from_slice(&broken(i));
    }
    let streams: [(u8, u16, &[u8]); 1] = [(0x0F, 0x101, &[])];
    for p in psi_packets(0x1000, &pmt(1, 0, 0x101, &[], &streams), 0) {
        data.extend_from_slice(&p);
    }
    for i in BEFORE..BEFORE + PACKETS {
        data.extend_from_slice(&broken(i));
    }
    let len = data.len() as u64;
    let store = temp_store(StoreOptions {
        mute_after: None,
        ..StoreOptions::default()
    });
    let run = begin(&store, len);
    let (mut probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let written: Arc<Mutex<Vec<(u64, u64)>>> = Arc::default();
    let (st, w) = (Arc::clone(&store), Arc::clone(&written));
    probe.on_publish = Some(Box::new(move |_, done, _| {
        st.flush().unwrap();
        // Compteurs du rapport : pas de parcours des messages à chaque lot.
        let n = st
            .message_groups(&MessageFilter {
                ids: vec!["tr-cc-error".to_owned()],
                ..MessageFilter::default()
            })
            .unwrap()
            .first()
            .map_or(0, |g| g.stored);
        lock(&w).push((done, n));
    }));
    let (_index, handle) = spawn(
        Arc::new(MemSource::new(data)),
        &store,
        IndexOptions {
            chunk_size: 16 << 10,
            publish_every: Duration::ZERO,
            ..IndexOptions::default()
        },
        vec![Box::new(probe)],
    );
    handle.join().unwrap();
    let written = lock(&written);
    let during = written.iter().map(|w| w.1).max().unwrap_or(0);
    assert!(during >= 20_000, "écrites pendant la passe : {written:?}");
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    assert_eq!(stats.unresolved, 0, "{stats:?}");
    let all = tr_messages(&store, run);
    let cc: Vec<_> = all.iter().filter(|m| m.id == "tr-cc-error").collect();
    assert_eq!(cc.len() as u64, BEFORE + PACKETS - 1);
    assert!(
        cc.iter()
            .all(|m| m.program == Some(1) && m.decode_idx.is_none())
    );
}

/// Une nouvelle analyse Tr lancée pendant l'indexation détache l'ancien observateur : plus
/// aucun travail (statistiques figées), plus aucune ligne de l'ancienne analyse.
#[test]
fn detached_observer_stops_writing() {
    let data = std::fs::read(corpus_file("tr_cc")).unwrap();
    let len = data.len() as u64;
    let store = temp_store(StoreOptions::default());
    let old = begin(&store, len);
    let (mut probe, end) = Probe::new(observer(&store, old, PacketFormat::Ts188, len));
    let new: Arc<Mutex<Option<RunId>>> = Arc::default();
    let frozen: Arc<Mutex<Option<TrObserverStats>>> = Arc::default();
    let (st, n, fr) = (Arc::clone(&store), Arc::clone(&new), Arc::clone(&frozen));
    probe.on_publish = Some(Box::new(move |_, done, obs| {
        let mut n = lock(&n);
        match *n {
            None if done > 0 => *n = Some(begin(&st, len)),
            // Premier `publish` après le lancement : l'observateur s'est détaché.
            Some(_) => {
                lock(&fr).get_or_insert(obs.stats());
            }
            None => {}
        }
    }));
    let (_index, handle) = spawn(
        Arc::new(MemSource::new(data)),
        &store,
        IndexOptions {
            chunk_size: 64 << 10,
            publish_every: Duration::ZERO,
            ..IndexOptions::default()
        },
        vec![Box::new(probe)],
    );
    handle.join().unwrap();
    store.flush().unwrap();
    let new = lock(&new).unwrap();
    let frozen = lock(&frozen).unwrap();
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, None);
    assert_eq!(stats, frozen, "travail après le détachement");
    // Le 1er 1.4 de tr_cc (paquet 5 403) vient après le détachement.
    assert_eq!(stats.occurrences, 0, "{stats:?}");
    assert!(tr_messages(&store, old).is_empty());
    assert!(store.tr_states(old).unwrap().is_empty());
    assert!(store.tr_summary(old, &[]).unwrap().is_empty());
    let info = store.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!(
        (info.run, info.status, info.bytes_done),
        (new, RunStatus::Running, 0)
    );
}

/// Fichier tronqué : l'analyse va au bout, `Complete`, sans panique.
#[test]
fn truncated_file_completes_run() {
    let (store, run, f) = index_corpus("hevc_720p_cut");
    let info = store.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!(
        (info.run, info.status, info.bytes_done),
        (run, RunStatus::Complete, f.reader().len())
    );
    assert!(!store.tr_states(run).unwrap().is_empty());
}

/// C10 : une indexation annulée met l'analyse en `Cancelled` ; ses résultats partiels restent.
#[test]
fn cancelled_indexing_cancels_the_run_and_keeps_partial_results() {
    let data = std::fs::read(corpus_file("tr_cc")).unwrap();
    let len = data.len() as u64;
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        inner: MemSource::new(data),
        bytes_per_s: 8 << 20,
    });
    let store = temp_store(StoreOptions::default());
    let run = begin(&store, len);
    let (mut probe, end) = Probe::new(observer(&store, run, PacketFormat::Ts188, len));
    let cancel = Arc::new(AtomicBool::new(false));
    let c = Arc::clone(&cancel);
    // Après le 1er 1.4 de tr_cc (paquet 5 403), avant la fin.
    probe.on_publish = Some(Box::new(move |_, done, _| {
        if done > 6_000 * 188 {
            c.store(true, Ordering::Relaxed);
        }
    }));
    let (_index, handle) = spawn(
        src,
        &store,
        IndexOptions {
            chunk_size: 64 << 10,
            ..IndexOptions::default()
        },
        vec![Box::new(probe)],
    );
    while !handle.is_finished() {
        if cancel.load(Ordering::Relaxed) {
            handle.cancel();
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let r = handle.join();
    assert!(matches!(r, Err(IndexError::Cancelled)), "{r:?}");
    let (stats, aborted) = lock(&end).unwrap();
    assert_eq!(aborted, Some(RunStatus::Cancelled));
    let info = store.run_info(RunKind::Tr).unwrap().unwrap();
    assert_eq!((info.run, info.status), (run, RunStatus::Cancelled));
    assert!(info.bytes_done > 0 && info.bytes_done < len, "{info:?}");
    assert!(!store.tr_states(run).unwrap().is_empty());
    assert!(stats.occurrences >= 1, "{stats:?}");
    let msgs = tr_messages(&store, run);
    find(&msgs, "1.4", Some(0x101), 5_403);
    assert!(
        store
            .tr_summary(run, &[0x101])
            .unwrap()
            .iter()
            .any(|s| s.indicator == Indicator::Continuity)
    );
}
