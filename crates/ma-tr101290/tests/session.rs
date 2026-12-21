//! `TransportAnalysis` (Tâche 12) : analyses de transport lancées avec l'indexation ou à la
//! demande, réanalyse qui remplace la précédente (D4), annulable et suivie ; attente de l'index
//! complet ; rafale de réanalyses sans mélange d'analyses (Review Focus 2) ; minutages de
//! PERF.JOB.01.
//!
//! Minutages : les tests de PERF.JOB.01 mesurent l'annulation et les requêtes pendant une
//! réanalyse dont la source est bridée (`LatencySource`) ; aucune attente fixe là où une
//! condition observée suffit. Ils restent sensibles à une machine très chargée (bornes de la
//! fiche : 500 ms, 100 ms).

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ma_core::{Cause, Family, Indicator, IndicatorState, Param};
use ma_io::testing::{LatencySource, MemSource, TruncatingSource};
use ma_io::{IoError, ReadAt};
use ma_store::{
    BitrateStats, MessageFilter, PageFrom, ReadLane, RunId, RunKind, RunStatus, SeriesPoint, Store,
    StoreError, StoreOptions, StoredMessage, TrStateRow, TrSummaryRow, Workspace,
};
use ma_testkit::corpus_file;
use ma_tr101290::{
    AnalysisOptions, AnalyzeError, Launch, TrConfig, TrConfigError, TransportAnalysis,
    TransportFailure,
};
use ma_ts::{
    IndexError, IndexHandle, IndexOptions, PacketFormat, TsFile, TsIndex, probe,
    spawn_index_observed,
};

/// Borne des attentes de fin (jamais atteinte sur une machine saine).
const IDLE: Duration = Duration::from_secs(120);

// ------------------------------------------------------------------ outils

fn temp_store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

/// Les deux greffons lancés avec l'indexation (analyses d'ouverture) ; les réglages par défaut
/// les lancent à la demande depuis la mesure de la Tâche 14 (09 §1).
fn with_index() -> AnalysisOptions {
    AnalysisOptions {
        tr: Launch::WithIndex,
        bitrate: Launch::WithIndex,
        ..AnalysisOptions::default()
    }
}

fn on_demand() -> AnalysisOptions {
    AnalysisOptions {
        tr: Launch::OnDemand,
        bitrate: Launch::OnDemand,
        ..AnalysisOptions::default()
    }
}

/// Fichier du corpus ouvert comme `ma-open` le fait : `prepare`, indexation observée, `attach`
/// du lecteur direct ; indexation et analyses d'ouverture terminées.
struct Opened {
    ta: Arc<TransportAnalysis>,
    store: Arc<Store>,
    file: TsFile,
}

fn open(name: &str, opts: AnalysisOptions) -> Opened {
    let path = corpus_file(name);
    let (file, format, start) = probe(&path).unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    let store = temp_store();
    let (ta, observers) =
        TransportAnalysis::prepare(Arc::clone(&store), format, start, len, opts).unwrap();
    // Syntaxe en `Full` : l'analyse `Syntax` est ouverte par l'indexeur.
    let mut file = TsFile::start_with_syntax(
        file,
        format,
        start,
        Arc::clone(&store),
        observers,
        ma_ts::SyntaxLevel::Full,
    );
    ta.attach(Arc::clone(file.index()), file.reader());
    file.join().unwrap();
    assert!(ta.wait_idle(IDLE), "analyses d'ouverture non terminées");
    Opened { ta, store, file }
}

/// Indexation d'un tampon en mémoire par `src` (bridée ou non), analyses de `opts` greffées.
struct InMemory {
    ta: Arc<TransportAnalysis>,
    store: Arc<Store>,
    index: Arc<TsIndex>,
    handle: IndexHandle,
}

fn index_in_memory(
    src: Arc<dyn ReadAt>,
    chunk_size: usize,
    opts: AnalysisOptions,
    reader: impl FnOnce(&Arc<TsIndex>) -> Arc<dyn ReadAt>,
) -> InMemory {
    let store = temp_store();
    let len = src.len();
    let (ta, observers) =
        TransportAnalysis::prepare(Arc::clone(&store), PacketFormat::Ts188, 0, len, opts).unwrap();
    let index = Arc::new(TsIndex::new(PacketFormat::Ts188, len, Arc::clone(&store)));
    let reader = reader(&index);
    let handle = spawn_index_observed(
        src,
        0,
        Arc::clone(&index),
        IndexOptions {
            chunk_size,
            ..IndexOptions::default()
        },
        Box::new(store.message_sink()),
        observers,
    );
    ta.attach(Arc::clone(&index), reader);
    InMemory {
        ta,
        store,
        index,
        handle,
    }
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

/// Lecteur de réanalyse compté ; note si une lecture a eu lieu avant l'index complet.
struct Watched {
    inner: Box<dyn ReadAt>,
    index: OnceLock<Arc<TsIndex>>,
    reads: AtomicU64,
    early: AtomicBool,
}

impl Watched {
    fn new(inner: Box<dyn ReadAt>) -> Arc<Watched> {
        Arc::new(Watched {
            inner,
            index: OnceLock::new(),
            reads: AtomicU64::new(0),
            early: AtomicBool::new(false),
        })
    }

    fn reads(&self) -> u64 {
        self.reads.load(Ordering::SeqCst)
    }

    /// Attend que le lecteur ait fait plus de `n` lectures (borné).
    fn wait_reads_over(&self, n: u64) {
        let t0 = Instant::now();
        while self.reads() <= n {
            assert!(t0.elapsed() < IDLE, "la réanalyse ne lit pas");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

impl ReadAt for Watched {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if self.index.get().is_some_and(|ix| !ix.progress().complete) {
            self.early.store(true, Ordering::SeqCst);
        }
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.read_at(offset, buf)
    }
}

fn mem(name: &str) -> MemSource {
    MemSource::new(std::fs::read(corpus_file(name)).unwrap())
}

/// Messages TR 101 290 enregistrés (toutes analyses).
fn all_tr_messages(store: &Store) -> Vec<StoredMessage> {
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
        out.extend(page);
    }
    out
}

fn tr_messages(store: &Store, run: RunId) -> Vec<StoredMessage> {
    all_tr_messages(store)
        .into_iter()
        .filter(|m| m.run == run)
        .collect()
}

const CC_IDS: [&str; 2] = ["tr-cc-error", "tr-cc-duplicate"];

/// Occurrence comparée entre deux analyses (tout sauf l'analyse et le rang d'écriture).
type Occ = (
    String,
    Option<u16>,
    Option<u64>,
    Option<u64>,
    Option<u32>,
    Option<u16>,
    Option<i64>,
    Option<Cause>,
    Vec<(String, Param)>,
);

fn occ(m: &StoredMessage) -> Occ {
    (
        m.id.clone(),
        m.pid,
        m.packet,
        m.offset,
        m.decode_idx,
        m.program,
        m.arrival,
        m.cause,
        m.params.clone(),
    )
}

/// Résultats complets des analyses courantes.
#[derive(Debug, PartialEq)]
struct Snapshot {
    messages: Vec<Occ>,
    states: Vec<TrStateRow>,
    summary: Vec<TrSummaryRow>,
    rates: BitrateStats,
    series: Vec<SeriesPoint>,
}

fn run_of(ta: &TransportAnalysis, kind: RunKind) -> ma_store::RunInfo {
    ta.run(kind).unwrap().expect("analyse attendue")
}

fn snapshot(ta: &TransportAnalysis, store: &Store) -> Snapshot {
    let tr = run_of(ta, RunKind::Tr);
    assert_eq!(tr.status, RunStatus::Complete);
    let mut messages: Vec<Occ> = tr_messages(store, tr.run).iter().map(occ).collect();
    messages.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
    Snapshot {
        messages,
        states: ta.states().unwrap(),
        summary: ta.summary(&[]).unwrap(),
        rates: ta.bitrate_stats(Duration::from_secs(1)).unwrap(),
        series: ta.bitrate_series(&[], 10_000).unwrap(),
    }
}

/// (identifiant, PID, paquet) des occurrences.
fn keys(msgs: &[StoredMessage]) -> BTreeSet<(String, Option<u16>, Option<u64>)> {
    msgs.iter()
        .map(|m| (m.id.clone(), m.pid, m.packet))
        .collect()
}

// ------------------------------------------------------------------ réglages

/// `tr_cc` : la réanalyse sans 1.4 n'a plus aucun message 1.4, l'état de 1.4 est « désactivé »,
/// et toutes les autres occurrences sont celles de l'analyse d'ouverture.
/// Une analyse `Syntax` n'est pas une analyse de transport : demandée ici, elle est ignorée.
#[test]
fn syntax_kind_is_not_a_transport_analysis() {
    let o = open("tr_cc", with_index());
    let before = run_of(&o.ta, RunKind::Tr).run;
    // M4 (F8) : l'analyse `Syntax` est celle que l'indexeur ouvre à son lancement ; la
    // demander ici n'en ouvre pas d'autre.
    let syntax = o.store.current_run(RunKind::Syntax);
    assert!(syntax.is_some());
    o.ta.analyze(&[RunKind::Syntax], TrConfig::default())
        .unwrap();
    assert!(o.ta.wait_idle(IDLE));
    assert_eq!(run_of(&o.ta, RunKind::Tr).run, before);
    assert_eq!(o.store.current_run(RunKind::Syntax), syntax);
}

#[ma_trace::covers("TS.TR.CFG.01")]
#[test]
fn disabling_cc_removes_only_cc_errors_on_reanalysis() {
    let o = open("tr_cc", with_index());
    // C32 : relevé avant la réanalyse, qui supprime l'analyse d'ouverture à son lancement.
    let opening = tr_messages(&o.store, run_of(&o.ta, RunKind::Tr).run);
    assert!(opening.iter().any(|m| CC_IDS.contains(&m.id.as_str())));
    let others: BTreeSet<_> = keys(&opening)
        .into_iter()
        .filter(|k| !CC_IDS.contains(&k.0.as_str()))
        .collect();

    let cfg = TrConfig::default().with(Indicator::Continuity, false);
    o.ta.analyze(&[RunKind::Tr], cfg.clone()).unwrap();
    assert!(o.ta.wait_idle(IDLE));
    assert_eq!(o.ta.config(), cfg);
    let run = run_of(&o.ta, RunKind::Tr);
    assert_eq!(run.status, RunStatus::Complete);
    assert_eq!(run.config, cfg.to_text());

    let now = tr_messages(&o.store, run.run);
    assert!(!now.iter().any(|m| CC_IDS.contains(&m.id.as_str())));
    assert_eq!(keys(&now), others);
    let cc: Vec<_> =
        o.ta.states()
            .unwrap()
            .into_iter()
            .filter(|s| s.indicator == Indicator::Continuity)
            .collect();
    assert!(!cc.is_empty());
    assert!(
        cc.iter().all(|s| s.state == IndicatorState::Disabled),
        "{cc:?}"
    );
    assert!(
        o.ta.summary(&[])
            .unwrap()
            .iter()
            .all(|s| s.indicator != Indicator::Continuity)
    );
}

/// `tr_pid` : avec la limite par défaut (5 s), la coupure de 4 s de 0x101 ne donne pas de 1.6 ;
/// réanalysé avec une limite de 3 s, elle en donne un, pendant la coupure.
#[ma_trace::covers("TS.TR1.PID.01")]
#[ma_trace::covers("TS.TR.CFG.01")]
#[test]
fn reanalysis_with_3s_limit_flags_the_4s_cut() {
    // Coupures de 0x101 (manifeste) : paquets 8 066 à 18 705, puis 26 682 à 42 634.
    const FIRST_CUT: std::ops::Range<u64> = 8_066..18_705;
    let o = open("tr_pid", with_index());
    let missing = |run: RunId| -> Vec<u64> {
        tr_messages(&o.store, run)
            .iter()
            .filter(|m| m.id == "tr-pid-missing" && m.pid == Some(0x101))
            .filter_map(|m| m.packet)
            .collect()
    };
    let opening = missing(run_of(&o.ta, RunKind::Tr).run);
    assert_eq!(opening, [39_848], "1.6 à l'ouverture");

    let mut cfg = TrConfig::default();
    cfg.pid_missing = Duration::from_secs(3);
    o.ta.analyze(&[RunKind::Tr], cfg).unwrap();
    assert!(o.ta.wait_idle(IDLE));
    let run = run_of(&o.ta, RunKind::Tr);
    assert_eq!(run.status, RunStatus::Complete);
    let now = missing(run.run);
    assert_eq!(now.len(), 2, "un 1.6 par coupure : {now:?}");
    assert!(FIRST_CUT.contains(&now[0]), "{now:?}");
    // 3 s de silence de plus que le dernier paquet : bien après le début de la coupure.
    assert!(now[0] > FIRST_CUT.start + 7_000, "{now:?}");
    assert!(
        now[1] < opening[0],
        "la 2e coupure est vue plus tôt : {now:?}"
    );
}

// ------------------------------------------------------------------ égalité des passes

/// Configuration par défaut : la réanalyse (passe `observe`) rend exactement les occurrences
/// (image courante comprise), les états, les résumés et les débits de l'analyse d'ouverture.
#[test]
fn reanalysis_equals_opening_analysis() {
    for name in ["tr_sync", "tr_pcr", "ts_tr"] {
        let o = open(name, with_index());
        // C32 : relevé avant le lancement de la réanalyse.
        let opening = snapshot(&o.ta, &o.store);
        assert!(!opening.states.is_empty(), "{name}");
        assert!(opening.rates.total_packets > 0, "{name}");
        let before = (
            run_of(&o.ta, RunKind::Tr).run,
            run_of(&o.ta, RunKind::Bitrate).run,
        );
        o.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
            .unwrap();
        assert!(o.ta.wait_idle(IDLE));
        let after = (
            run_of(&o.ta, RunKind::Tr).run,
            run_of(&o.ta, RunKind::Bitrate).run,
        );
        assert!(after.0 > before.0 && after.1 > before.1, "{name}");
        assert_eq!(run_of(&o.ta, RunKind::Bitrate).status, RunStatus::Complete);
        let again = snapshot(&o.ta, &o.store);
        assert_eq!(again, opening, "{name}");
        if name != "ts_tr" {
            assert!(
                opening.messages.iter().any(|m| m.4.is_some()),
                "{name} : occurrences avec image"
            );
        }
    }
}

// ------------------------------------------------------------------ rafale (Review Focus 2)

fn storm_cfg(i: usize) -> TrConfig {
    if i.is_multiple_of(2) {
        TrConfig::default()
    } else {
        TrConfig::default().with(Indicator::Continuity, false)
    }
}

fn storm_kinds(i: usize) -> &'static [RunKind] {
    if i.is_multiple_of(3) {
        &[RunKind::Tr, RunKind::Bitrate]
    } else {
        &[RunKind::Tr]
    }
}

/// 20 réanalyses en rafale, réglages alternés, la moitié pendant l'indexation (analyses
/// d'ouverture en cours), l'autre moitié chacune pendant la lecture de la précédente : une seule
/// analyse par genre en base, celle des derniers réglages ; aucun message, état, résumé,
/// histogramme ni tranche d'une autre analyse (ni de l'indexation, ni de l'autre genre).
#[test]
fn reanalysis_storm_never_mixes_runs() {
    let data = mem("tr_cc");
    let watched = Watched::new(Box::new(mem("tr_cc")));
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        bytes_per_s: data.len() * 2, // ≈ 0,5 s d'indexation
        inner: data,
    });
    let w = Arc::clone(&watched);
    let m = index_in_memory(src, 64 << 10, with_index(), move |_| w);

    let mut last = 0;
    for i in 0..10 {
        m.ta.analyze(storm_kinds(i), storm_cfg(i)).unwrap();
        last = i;
    }
    assert!(!m.index.progress().complete, "rafale pendant l'indexation");
    m.handle.join().unwrap();
    for i in 10..20 {
        let reads = watched.reads();
        m.ta.analyze(storm_kinds(i), storm_cfg(i)).unwrap();
        // La réanalyse lit : la suivante la remplace en cours de lecture.
        watched.wait_reads_over(reads);
        last = i;
    }
    assert!(m.ta.wait_idle(IDLE));

    let cfg = storm_cfg(last);
    assert_eq!(m.ta.config(), cfg);
    let tr = run_of(&m.ta, RunKind::Tr);
    let br = run_of(&m.ta, RunKind::Bitrate);
    assert_eq!(tr.status, RunStatus::Complete);
    assert_eq!(br.status, RunStatus::Complete);
    assert_eq!(tr.config, cfg.to_text());
    assert_eq!(m.store.current_run(RunKind::Tr), Some(tr.run));
    assert_eq!(m.store.current_run(RunKind::Bitrate), Some(br.run));

    // Aucune ligne d'une autre analyse, de l'indexation (0) ni de l'autre genre.
    for r in 0..=tr.run.max(br.run) {
        if r != tr.run {
            assert!(m.store.tr_states(r).unwrap().is_empty(), "états de {r}");
            assert!(
                m.store.tr_summary(r, &[]).unwrap().is_empty(),
                "résumé de {r}"
            );
            for ind in Indicator::ALL {
                assert!(
                    m.store
                        .tr_histogram(r, ind, None, 10)
                        .unwrap()
                        .iter()
                        .all(|&n| n == 0),
                    "histogramme de {r}"
                );
            }
        }
        if r != br.run {
            let s = m.store.bitrate_stats(r, 10).unwrap();
            assert!(s.total_packets == 0 && s.pids.is_empty(), "débits de {r}");
            assert!(m.store.bitrate_series(r, &[], 10).unwrap().is_empty());
        }
    }
    let runs: BTreeSet<RunId> = all_tr_messages(&m.store).iter().map(|x| x.run).collect();
    assert!(runs.iter().all(|&r| r == 0 || r == tr.run), "{runs:?}");
    let msgs = tr_messages(&m.store, tr.run);
    assert!(!msgs.iter().any(|x| CC_IDS.contains(&x.id.as_str())));
    let states = m.ta.states().unwrap();
    assert!(
        states
            .iter()
            .filter(|s| s.indicator == Indicator::Continuity)
            .all(|s| s.state == IndicatorState::Disabled)
    );

    // Les résultats sont ceux d'une analyse seule avec ces réglages.
    let storm = snapshot(&m.ta, &m.store);
    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], cfg).unwrap();
    assert!(m.ta.wait_idle(IDLE));
    assert_eq!(snapshot(&m.ta, &m.store), storm);
}

// ------------------------------------------------------------------ PERF.JOB.01

/// Lectures d'une passe complète de `tr_cc` et `ts_tr` (10 Mo) : 3 blocs de 4 Mio, au moins.
const FULL_PASS_READS: u64 = 3;

/// Fichier indexé à l'ouverture sans analyse, réanalyse lue par une source bridée (`latency`
/// par bloc de 4 Mio : 3 blocs pour les 10 Mo de `ts_tr`/`tr_cc`).
fn throttled_reanalysis(name: &str, latency: Duration) -> (Opened, Arc<Watched>) {
    let o = open(name, on_demand());
    let slow = LatencySource::new(mem(name), latency);
    let watched = Watched::new(Box::new(slow));
    o.ta.attach(
        Arc::clone(o.file.index()),
        Arc::clone(&watched) as Arc<dyn ReadAt>,
    );
    o.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    (o, watched)
}

/// Annulation d'une réanalyse en cours de lecture : `run(Tr)` est `Cancelled` moins de 500 ms
/// après `cancel`, les états et résumés partiels restent lisibles.
#[ma_trace::covers("PERF.JOB.01")]
#[test]
fn reanalysis_cancel_under_500ms() {
    // 1,2 s par bloc : passe de plus de 3 s.
    let (o, watched) = throttled_reanalysis("tr_cc", Duration::from_millis(1_200));
    // Premier bloc traité, deuxième en lecture : passe en cours.
    watched.wait_reads_over(1);
    assert_eq!(run_of(&o.ta, RunKind::Tr).status, RunStatus::Running);

    let t0 = Instant::now();
    o.ta.cancel();
    while run_of(&o.ta, RunKind::Tr).status != RunStatus::Cancelled {
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "annulation trop lente"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(run_of(&o.ta, RunKind::Bitrate).status, RunStatus::Cancelled);

    // Le fil s'arrête au bloc suivant ; les résultats partiels restent, l'état aussi.
    assert!(o.ta.wait_idle(IDLE));
    assert_eq!(run_of(&o.ta, RunKind::Tr).status, RunStatus::Cancelled);
    assert!(!o.ta.states().unwrap().is_empty());
    let summary = o.ta.summary(&[]).unwrap();
    assert!(
        summary.iter().any(|s| s.indicator == Indicator::Continuity),
        "{summary:?}"
    );
    // Le fil s'est arrêté au bloc en lecture lors de l'annulation : une passe allée au bout en
    // aurait lu au moins 3, et son avancement serait la taille du fichier.
    assert_eq!(watched.reads(), 2, "la passe n'a pas été arrêtée");
    let run = run_of(&o.ta, RunKind::Tr);
    assert!(run.bytes_done < run.bytes_total, "{run:?}");
}

/// Repère : une passe complète lit bien plus de 2 blocs (sinon l'affirmation du test
/// d'annulation ne prouverait rien).
#[test]
fn full_pass_reads_three_blocks() {
    let (o, watched) = throttled_reanalysis("tr_cc", Duration::ZERO);
    assert!(o.ta.wait_idle(IDLE));
    assert_eq!(run_of(&o.ta, RunKind::Tr).status, RunStatus::Complete);
    assert!(watched.reads() >= FULL_PASS_READS, "{}", watched.reads());
}

/// Pendant une réanalyse bridée, les requêtes de navigation (AU, image courante, alignement, page
/// de messages) répondent chacune en moins de 100 ms : au moins 500, et tant que deux blocs de la
/// réanalyse n'ont pas été traités (analyse et envois à l'écrivain pendant les requêtes).
#[ma_trace::covers("PERF.JOB.01")]
#[test]
fn index_queries_stay_under_100ms_during_reanalysis() {
    let (o, watched) = throttled_reanalysis("ts_tr", Duration::from_millis(80));
    watched.wait_reads_over(0);
    let first = watched.reads();
    let t_start = Instant::now();
    let index = o.file.index();
    let (pid, _) = index.videos()[0];
    let frames = index.with_video(pid, ma_ts::VideoIndex::published).unwrap();
    assert!(frames > 0);
    let program = index.structure().programs[0].number;
    let len = index.progress().bytes_total;
    let mut worst = Duration::ZERO;
    let mut i = 0u32;
    // Lecture n° `first + 2` commencée : les blocs `first` et `first + 1` ont été traités.
    while i < 500 || watched.reads() < first + 2 {
        assert!(t_start.elapsed() < IDLE, "la réanalyse n'avance pas");
        let k = i.wrapping_mul(7_919) % frames;
        let t0 = Instant::now();
        match i % 4 {
            0 => assert!(index.au(pid, k).unwrap().is_some()),
            1 => {
                index
                    .frame_at(ReadLane::Query, program, u64::from(i) * 7_919 % len, true)
                    .unwrap();
            }
            2 => {
                index.aligned(pid, k).unwrap();
            }
            _ => {
                o.store
                    .messages(&MessageFilter::default(), PageFrom::Start, 100)
                    .unwrap();
            }
        }
        let took = t0.elapsed();
        worst = worst.max(took);
        assert!(took < Duration::from_millis(100), "requête {i} : {took:?}");
        i += 1;
    }
    eprintln!(
        "{i} requêtes, la plus lente : {worst:?} ; lectures {first} → {}",
        watched.reads()
    );
    o.ta.cancel();
    assert!(o.ta.wait_idle(IDLE));
}

// ------------------------------------------------------------------ lancement

/// Réanalyse demandée pendant l'indexation : sa lecture ne commence qu'à l'index complet, et son
/// résultat est celui d'une réanalyse lancée après coup.
#[test]
fn reanalysis_waits_for_indexing() {
    let data = mem("ts_tr");
    let watched = Watched::new(Box::new(mem("ts_tr")));
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        bytes_per_s: data.len() * 2,
        inner: data,
    });
    let w = Arc::clone(&watched);
    let m = index_in_memory(src, 64 << 10, with_index(), move |ix| {
        w.index.set(Arc::clone(ix)).unwrap();
        w
    });
    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    assert!(
        !m.index.progress().complete,
        "réanalyse lancée pendant l'indexation"
    );
    m.handle.join().unwrap();
    assert!(m.ta.wait_idle(IDLE));
    assert!(watched.reads() > 0, "la réanalyse a lu");
    assert!(
        !watched.early.load(Ordering::SeqCst),
        "lecture avant l'index complet"
    );
    let during = snapshot(&m.ta, &m.store);

    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    assert!(m.ta.wait_idle(IDLE));
    assert_eq!(snapshot(&m.ta, &m.store), during);
}

/// Greffons à la demande : aucune analyse à l'ouverture (ni état, ni débit) ; une analyse lancée
/// par `analyze` ne concerne que le genre demandé.
#[test]
fn on_demand_launch_does_nothing_until_asked() {
    let (ta, observers) =
        TransportAnalysis::prepare(temp_store(), PacketFormat::Ts188, 0, 1_000, on_demand())
            .unwrap();
    assert!(observers.is_empty());
    drop(ta);

    let o = open("ts_tr", on_demand());
    assert_eq!(o.ta.run(RunKind::Tr).unwrap(), None);
    assert_eq!(o.ta.run(RunKind::Bitrate).unwrap(), None);
    assert!(o.ta.states().unwrap().is_empty());
    assert!(o.ta.summary(&[]).unwrap().is_empty());
    assert_eq!(
        o.ta.bitrate_stats(Duration::from_secs(1))
            .unwrap()
            .total_packets,
        0
    );
    assert!(o.ta.bitrate_series(&[], 10).unwrap().is_empty());
    assert!(o.ta.pcr_info(0x201, 10).unwrap().is_empty());
    assert!(
        o.ta.histogram(Indicator::Continuity, None, 10)
            .unwrap()
            .is_empty()
    );

    o.ta.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
    assert!(o.ta.wait_idle(IDLE));
    assert_eq!(run_of(&o.ta, RunKind::Tr).status, RunStatus::Complete);
    assert!(!o.ta.states().unwrap().is_empty());
    assert!(!o.ta.pcr_info(0x201, 10).unwrap().is_empty());
    assert_eq!(o.ta.run(RunKind::Bitrate).unwrap(), None);
    assert_eq!(
        o.ta.bitrate_stats(Duration::from_secs(1))
            .unwrap()
            .total_packets,
        0
    );
}

/// Indexation en échec (fichier tronqué) sans greffon d'ouverture : une réanalyse demandée ne
/// reste pas en attente, elle finit `Failed` en temps borné (`TsIndex::pass_ended`).
#[test]
fn reanalysis_fails_when_indexing_fails_without_opening_analyses() {
    let data = mem("ts_tr");
    let cut = data.len() / 2;
    let src: Arc<dyn ReadAt> = Arc::new(TruncatingSource::new(data, cut));
    let m = index_in_memory(src, 64 << 10, on_demand(), |_| {
        Arc::new(mem("ts_tr")) as Arc<dyn ReadAt>
    });
    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    assert!(m.handle.join().is_err(), "indexation en échec");
    assert!(!m.index.progress().complete && m.index.pass_ended());
    let t0 = Instant::now();
    assert!(
        m.ta.wait_idle(Duration::from_secs(10)),
        "réanalyse restée en attente"
    );
    eprintln!("fin de la réanalyse après l'échec : {:?}", t0.elapsed());
    for kind in [RunKind::Tr, RunKind::Bitrate] {
        assert_eq!(run_of(&m.ta, kind).status, RunStatus::Failed, "{kind:?}");
    }
    let failure = m.ta.failure();
    assert!(
        matches!(failure, Some(TransportFailure::Unindexed)),
        "{failure:?}"
    );
}

/// L'écrivain arrêté sur une erreur pendant une réanalyse : elle finit sans `Complete`, et sa
/// cause est la base (`WriterFailed`), jamais une lecture.
#[test]
fn writer_failure_is_kept_as_the_failure_cause() {
    let (o, watched) = throttled_reanalysis("tr_cc", Duration::from_millis(300));
    assert!(o.ta.failure().is_none());
    watched.wait_reads_over(1);
    // Même ligne deux fois : clé primaire violée, l'écrivain s'arrête.
    o.store.put_frames(999, 0, 4, vec![0; 4]).unwrap();
    let _ = o.store.put_frames(999, 0, 4, vec![0; 4]);
    assert!(o.store.flush().is_err());
    assert!(o.ta.wait_idle(IDLE));
    let failure = o.ta.failure();
    assert!(
        matches!(
            failure,
            Some(TransportFailure::Store(StoreError::WriterFailed(_)))
        ),
        "{failure:?}"
    );
}

/// Indexation annulée (sans `discard` de la base), avec ou sans greffons d'ouverture : la
/// réanalyse demandée pendant l'indexation finit `Cancelled`, pas `Failed` (la passe n'a pas
/// échoué).
#[test]
fn reanalysis_is_cancelled_when_indexing_is_cancelled() {
    for opts in [with_index(), on_demand()] {
        reanalysis_after_cancelled_indexing(opts);
    }
}

fn reanalysis_after_cancelled_indexing(opts: AnalysisOptions) {
    let data = mem("ts_tr");
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        bytes_per_s: data.len() / 4,
        inner: data,
    });
    let m = index_in_memory(src, 64 << 10, opts, |_| {
        Arc::new(mem("ts_tr")) as Arc<dyn ReadAt>
    });
    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    m.handle.cancel();
    assert!(matches!(m.handle.join(), Err(IndexError::Cancelled)));
    assert!(!m.index.progress().complete && m.index.pass_ended());
    assert!(!m.store.is_discarded());
    assert!(
        m.ta.wait_idle(Duration::from_secs(10)),
        "réanalyse restée en attente"
    );
    for kind in [RunKind::Tr, RunKind::Bitrate] {
        assert_eq!(run_of(&m.ta, kind).status, RunStatus::Cancelled, "{kind:?}");
    }
}

/// Réglages par défaut : lancement à la demande pour les deux greffons, fixé par la mesure de la
/// Tâche 14 (règle des 10 %, 09 §1) : aucun observateur greffé, aucune analyse en base.
#[test]
fn default_options_launch_on_demand() {
    let o = AnalysisOptions::default();
    assert_eq!(o.tr, Launch::OnDemand);
    assert_eq!(o.bitrate, Launch::OnDemand);
    assert_eq!(o.config, TrConfig::default());
    let store = temp_store();
    let (ta, observers) =
        TransportAnalysis::prepare(Arc::clone(&store), PacketFormat::Ts188, 0, 1_000, o).unwrap();
    assert!(observers.is_empty());
    assert!(ta.run(RunKind::Tr).unwrap().is_none());
    assert!(ta.run(RunKind::Bitrate).unwrap().is_none());
    // Avec l'indexation : un observateur par greffon.
    let (_ta, observers) =
        TransportAnalysis::prepare(temp_store(), PacketFormat::Ts188, 0, 1_000, with_index())
            .unwrap();
    assert_eq!(observers.len(), 2);
}

// ------------------------------------------------------------------ analyse lancée identifiée

/// `analyze` rend l'analyse commencée de chaque genre : ce sont les analyses courantes de la base
/// dès son retour.
#[test]
fn analyze_returns_the_runs_it_started() {
    let o = open("ts_ref", on_demand());
    let runs =
        o.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
            .unwrap();
    assert_eq!(runs.len(), 2);
    for (kind, run) in &runs {
        assert_eq!(o.store.current_run(*kind), Some(*run), "{kind:?}");
    }
    let kinds: Vec<RunKind> = runs.iter().map(|r| r.0).collect();
    assert_eq!(kinds, [RunKind::Tr, RunKind::Bitrate]);
    // Genre répété, `Syntax` ignorée : une analyse par genre de transport.
    let again =
        o.ta.analyze(
            &[RunKind::Tr, RunKind::Syntax, RunKind::Tr],
            TrConfig::default(),
        )
        .unwrap();
    assert_eq!(again.len(), 1);
    assert_eq!(o.store.current_run(RunKind::Tr), Some(again[0].1));
    assert_ne!(again[0].1, runs[0].1);
    assert!(o.ta.wait_idle(IDLE));
}

/// Configuration invalide : refusée par `analyze` (`AnalyzeError::Config`), aucune analyse
/// commencée.
#[test]
fn analyze_refuses_an_invalid_config() {
    let o = open("ts_ref", on_demand());
    let mut bad = TrConfig::default();
    bad.pat_interval = Duration::ZERO;
    let r = o.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], bad);
    assert!(
        matches!(
            r,
            Err(AnalyzeError::Config(TrConfigError::ZeroDuration {
                field: "pat_interval"
            }))
        ),
        "{r:?}"
    );
    assert_eq!(o.store.current_run(RunKind::Tr), None);
    assert_eq!(o.store.current_run(RunKind::Bitrate), None);
    // Erreur de la base : `AnalyzeError::Store`.
    o.store.discard();
    assert!(matches!(
        o.ta.analyze(&[RunKind::Tr], TrConfig::default()),
        Err(AnalyzeError::Store(StoreError::Discarded))
    ));
}

/// `prepare` refuse une configuration invalide (`AnalyzeError::Config`), lancement avec
/// l'indexation comme à la demande : aucune analyse commencée, aucune fenêtre ramenée en silence.
#[test]
fn prepare_refuses_an_invalid_config() {
    for launch in [Launch::WithIndex, Launch::OnDemand] {
        let mut config = TrConfig::default();
        config.mean_rate_window = Duration::from_secs(601);
        let store = temp_store();
        let r = TransportAnalysis::prepare(
            Arc::clone(&store),
            PacketFormat::Ts188,
            0,
            1_000,
            AnalysisOptions {
                config,
                tr: launch,
                bitrate: launch,
                ..AnalysisOptions::default()
            },
        );
        assert!(
            matches!(
                r,
                Err(AnalyzeError::Config(TrConfigError::MeanRateWindowTooLong { max }))
                    if max == Duration::from_secs(600)
            ),
            "{launch:?}"
        );
        assert_eq!(store.current_run(RunKind::Tr), None);
        assert_eq!(store.current_run(RunKind::Bitrate), None);
    }
}

/// L'attente de l'index complet ne sonde pas : pendant une indexation ralentie à environ 1 s, le
/// fil de réanalyse se réveille au plus une fois par tranche de 100 ms (fin de passe notifiée,
/// annulation consultée entre deux tranches), plus une marge : environ 15, contre environ 500
/// avec l'ancien sondage de 2 ms. La borne suit la durée réelle de l'indexation (machine
/// chargée).
#[test]
fn reanalysis_waits_without_polling() {
    let data = mem("ts_tr");
    let src: Arc<dyn ReadAt> = Arc::new(Throttled {
        bytes_per_s: data.len(),
        inner: data,
    });
    let m = index_in_memory(src, 64 << 10, on_demand(), |_| {
        Arc::new(mem("ts_tr")) as Arc<dyn ReadAt>
    });
    let t0 = Instant::now();
    m.ta.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    m.handle.join().unwrap();
    let indexed = t0.elapsed();
    assert!(m.ta.wait_idle(IDLE));
    let wakeups = m.ta.index_wakeups();
    eprintln!("indexation {indexed:?}, réveils de l'attente : {wakeups}");
    assert!(indexed >= Duration::from_millis(500), "{indexed:?}");
    let bound = u64::try_from(indexed.as_millis() / 100).unwrap_or(u64::MAX) + 5;
    assert!(wakeups <= bound, "{wakeups} réveils (borne {bound})");
    for kind in [RunKind::Tr, RunKind::Bitrate] {
        assert_eq!(run_of(&m.ta, kind).status, RunStatus::Complete, "{kind:?}");
    }
}
