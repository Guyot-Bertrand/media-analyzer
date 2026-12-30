//! Lancement des analyses (option C), API TR 101 290 et débits de l'analyse reflétée, résultats
//! partiels, annulation, relance sans accumulation de fils (PERF.JOB.01, TS.TR.PARTIAL.01).

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{
    FAKE_TRACK, TestEngine, WAIT, engine_with_fake, engine_with_hooks, fake_file, wait_index,
    wait_job, wait_state,
};
use ma_decode::fake::FakeSource;
use ma_engine::api::{
    AnalysisKind, AnalysisRef, AnalysisStatus, AnalysisWait, ApiError, BitrateStats,
    DecodeModeName, Event, FrameRequest, HwDecode, IndicatorStateName, IndicatorView, JobId,
    JobInfo, JobKind, JobResult, JobState, JobStep, LaunchPolicy, MAX_PAGE, NavMode,
    NotReadyReason, PassState, Reply, ReportCounts, ReportFilter, ReportFrom, RequestField,
    RunState, SessionId, SessionState, TrDashboard, TrIndicatorCode, TrPriority, UnsupportedReason,
    Verdict,
};
use ma_engine::{Engine, MAX_WINDOW, QUERY_BUDGET, RETIRE_WAIT, TestHooks};
use ma_io::{IoError, ReadAt};
use ma_open::{BackgroundReader, OpenOptions, Registry};
use ma_store::{MessageFilter, ReadLane, RunKind};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::TestServer;
use ma_testkit::{corpus_file, corpus_file_if_present, manifest};
use ma_tr101290::TrConfig;

/// Lecteur des passes de fond ralenti : `per_mib` par Mio lu (l'indexation n'est pas touchée),
/// par pas de 5 ms. `hurry` levé : les lectures, y compris celle en cours, vont à la vitesse du
/// disque. Le ralenti figure un long fichier, pas un disque lent : une annulation mesurée lève
/// `hurry`, le bloc de 4 Mio en lecture finit alors comme sur un vrai disque.
struct Slow {
    inner: Arc<dyn ReadAt>,
    per_mib: Duration,
    hurry: Arc<AtomicBool>,
}

impl ReadAt for Slow {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        #[expect(clippy::cast_precision_loss, reason = "délai de test")]
        let mib = buf.len() as f64 / f64::from(1 << 20);
        let until = Instant::now() + self.per_mib.mul_f64(mib);
        while Instant::now() < until && !self.hurry.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.inner.read_at(offset, buf)
    }
}

/// Crochets : analyses lues à `per_mib` par Mio (par-dessus la barrière du moteur), jusqu'à ce
/// que `hurry` soit levé.
fn slowed_until(per_mib: Duration, hurry: &Arc<AtomicBool>) -> TestHooks {
    let hurry = Arc::clone(hurry);
    TestHooks {
        registry: Some(Arc::new(move |o: OpenOptions| {
            let gate = o.background_reader.clone();
            let hurry = Arc::clone(&hurry);
            let wrap: BackgroundReader = Arc::new(move |r| {
                let r = match &gate {
                    Some(g) => g(r),
                    None => r,
                };
                Arc::new(Slow {
                    inner: r,
                    per_mib,
                    hurry: Arc::clone(&hurry),
                }) as Arc<dyn ReadAt>
            });
            Registry::mvp_opts(OpenOptions {
                background_reader: Some(wrap),
                ..o
            })
        })),
        ..TestHooks::default()
    }
}

/// Crochets : analyses lues à `per_mib` par Mio, du début à la fin.
fn slowed(per_mib: Duration) -> TestHooks {
    slowed_until(per_mib, &Arc::new(AtomicBool::new(false)))
}

/// Analyse de `tr_cc` (10 Mo) ralentie à environ 5 s.
fn five_seconds() -> TestHooks {
    slowed(Duration::from_millis(500))
}

/// Comme [`five_seconds`], ralenti levé par le drapeau rendu.
fn five_seconds_until() -> (TestHooks, Arc<AtomicBool>) {
    let hurry = Arc::new(AtomicBool::new(false));
    (slowed_until(Duration::from_millis(500), &hurry), hurry)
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
    value(
        t,
        s,
        t.tr_dashboard(s, Vec::new()),
        JobResult::into_tr_dashboard,
    )
}

fn bitrate(t: &Engine, s: SessionId) -> BitrateStats {
    value(
        t,
        s,
        t.bitrate_stats(s, 1_000),
        JobResult::into_bitrate_stats,
    )
}

fn statuses(t: &Engine, s: SessionId) -> Vec<AnalysisStatus> {
    t.analyses(s).expect("analyses").value.analyses
}

fn status(t: &Engine, s: SessionId, kind: AnalysisKind) -> AnalysisStatus {
    statuses(t, s)
        .into_iter()
        .find(|a| a.kind == kind)
        .expect("genre listé")
}

/// Tâches de la session hors indexation et timing (sa propre décision, `tests/timing.rs`), par identifiant.
fn analysis_jobs(t: &Engine, s: SessionId) -> Vec<JobInfo> {
    t.jobs(s)
        .expect("tâches")
        .value
        .jobs
        .into_iter()
        .filter(|j| !matches!(j.kind, JobKind::Index | JobKind::Timing))
        .collect()
}

fn start(t: &Engine, s: SessionId, kinds: &[AnalysisKind]) -> Vec<JobId> {
    let a = t.start_analysis(s, kinds.to_vec()).expect("lancement");
    assert_eq!(a.session, s);
    a.value.jobs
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
            && info.job == job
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
    for name in ["ts_ref", "es_h264", "conf_level", "conf_level_frag"] {
        let transport: &[AnalysisKind] = if name == "ts_ref" {
            &[AnalysisKind::Tr101290, AnalysisKind::Bitrate]
        } else {
            &[]
        };
        for (policy, mode, launches) in table {
            // Le contrôle vidéo ne dépend pas du décodage.
            let syntax = policy != OnDemand;
            let (mut launched_jobs, mut kinds) = (Vec::new(), Vec::new());
            if launches && !transport.is_empty() {
                launched_jobs.push(JobKind::Transport);
            } else {
                kinds.extend_from_slice(transport);
            }
            if syntax {
                launched_jobs.push(JobKind::SyntaxCheck);
            } else {
                kinds.push(AnalysisKind::Syntax);
            }
            let case = format!("{name} {policy:?} {mode:?}");
            let t = engine_with_hooks(hooked_mode(mode));
            set_launch(&t, policy);
            let s = open(&t, &corpus_file(name));
            assert!(
                wait_until(WAIT, || statuses(&t, s)[0].auto.is_some()),
                "{case} : aucune décision"
            );
            // Timing et buffers : leur propre décision (`tests/timing.rs`).
            let own = [AnalysisKind::Timing, AnalysisKind::Buffers];
            let ours = |a: &&AnalysisStatus| a.available && !own.contains(&a.kind);
            for a in statuses(&t, s).iter().filter(ours) {
                let auto = if a.kind == AnalysisKind::Syntax {
                    syntax
                } else {
                    launches
                };
                let why = if policy == OnDemand {
                    AnalysisWait::OnDemand
                } else {
                    AnalysisWait::SoftwareDecoding
                };
                assert_eq!(a.auto, Some(auto), "{case} {:?}", a.kind);
                assert_eq!(a.wait, (!auto).then_some(why), "{case} {:?}", a.kind);
            }
            let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
            let announced: Vec<Vec<AnalysisKind>> = std::iter::from_fn(|| t.rx.try_recv())
                .filter_map(|e| match e {
                    Event::AnalysisAvailable { session, kinds } if session == s => Some(kinds),
                    _ => None,
                })
                .collect();
            assert_eq!(jobs, launched_jobs, "{case}");
            let expected: Vec<_> = (!kinds.is_empty()).then_some(kinds).into_iter().collect();
            assert_eq!(announced, expected, "{case}");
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
    for a in statuses(&t, s) {
        // Ni le contrôle vidéo, ni le timing n'attendent le mode de décodage ; les buffers, l'onglet.
        let want = match a.kind {
            AnalysisKind::Syntax | AnalysisKind::Timing => (Some(true), None),
            AnalysisKind::Buffers => (Some(false), Some(AnalysisWait::OnDemand)),
            _ => (None, None),
        };
        assert_eq!((a.auto, a.wait), want, "{:?}", a.kind);
    }
    let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
    assert_eq!(jobs, [JobKind::SyntaxCheck]);
    mode.store(1, Ordering::Release);
    assert!(
        wait_until(Duration::from_secs(5), || status(
            &t,
            s,
            AnalysisKind::Tr101290
        )
        .auto
            == Some(true)),
        "décision non prise une fois le mode connu"
    );
    let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
    assert_eq!(jobs, vec![JobKind::SyntaxCheck, JobKind::Transport]);

    // Sans crochet : le mode du service d'images, connu à la 1re image décodée.
    let src = FakeSource::closed_gops(3, 10, 2);
    let t = engine_with_fake(&src, true);
    let s = open(&t, &fake_file(t.files.path(), &src));
    wait_index(&t, &t.rx);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(status(&t, s, AnalysisKind::Tr101290).auto, None);
    let ticket = t
        .request_frame(
            s,
            FrameRequest {
                video: FAKE_TRACK,
                pres_idx: 0,
                region: None,
                out_width: 64,
                out_height: 36,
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
        wait_until(Duration::from_secs(5), || status(
            &t,
            s,
            AnalysisKind::Tr101290
        )
        .auto
            == Some(true)),
        "décision non prise à la 1re image décodée (matériel)"
    );
    // Média factice : aucune analyse disponible, aucune tâche.
    assert!(statuses(&t, s).iter().all(|a| !a.available));
    assert_eq!(analysis_jobs(&t, s), Vec::<JobInfo>::new());
}

/// Contrôle vidéo demandé pendant l'indexation, puis décision de lancement : une seule tâche.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn syntax_launched_once() {
    for name in ["ts_ref", "conf_level"] {
        let t = engine_with_hooks(TestHooks {
            decode_mode: Some(Arc::new(|| DecodeModeName::Hardware)),
            ..delayed_commits(Duration::from_secs(1))
        });
        let s = open(&t, &corpus_file(name));
        assert!(!t.session().file.expect("fichier").index.complete, "{name}");
        let job = start(&t, s, &[AnalysisKind::Syntax])[0];
        wait_index(&t, &t.rx);
        assert!(wait_until(WAIT, || statuses(&t, s)[0].auto.is_some()));
        let syntax: Vec<JobId> = analysis_jobs(&t, s)
            .iter()
            .filter(|j| j.kind == JobKind::SyntaxCheck)
            .map(|j| j.job)
            .collect();
        assert_eq!(syntax, [job], "{name}");
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done, "{name}");
    }
}

/// Lectures reçues : hors `HEAD`, qui vérifie seulement que le média n'a pas changé.
fn reads(server: &TestServer) -> usize {
    let all = server.requests();
    all.iter().filter(|r| r.0 != "HEAD").count()
}

/// [`reads`] une fois qu'il n'y en a plus depuis 300 ms (fin de l'indexation, des images et des relectures).
fn settled_requests(server: &TestServer) -> usize {
    let (mut seen, mut since) = (reads(server), Instant::now());
    let t0 = Instant::now();
    while since.elapsed() < Duration::from_millis(300) {
        assert!(t0.elapsed() < WAIT, "requêtes sans fin");
        std::thread::sleep(Duration::from_millis(10));
        let now = reads(server);
        if now != seen {
            (seen, since) = (now, Instant::now());
        }
    }
    seen
}

/// Variante HLS en fMP4, même avec `Always`, et après un changement de variante : aucune tâche ni
/// requête pour le contrôle vidéo avant la demande ; demandé, il lit les segments restés en cache.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn hls_fmp4_variant_waits_for_a_request() {
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 2, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
    set_launch(&t, LaunchPolicy::Always);
    let mut s = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    for v in [0, 1] {
        s = t.analyze_variant(s, Some(v)).expect("variante");
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        assert!(wait_until(WAIT, || {
            statuses(&t, s).iter().any(|a| a.available)
                && status(&t, s, AnalysisKind::Syntax).auto.is_some()
        }));
        let before = settled_requests(&server);
        let a = status(&t, s, AnalysisKind::Syntax);
        assert_eq!(
            (a.auto, a.wait, a.current),
            (Some(false), Some(AnalysisWait::RemoteMedia), None),
            "variante {v}"
        );
        let syntax = |j: &JobInfo| j.kind == JobKind::SyntaxCheck;
        assert!(!analysis_jobs(&t, s).iter().any(syntax), "variante {v}");
        // Ni les buffers, onglet Timing ouvert.
        let video = t.session().file.expect("fichier").video.expect("vidéo");
        t.timing_view(s, video, true).expect("vue");
        let a = status(&t, s, AnalysisKind::Buffers);
        let wait = Some(AnalysisWait::RemoteMedia);
        assert_eq!((a.wait, a.current), (wait, None), "variante {v}");
        let buffers = |j: &JobInfo| j.kind == JobKind::Buffers;
        assert!(!analysis_jobs(&t, s).iter().any(buffers), "variante {v}");
        let job = start(&t, s, &[AnalysisKind::Syntax])[0];
        assert_eq!(
            wait_job(&t.rx, job, WAIT).state,
            JobState::Done,
            "variante {v}"
        );
        assert_eq!(reads(&server), before, "variante {v}");
    }
}

/// MP4 et fMP4 distants : rien n'est téléchargé pour le contrôle vidéo avant une demande, quel que soit
/// le réglage, et l'état dit pourquoi ; demandé, il juge comme en local.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn remote_mp4_waits_for_a_request_and_says_why() {
    use LaunchPolicy::{Always, Auto, OnDemand};
    let path = corpus_file("conf_level");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let open_url = |t: &TestEngine, name: &str| {
        let file = corpus_file(name);
        let file = file.file_name().unwrap().to_str().unwrap();
        let s = t
            .open_url(server.url(&format!("/{file}")).as_str())
            .expect("open_url");
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        assert!(wait_until(WAIT, || {
            statuses(t, s).iter().any(|a| a.available)
                && status(t, s, AnalysisKind::Syntax).auto.is_some()
        }));
        s
    };
    for name in ["conf_level", "conf_level_frag"] {
        // Requêtes de la seule ouverture, réglage `OnDemand` : le témoin.
        let mut opening = None;
        for policy in [OnDemand, Auto, Always] {
            let asked = reads(&server);
            let case = format!("{name} {policy:?}");
            let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
            set_launch(&t, policy);
            let s = open_url(&t, name);
            let a = status(&t, s, AnalysisKind::Syntax);
            assert_eq!(
                (a.available, a.auto, a.wait, a.current),
                (true, Some(false), Some(AnalysisWait::RemoteMedia), None),
                "{case}"
            );
            assert_eq!(analysis_jobs(&t, s), Vec::<JobInfo>::new(), "{case}");
            // La fiche dit la même raison (décision du porteur R14).
            let sheet = || {
                let video = t.session().file.expect("fichier").video.expect("vidéo");
                let r = t.video_sheet(s, video, 0);
                value(&t, s, r, JobResult::into_video_sheet)
            };
            let before = sheet();
            let ready = settled_requests(&server);
            let opened = *opening.get_or_insert(ready - asked);
            assert_eq!(ready - asked, opened, "{case}");
            let wait = Some(AnalysisWait::RemoteMedia);
            assert_eq!((before.pass, before.wait), (PassState::Off, wait), "{case}");
            assert!(before.rows.iter().all(|r| r.verdict != Verdict::Ok));
            let job = start(&t, s, &[AnalysisKind::Syntax])[0];
            assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done, "{case}");
            assert!(reads(&server) > ready, "{case}");
            assert_eq!(status(&t, s, AnalysisKind::Syntax).wait, None, "{case}");
            let after = sheet();
            assert_eq!((after.pass, after.wait), (PassState::Done, None), "{case}");
        }
    }
}

/// Fichier TS en HTTP simple : chaque passe le retélécharge en entier, donc aucune ne part sans demande, quel
/// que soit le réglage, et l'état dit pourquoi. Une demande les lance.
#[ma_trace::covers("VCONF.RUN.01", "BUF.PASS.01")]
#[test]
fn http_ts_waits_for_a_request_and_says_why() {
    let path = corpus_file("ts_ref");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let url = server.url(&format!("/{}", path.file_name().unwrap().to_str().unwrap()));
    let kinds = [
        AnalysisKind::Tr101290,
        AnalysisKind::Bitrate,
        AnalysisKind::Syntax,
        AnalysisKind::Buffers,
    ];
    let wait = Some(AnalysisWait::RemoteMedia);
    for policy in [
        LaunchPolicy::OnDemand,
        LaunchPolicy::Auto,
        LaunchPolicy::Always,
    ] {
        let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
        set_launch(&t, policy);
        let s = t.open_url(url.as_str()).expect("open_url");
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        assert!(wait_until(WAIT, || {
            statuses(&t, s).iter().any(|a| a.available)
                && kinds.iter().all(|&k| status(&t, s, k).auto.is_some())
        }));
        // L'onglet Timing ouvert ne lance pas les buffers.
        let video = t.session().file.expect("fichier").video.expect("vidéo");
        t.timing_view(s, video, true).expect("vue");
        let before = settled_requests(&server);
        for k in kinds {
            let a = status(&t, s, k);
            let got = (a.available, a.auto, a.wait, a.current);
            assert_eq!(got, (true, Some(false), wait, None), "{policy:?} {k:?}");
        }
        assert!(analysis_jobs(&t, s).is_empty(), "{policy:?}");
        for job in start(&t, s, &kinds) {
            assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
        }
        assert!(reads(&server) > before, "{policy:?}");
        for k in kinds {
            assert_eq!(status(&t, s, k).wait, None, "{policy:?} {k:?}");
        }
    }
}

/// Petit fichier d'un serveur sans lecture partielle : lu d'un bloc à l'ouverture, il est en mémoire. L'analyser ne
/// télécharge plus rien : rien n'attend.
#[ma_trace::covers("VCONF.RUN.01", "BUF.PASS.01")]
#[test]
fn http_ts_held_in_memory_starts_alone() {
    let path = corpus_file("ts_ref");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let name = format!("/{}", path.file_name().unwrap().to_str().unwrap());
    server.fault(&name, ma_testkit::http::Fault::NoRange);
    let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
    let s = t.open_url(server.url(&name).as_str()).expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    for k in [AnalysisKind::Tr101290, AnalysisKind::Syntax] {
        assert!(wait_until(WAIT, || status(&t, s, k).auto.is_some()));
        let a = status(&t, s, k);
        assert_eq!((a.auto, a.wait), (Some(true), None), "{k:?}");
    }
}

/// Variante HLS en TS : ses segments, lus en entier à l'indexation, restent en cache ; ses analyses partent
/// seules.
#[ma_trace::covers("VCONF.RUN.01")]
#[test]
fn hls_ts_variant_starts_alone() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
    let s = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    for k in [AnalysisKind::Tr101290, AnalysisKind::Syntax] {
        assert!(wait_until(WAIT, || status(&t, s, k).auto.is_some()));
        assert_eq!(status(&t, s, k).auto, Some(true), "{k:?}");
    }
}

#[test]
fn transport_answers_name_their_session() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "ts_ref");
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr101290, AnalysisKind::Bitrate])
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
            &t.tr_histogram(s, TrIndicatorCode::Continuity, None, Vec::new(), 16)
                .expect("histogramme")
        ),
        s
    );
    assert_eq!(session_of(&t.pcr_info(s, 0x100, 16).expect("PCR")), s);
    assert_eq!(session_of(&t.bitrate_stats(s, 1_000).expect("débits")), s);
    assert_eq!(
        session_of(&t.bitrate_series(s, Vec::new(), 16, None).expect("série")),
        s
    );
    assert_eq!(
        t.start_analysis(s, Vec::new()),
        Err(ApiError::InvalidRequest {
            field: RequestField::Kinds
        })
    );
    let u = open(&t, &corpus_file("ts_ref"));
    let closed = ApiError::SessionClosed { session: s };
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr101290])
            .unwrap_err(),
        closed
    );
    assert_eq!(t.analyses(s).unwrap_err(), closed);
    assert_eq!(t.tr_dashboard(s, Vec::new()).unwrap_err(), closed);
    assert_eq!(t.bitrate_stats(s, 1_000).unwrap_err(), closed);
    // Rien de lancé sur la nouvelle session : toute réponse est prête, sans analyse reflétée et
    // vide (règle unique « pas d'analyse »).
    assert_eq!(dashboard(&t, u).analysis, None);
    assert_eq!(bitrate(&t, u).analysis, None);
    let series = value(
        &t,
        u,
        t.bitrate_series(u, Vec::new(), 16, None),
        JobResult::into_bitrate_series,
    );
    assert_eq!((series.analysis, series.points.len()), (None, 0));
    let hist = value(
        &t,
        u,
        t.tr_histogram(u, TrIndicatorCode::Continuity, None, Vec::new(), 16),
        JobResult::into_tr_histogram,
    );
    assert_eq!((hist.analysis, hist.buckets.len()), (None, 0));
    let pcr = value(&t, u, t.pcr_info(u, 256, 16), JobResult::into_pcr_info);
    assert_eq!((pcr.analysis, pcr.rows.len()), (None, 0));
}

#[test]
fn analysis_requested_during_indexing_waits_for_the_index() {
    let t = engine_with_hooks(delayed_commits(Duration::from_secs(1)));
    let s = open(&t, &corpus_file("ts_ref"));
    let indexed = |t: &TestEngine| t.session().file.expect("fichier").index.complete;
    assert!(!indexed(&t), "index déjà complet");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let info = analysis_jobs(&t, s)
        .into_iter()
        .find(|j| j.job == job)
        .expect("tâche listée");
    assert_eq!(
        (info.state, info.step),
        (JobState::Pending, Some(JobStep::WaitingForIndex))
    );
    let store = Arc::clone(t.test_media(s).expect("média").store());
    // Tant qu'elle attend, aucune analyse TR n'est commencée (aucun message TR écrit) ; elle ne
    // l'est qu'une fois l'index complet.
    let state = |t: &TestEngine| {
        analysis_jobs(t, s)
            .into_iter()
            .find(|j| j.job == job)
            .map(|j| j.state)
    };
    assert!(wait_until(WAIT, || {
        let running = state(&t) != Some(JobState::Pending);
        let started = store.current_run(RunKind::Tr).is_some();
        if running || started {
            assert!(indexed(&t), "tâche admise avant la fin de l'indexation");
        }
        if !running {
            assert!(!started, "analyse commencée par une tâche en attente");
        }
        running
    }));
    assert!(
        matches!(state(&t), Some(JobState::Running | JobState::Done)),
        "{:?}",
        state(&t)
    );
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
    let job = start(t, s, &[AnalysisKind::Tr101290])[0];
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
    // (précision du PCR, 8 PCR de part et d'autre) ne l'est pas encore. Lecture à 500 ms par Mio
    // (2 s par bloc) jusqu'aux premiers états : le premier relevé ne peut pas être manqué ; puis
    // à la vitesse du disque.
    let (hooks, hurry) = five_seconds_until();
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "ts_cbr25");
    let (job, first) = first_states(&t, s);
    hurry.store(true, Ordering::Release);
    let analysis = first.analysis.expect("analyse reflétée");
    assert_eq!(analysis.state, RunState::Running, "{first:#?}");
    assert_eq!(analysis.job, Some(job));
    let pending: Vec<_> = first
        .states
        .iter()
        .filter(|r| r.state == IndicatorStateName::Pending)
        .map(|r| (r.indicator, r.pid))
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
        end.states
            .iter()
            .any(|r| r.indicator == TrIndicatorCode::Continuity
                && r.pid == Some(0x101)
                && r.state == IndicatorStateName::Error),
        "{end:#?}"
    );
    let (total, packet) = expected("tr_cc", "1.4", 0x101);
    let row = end
        .summary
        .iter()
        .find(|r| r.indicator == TrIndicatorCode::Continuity && r.pid == Some(0x101))
        .expect("résumé 1.4 de 0x101");
    assert_eq!((row.total, row.first.packet), (total, packet));
}

/// Ligne de l'indicateur `code` du tableau de bord.
fn indicator(d: &TrDashboard, code: TrIndicatorCode) -> &IndicatorView {
    d.indicators
        .iter()
        .find(|v| v.indicator == code)
        .expect("indicateur au tableau de bord")
}

#[test]
fn dashboard_gathers_each_indicator_over_the_requested_pids() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    // Tous les PID : les 13 indicateurs dans l'ordre de la norme, 1.4 en erreur avec les six
    // occurrences du manifeste (0x100 et 0x101 réunis), la première et la dernière.
    let d = dashboard(&t, s);
    assert_eq!(
        d.indicators.iter().map(|v| v.indicator).collect::<Vec<_>>(),
        TrIndicatorCode::ALL
    );
    let cc = indicator(&d, TrIndicatorCode::Continuity);
    let packets: Vec<u64> = manifest("tr_cc")
        .expect()
        .iter()
        .filter(|e| e.ind == "1.4")
        .map(|e| e.packet)
        .collect();
    assert_eq!(cc.priority, TrPriority::P1);
    assert_eq!(cc.state, Some(IndicatorStateName::Error));
    assert_eq!(cc.total, u64::try_from(packets.len()).unwrap());
    assert_eq!(cc.first.map(|o| o.packet), packets.iter().min().copied());
    assert_eq!(cc.last.map(|o| o.packet), packets.iter().max().copied());
    // Le résumé de 0x101 a la même première occurrence (image comprise).
    let row = d
        .summary
        .iter()
        .find(|r| r.indicator == TrIndicatorCode::Continuity && r.pid == Some(0x101))
        .expect("résumé 1.4 de 0x101");
    assert_eq!(cc.first, Some(row.first));
    let sync = indicator(&d, TrIndicatorCode::SyncLoss);
    assert_eq!(sync.state, Some(IndicatorStateName::Correct));
    assert_eq!((sync.total, sync.first, sync.last), (0, None, None));
    assert_eq!(indicator(&d, TrIndicatorCode::Crc).priority, TrPriority::P2);

    // PID 0x100 seul : le 1.4 de 0x100 seulement ; 1.1 (ligne sans PID) sans objet.
    let only = value(
        &t,
        s,
        t.tr_dashboard(s, vec![0x100]),
        JobResult::into_tr_dashboard,
    );
    let (total, first) = expected("tr_cc", "1.4", 0x100);
    let cc = indicator(&only, TrIndicatorCode::Continuity);
    assert_eq!((cc.total, cc.first.map(|o| o.packet)), (total, Some(first)));
    assert_eq!(indicator(&only, TrIndicatorCode::SyncLoss).state, None);

    // Programme 1 (PMT 0x1000, vidéo 0x100 porteuse du PCR, audio 0x101) : les six 1.4 ;
    // programme 2 (PMT 0x1001, audio 0x201) : aucune, 1.4 contrôlé et correct.
    let prog1 = value(
        &t,
        s,
        t.tr_dashboard(s, vec![0x100, 0x101, 0x1000]),
        JobResult::into_tr_dashboard,
    );
    let cc = indicator(&prog1, TrIndicatorCode::Continuity);
    assert_eq!((cc.total, cc.state), (6, Some(IndicatorStateName::Error)));
    let prog2 = value(
        &t,
        s,
        t.tr_dashboard(s, vec![0x201, 0x1001]),
        JobResult::into_tr_dashboard,
    );
    let cc = indicator(&prog2, TrIndicatorCode::Continuity);
    assert_eq!((cc.total, cc.state), (0, Some(IndicatorStateName::Correct)));

    // Histogramme d'un programme : parts des PID sommées par le moteur (six occurrences), égales
    // à la somme des histogrammes de chaque PID ; requête rappelée.
    let hist = |pid: Option<u16>, pids: Vec<u16>| {
        value(
            &t,
            s,
            t.tr_histogram(s, TrIndicatorCode::Continuity, pid, pids, 16),
            JobResult::into_tr_histogram,
        )
    };
    let both = hist(None, vec![0x100, 0x101, 0x1000]);
    assert_eq!(both.pids, vec![0x100, 0x101, 0x1000]);
    assert_eq!(both.buckets.iter().sum::<u64>(), 6);
    let (video, audio) = (hist(Some(0x100), Vec::new()), hist(Some(0x101), Vec::new()));
    let summed: Vec<u64> = video
        .buckets
        .iter()
        .zip(&audio.buckets)
        .map(|(x, y)| x + y)
        .collect();
    assert_eq!(both.buckets, summed);
    // `pid` et `pids` réunis.
    assert_eq!(hist(Some(0x100), vec![0x101]).buckets, summed);
}

#[test]
fn tr_replies_echo_their_request_and_locate_occurrences() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let file = t.session().file.expect("fichier");
    let videos: Vec<u32> = file.videos.iter().map(|v| v.video).collect();
    // Occurrence du tableau de bord : image de la vidéo par défaut, située en présentation.
    let row = dashboard(&t, s)
        .summary
        .into_iter()
        .find(|r| r.indicator == TrIndicatorCode::Continuity && r.pid == Some(0x101))
        .expect("résumé 1.4 de 0x101");
    for o in [row.first, row.last] {
        let f = o.frame.expect("image de l'occurrence");
        assert!(videos.contains(&f.video), "{f:?} hors de {videos:?}");
        assert!(f.pres_idx.is_some(), "{f:?}");
    }
    // Histogramme : requête rappelée, étendue en octets jusqu'à la fin du fichier, total exact.
    let h = value(
        &t,
        s,
        t.tr_histogram(s, TrIndicatorCode::Continuity, Some(0x101), Vec::new(), 16),
        JobResult::into_tr_histogram,
    );
    assert_eq!(
        (h.indicator, h.pid),
        (TrIndicatorCode::Continuity, Some(0x101))
    );
    assert!(h.offset_from < h.offset_to, "{h:?}");
    assert_eq!(h.offset_to, file.size);
    assert_eq!(h.buckets.len(), 16);
    assert_eq!(h.buckets.iter().sum::<u64>(), row.total);
    // Informations PCR : PID rappelé.
    let p = value(&t, s, t.pcr_info(s, 0x100, 16), JobResult::into_pcr_info);
    assert_eq!(p.pid, 0x100);
}

/// Série des débits située dans les images d'une piste (navigation par le temps, TS.BR.02) :
/// chaque point de `ts_ref` porte l'image de la vidéo demandée qui contient son premier paquet,
/// rangée comme les positions (le début des images croît avec `decode_idx`) ; sans piste
/// demandée, aucune image.
#[test]
fn series_points_locate_their_frame_in_the_requested_video() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "ts_ref");
    let job = start(&t, s, &[AnalysisKind::Bitrate])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let video = t.session().file.expect("fichier").videos[0].video;
    let series = value(
        &t,
        s,
        t.bitrate_series(s, Vec::new(), 64, Some(video)),
        JobResult::into_bitrate_series,
    );
    // `ts_ref` dure 2 s : 20 tranches de 100 ms, un point chacune.
    assert_eq!(series.points.len(), 20);
    let mut last = 0;
    for p in &series.points {
        let f = p.frame.expect("image du point");
        assert_eq!(f.video, video);
        assert!(f.pres_idx.is_some(), "{f:?}");
        assert!(f.decode_idx >= last, "{p:?}");
        last = f.decode_idx;
    }
    let none = value(
        &t,
        s,
        t.bitrate_series(s, Vec::new(), 64, None),
        JobResult::into_bitrate_series,
    );
    assert!(none.points.iter().all(|p| p.frame.is_none()));
    let other = value(
        &t,
        s,
        t.bitrate_series(s, Vec::new(), 64, Some(video + 1_000)),
        JobResult::into_bitrate_series,
    );
    assert!(other.points.iter().all(|p| p.frame.is_none()));
    // Index fini : aucun point en attente (la dernière image contient la fin du fichier).
    assert!(series.points.iter().all(|p| !p.frame_pending));
    // À 50 % de la durée (tranche 10 sur 20) : l'image médiane des 100 images du manifeste.
    let mid = &series.points[10];
    assert_eq!(mid.frame.and_then(|f| f.pres_idx), Some(50), "{mid:?}");
}

/// `mpts_3prog` modifié : un paquet de la SDT (PID 0x11, hors programme) retiré au milieu
/// (rupture 1.4 sur le paquet SDT suivant), puis une PAT de version 1 en fin de fichier qui
/// range les mêmes programmes dans l'ordre 3, 1, 2. Rend le chemin et l'offset de la rupture.
fn mpts_reordered_with_an_sdt_gap(dir: &Path) -> (std::path::PathBuf, u64) {
    let data = std::fs::read(corpus_file("mpts_3prog")).expect("mpts_3prog");
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let sdt: Vec<usize> = data
        .as_chunks::<188>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, p)| pid(*p) == 0x11)
        .map(|(i, _)| i)
        .collect();
    assert!(sdt.len() >= 3, "{sdt:?}");
    let (gone, next) = (sdt[sdt.len() / 2], sdt[sdt.len() / 2 + 1]);
    let mut out = data[..gone * 188].to_vec();
    out.extend_from_slice(&data[(gone + 1) * 188..]);
    // Même identifiant de flux, compteur de continuité de la PAT poursuivi.
    let first_pat = data
        .as_chunks::<188>()
        .0
        .iter()
        .find(|p| pid(*p) == 0)
        .expect("PAT");
    let ts_id = u16::from(first_pat[8]) << 8 | u16::from(first_pat[9]);
    let cc = data
        .as_chunks::<188>()
        .0
        .iter()
        .rev()
        .find(|p| pid(*p) == 0)
        .map_or(0, |p| (p[3] + 1) & 0x0F);
    let pat = ma_ts::testutil::pat(ts_id, 1, &[(3, 0x1002), (1, 0x1000), (2, 0x1001)]);
    for p in ma_ts::testutil::psi_packets(0, &pat, cc) {
        out.extend_from_slice(&p);
    }
    let path = dir.join("mpts_reordered.ts");
    std::fs::write(&path, out).expect("écriture");
    (path, (next as u64 - 1) * 188)
}

/// MPTS : l'image d'une occurrence est relue dans le programme où l'analyse l'a cherchée. Une
/// rupture 1.4 sur la SDT (hors programme) est située par l'analyse sur le premier programme de
/// la PAT **à cet instant** (1) ; la PAT finale range le programme 3 en tête. Le tableau de bord
/// situe l'occurrence sur la vidéo du programme 1, comme la ligne du rapport du même message.
#[test]
fn occurrence_frames_follow_the_program_the_analysis_searched() {
    let dir = tempfile::tempdir().expect("dossier");
    let (path, gap) = mpts_reordered_with_an_sdt_gap(dir.path());
    let t = engine_with_hooks(TestHooks::default());
    let s = open(&t, &path);
    wait_index(&t, &t.rx);
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let reference = |program: u16| {
        let file = t.session().file.expect("fichier");
        file.videos
            .iter()
            .find(|v| v.program == Some(program))
            .map(|v| v.video)
    };
    let (v1, v3) = (reference(1).expect("vidéo du programme 1"), reference(3));
    assert_ne!(Some(v1), v3);
    let row = dashboard(&t, s)
        .summary
        .into_iter()
        .find(|r| r.indicator == TrIndicatorCode::Continuity && r.pid == Some(0x11))
        .expect("résumé 1.4 de la SDT");
    assert_eq!((row.total, row.first.offset), (1, gap), "{row:?}");
    let frame = row.first.frame.expect("image de l'occurrence");
    assert_eq!(frame.video, v1, "{frame:?}");
    assert!(frame.pres_idx.is_some(), "{frame:?}");
    let filter = ReportFilter {
        ids: vec!["tr-cc-error".to_owned()],
        ..ReportFilter::default()
    };
    let page = value(
        &t,
        s,
        t.report_page(s, filter, ReportFrom::Start, MAX_PAGE),
        JobResult::into_report_page,
    );
    let line = page
        .rows
        .iter()
        .find(|r| r.pid == Some(0x11))
        .expect("ligne 1.4 de la SDT");
    assert_eq!(line.program, Some(1), "{line:?}");
    assert_eq!(line.frame, Some(frame), "{line:?}");
}

#[test]
fn progress_is_reported_at_least_once_per_second() {
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let mut last: Option<Instant> = None;
    let mut gaps = Vec::new();
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline, "analyse non finie");
        let Some(Event::Job { job: info }) = t.rx.recv_timeout(Duration::from_millis(10)) else {
            continue;
        };
        if info.job != job {
            continue;
        }
        // Le contrôle vidéo, lancé d'office à l'index complet, prend parfois la passe de fichier le premier :
        // l'attente qui suit n'est pas l'analyse.
        if info.state == JobState::Pending {
            continue;
        }
        if let Some(last) = last.replace(Instant::now()) {
            gaps.push(last.elapsed());
        }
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
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let before = dashboard(&t, s);
    let a = before.analysis.expect("analyse").run;
    assert_ne!(before.summary.len(), 0);
    let again = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let first = dashboard(&t, s);
    let analysis = first.analysis.expect("analyse reflétée");
    assert_ne!(analysis.run, a);
    assert_eq!(analysis.state, RunState::Running);
    assert_eq!(analysis.job, Some(again));
    assert!(first.summary.is_empty(), "{first:#?}");
    // Jusqu'à la fin de la relance, jamais les lignes de `a`.
    let deadline = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < deadline, "relance jamais finie");
        let r = dashboard(&t, s).analysis.expect("analyse");
        assert_ne!(r.run, a);
        if r.state == RunState::Complete {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(wait_job(&t.rx, again, WAIT).state, JobState::Done);
}

/// Annule `job` : la fin `Cancelled` arrive en moins de 500 ms, fils de l'analyse arrêtés ; puis
/// ralenti rétabli.
///
/// Le ralenti n'est levé (voir [`Slow`]) qu'une fois l'annulation passée à l'analyse, sa ligne
/// `Cancelled` lisible en base : elle seule peut alors arrêter les fils. Levé dès la demande, le
/// reste d'un fichier court se lisait entre deux consultations de l'annulation par le suivi
/// (`CANCEL_SLICE`, 50 ms), et l'analyse finissait `Complete`, la tâche `Done`, à juste titre.
fn cancel_fast(t: &TestEngine, s: SessionId, job: JobId, hurry: &AtomicBool) {
    let runs = analysis_jobs(t, s)
        .into_iter()
        .find(|j| j.job == job)
        .expect("tâche listée")
        .runs;
    assert!(!runs.is_empty(), "analyse pas encore lancée");
    let media = t.test_media(s).expect("média");
    let asked = Instant::now();
    t.cancel_job(s, job).expect("annulation");
    let seen = wait_until(WAIT, || {
        runs.iter().all(|r| {
            let kind = match r.kind {
                AnalysisKind::Tr101290 => RunKind::Tr,
                AnalysisKind::Bitrate => RunKind::Bitrate,
                AnalysisKind::Syntax => RunKind::Syntax,
                AnalysisKind::Manifest => RunKind::Manifest,
                AnalysisKind::Timing => RunKind::Timing,
                AnalysisKind::Buffers => RunKind::Buffers,
            };
            media
                .store()
                .run_info(kind)
                .expect("base")
                .is_some_and(|i| i.run == r.run && i.status == ma_store::RunStatus::Cancelled)
        })
    });
    assert!(seen, "annulation jamais passée à l'analyse");
    hurry.store(true, Ordering::Release);
    let end = wait_job(&t.rx, job, WAIT);
    let took = asked.elapsed();
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert!(took < Duration::from_millis(500), "annulée en {took:?}");
    // Ralenti rétabli une fois les fils arrêtés seulement : un fil encore vivant ne reprend
    // jamais des lectures lentes.
    let idle = match media.transport() {
        Some(ta) => ta.wait_idle(WAIT),
        None => media
            .syntax_analysis()
            .expect("syntaxe")
            .wait(WAIT)
            .is_some(),
    };
    assert!(idle, "fils de l'analyse encore vivants");
    hurry.store(false, Ordering::Release);
}

#[test]
#[ma_trace::covers("PERF.JOB.01")]
fn cancelled_analysis_stops_under_500ms_and_keeps_partial_results() {
    // TR 101 290 : `tr_cc` (défauts injectés, un résumé à garder) ; `ts_tr` est propre.
    let (hooks, hurry) = five_seconds_until();
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert!(wait_until(WAIT, || !dashboard(&t, s).summary.is_empty()));
    cancel_fast(&t, s, job, &hurry);
    let ta = t
        .test_media(s)
        .expect("média")
        .transport()
        .expect("transport");
    assert!(ta.wait_idle(Duration::ZERO), "fils ma-tr encore vivants");
    let d = dashboard(&t, s);
    assert_eq!(d.analysis.expect("analyse").state, RunState::Cancelled);
    assert_ne!(d.summary.len(), 0);

    // Transport demandé avec les débits : les tranches écrites restent.
    let job = start(&t, s, &[AnalysisKind::Tr101290, AnalysisKind::Bitrate])[0];
    assert!(wait_until(WAIT, || bitrate(&t, s).total_packets > 0));
    cancel_fast(&t, s, job, &hurry);
    let b = bitrate(&t, s);
    assert_eq!(b.analysis.expect("analyse").state, RunState::Cancelled);
    assert!(b.total_packets > 0 && !b.pids.is_empty(), "{b:?}");
    assert_eq!(
        dashboard(&t, s).analysis.expect("analyse").state,
        RunState::Cancelled
    );

    // Contrôle de syntaxe (ES brut, relu entrée par entrée). `es_h264` fait 5 Mo et 250 images :
    // à 5 s par Mio, environ 24 s, dont 0,1 s par image en moyenne.
    let hurry = Arc::new(AtomicBool::new(false));
    let hooks = slowed_until(Duration::from_secs(5), &hurry);
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "es_h264");
    let job = start(&t, s, &[AnalysisKind::Syntax])[0];
    assert!(wait_until(WAIT, || status(&t, s, AnalysisKind::Syntax)
        .current
        .is_some_and(|c| c.run != 0 && c.bytes_done > 0)));
    cancel_fast(&t, s, job, &hurry);
    let sa = t
        .test_media(s)
        .expect("média")
        .syntax_analysis()
        .expect("syntaxe");
    // Fil fini (`Some`), arrêté par l'annulation et non allé au bout du fichier.
    assert_eq!(
        sa.wait(Duration::ZERO),
        Some(ma_store::RunStatus::Cancelled)
    );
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
    let first = start(&t, s, &[AnalysisKind::Tr101290])[0];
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
    assert_eq!(done[0].job, jobs.last().expect("relance").job);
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
    // Le lancement automatique du contrôle vidéo ajouterait une tâche, selon l'instant.
    set_launch(&t, LaunchPolicy::OnDemand);
    let s = open_indexed(&t, "ts_ref");
    for job in start(&t, s, &[AnalysisKind::Tr101290, AnalysisKind::Syntax]) {
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    }
    let before: BTreeSet<JobId> = analysis_jobs(&t, s).iter().map(|j| j.job).collect();
    let mut st = t.settings();
    st.tr101290.pat_interval_ms += 100;
    t.set_settings(st).expect("réglages");
    let new: Vec<JobInfo> = analysis_jobs(&t, s)
        .into_iter()
        .filter(|j| !before.contains(&j.job))
        .collect();
    assert_eq!(
        new.iter().map(|j| j.kind).collect::<Vec<_>>(),
        vec![JobKind::Transport]
    );
    let end = wait_job(&t.rx, new[0].job, WAIT);
    assert_eq!(end.state, JobState::Done);
    assert_eq!(
        end.runs.iter().map(|r| r.kind).collect::<Vec<_>>(),
        vec![AnalysisKind::Tr101290]
    );
    // Un réglage d'un autre domaine ne relance rien.
    let mut st = t.settings();
    st.video.jump_gops = 2;
    t.set_settings(st).expect("réglages");
    assert_eq!(analysis_jobs(&t, s).len(), 3);
}

/// Média à télécharger : un réglage changé ne relance rien, mais les résultats gardés disent qu'ils sont ceux des
/// anciens réglages, jusqu'à une demande ou au retour des réglages.
#[ma_trace::covers("VCONF.RUN.01")]
#[test]
fn a_tr_setting_change_never_downloads_again_alone() {
    let path = corpus_file("ts_ref");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let url = server.url(&format!("/{}", path.file_name().unwrap().to_str().unwrap()));
    let t = engine_with_hooks(hooked_mode(DecodeModeName::Hardware));
    let s = t.open_url(url.as_str()).expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let shift = |ms: i64| {
        let mut st = t.settings();
        let now = i64::from(st.tr101290.pat_interval_ms);
        st.tr101290.pat_interval_ms = u32::try_from(now + ms).unwrap();
        t.set_settings(st).expect("réglages");
    };
    shift(10);
    assert!(!dashboard(&t, s).outdated, "aucune analyse");
    let kinds = [AnalysisKind::Tr101290, AnalysisKind::Bitrate];
    for job in start(&t, s, &kinds) {
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    }
    assert!(!dashboard(&t, s).outdated);
    let (jobs, before) = (analysis_jobs(&t, s).len(), settled_requests(&server));

    shift(100);
    assert_eq!(analysis_jobs(&t, s).len(), jobs, "rien ne repart seul");
    assert_eq!(settled_requests(&server), before);
    let kept = dashboard(&t, s);
    assert!(kept.outdated && !kept.indicators.is_empty());
    shift(-100);
    assert!(!dashboard(&t, s).outdated, "réglages revenus");

    shift(100);
    for job in start(&t, s, &kinds) {
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    }
    assert!(!dashboard(&t, s).outdated);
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
        let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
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
    let no_transport = ApiError::Unsupported {
        reason: UnsupportedReason::NoTransport,
    };
    assert_eq!(t.tr_dashboard(s, Vec::new()), Err(no_transport.clone()));
    assert_eq!(t.bitrate_stats(s, 1_000), Err(no_transport.clone()));
    assert_eq!(
        t.start_analysis(s, vec![AnalysisKind::Tr101290]),
        Err(no_transport)
    );
    let a = statuses(&t, s);
    let available: Vec<(AnalysisKind, bool)> = a.iter().map(|a| (a.kind, a.available)).collect();
    assert_eq!(
        available,
        vec![
            (AnalysisKind::Tr101290, false),
            (AnalysisKind::Bitrate, false),
            (AnalysisKind::Syntax, true),
            // Pas d'entrée `manifest` : session sans manifeste (M8a, tâche 14).
            (AnalysisKind::Timing, true),
            (AnalysisKind::Buffers, true),
        ]
    );
}

/// Loquet à usage unique entre le test et le crochet `tracking_stopped`.
#[derive(Default)]
struct Latch {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Latch {
    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn wait(&self) -> bool {
        let open = self.open.lock().unwrap();
        let (open, _) = self.cv.wait_timeout_while(open, WAIT, |o| !*o).unwrap();
        *open
    }
}

/// Crochets : le suivi de la première analyse s'arrête, fils de l'analyse arrêtés, avant ses
/// dernières lectures ; `reached` ouvert, il attend `go`.
fn paused_tracking() -> (TestHooks, Arc<Latch>, Arc<Latch>) {
    let (reached, go) = (Arc::new(Latch::default()), Arc::new(Latch::default()));
    let armed = AtomicBool::new(true);
    let hook = {
        let (reached, go) = (Arc::clone(&reached), Arc::clone(&go));
        move || {
            if armed.swap(false, Ordering::AcqRel) {
                reached.open();
                assert!(go.wait(), "barrière jamais levée");
            }
        }
    };
    let hooks = TestHooks {
        tracking_stopped: Some(Arc::new(hook)),
        ..TestHooks::default()
    };
    (hooks, reached, go)
}

#[test]
fn close_during_the_final_reads_finishes_cancelled() {
    // Fils de l'analyse arrêtés, suivi retenu avant ses dernières lectures ; fermeture : la base
    // est supprimée (au plus `RETIRE_WAIT` après), puis le suivi relit : `Discarded`, jeton levé
    // par la fermeture ⇒ `Cancelled`, à chaque fois.
    for _ in 0..3 {
        let (hooks, reached, go) = paused_tracking();
        let t = engine_with_hooks(hooks);
        let s = open_indexed(&t, "ts_ref");
        let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
        let store = Arc::clone(t.test_media(s).expect("média").store());
        assert!(reached.wait(), "suivi jamais arrêté");
        t.close(s).expect("fermeture");
        assert!(wait_until(WAIT, || store.is_discarded()));
        go.open();
        let end = wait_job(&t.rx, job, WAIT);
        assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    }
}

#[test]
fn read_error_after_cancel_ends_cancelled() {
    // Copie tronquée après l'indexation : la passe s'arrête sur une lecture en échec
    // (`truncated`). Suivi retenu (fils arrêtés, avant ses dernières lectures), tâche annulée,
    // puis suivi relâché : il rend l'échec de lecture, mais l'annulation a été demandée avant ⇒
    // `Cancelled`.
    let (hooks, reached, go) = paused_tracking();
    let t = engine_with_hooks(hooks);
    let path = t.files.path().join("copie.ts");
    std::fs::copy(corpus_file("ts_ref"), &path).expect("copie");
    let s = open(&t, &path);
    wait_index(&t, &t.rx);
    let size = std::fs::metadata(&path).expect("taille").len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("ouverture")
        .set_len(size / 2)
        .expect("troncature");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert!(reached.wait(), "suivi jamais arrêté");
    t.cancel_job(s, job).expect("annulation");
    go.open();
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!((end.state, end.error), (JobState::Cancelled, None));
}

#[test]
fn read_discarded_under_the_tracker_finishes_cancelled() {
    // Le suivi est dans sa lecture (voie « analyses » tenue au-delà de `RETIRE_WAIT`) quand la
    // fermeture supprime la base : `Discarded` relabellisé `Cancelled` (jeton levé).
    let (hooks, reached, go) = paused_tracking();
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "ts_ref");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let store = Arc::clone(t.test_media(s).expect("média").store());
    assert!(reached.wait(), "suivi jamais arrêté");
    let before = store.lane_reads(ReadLane::Analysis);
    let holder = {
        let store = Arc::clone(&store);
        std::thread::spawn(move || {
            let ms = u32::try_from(RETIRE_WAIT.as_millis()).unwrap() * 10;
            store.sleep_on(ReadLane::Analysis, ms)
        })
    };
    assert!(wait_until(WAIT, || store.lane_reads(ReadLane::Analysis) > before));
    go.open();
    t.close(s).expect("fermeture");
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert!(matches!(
        holder.join().expect("voie tenue"),
        Err(ma_store::StoreError::Discarded)
    ));
}

#[test]
fn tracking_ends_when_the_writer_fails() {
    // Écrivain arrêté sur une erreur pendant l'analyse : la ligne de l'analyse reste `Running`
    // en base ; la tâche finit `Failed` (`Internal` : la base, jamais `Io`) et libère son
    // créneau.
    let (hooks, hurry) = five_seconds_until();
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert!(wait_until(WAIT, || status(&t, s, AnalysisKind::Tr101290)
        .current
        .is_some_and(|c| c.bytes_done > 0)));
    let store = Arc::clone(t.test_media(s).expect("média").store());
    // Même ligne deux fois : clé primaire violée, l'écrivain s'arrête.
    store.put_frames(999, 0, 4, vec![0; 4]).expect("envoi");
    let _ = store.put_frames(999, 0, 4, vec![0; 4]);
    assert!(store.flush().is_err());
    hurry.store(true, Ordering::Release);
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Failed, "{end:?}");
    assert!(
        matches!(end.error, Some(ApiError::Internal { .. })),
        "{end:?}"
    );
    // L'analyse reflétée suit la tâche : jamais `Running` après sa fin.
    let current = status(&t, s, AnalysisKind::Tr101290)
        .current
        .expect("analyse");
    assert_eq!(
        (current.job, current.state),
        (Some(job), RunState::Failed),
        "{current:?}"
    );
    // Créneau libéré : une passe suivante est admise.
    let next = start(&t, s, &[AnalysisKind::Syntax])[0];
    let after = wait_job(&t.rx, next, WAIT);
    assert_ne!(after.state, JobState::Pending, "{after:?}");
}

#[test]
fn analysis_replaced_outside_its_job_is_not_left_running() {
    // Analyse TR relancée hors du moteur (`TransportAnalysis::analyze`) : le suivi de la tâche
    // voit une autre analyse courante et finit `Cancelled` ; son analyse reflétée aussi. Une
    // relance par le moteur ensuite est reflétée telle quelle.
    let (hooks, hurry) = five_seconds_until();
    let t = engine_with_hooks(hooks);
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert!(wait_until(WAIT, || status(&t, s, AnalysisKind::Tr101290)
        .current
        .is_some_and(|c| c.bytes_done > 0)));
    let run = status(&t, s, AnalysisKind::Tr101290)
        .current
        .expect("analyse")
        .run;
    let ta = t
        .test_media(s)
        .expect("média")
        .transport()
        .expect("transport");
    let outside = ta
        .analyze(&[RunKind::Tr], TrConfig::default())
        .expect("relance hors du moteur");
    assert_ne!(outside.first().map(|&(_, r)| r), Some(run));
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    let current = status(&t, s, AnalysisKind::Tr101290)
        .current
        .expect("analyse");
    assert_eq!(
        (current.job, current.run, current.state),
        (Some(job), run, RunState::Cancelled),
        "{current:?}"
    );
    hurry.store(true, Ordering::Release);
    assert!(ta.wait_idle(WAIT), "fils ma-tr encore vivants");

    // Relance par le moteur : l'analyse reflétée est la sienne.
    let next = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let end = wait_job(&t.rx, next, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let current = status(&t, s, AnalysisKind::Tr101290)
        .current
        .expect("analyse");
    assert_eq!(
        (current.job, current.state),
        (Some(next), RunState::Complete),
        "{current:?}"
    );
}

#[test]
fn next_pass_waits_for_the_cancelled_threads() {
    // 300 ms par bloc de 4 Mio, jamais levé : les fils `ma-tr` finissent leur bloc en cours
    // (moins que `STOP_BUDGET`) ; la passe suivante n'est admise qu'une fois arrêtés.
    let t = engine_with_hooks(slowed(Duration::from_millis(75)));
    let s = open_indexed(&t, "ts_cbr25");
    let tr = start(&t, s, &[AnalysisKind::Tr101290])[0];
    assert!(wait_until(WAIT, || status(&t, s, AnalysisKind::Tr101290)
        .current
        .is_some_and(|c| c.bytes_done > 0)));
    let syntax = start(&t, s, &[AnalysisKind::Syntax])[0];
    let ta = t
        .test_media(s)
        .expect("média")
        .transport()
        .expect("transport");
    assert!(!ta.wait_idle(Duration::ZERO), "analyse TR déjà finie");
    t.cancel_job(s, tr).expect("annulation");
    wait_job_state(&t, syntax, JobState::Running);
    assert!(
        ta.wait_idle(Duration::ZERO),
        "passe suivante admise avant l'arrêt des fils ma-tr"
    );
    let ended = analysis_jobs(&t, s).into_iter().find(|j| j.job == tr);
    assert_eq!(ended.map(|j| j.state), Some(JobState::Cancelled));
}

fn report_counts(t: &Engine, s: SessionId) -> ReportCounts {
    value(
        t,
        s,
        t.report_counts(s, ReportFilter::default()),
        JobResult::into_report_counts,
    )
}

/// Compteurs en base des analyses courantes de `s`.
fn stored_counts(t: &Engine, s: SessionId) -> ReportCounts {
    let store = Arc::clone(t.test_media(s).expect("média").store());
    let c = store
        .message_counts(&MessageFilter::default())
        .expect("compteurs en base");
    let mut runs: Vec<u32> = std::iter::once(0)
        .chain(
            [RunKind::Tr, RunKind::Bitrate, RunKind::Syntax]
                .into_iter()
                .filter_map(|k| store.current_run(k)),
        )
        .chain(store.current_track_runs())
        .collect();
    runs.sort_unstable();
    ReportCounts {
        errors: c.errors,
        warnings: c.warnings,
        infos: c.infos,
        muted: c.muted,
        runs,
    }
}

#[test]
fn report_counts_are_read_back_after_a_resync() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "tr_cc");
    // Avant toute analyse : les messages de l'indexation.
    assert_eq!(report_counts(&t, s), stored_counts(&t, s));
    // Relances sans lire les événements : la file déborde (`Event::Resync`).
    let mut last = None;
    for _ in 0..1_100 {
        last = Some(start(&t, s, &[AnalysisKind::Tr101290])[0]);
    }
    let last = last.expect("relance");
    assert!(wait_until(WAIT * 4, || analysis_jobs(&t, s)
        .iter()
        .any(|j| j.job == last && j.state == JobState::Done)));
    assert_eq!(t.rx.try_recv(), Some(Event::Resync));
    let counts = report_counts(&t, s);
    assert_eq!(counts, stored_counts(&t, s));
    assert!(counts.errors > 0, "{counts:?}");
    t.close(s).expect("fermeture");
    assert_eq!(
        t.report_counts(s, ReportFilter::default()).unwrap_err(),
        ApiError::SessionClosed { session: s }
    );
}

#[test]
fn report_counts_event_follows_the_analysis() {
    // Analyse ralentie (environ 5 s) : plusieurs relevés pendant qu'elle avance.
    let t = engine_with_hooks(five_seconds());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
    let mut seen = Vec::new();
    let mut done = false;
    let deadline = Instant::now() + WAIT * 2;
    // Jusqu'à la fin de la tâche, puis ce qui reste dans la file (un relevé retenu par la limite
    // de débit du canal arrive dans les 100 ms).
    loop {
        let e = if done {
            t.rx.recv_timeout(Duration::from_millis(500))
        } else {
            let left = deadline.saturating_duration_since(Instant::now());
            Some(t.rx.recv_timeout(left).expect("analyse non finie"))
        };
        match e {
            Some(Event::ReportCounts { session, counts }) => {
                assert_eq!(session, s);
                seen.push(counts);
            }
            Some(Event::Job { job: info }) if info.job == job && info.state == JobState::Done => {
                done = true;
            }
            Some(Event::Resync) => panic!("événements perdus"),
            Some(_) => {}
            None => break,
        }
    }
    assert!(
        seen.windows(2).any(|w| w[1].errors > w[0].errors),
        "aucun relevé croissant : {seen:?}"
    );
    // Le dernier relevé émis est celui que l'accesseur relit.
    assert_eq!(seen.last().cloned(), Some(report_counts(&t, s)));
}

/// CRC 32 des sections MPEG-2 (polynôme 0x04C11DB7, sans réflexion).
fn mpeg_crc(data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Copie de `ts_ref` sans piste vidéo : dans chaque PMT, les flux vidéo (MPEG-1/2, MPEG-4,
/// H.264, HEVC) deviennent des données privées (0x06), CRC recalculé.
fn without_video(dir: &Path) -> std::path::PathBuf {
    let mut data = std::fs::read(corpus_file("ts_ref")).expect("ts_ref");
    let pid = |p: &[u8]| (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]);
    let mut retyped = 0;
    for p in data.as_chunks_mut::<188>().0 {
        // PMT de `ts_ref` (PID 0x1000), début de section, charge utile seule.
        if pid(p) != 0x1000 || p[1] & 0x40 == 0 || (p[3] >> 4) & 0x3 != 1 {
            continue;
        }
        let at = 5 + usize::from(p[4]);
        let len = (usize::from(p[at + 1] & 0x0F) << 8) | usize::from(p[at + 2]);
        let end = at + 3 + len - 4;
        let info = (usize::from(p[at + 10] & 0x0F) << 8) | usize::from(p[at + 11]);
        let mut es = at + 12 + info;
        while es + 5 <= end {
            if matches!(p[es], 0x01 | 0x02 | 0x10 | 0x1B | 0x24) {
                p[es] = 0x06;
                retyped += 1;
            }
            es += 5 + ((usize::from(p[es + 3] & 0x0F) << 8) | usize::from(p[es + 4]));
        }
        let crc = mpeg_crc(&p[at..end]);
        p[end..end + 4].copy_from_slice(&crc.to_be_bytes());
    }
    assert!(retyped > 0, "aucune PMT retouchée");
    let path = dir.join("no_video.ts");
    std::fs::write(&path, data).expect("copie");
    path
}

#[test]
fn launch_decision_does_not_wait_for_frames_that_cannot_come() {
    // Sans crochet ni image demandée, le mode du service d'images reste inconnu ; la décision
    // est prise quand même.
    let decided = |t: &TestEngine, s: SessionId| {
        assert!(
            wait_until(WAIT, || statuses(t, s)[0].auto.is_some()),
            "aucune décision"
        );
        statuses(t, s)[0].auto
    };
    // `hw_decode = off` : logiciel d'emblée, `Auto` laisse à la demande.
    let t = engine_with_hooks(TestHooks::default());
    let mut st = t.settings();
    st.video.hw_decode = HwDecode::Off;
    t.set_settings(st).expect("réglages");
    let s = open_indexed(&t, "ts_ref");
    assert_eq!(decided(&t, s), Some(false));
    // Le contrôle vidéo part dans tous les modes.
    let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
    assert_eq!(jobs, [JobKind::SyntaxCheck]);

    // Sans piste vidéo : la règle (logiciel d'emblée) est gardée par `launch.rs`, mais un tel
    // fichier n'ouvre pas de session (`OpenError::NoVideo` ⇒ `Unsupported { NoVideo }`).
    let t = engine_with_hooks(TestHooks::default());
    t.open(&without_video(t.files.path()), None);
    let failed = loop {
        match t.rx.recv_timeout(WAIT) {
            Some(Event::Session {
                state: SessionState::Failed,
                error,
                ..
            }) => break error,
            Some(Event::Session {
                state: SessionState::Ready,
                ..
            }) => panic!("fichier sans vidéo ouvert"),
            Some(_) => {}
            None => panic!("ouverture sans issue"),
        }
    };
    assert_eq!(
        failed,
        Some(ApiError::Unsupported {
            reason: UnsupportedReason::NoVideo
        })
    );

    // `Always` : lancé sans attendre le mode.
    let t = engine_with_hooks(TestHooks::default());
    set_launch(&t, LaunchPolicy::Always);
    let s = open_indexed(&t, "ts_ref");
    assert_eq!(decided(&t, s), Some(true));
    let jobs: Vec<JobKind> = analysis_jobs(&t, s).iter().map(|j| j.kind).collect();
    assert_eq!(jobs, vec![JobKind::Transport, JobKind::SyntaxCheck]);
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
        .jobs
        .into_iter()
        .find(|j| j.kind == JobKind::Index)
        .expect("indexation")
        .job;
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

fn timed_requests() -> [(&'static str, Timed); 5] {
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
        ("report_page", |e, s, _| {
            e.report_page(s, ReportFilter::default(), ReportFrom::End, MAX_PAGE)
                .map(|_| ())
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
    let job = start(&t, s, &[AnalysisKind::Tr101290])[0];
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
        .any(|j| j.job == job && j.state == JobState::Running)));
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

/// Paquets insérés dans `ts_ref` par [`ts_ref_with_early_pcrs`], après ses trois premiers
/// (SDT, PAT, PMT).
const EARLY_PACKETS: usize = 42;

/// Paquet PCR seul du PID `pid` (champ d'adaptation seul, compteur `cc` inchangé faute de charge
/// utile), PCR `pcr` (ticks de 27 MHz).
fn pcr_only_packet(pid: u16, cc: u8, pcr: u64) -> [u8; 188] {
    let (base, ext) = (pcr / 300, pcr % 300);
    let mut p = [0xFFu8; 188];
    #[expect(clippy::cast_possible_truncation, reason = "octets du PID et du PCR")]
    {
        p[..6].copy_from_slice(&[
            0x47,
            (pid >> 8) as u8,
            pid as u8,
            0x20 | (cc & 0x0F),
            183,
            0x10,
        ]);
        p[6] = (base >> 25) as u8;
        p[7] = (base >> 17) as u8;
        p[8] = (base >> 9) as u8;
        p[9] = (base >> 1) as u8;
        p[10] = ((base & 1) << 7) as u8 | 0x7E | (ext >> 8) as u8;
        p[11] = ext as u8;
    }
    p
}

/// `ts_ref` où sont insérés, après sa PMT (3e paquet) et avant sa 1re image, trois paquets PCR
/// seuls de 0x100 espacés de 40 ms (le dernier 40 ms avant le 1er PCR du fichier), chacun suivi
/// de 13 paquets nuls : l'horloge d'arrivée a son débit avant la 1re image, le premier point de
/// la série commence avant elle.
fn ts_ref_with_early_pcrs(dir: &Path) -> std::path::PathBuf {
    let data = std::fs::read(corpus_file("ts_ref")).expect("ts_ref");
    let first = data
        .as_chunks::<188>()
        .0
        .iter()
        .find(|p| {
            let pid = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
            pid == 0x100 && p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0
        })
        .expect("paquet PCR de 0x100");
    let base = u64::from(first[6]) << 25
        | u64::from(first[7]) << 17
        | u64::from(first[8]) << 9
        | u64::from(first[9]) << 1
        | u64::from(first[10]) >> 7;
    let pcr0 = base * 300 + (u64::from(first[10] & 1) << 8 | u64::from(first[11]));
    let mut null = [0xFFu8; 188];
    null[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    let mut out = data[..3 * 188].to_vec();
    for k in (1..=3u64).rev() {
        out.extend_from_slice(&pcr_only_packet(0x100, first[3], pcr0 - k * 1_080_000));
        for _ in 0..13 {
            out.extend_from_slice(&null);
        }
    }
    assert_eq!(out.len(), (3 + EARLY_PACKETS) * 188);
    out.extend_from_slice(&data[3 * 188..]);
    let path = dir.join("ts_ref_early_pcrs.ts");
    std::fs::write(&path, out).expect("écriture");
    path
}

/// Point avant la première image : `frame` absente, sans attente (`frame_pending` faux) ; les
/// suivants sont situés.
#[test]
fn series_point_before_the_first_frame_has_no_frame() {
    let dir = tempfile::tempdir().expect("dossier");
    let t = engine_with_hooks(TestHooks::default());
    let s = open(&t, &ts_ref_with_early_pcrs(dir.path()));
    wait_index(&t, &t.rx);
    let job = start(&t, s, &[AnalysisKind::Bitrate])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let video = t.session().file.expect("fichier").videos[0].video;
    let series = value(
        &t,
        s,
        t.bitrate_series(s, Vec::new(), 64, Some(video)),
        JobResult::into_bitrate_series,
    );
    let first = &series.points[0];
    assert!(
        first.offset < ((3 + EARLY_PACKETS) * 188) as u64,
        "{first:?}"
    );
    assert_eq!(
        (first.frame, first.frame_pending),
        (None, false),
        "{first:?}"
    );
    let last = series.points.last().expect("points");
    assert!(last.frame.is_some() && !last.frame_pending, "{last:?}");
}

/// Débits relancés seuls après une passe TR 101 290 et débits finie : l'analyse TR reste la
/// même (même analyse, terminée, résultats gardés) ; seuls les débits repartent.
#[test]
fn bitrate_relaunch_after_a_finished_pass_keeps_the_tr_analysis() {
    let t = engine_with_hooks(TestHooks::default());
    let s = open_indexed(&t, "tr_cc");
    let job = start(&t, s, &[AnalysisKind::Tr101290, AnalysisKind::Bitrate])[0];
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    let before = dashboard(&t, s);
    let tr = before.analysis.expect("analyse TR");
    let br = bitrate(&t, s).analysis.expect("analyse des débits");
    let again = start(&t, s, &[AnalysisKind::Bitrate]);
    assert_eq!(again.len(), 1);
    assert_eq!(wait_job(&t.rx, again[0], WAIT).state, JobState::Done);
    let after = dashboard(&t, s);
    assert_eq!(after.analysis, Some(tr));
    assert_eq!(after.summary, before.summary);
    let br2 = bitrate(&t, s)
        .analysis
        .expect("nouvelle analyse des débits");
    assert_ne!(br2.run, br.run);
    assert_eq!((br2.state, br2.job), (RunState::Complete, Some(again[0])));
}
