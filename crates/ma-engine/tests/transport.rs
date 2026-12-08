//! Lancement des analyses (option C), API TR 101 290 et débits de l'analyse reflétée, résultats
//! partiels, annulation, relance sans accumulation de fils (PERF.JOB.01, TS.TR.PARTIAL.01).

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    FAKE_TRACK, TestEngine, WAIT, engine_with_fake, engine_with_hooks, fake_file, wait_index,
    wait_job, wait_state,
};
use ma_decode::fake::FakeSource;
use ma_engine::api::{
    AnalysisKind, AnalysisRef, AnalysisStatus, ApiError, BitrateView, DecodeModeName, Event,
    FrameRequest, IndicatorStateName, JobId, JobInfo, JobKind, JobResult, JobState, JobStep,
    LaunchPolicy, NavMode, NotReadyReason, Reply, RunState, SessionId, SessionState, TrDashboard,
};
use ma_engine::{Engine, MAX_WINDOW, QUERY_BUDGET, TestHooks};
use ma_io::{IoError, ReadAt};
use ma_open::{BackgroundReader, OpenOptions, Registry};
use ma_store::{MessageFilter, RunKind};
use ma_testkit::{corpus_file, corpus_file_if_present, manifest};

/// Lecteur des passes de fond ralenti : `per_mib` par Mio lu (l'indexation n'est pas touchée).
struct Slow {
    inner: Arc<dyn ReadAt>,
    per_mib: Duration,
}

impl ReadAt for Slow {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        #[expect(clippy::cast_precision_loss, reason = "délai de test")]
        let mib = buf.len() as f64 / f64::from(1 << 20);
        std::thread::sleep(self.per_mib.mul_f64(mib));
        self.inner.read_at(offset, buf)
    }
}

/// Crochets : analyses lues à `per_mib` par Mio (par-dessus la barrière du moteur).
fn slowed(per_mib: Duration) -> TestHooks {
    TestHooks {
        registry: Some(Arc::new(move |o: OpenOptions| {
            let gate = o.background_reader.clone();
            let wrap: BackgroundReader = Arc::new(move |r| {
                let r = match &gate {
                    Some(g) => g(r),
                    None => r,
                };
                Arc::new(Slow { inner: r, per_mib }) as Arc<dyn ReadAt>
            });
            Registry::mvp_opts(OpenOptions {
                background_reader: Some(wrap),
                ..o
            })
        })),
        ..TestHooks::default()
    }
}

/// Analyse de `tr_cc` (10 Mo) ralentie à environ 5 s.
fn five_seconds() -> TestHooks {
    slowed(Duration::from_millis(500))
}

fn delayed_commits(delay: Duration) -> TestHooks {
    TestHooks {
        store_options: Some(Arc::new(move |o: &mut ma_store::StoreOptions| {
            o.commit_delay = delay;
        })),
        ..TestHooks::default()
    }
}

fn open(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    s
}

fn open_indexed(t: &TestEngine, name: &str) -> SessionId {
    let s = open(t, &corpus_file(name));
    wait_index(t, &t.rx);
    s
}

/// Valeur d'une réponse, en prenant le résultat d'une réponse différée.
fn value<T>(
    t: &Engine,
    s: SessionId,
    r: Result<Reply<T>, ApiError>,
    unwrap: fn(JobResult) -> Option<T>,
) -> T {
    match r.expect("requête") {
        Reply::Ready { session, value } => {
            assert_eq!(session, s);
            value
        }
        Reply::Deferred { session, job } => {
            assert_eq!(session, s);
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(a) => return unwrap(a.value).expect("résultat d'une autre requête"),
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

fn dashboard(t: &Engine, s: SessionId) -> TrDashboard {
    value(t, s, t.tr_dashboard(s, Vec::new()), |r| match r {
        JobResult::TrDashboard { value } => Some(value),
        _ => None,
    })
}

fn bitrate(t: &Engine, s: SessionId) -> BitrateView {
    value(t, s, t.bitrate_stats(s, 1_000), |r| match r {
        JobResult::BitrateStats { value } => Some(value),
        _ => None,
    })
}

fn statuses(t: &Engine, s: SessionId) -> Vec<AnalysisStatus> {
    t.analyses(s).expect("analyses").value
}

fn status(t: &Engine, s: SessionId, kind: AnalysisKind) -> AnalysisStatus {
    statuses(t, s)
        .into_iter()
        .find(|a| a.kind == kind)
        .expect("genre listé")
}

/// Tâches de la session hors indexation, par identifiant.
fn analysis_jobs(t: &Engine, s: SessionId) -> Vec<JobInfo> {
    t.jobs(s)
        .expect("tâches")
        .value
        .into_iter()
        .filter(|j| j.kind != JobKind::Index)
        .collect()
}

fn start(t: &Engine, s: SessionId, kinds: &[AnalysisKind]) -> Vec<JobId> {
    let a = t.start_analysis(s, kinds.to_vec()).expect("lancement");
    assert_eq!(a.session, s);
    a.value
}

fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Lit les événements jusqu'à `Job { job, state }` ; échoue au-delà de [`WAIT`].
fn wait_job_state(t: &TestEngine, job: JobId, state: JobState) -> JobInfo {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e =
            t.rx.recv_timeout(left)
                .unwrap_or_else(|| panic!("pas d'état {state:?} de la tâche {job:?}"));
        if let Event::Job { job: info } = e
            && info.id == job
            && info.state == state
        {
            return info;
        }
    }
}

fn session_of<T>(r: &Reply<T>) -> SessionId {
    match *r {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
    }
}

fn hooked_mode(mode: DecodeModeName) -> TestHooks {
    TestHooks {
        decode_mode: Some(Arc::new(move || mode)),
        ..TestHooks::default()
    }
}

fn set_launch(t: &Engine, policy: LaunchPolicy) {
    let mut st = t.settings();
    st.analysis.launch = policy;
    t.set_settings(st).expect("réglages");
}

#[test]
fn launch_policy_table() {
    use DecodeModeName::{Hardware, Software};
    use LaunchPolicy::{Always, Auto, OnDemand};
    let table = [
        (Auto, Hardware, true),
        (Auto, Software, false),
        (OnDemand, Hardware, false),
        (OnDemand, Software, false),
        (Always, Hardware, true),
        (Always, Software, true),
    ];
    for name in ["ts_ref", "es_h264"] {
        let (kinds, launched_jobs) = if name == "ts_ref" {
            (
                vec![
                    AnalysisKind::Tr,
                    AnalysisKind::Bitrate,
                    AnalysisKind::Syntax,
                ],
                vec![JobKind::Transport, JobKind::SyntaxCheck],
            )
        } else {
            (vec![AnalysisKind::Syntax], vec![JobKind::SyntaxCheck])
        };
        for (policy, mode, launches) in table {
            let case = format!("{name} {policy:?} {mode:?}");
            let t = engine_with_hooks(hooked_mode(mode));
            set_launch(&t, policy);
            let s = open(&t, &corpus_file(name));
            assert!(
                wait_until(WAIT, || statuses(&t, s)[0].auto.is_some()),
                "{case} : aucune décision"
            );
            assert!(statuses(&t, s).iter().all(|a| a.auto == Some(launches)));
            let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
            let announced: Vec<Vec<AnalysisKind>> = std::iter::from_fn(|| t.rx.try_recv())
                .filter_map(|e| match e {
                    Event::AnalysisAvailable { session, kinds } if session == s => Some(kinds),
                    _ => None,
                })
                .collect();
            if launches {
                assert_eq!(jobs, launched_jobs, "{case}");
                assert!(announced.is_empty(), "{case} : {announced:?}");
            } else {
                assert!(jobs.is_empty(), "{case} : {jobs:?}");
                assert_eq!(announced, vec![kinds.clone()], "{case}");
            }
        }
    }
}

#[test]
fn decision_waits_for_the_decode_mode() {
    // Mode imposé : `Unknown` (0), puis `Hardware` (1).
    let mode = Arc::new(AtomicU8::new(0));
    let hook = {
        let mode = Arc::clone(&mode);
        TestHooks {
            decode_mode: Some(Arc::new(move || match mode.load(Ordering::Acquire) {
                0 => DecodeModeName::Unknown,
                _ => DecodeModeName::Hardware,
            })),
            ..TestHooks::default()
        }
    };
    let t = engine_with_hooks(hook);
    let s = open_indexed(&t, "ts_ref");
    std::thread::sleep(Duration::from_millis(300));
    assert!(statuses(&t, s).iter().all(|a| a.auto.is_none()));
    assert_eq!(analysis_jobs(&t, s), Vec::<JobInfo>::new());
    mode.store(1, Ordering::Release);
    assert!(
        wait_until(Duration::from_secs(5), || status(&t, s, AnalysisKind::Tr)
            .auto
            == Some(true)),
        "décision non prise une fois le mode connu"
    );
    let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
    assert_eq!(jobs, vec![JobKind::Transport, JobKind::SyntaxCheck]);

    // Sans crochet : le mode du service d'images, connu à la 1re image décodée.
    let src = FakeSource::closed_gops(3, 10, 2);
    let t = engine_with_fake(&src, true);
    let s = open(&t, &fake_file(t.files.path(), &src));
    wait_index(&t, &t.rx);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(&t, s, AnalysisKind::Tr).auto, None);
    let ticket = t
        .request_frame(
            s,
            FrameRequest {
                video: FAKE_TRACK,
                pres_idx: 0,
                region: None,
                out_w: 64,
                out_h: 36,
            },
        )
        .expect("demande d'image")
        .value;
    assert!(wait_until(WAIT, || t
        .wait_frame(s, ticket, QUERY_BUDGET)
        .expect("issue")
        .value
        .is_some()));
    assert!(
        wait_until(Duration::from_secs(5), || status(&t, s, AnalysisKind::Tr)
            .auto
            == Some(true)),
        "décision non prise à la 1re image décodée (matériel)"
    );
    // Média factice : aucune analyse disponible, aucune tâche.
    assert!(statuses(&t, s).iter().all(|a| !a.available));
    assert_eq!(analysis_jobs(&t, s), Vec::<JobInfo>::new());
}

#[test]
fn transport_answers_name_their_session() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "ts_ref");
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr, AnalysisKind::Bitrate])
            .expect("lancement")
            .session,
        s
    );
    assert_eq!(t.analyses(s).expect("analyses").session, s);
    assert_eq!(
        session_of(&t.tr_dashboard(s, Vec::new()).expect("tableau")),
        s
    );
    assert_eq!(
        session_of(
            &t.tr_histogram(s, "1.4".into(), None, 16)
                .expect("histogramme")
        ),
        s
    );
    assert_eq!(session_of(&t.pcr_info(s, 0x100, 16).expect("PCR")), s);
    assert_eq!(session_of(&t.bitrate_stats(s, 1_000).expect("débits")), s);
    assert_eq!(
        session_of(&t.bitrate_series(s, Vec::new(), 16).expect("série")),
        s
    );
    assert_eq!(
        t.tr_histogram(s, "9.9".into(), None, 16),
        Err(ApiError::InvalidRequest {
            field: "indicator".into()
        })
    );
    assert_eq!(
        t.start_analysis(s, Vec::new()),
        Err(ApiError::InvalidRequest {
            field: "kinds".into()
        })
    );
    let u = open(&t, &corpus_file("ts_ref"));
    let closed = ApiError::SessionClosed { session: s };
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr]).unwrap_err(),
        closed
    );
    assert_eq!(t.analyses(s).unwrap_err(), closed);
    assert_eq!(t.tr_dashboard(s, Vec::new()).unwrap_err(), closed);
    assert_eq!(t.bitrate_stats(s, 1_000).unwrap_err(), closed);
    // Rien de lancé sur la nouvelle session : aucune analyse reflétée.
    assert_eq!(dashboard(&t, u).analysis, None);
    assert_eq!(bitrate(&t, u).analysis, None);
    assert_eq!(
        t.bitrate_series(u, Vec::new(), 16),
        Err(ApiError::NotReady {
            reason: NotReadyReason::NoAnalysis
        })
    );
}

#[test]
fn analysis_requested_during_indexing_waits_for_the_index() {
    let t = engine_with_hooks(delayed_commits(Duration::from_secs(1)));
    let s = open(&t, &corpus_file("ts_ref"));
    let indexed = |t: &TestEngine| t.session().file.expect("fichier").index.complete;
    assert!(!indexed(&t), "index déjà complet");
    let job = start(&t, s, &[AnalysisKind::Tr])[0];
    let info = analysis_jobs(&t, s)
        .into_iter()
        .find(|j| j.id == job)
        .expect("tâche listée");
    assert_eq!(
        (info.state, info.step),
        (JobState::Pending, Some(JobStep::WaitingForIndex))
    );
    let store = Arc::clone(t.test_media(s).expect("média").store());
    // Tant qu'elle attend, aucune analyse TR n'est commencée (aucun message TR écrit) ; elle ne
    // l'est qu'une fois l'index complet.
    assert!(wait_until(WAIT, || {
        let started = store.current_run(RunKind::Tr).is_some();
        if started {
            assert!(
                indexed(&t),
                "analyse commencée avant la fin de l'indexation"
            );
        }
        started
    }));
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(end.runs.len(), 1);
}

/// Occurrences du manifeste de `name` pour l'indicateur `ind` sur `pid`.
fn expected(name: &str, ind: &str, pid: u16) -> (u64, u64) {
    let all: Vec<u64> = manifest(name)
        .expect()
        .iter()
        .filter(|e| e.ind == ind && e.pid == Some(pid))
        .map(|e| e.packet)
        .collect();
    (
        u64::try_from(all.len()).unwrap(),
        *all.iter().min().expect("occurrences au manifeste"),
    )
}

/// Analyse TR lancée sur `name` (déjà indexé) ; premier tableau dont les états sont validés.
fn first_states(t: &TestEngine, s: SessionId) -> (JobId, TrDashboard) {
    let job = start(t, s, &[AnalysisKind::Tr])[0];
    let mut first = None;
    assert!(wait_until(WAIT, || {
        let d = dashboard(t, s);
        let filled = !d.states.is_empty();
        first = Some(d);
        filled
    }));
    (job, first.expect("tableau"))
}

#[test]
fn dashboard_shows_pending_indicators_then_fills() {
    // Les états sont validés au plus tôt après 4 096 paquets (`PUBLISH_CHECK_PACKETS`) : 1,5 s
    // de `tr_cc` à 4 Mb/s, où tout est déjà évalué ; 0,23 s de `ts_cbr25` à 27 Mb/s, où 2.4
    // (précision du PCR, 8 PCR de part et d'autre) ne l'est pas encore.
    let t = engine_with_hooks(slowed(Duration::from_millis(100)));
    let s = open_indexed(&t, "ts_cbr25");
    let (job, first) = first_states(&t, s);
    let analysis = first.analysis.expect("analyse reflétée");
    assert_eq!(analysis.state, RunState::Running, "{first:#?}");
    assert_eq!(analysis.job, Some(job));
    let pending: Vec<_> = first
        .states
        .iter()
        .filter(|r| r.state == IndicatorStateName::Pending)
        .map(|r| (r.indicator.clone(), r.pid))
        .collect();
    assert!(
        !pending.is_empty(),
        "aucun indicateur en cours : {first:#?}"
    );
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let end = dashboard(&t, s);
    assert_eq!(end.analysis.expect("analyse").state, RunState::Complete);
    for (indicator, pid) in pending {
        let row = end
            .states
            .iter()
            .find(|r| r.indicator == indicator && r.pid == pid)
            .expect("indicateur gardé");
        assert_ne!(row.state, IndicatorStateName::Pending, "{row:?}");
    }

    // Défauts injectés : 1.4 en erreur, total et première occurrence du manifeste.
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "tr_cc");
    let (job, first) = first_states(&t, s);
    assert_eq!(first.analysis.expect("analyse").state, RunState::Running);
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let end = dashboard(&t, s);
    assert_eq!(end.analysis.expect("analyse").state, RunState::Complete);
    assert!(
        end.states.iter().any(|r| r.indicator == "1.4"
            && r.pid == Some(0x101)
            && r.state == IndicatorStateName::Error),
        "{end:#?}"
    );
    let (total, packet) = expected("tr_cc", "1.4", 0x101);
    let row = end
        .summary
        .iter()
        .find(|r| r.indicator == "1.4" && r.pid == Some(0x101))
        .expect("résumé 1.4 de 0x101");
    assert_eq!((row.total, row.first.packet), (total, packet));
}

#[test]
fn progress_is_reported_at_least_once_per_second() {
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr])[0];
    let mut last = Instant::now();
    let mut gaps = Vec::new();
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline, "analyse non finie");
        let Some(Event::Job { job: info }) = t.rx.recv_timeout(Duration::from_millis(10)) else {
            continue;
        };
        if info.id != job {
            continue;
        }
        gaps.push(last.elapsed());
        last = Instant::now();
        if matches!(
            info.state,
            JobState::Done | JobState::Cancelled | JobState::Failed
        ) {
            assert_eq!(info.state, JobState::Done);
            break;
        }
    }
    let worst = gaps.iter().max().copied().unwrap_or_default();
    assert!(gaps.len() >= 5, "trop peu de rendus : {gaps:?}");
    assert!(
        worst <= Duration::from_secs(1),
        "écart de {worst:?} : {gaps:?}"
    );
}

#[test]
fn reply_names_the_new_run_right_after_a_relaunch() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let before = dashboard(&t, s);
    let a = before.analysis.expect("analyse").run;
    assert_ne!(before.summary.len(), 0);
    let again = start(&t, s, &[AnalysisKind::Tr])[0];
    let first = dashboard(&t, s);
    let analysis = first.analysis.expect("analyse reflétée");
    assert_ne!(analysis.run, a);
    assert_eq!(analysis.state, RunState::Running);
    assert_eq!(analysis.job, Some(again));
    assert!(first.summary.is_empty(), "{first:#?}");
    // Jusqu'à la fin de la relance, jamais les lignes de `a`.
    loop {
        let r = dashboard(&t, s).analysis.expect("analyse");
        assert_ne!(r.run, a);
        if r.state == RunState::Complete {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(wait_job(&t.rx, again, WAIT).state, JobState::Done);
}

/// Annule `job` : la fin `Cancelled` arrive en moins de 500 ms.
fn cancel_fast(t: &TestEngine, s: SessionId, job: JobId) {
    let asked = Instant::now();
    t.cancel_job(s, job).expect("annulation");
    let end = wait_job(&t.rx, job, WAIT);
    let took = asked.elapsed();
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert!(took < Duration::from_millis(500), "annulée en {took:?}");
}

#[test]
#[ma_trace::covers("PERF.JOB.01")]
fn cancelled_analysis_stops_under_500ms_and_keeps_partial_results() {
    // TR 101 290 : `tr_cc` (défauts injectés, un résumé à garder) ; `ts_tr` est propre.
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr])[0];
    assert!(wait_until(WAIT, || !dashboard(&t, s).summary.is_empty()));
    cancel_fast(&t, s, job);
    let d = dashboard(&t, s);
    assert_eq!(d.analysis.expect("analyse").state, RunState::Cancelled);
    assert_ne!(d.summary.len(), 0);

    // Transport demandé avec les débits : les tranches écrites restent.
    let job = start(&t, s, &[AnalysisKind::Tr, AnalysisKind::Bitrate])[0];
    assert!(wait_until(WAIT, || bitrate(&t, s).total_packets > 0));
    cancel_fast(&t, s, job);
    let b = bitrate(&t, s);
    assert_eq!(b.analysis.expect("analyse").state, RunState::Cancelled);
    assert!(b.total_packets > 0 && !b.pids.is_empty(), "{b:?}");
    assert_eq!(
        dashboard(&t, s).analysis.expect("analyse").state,
        RunState::Cancelled
    );

    // Contrôle de syntaxe (ES brut, relu par blocs ralentis).
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "es_h264");
    let job = start(&t, s, &[AnalysisKind::Syntax])[0];
    assert!(wait_until(WAIT, || status(&t, s, AnalysisKind::Syntax)
        .current
        .is_some_and(|c| c.run != 0 && c.bytes_done > 0)));
    cancel_fast(&t, s, job);
    let current = status(&t, s, AnalysisKind::Syntax)
        .current
        .expect("analyse");
    assert_eq!(current.state, RunState::Cancelled, "{current:?}");
    let info = t
        .test_media(s)
        .expect("média")
        .store()
        .run_info(RunKind::Syntax)
        .expect("base")
        .expect("analyse en base");
    assert_eq!(
        (info.run, info.status),
        (current.run, ma_store::RunStatus::Cancelled)
    );
}

/// Nombre de fils `ma-tr` du processus (`/proc/self/task/*/comm`).
fn tr_threads() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |d| {
        d.filter_map(Result::ok)
            .filter(|e| {
                std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "ma-tr")
            })
            .count()
    })
}

#[test]
fn relaunch_storm_keeps_one_pass() {
    let t = engine_with_hooks(slowed(Duration::from_millis(200)));
    let s = open_indexed(&t, "tr_cc");
    let first = start(&t, s, &[AnalysisKind::Tr])[0];
    wait_job_state(&t, first, JobState::Running);
    // Compteur de test : fils `ma-tr` vivants, relevés en continu.
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicUsize::new(0));
    let sampler = {
        let (stop, peak) = (Arc::clone(&stop), Arc::clone(&peak));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                peak.fetch_max(tr_threads(), Ordering::AcqRel);
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let base = t.settings();
    for i in 0..10_u32 {
        let mut st = base.clone();
        st.tr101290.pat_interval_ms = 100 + i;
        t.set_settings(st).expect("réglages");
        std::thread::sleep(Duration::from_millis(20));
    }
    let transport = |t: &TestEngine| {
        analysis_jobs(t, s)
            .into_iter()
            .filter(|j| j.kind == JobKind::Transport)
            .collect::<Vec<_>>()
    };
    assert!(wait_until(WAIT, || transport(&t).iter().all(|j| matches!(
        j.state,
        JobState::Done | JobState::Cancelled | JobState::Failed
    ))));
    stop.store(true, Ordering::Release);
    sampler.join().expect("relevé");
    let jobs = transport(&t);
    assert_eq!(jobs.len(), 11, "{jobs:#?}");
    let done: Vec<_> = jobs.iter().filter(|j| j.state == JobState::Done).collect();
    assert_eq!(done.len(), 1, "{jobs:#?}");
    assert_eq!(done[0].id, jobs.last().expect("relance").id);
    assert!(
        jobs[..10].iter().all(|j| j.state == JobState::Cancelled),
        "{jobs:#?}"
    );
    let peak = peak.load(Ordering::Acquire);
    assert!(peak <= 1, "{peak} groupes de fils ma-tr vivants");
    // L'analyse finie est celle des derniers réglages.
    assert_eq!(
        t.test_media(s)
            .expect("média")
            .transport()
            .expect("transport")
            .config()
            .pat_interval,
        Duration::from_millis(109)
    );
}

#[test]
fn changing_a_tr_setting_relaunches_only_tr() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "ts_ref");
    for job in start(&t, s, &[AnalysisKind::Tr, AnalysisKind::Syntax]) {
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    }
    let before: BTreeSet<JobId> = analysis_jobs(&t, s).iter().map(|j| j.id).collect();
    let mut st = t.settings();
    st.tr101290.pat_interval_ms += 100;
    t.set_settings(st).expect("réglages");
    let new: Vec<JobInfo> = analysis_jobs(&t, s)
        .into_iter()
        .filter(|j| !before.contains(&j.id))
        .collect();
    assert_eq!(
        new.iter().map(|j| j.kind).collect::<Vec<_>>(),
        vec![JobKind::Transport]
    );
    let end = wait_job(&t.rx, new[0].id, WAIT);
    assert_eq!(end.state, JobState::Done);
    assert_eq!(
        end.runs.iter().map(|r| r.kind).collect::<Vec<_>>(),
        vec![AnalysisKind::Tr]
    );
    // Un réglage d'un autre domaine ne relance rien.
    let mut st = t.settings();
    st.video.jump_gops = 2;
    t.set_settings(st).expect("réglages");
    assert_eq!(analysis_jobs(&t, s).len(), 3);
}

#[test]
fn mute_subset_is_stable_across_runs() {
    let t = engine_with_hooks(TestHooks::default());
    let mut st = t.settings();
    st.report.mute_after = 10;
    t.set_settings(st).expect("réglages");
    let mut runs = Vec::new();
    for _ in 0..2 {
        let s = open_indexed(&t, "tr_cc");
        let job = start(&t, s, &[AnalysisKind::Tr])[0];
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
        let store = Arc::clone(t.test_media(s).expect("média").store());
        store.flush().expect("validation");
        let kept: Vec<(String, Option<u16>, Option<u64>)> = store
            .messages_at(&MessageFilter::default(), 0, 1_000_000)
            .expect("messages")
            .into_iter()
            .map(|m| (m.id, m.pid, m.packet))
            .collect();
        runs.push(kept);
    }
    assert_ne!(runs[0].len(), 0);
    assert_eq!(runs[0], runs[1]);
}

#[test]
fn raw_es_has_no_transport() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "es_h264");
    assert_eq!(t.tr_dashboard(s, Vec::new()), Err(ApiError::Unsupported));
    assert_eq!(t.bitrate_stats(s, 1_000), Err(ApiError::Unsupported));
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr]),
        Err(ApiError::Unsupported)
    );
    let a = statuses(&t, s);
    let available: Vec<(AnalysisKind, bool)> = a.iter().map(|a| (a.kind, a.available)).collect();
    assert_eq!(
        available,
        vec![
            (AnalysisKind::Tr, false),
            (AnalysisKind::Bitrate, false),
            (AnalysisKind::Syntax, true),
        ]
    );
}

#[test]
fn close_during_the_final_reads_finishes_cancelled() {
    // Validations retardées : les fils `ma-tr` finis, la tâche relit la ligne de l'analyse
    // jusqu'à sa validation ; une fermeture pendant ce temps (base supprimée) finit `Cancelled`.
    let t = engine_with_hooks(delayed_commits(Duration::from_millis(300)));
    let mut cancelled = 0;
    for i in 0..6_u64 {
        let s = open_indexed(&t, "ts_ref");
        let job = start(&t, s, &[AnalysisKind::Tr])[0];
        let media = t.test_media(s).expect("média");
        let ta = media.transport().expect("transport");
        // Fils de l'analyse arrêtés (passe finie), ligne finale pas encore validée.
        assert!(ta.wait_idle(WAIT));
        std::thread::sleep(Duration::from_millis(30 * i));
        t.close(s).expect("fermeture");
        let end = wait_job(&t.rx, job, WAIT);
        assert!(
            matches!(end.state, JobState::Cancelled | JobState::Done),
            "{end:?}"
        );
        cancelled += usize::from(end.state == JobState::Cancelled);
    }
    assert!(cancelled > 0, "aucune fermeture pendant les relectures");
}

#[test]
fn syntax_check_waiting_on_a_cancelled_index_finishes_cancelled() {
    let t = engine_with_hooks(delayed_commits(Duration::from_secs(1)));
    let s = open(&t, &corpus_file("ts_ref"));
    let job = start(&t, s, &[AnalysisKind::Syntax])[0];
    let index = t
        .jobs(s)
        .expect("tâches")
        .value
        .into_iter()
        .find(|j| j.kind == JobKind::Index)
        .expect("indexation")
        .id;
    t.cancel_job(s, index).expect("annulation de l'indexation");
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Syntax]),
        Err(ApiError::NotReady {
            reason: NotReadyReason::IndexIncomplete
        })
    );
    assert_eq!(
        status(&t, s, AnalysisKind::Syntax)
            .current
            .map(|c: AnalysisRef| c.state),
        Some(RunState::Cancelled)
    );
}

/// Requête tournante (`name`, appel) de la mesure de 100 ms.
type Timed = fn(&Engine, SessionId, u32) -> Result<(), ApiError>;

fn timed_requests() -> [(&'static str, Timed); 4] {
    [
        ("structure", |e, s, _| e.structure(s).map(|_| ())),
        ("frames_window", |e, s, v| {
            e.frames_window(s, v, NavMode::All, 0, MAX_WINDOW)
                .map(|_| ())
        }),
        ("nav_targets", |e, s, v| {
            e.nav_targets(s, v, NavMode::Intra, 10).map(|_| ())
        }),
        ("tr_dashboard", |e, s, _| {
            e.tr_dashboard(s, Vec::new()).map(|_| ())
        }),
    ]
}

#[test]
#[ma_trace::covers("PERF.JOB.01")]
fn queries_answer_within_100ms_during_indexing_and_analysis() {
    let Some(path) = corpus_file_if_present("uhd_big") else {
        eprintln!("uhd_big absent : test non exécuté (cargo xtask corpus gen --big)");
        return;
    };
    let t = engine_with_hooks(TestHooks::default());
    let s = open(&t, &path);
    let video = t.session().file.and_then(|f| f.video).expect("piste");
    let job = start(&t, s, &[AnalysisKind::Tr])[0];
    let requests = timed_requests();
    let worst = Mutex::new(Vec::new());
    let run = |phase: &str, n: usize| {
        for i in 0..n {
            while t.rx.try_recv().is_some() {}
            let (name, request) = requests[i % requests.len()];
            let asked = Instant::now();
            request(&t, s, video).unwrap_or_else(|e| panic!("{phase} {name} : {e:?}"));
            let took = asked.elapsed();
            assert!(
                took < Duration::from_millis(100),
                "{phase} {name} : {took:?} sur le fil appelant"
            );
            worst.lock().unwrap().push(took);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let indexing = !t.session().file.expect("fichier").index.complete;
    assert!(indexing, "uhd_big indexé avant la première requête");
    run("indexation", 1_000);
    assert!(wait_until(WAIT * 10, || analysis_jobs(&t, s)
        .iter()
        .any(|j| j.id == job && j.state == JobState::Running)));
    run("analyse", 1_000);
    assert_eq!(
        statuses(&t, s)[0].current.map(|c| c.state),
        Some(RunState::Running),
        "analyse finie avant la fin des requêtes"
    );
    let worst = worst
        .into_inner()
        .unwrap()
        .into_iter()
        .max()
        .unwrap_or_default();
    eprintln!("pire requête : {worst:?}");
}
