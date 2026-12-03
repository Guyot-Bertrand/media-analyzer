//! `BitrateObserver` (Tâche 11) : débits par PID sur la passe d'indexation — tranches de 100 ms
//! d'arrivée en base, parts en paquets, débit moyen du multiplex ramené à 188 octets par paquet,
//! minimum et maximum sur fenêtre glissante, série ramenée à N points ; parts seules sans base de
//! temps ; mémoire bornée.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::assert_is_empty
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use ma_io::testing::MemSource;
use ma_store::{
    BitrateStats, RunId, RunKind, RunStatus, SLICE_TICKS, Store, StoreError, StoreOptions,
    Workspace,
};
use ma_testkit::{
    corpus_file, corpus_file_if_present, manifest, tsduck_pid_mean_rates, tsduck_pid_stats,
};
use ma_tr101290::BitrateObserver;
use ma_ts::testutil::{packet, pat, pmt, psi_packets};
use ma_ts::{
    IndexOptions, PacketFormat, PacketObserver, ScanEvent, TsFile, TsIndex, probe,
    spawn_index_observed,
};

// ------------------------------------------------------------------ outils

fn temp_store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

fn begin(store: &Store, total: u64) -> RunId {
    store
        .begin_run(RunKind::Bitrate, String::new(), total)
        .unwrap()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Premier paquet (offset, numéro) de chaque tranche d'arrivée, relevé hors du compteur.
type FirstOfSlice = Arc<Mutex<BTreeMap<i64, (u64, u64)>>>;

/// `BitrateObserver` enveloppé : relève le premier paquet de chaque tranche.
struct Recorder {
    inner: BitrateObserver,
    first: FirstOfSlice,
}

impl PacketObserver for Recorder {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        if let (ScanEvent::Packet(p), Some(a)) = (ev, arrival) {
            lock(&self.first)
                .entry(a.div_euclid(SLICE_TICKS))
                .or_insert((p.offset, p.index));
        }
        self.inner.event(ev, arrival);
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.inner.publish(index, done)
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        self.inner.finish(index, end)
    }

    fn abort(&mut self, status: RunStatus) {
        self.inner.abort(status);
    }
}

/// Fichier indexé avec un `BitrateObserver` d'une nouvelle analyse ; rend aussi le premier
/// paquet de chaque tranche.
fn index_path(path: &Path) -> (Arc<Store>, RunId, FirstOfSlice) {
    let (file, format, start) = probe(path).unwrap();
    let len = std::fs::metadata(path).unwrap().len();
    let store = temp_store();
    let run = begin(&store, len);
    let first = FirstOfSlice::default();
    let obs = Recorder {
        inner: BitrateObserver::new(Arc::clone(&store), run, format),
        first: Arc::clone(&first),
    };
    let mut f =
        TsFile::start_observed(file, format, start, Arc::clone(&store), vec![Box::new(obs)]);
    f.join().unwrap();
    let info = store.run_info(RunKind::Bitrate).unwrap().unwrap();
    assert_eq!((info.run, info.status), (run, RunStatus::Complete));
    (store, run, first)
}

fn index_corpus(name: &str) -> (Arc<Store>, RunId, FirstOfSlice) {
    index_path(&corpus_file(name))
}

fn stats_of(name: &str) -> BitrateStats {
    let (store, run, _) = index_corpus(name);
    store.bitrate_stats(run, 10).unwrap()
}

fn rate_of(s: &BitrateStats, pid: u16) -> f64 {
    s.pids
        .iter()
        .find(|p| p.pid == pid)
        .and_then(|p| p.mean_bps)
        .unwrap_or_else(|| panic!("PID {pid:#x} sans débit : {s:?}"))
}

fn within(got: f64, want: f64, rel: f64) -> bool {
    (got - want).abs() <= want.abs() * rel
}

// ------------------------------------------------------------------ tests

#[ma_trace::covers("TS.BR.01")]
#[test]
fn cbr25_mean_rate_within_one_percent() {
    let e = manifest("ts_cbr25");
    let s = stats_of("ts_cbr25");
    let mux = s.mux_bps.expect("débit du multiplex");
    let want = e.muxrate().unwrap() as f64;
    assert!(within(mux, want, 0.01), "multiplex {mux} contre {want}");
    let video = rate_of(&s, 0x100);
    let want = e.expected_bps(0x100).unwrap() as f64;
    assert!(within(video, want, 0.01), "0x100 {video} contre {want}");
}

#[ma_trace::covers("TS.BR.01")]
#[test]
fn shares_sum_to_one_hundred_percent() {
    for name in ["ts_ref", "ts_tr", "mpts_tracks"] {
        let s = stats_of(name);
        assert!(s.total_packets > 0, "{name}");
        let sum: f64 = s.pids.iter().map(|p| p.share).sum();
        assert!((sum - 1.0).abs() < 1e-9, "{name} : Σ parts = {sum}");
        let packets: u64 = s.pids.iter().map(|p| p.packets).sum();
        assert_eq!(packets, s.total_packets, "{name}");
        // PID nul compris (part du bourrage), quand le fichier en a.
        let mux = s.mux_bps.expect(name);
        let sum: f64 = s.pids.iter().filter_map(|p| p.mean_bps).sum();
        assert!(
            within(sum, mux, 1e-9),
            "{name} : Σ débits {sum} contre {mux}"
        );
    }
}

/// Écart toléré face à `tsanalyze` : 1 %, ou 2 kb/s (PID de tables, très lents).
fn close_to_tsduck(got: f64, want: u64) -> bool {
    let d = (got - want as f64).abs();
    d * 100.0 <= want as f64 || d <= 2_000.0
}

#[test]
fn rates_match_tsanalyze() {
    let s = stats_of("ts_tr");
    let oracle = tsduck_pid_stats(&corpus_file("ts_tr"));
    assert!(!oracle.is_empty());
    for &(pid, bps, _) in &oracle {
        let got = rate_of(&s, pid);
        assert!(
            close_to_tsduck(got, bps),
            "PID {pid:#x} : {got} contre {bps} (tsanalyze)"
        );
    }
    // Les mêmes PID des deux côtés.
    let mut ours: Vec<u16> = s.pids.iter().map(|p| p.pid).collect();
    let mut theirs: Vec<u16> = oracle.iter().map(|o| o.0).collect();
    ours.sort_unstable();
    theirs.sort_unstable();
    assert_eq!(ours, theirs);
}

/// Paquets de 188 octets d'un fichier de `size` octets par période (synchro à `start`), écrits
/// dans un fichier temporaire : `tsanalyze` ne lit pas les paquets de 208 octets.
fn stripped_188(path: &Path, start: u64, size: usize) -> std::path::PathBuf {
    let data = std::fs::read(path).unwrap();
    let out: Vec<u8> = data[start as usize..]
        .chunks_exact(size)
        .flat_map(|c| c[..188].iter().copied())
        .collect();
    let dst = std::env::temp_dir().join(format!("ma-bitrate-188-{}.ts", std::process::id()));
    std::fs::write(&dst, out).unwrap();
    dst
}

/// C27 : en 204 et 208 octets, le débit du multiplex compte 188 octets par paquet, comme
/// `TSDuck` (sans cela, l'écart atteint 8,5 à 10,6 %). `TSDuck` lit le fichier de 204 octets tel
/// quel ; celui de 208 octets lui est donné ramené à 188 octets par paquet. Ces fichiers sont à
/// débit variable : la référence est le débit moyen selon la norme tiré des données de `TSDuck`
/// (`tsduck_pid_mean_rates`), et non le débit de `tsanalyze`, moyenne non pondérée des
/// intervalles de PCR (+1,4 % ici ; Tâche 13).
#[test]
fn mux_rate_counts_188_bytes_per_packet() {
    for name in ["ts204_h264", "ts208_h264"] {
        let path = corpus_file(name);
        let (_, format, start) = probe(&path).unwrap();
        let s = stats_of(name);
        let mux = s.mux_bps.expect(name);
        let oracle = if format == PacketFormat::Ts208 {
            let tmp = stripped_188(&path, start, format.size());
            let o = tsduck_pid_mean_rates(&tmp);
            std::fs::remove_file(tmp).unwrap();
            o
        } else {
            assert_eq!(format, PacketFormat::Rs204, "{name}");
            tsduck_pid_mean_rates(&path)
        };
        let want: f64 = oracle.iter().map(|o| o.1).sum();
        assert!(
            within(mux, want, 0.01),
            "{name} : multiplex {mux} contre {want} (TSDuck)"
        );
        for &(pid, bps) in &oracle {
            let got = rate_of(&s, pid);
            let d = (got - bps).abs();
            assert!(
                d * 100.0 <= bps || d <= 2_000.0,
                "{name} PID {pid:#x} : {got} contre {bps}"
            );
        }
    }
}

/// Série ramenée à `points` points de l'analyse de `name` : une valeur par PID à chaque point,
/// `total_bps` = leur somme ; le point du milieu porte la position du premier paquet de sa
/// première tranche. Rend le nombre de points.
fn check_series(name: &str, points: u32) -> usize {
    let (store, run, first) = index_corpus(name);
    let stats = store.bitrate_stats(run, 10).unwrap();
    let pids: Vec<u16> = stats.pids.iter().map(|p| p.pid).collect();
    let series = store.bitrate_series(run, &[], points).unwrap();
    let first = lock(&first);
    // Autant de points que demandé, ou une tranche par point si le fichier est plus court.
    assert_eq!(series.len(), first.len().min(points as usize), "{name}");
    for p in &series {
        let got: Vec<u16> = p.bps.iter().map(|b| b.0).collect();
        assert_eq!(got, pids, "{name} : {p:?}");
        let sum: f64 = p.bps.iter().map(|b| b.1).sum();
        assert!(within(sum, p.total_bps, 1e-9), "{name} : {p:?}");
    }
    let mid = &series[series.len() / 2];
    let want = first.get(&mid.slice_from).copied();
    assert_eq!(Some((mid.offset, mid.packet)), want, "{name} : {mid:?}");
    assert_eq!(mid.offset, mid.packet * 188, "{name}");
    // Les tranches couvrent toute l'arrivée relevée.
    assert_eq!(series[0].slice_from, *first.keys().next().unwrap());
    assert_eq!(
        series.last().unwrap().slice_to,
        *first.keys().last().unwrap() + 1
    );
    series.len()
}

/// TS.BR.02, côté moteur : une série par PID et un total, ramenés à 50 points. `ts_ref` ne dure
/// que 2 s (20 tranches) : 20 points ; `ts_tr` (20 s) en donne bien 50.
#[test]
fn series_has_one_series_per_pid_and_a_total() {
    assert_eq!(check_series("ts_ref", 50), 20);
    assert_eq!(check_series("ts_tr", 50), 50);
}

/// `tr_pid` : coupure de 6 s de 0x101 ⇒ minimum nul sur une fenêtre d'une seconde.
#[test]
fn min_max_on_one_second_window() {
    let s = stats_of("tr_pid");
    let p = s.pids.iter().find(|p| p.pid == 0x101).expect("0x101");
    let mean = p.mean_bps.unwrap();
    assert_eq!(p.min_bps, Some(0.0), "{p:?}");
    assert!(p.max_bps.unwrap() >= mean, "{p:?}");
}

/// Review Focus 1 : sans aucun PCR, les parts en paquets seulement, les bit/s à `None`.
#[test]
fn no_pcr_gives_shares_only() {
    let mut data = Vec::new();
    let streams: [(u8, u16, &[u8]); 1] = [(0x0F, 0x101, &[])];
    for k in 0..40u8 {
        for p in psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), k) {
            data.extend_from_slice(&p);
        }
        // PCR_PID annoncé (0x101), jamais porté.
        for p in psi_packets(0x1000, &pmt(1, 0, 0x101, &[], &streams), k) {
            data.extend_from_slice(&p);
        }
        for i in 0..6u8 {
            data.extend_from_slice(&packet(0x101, false, (k * 6 + i) & 0x0F, None, &[0; 184]));
        }
        for _ in 0..2 {
            data.extend_from_slice(&packet(0x1FFF, false, 0, None, &[0xFF; 184]));
        }
    }
    let len = data.len() as u64;
    let store = temp_store();
    let run = begin(&store, len);
    let index = Arc::new(TsIndex::new(PacketFormat::Ts188, len, Arc::clone(&store)));
    let obs = BitrateObserver::new(Arc::clone(&store), run, PacketFormat::Ts188);
    spawn_index_observed(
        Arc::new(MemSource::new(data)),
        0,
        index,
        IndexOptions::default(),
        Box::new(store.message_sink()),
        vec![Box::new(obs)],
    )
    .join()
    .unwrap();
    let s = store.bitrate_stats(run, 10).unwrap();
    assert_eq!(s.total_packets, 40 * 10);
    assert_eq!(s.mux_bps, None);
    let shares: Vec<(u16, u64, f64)> = s.pids.iter().map(|p| (p.pid, p.packets, p.share)).collect();
    assert_eq!(
        shares,
        vec![
            (0x0000, 40, 0.1),
            (0x0101, 240, 0.6),
            (0x1000, 40, 0.1),
            (0x1FFF, 80, 0.2)
        ]
    );
    assert!(
        s.pids
            .iter()
            .all(|p| p.mean_bps.is_none() && p.min_bps.is_none() && p.max_bps.is_none()),
        "{s:?}"
    );
    assert!(store.bitrate_series(run, &[], 50).unwrap().is_empty());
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
    kib * 1024
}

/// PERF.INDEX.02 avec le compteur actif : l'indexation de `uhd_big` (4 Go) reste sous 200 Mio.
#[test]
fn bitrate_memory_is_bounded() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    let before = vm_hwm();
    let (store, run, first) = index_path(&path);
    let after = vm_hwm();
    let s = store.bitrate_stats(run, 10).unwrap();
    eprintln!(
        "uhd_big : {} paquets, {} tranches, multiplex {:?} b/s, VmHWM {} → {} Mio (+{} Mio)",
        s.total_packets,
        lock(&first).len(),
        s.mux_bps,
        before >> 20,
        after >> 20,
        (after - before) >> 20
    );
    assert!(s.mux_bps.is_some());
    assert!(after - before < 200 << 20);
}
