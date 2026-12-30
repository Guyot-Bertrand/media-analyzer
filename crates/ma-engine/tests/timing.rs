//! Onglet Timing (M8f) : lancement de l'analyse, vue, séries, horodatages d'une image et réglages.

mod common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{
    TestEngine, WAIT, engine_custom, engine_with_hooks, wait_index, wait_job, wait_state,
};
use ma_bits::{BitWriter, escape};
use ma_core::{Codec, StampFlags};
use ma_decode::{DecodeError, DecodeErrorKind, Decoder, DecoderFactory, ModePref};
use ma_engine::api::{
    AnalysisKind, AnalysisStatus, AnalysisWait, ApiError, BreakCauseName, BuffersLaunch,
    BuffersRulesView, CadenceSourceName, CurveName, CurveUnit, DecodeModeName, ExportFormat,
    ExportedView, FamilyName, FrameIndex, FrameRequest, JobId, JobInfo, JobKind, JobResult,
    JobState, LaunchPolicy, Locale, MAX_CURVE_POINTS, MAX_PAGE, NoSlope, NotReadyReason, PassState,
    PictureTiming, Reply, ReportExport, ReportFilter, ReportFrom, ReportRow, RequestField,
    SeriesQuery, SessionId, SessionState, Severity, TimingJob, TimingReason, TimingSeries,
    TimingSettings, TimingUnjudged, TimingView, Verdict, ViewExport,
};
use ma_engine::{Engine, ExportPoint, TestHooks};
use ma_open::FsResolver;
use ma_testkit::corpus_file;
use ma_testkit::cut::{SourcePicture, cut_before, drop_packets, picture_map, split_heads};
use ma_testkit::http::TestServer;
use ma_testkit::tstd_mux::{AUDIO_PID, PacketPlan, TestAu, TstdMux, VIDEO_PID, slot_tick};
use ma_trace::covers;

const VIDEO: u32 = VIDEO_PID as u32;
const MS: i64 = 27_000;
/// Débit des flux fabriqués : un paquet toutes les 7,52 ms.
const RATE: u64 = 200_000;
const OWN: StampFlags = StampFlags::PTS.with(StampFlags::OWN_PES);

// ------------------------------------------------------------------ flux fabriqués

fn nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, header];
    v.extend(escape(&w.finish()));
    v
}

/// SPS 0 et PPS 0, à 25 images par seconde déclarées fixes ; `low_delay` : un HRD qui déclare le faible délai.
fn sets(low_delay: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.ue(2);
    w.ue(1);
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    w.u(2, 0b11);
    w.u(1, 0);
    w.u(1, 1);
    w.u(4, 0);
    w.u(1, 1);
    w.u(32, 1);
    w.u(32, 50);
    w.u(1, 1);
    if low_delay {
        w.u(1, 1);
        w.ue(0);
        w.u(8, 0);
        w.ue(999);
        w.ue(999);
        w.u(1, 0);
        w.u(5, 23);
        w.u(5, 23);
        w.u(5, 23);
        w.u(5, 0);
        w.u(1, 0);
        w.u(1, 1);
        w.u(2, 0);
    } else {
        w.u(4, 0);
    }
    let sps = nal(0x67, w);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(2, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(3, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(3, 0b100);
    [sps, nal(0x68, w)].concat()
}

/// Access unit : IDR et ses jeux toutes les 100 images, sinon P de référence.
fn picture(rank: u64) -> Vec<u8> {
    picture_in(rank, false)
}

fn picture_in(rank: u64, low_delay: bool) -> Vec<u8> {
    let idr = rank == 0;
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.u(4, rank % 16);
    if idr {
        w.ue(0);
    }
    w.u(6, (2 * rank) % 64);
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    let mut au = vec![0, 0, 0, 1, 0x09, 0xF0];
    if idr {
        au.extend(sets(low_delay));
    }
    au.extend(nal(if idr { 0x65 } else { 0x41 }, w));
    au
}

fn plain(n: u64, pts: impl Fn(i64) -> i64) -> Vec<TestAu> {
    (0..n)
        .map(|i| TestAu {
            bytes: picture(i % 100),
            pts: pts(i64::try_from(i).unwrap()),
            dts: None,
            stamps: OWN,
        })
        .collect()
}

/// PTS à 25 images par seconde depuis 1 s.
fn at_25(i: i64) -> i64 {
    90_000 + i * 3_600
}

fn mux(aus: Vec<TestAu>) -> TstdMux {
    TstdMux::constant(RATE).video(Codec::H264, aus)
}

fn packet_at(ms: i64) -> u64 {
    u64::try_from(ms * MS).unwrap() * RATE / (188 * 8 * 27_000_000)
}

/// Instant de l'image `i` dans le multiplex, en ms.
fn sent(i: i64) -> i64 {
    100 + 40 * i
}

/// 500 images qui perdent 122 ms de marge en 20 s : elle passe sous 40 ms.
fn drifting() -> Vec<u8> {
    let aus = plain(500, |i| (sent(i) + 130) * 90 - 22 * i);
    let place = |(i, au): (i64, &TestAu)| {
        let payload = 14 + au.bytes.len();
        PacketPlan {
            at: slot_tick(RATE, packet_at(sent(i))),
            pid: VIDEO_PID,
            adaptation: u8::try_from(184 - payload).unwrap(),
            payload,
            duplicate: false,
        }
    };
    let places = (0..).zip(&aus).map(place).collect();
    mux(aus).place(places).build().0
}

/// 600 images saines, deux bases de temps.
fn two_bases() -> Vec<u8> {
    let mut aus = plain(600, at_25);
    for (i, au) in (0..).zip(&mut aus).skip(300) {
        au.pts = 9_000_000 + (i - 300) * 3_600;
    }
    mux(aus)
        .discontinuity_at(packet_at(12_600), 9_000_000 - 54_000)
        .build()
        .0
}

// ------------------------------------------------------------------ moteur

fn engine(f: impl FnOnce(&mut TimingSettings)) -> TestEngine {
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        ..TestHooks::default()
    });
    configure(&t, f);
    t
}

fn configure(t: &Engine, f: impl FnOnce(&mut TimingSettings)) {
    let mut s = t.settings();
    let mut c = s.timing.unwrap_or_default();
    f(&mut c);
    s.timing = Some(c);
    t.set_settings(s).expect("réglages");
}

fn on_demand() -> TestEngine {
    let t = engine(|_| {});
    let mut s = t.settings();
    s.analysis.launch = LaunchPolicy::OnDemand;
    t.set_settings(s).expect("réglages");
    t
}

/// Ouvre `bytes` et attend son index ; sa vidéo choisie.
fn open(t: &TestEngine, bytes: &[u8]) -> (SessionId, u32) {
    let path = t.files.path().join("t.ts");
    std::fs::write(&path, bytes).expect("fichier");
    open_path(t, &path)
}

fn open_path(t: &TestEngine, path: &std::path::Path) -> (SessionId, u32) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    let file = t.session().file.expect("fichier");
    (s, file.video.expect("vidéo"))
}

fn value<T>(
    t: &Engine,
    s: SessionId,
    r: Reply<T>,
    unwrap: fn(JobResult) -> Option<T>,
) -> Result<T, ApiError> {
    let job = match r {
        Reply::Ready { value, .. } => return Ok(value),
        Reply::Deferred { job, .. } => job,
    };
    let deadline = Instant::now() + WAIT;
    loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning,
            }) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            r => return r.map(|a| unwrap(a.value).expect("résultat d'une autre requête")),
        }
    }
}

fn view(t: &Engine, s: SessionId, video: u32) -> TimingView {
    let r = t.timing_view(s, video, false).expect("vue");
    value(t, s, r, JobResult::into_timing_view).expect("vue")
}

/// Vue d'une analyse finie.
fn done(t: &Engine, s: SessionId, video: u32) -> TimingView {
    let deadline = Instant::now() + WAIT;
    loop {
        let v = view(t, s, video);
        if v.timing == PassState::Done {
            return v;
        }
        let going = matches!(v.timing, PassState::Waiting | PassState::Running { .. });
        assert!(going && Instant::now() < deadline, "{:?}", v.timing);
        assert_eq!(v.verdict, Verdict::Pending);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ask(t: &Engine, s: SessionId, q: SeriesQuery) -> Result<TimingSeries, ApiError> {
    let r = t.timing_series(s, q)?;
    value(t, s, r, JobResult::into_timing_series)
}

fn query(curves: &[CurveName], from: i64, to: i64, points: u32) -> SeriesQuery {
    SeriesQuery {
        video: VIDEO,
        audio: None,
        curves: curves.to_vec(),
        from,
        to,
        points,
        cpb: None,
    }
}

fn picture_of(t: &Engine, s: SessionId, idx: u32) -> Result<PictureTiming, ApiError> {
    let r = t.timing_picture(s, VIDEO, idx, false)?;
    value(t, s, r, JobResult::into_timing_picture)
}

fn report(t: &Engine, s: SessionId) -> Vec<ReportRow> {
    let r = t.report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE);
    value(t, s, r.expect("rapport"), JobResult::into_report_page)
        .expect("rapport")
        .rows
}

fn said(t: &Engine, s: SessionId) -> Vec<String> {
    let rows = report(t, s).into_iter();
    let of = rows.filter(|r| ["timing", "buffer"].contains(&r.sub_family.as_str()));
    of.map(|r| r.description.id).collect()
}

fn jobs(t: &Engine, s: SessionId) -> Vec<JobInfo> {
    jobs_of(t, s, JobKind::Timing)
}

fn jobs_of(t: &Engine, s: SessionId, kind: JobKind) -> Vec<JobInfo> {
    let all = t.jobs(s).expect("tâches").value.jobs.into_iter();
    all.filter(|j| j.kind == kind).collect()
}

/// Première analyse lancée, juste après l'index complet.
fn launched(t: &Engine, s: SessionId) -> JobId {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(j) = jobs(t, s).first() {
            return j.job;
        }
        assert!(Instant::now() < deadline, "aucune analyse");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn status(t: &Engine, s: SessionId, kind: AnalysisKind) -> AnalysisStatus {
    let all = t.analyses(s).expect("analyses").value.analyses;
    all.into_iter().find(|a| a.kind == kind).expect("genre")
}

fn finished(t: &TestEngine, job: JobId) {
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
}

fn curve(v: &TimingView, id: CurveName) -> &ma_engine::api::CurveInfo {
    v.curves.iter().find(|c| c.id == id).expect("courbe")
}

// ------------------------------------------------------------------ lancement

/// Lancée seule dès l'index complet, décodage logiciel compris : elle ne lit pas le fichier.
#[covers("TIME.MARGIN.02", "UI.TIMING.08")]
#[test]
fn timing_runs_after_index() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    finished(&t, launched(&t, s));
    let a = status(&t, s, AnalysisKind::Timing);
    assert_eq!((a.available, a.auto, a.wait), (true, Some(true), None));
    assert!(a.current.expect("lancée").run > 0);
    // Déjà au rapport, sans que l'onglet ait été ouvert.
    assert!(said(&t, s).contains(&"tim-margin-low".to_owned()));

    let v = view(&t, s, video);
    assert_eq!((v.timing, v.timing_wait), (PassState::Done, None));
    assert_eq!((v.buffers, v.stale), (PassState::Off, false));
    assert_eq!(v.verdict, Verdict::Warning);
    let low = v.episodes.iter().find(|e| e.id == "tim-margin-low");
    let low = low.expect("épisode");
    assert_eq!(low.severity, Severity::Warning);
    assert_eq!(low.hint, "tim-margin-low-hint");
    assert!(low.start < low.end && low.end < v.duration && low.worst < 40 * MS);
    let rows = report(&t, s);
    let row = rows.iter().find(|r| Some(r.seq) == low.message);
    assert_eq!(row.expect("message").description.id, "tim-margin-low");
    assert_eq!(v.episodes_total, v.episodes.len() as u64);

    let margin = curve(&v, CurveName::Margin);
    assert!(margin.available && margin.reason.is_none() && !margin.estimated);
    let av = curve(&v, CurveName::Av);
    assert_eq!(
        (av.available, av.reason),
        (false, Some(TimingReason::NoAudio))
    );
    let cadence = curve(&v, CurveName::Cadence).cadence.expect("cadence");
    assert_eq!((cadence.num, cadence.den), (25, 1));
    assert_eq!(cadence.source, CadenceSourceName::Declared);
    assert!(!cadence.varies);
    assert_eq!(jobs(&t, s).len(), 1, "la vue ne relance rien");
}

/// À la demande : rien ne part avant que l'onglet demande sa vue.
#[covers("UI.TIMING.08")]
#[test]
fn on_demand_waits_for_view() {
    let t = on_demand();
    let (s, video) = open(&t, &drifting());
    let deadline = Instant::now() + WAIT;
    while status(&t, s, AnalysisKind::Timing).auto.is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let a = status(&t, s, AnalysisKind::Timing);
    let on_demand = Some(AnalysisWait::OnDemand);
    assert_eq!((a.auto, a.wait, a.current), (Some(false), on_demand, None));
    assert_eq!(jobs(&t, s), []);

    done(&t, s, video);
    assert_eq!(status(&t, s, AnalysisKind::Timing).wait, None);
    assert_eq!(jobs(&t, s).len(), 1);
}

/// Indexation ralentie d'une seconde.
fn slow_index() -> TestHooks {
    TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| {
            o.commit_delay = Duration::from_secs(1);
        })),
        ..TestHooks::default()
    }
}

/// Demandée pendant l'indexation puis annulée, elle ne repart que sur demande, même si la vue est relue.
#[test]
fn a_cancelled_analysis_waits_for_a_request() {
    let t = engine_with_hooks(slow_index());
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    assert_eq!(view(&t, s, video).timing, PassState::Waiting);
    t.cancel_job(s, jobs(&t, s)[0].job).expect("annulation");
    wait_index(&t, &t.rx);
    let v = view(&t, s, video);
    assert_eq!(v.timing, PassState::Cancelled { percent: 0 });
    assert_eq!((v.verdict, v.timing_wait), (Verdict::Pending, None));
    let q = SeriesQuery {
        video,
        ..query(&[CurveName::Margin], 0, 1, 1)
    };
    assert_eq!(ask(&t, s, q).expect("séries").complete_to, Some(0));
    assert_eq!(jobs(&t, s).len(), 1);
    let kinds = vec![AnalysisKind::Timing];
    let job = t.start_analysis(s, kinds).expect("lancement").value.jobs[0];
    finished(&t, job);
    assert_eq!(view(&t, s, video).timing, PassState::Done);
}

/// Indexation arrêtée : aucune analyse ne partira, et la vue le dit.
#[covers("UI.TIMING.08")]
#[test]
fn view_says_wait_reason() {
    let t = engine_with_hooks(slow_index());
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let all = t.jobs(s).expect("tâches").value.jobs;
    let index = all.iter().find(|j| j.kind == JobKind::Index);
    let index = index.expect("indexation").job;
    t.cancel_job(s, index).expect("annulation");
    wait_job(&t.rx, index, WAIT);
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    let deadline = Instant::now() + WAIT;
    let v = loop {
        let v = view(&t, s, video);
        if v.timing == PassState::Off || Instant::now() > deadline {
            break v;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(v.timing, PassState::Off);
    assert_eq!(v.timing_wait, Some(AnalysisWait::IndexIncomplete));
    assert_eq!(v.verdict, Verdict::Pending);
    assert_eq!(v.episodes, []);
    let unknown = t.timing_view(s, 0x1ABC, false).map(|_| ());
    assert_eq!(unknown, Err(ApiError::UnknownVideo { video: 0x1ABC }));
    // « Pas encore » serait faux : rien ne viendra.
    let asked = t.timing_picture(s, video, 0, false);
    let said = asked.and_then(|r| value(&t, s, r, JobResult::into_timing_picture));
    let reason = NotReadyReason::IndexIncomplete;
    assert_eq!(said, Err(ApiError::NotReady { reason }));
}

/// Tient l'analyse à chaque consultation de l'annulation, jusqu'à ce que le test la laisse avancer.
#[derive(Default)]
struct Gate {
    /// (pas permis, analyse arrêtée au pas suivant)
    state: Mutex<(u64, bool)>,
    moved: Condvar,
}

impl Gate {
    fn wait(&self) {
        let mut st = self.state.lock().unwrap();
        while st.0 == 0 {
            st.1 = true;
            self.moved.notify_all();
            st = self.moved.wait(st).unwrap();
        }
        st.0 -= 1;
        st.1 = false;
    }

    fn allow(&self, steps: u64) {
        let mut st = self.state.lock().unwrap();
        (st.0, st.1) = (steps, false);
        self.moved.notify_all();
    }

    /// Laisse faire un pas, et attend le suivant.
    fn step(&self) {
        self.allow(1);
        let st = self.state.lock().unwrap();
        let parked = self.moved.wait_timeout_while(st, WAIT, |st| !st.1);
        assert!(!parked.unwrap().1.timed_out(), "analyse perdue");
    }
}

/// Analyse d'une vidéo de six minutes, tenue dès que des points de la marge sont écrits.
fn held() -> (TestEngine, Arc<Gate>, SessionId, u32) {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        timing_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &mux(plain(9_000, at_25)).build().0);
    launched(&t, s);
    let store = Arc::clone(t.test_media(s).expect("média").store());
    for _ in 0..100_000 {
        gate.step();
        store.flush().expect("base");
        let q = query(&[CurveName::Margin], 0, 1, 1);
        if ask(&t, s, q).expect("séries").complete_to > Some(0) {
            return (t, gate, s, video);
        }
    }
    panic!("aucun point");
}

/// Pendant l'analyse, les courbes se lisent jusqu'où elles sont écrites ; le reste vient à la fin.
#[covers("UI.TIMING.08")]
#[test]
fn a_running_analysis_shows_what_is_written() {
    let (t, gate, s, video) = held();
    let v = view(&t, s, video);
    assert!(
        matches!(v.timing, PassState::Running { percent: 0..=99 }),
        "{:?}",
        v.timing
    );
    assert_eq!((v.verdict, v.unjudged.len()), (Verdict::Pending, 0));
    assert!(curve(&v, CurveName::Margin).available && v.duration > 0);

    let ask_all = || ask(&t, s, query(&[CurveName::Margin], 0, i64::MAX, 100)).expect("séries");
    let part = ask_all();
    assert_eq!(part.complete_to, Some(v.duration));
    let last = part.series[0].points.last().expect("point").t;
    assert!(last < v.duration && part.series[0].stats.is_some());

    gate.allow(u64::MAX);
    let end = done(&t, s, video);
    assert!(end.duration > v.duration);
    let whole = ask_all();
    assert_eq!(whole.complete_to, None);
    assert!(whole.series[0].points.last().expect("point").t > last);
    // Ce qui était montré n'a pas changé.
    let again = query(&[CurveName::Margin], 0, v.duration, 100);
    let again = ask(&t, s, again).expect("séries");
    assert_eq!(again.series[0].points, part.series[0].points);
}

/// Annulée en route : l'état et l'avancement le disent, sans aucun verdict ; elle ne repart que sur demande.
#[test]
fn a_started_analysis_can_be_cancelled() {
    let (t, gate, s, video) = held();
    let job = jobs(&t, s)[0].job;
    t.cancel_job(s, job).expect("annulation");
    gate.allow(u64::MAX);
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    let v = view(&t, s, video);
    assert!(
        matches!(v.timing, PassState::Cancelled { percent: 0..=99 }),
        "{:?}",
        v.timing
    );
    assert_eq!(
        (v.verdict, v.stale, v.episodes.len()),
        (Verdict::Pending, false, 0)
    );
    assert_eq!(jobs(&t, s).len(), 1);
    let kinds = vec![AnalysisKind::Timing];
    let job = t.start_analysis(s, kinds).expect("lancement").value.jobs[0];
    finished(&t, job);
    assert_eq!(checked(&t, s, video).verdict, Verdict::Ok);
}

/// Fichier réécrit depuis son ouverture : l'analyse échoue, et la vue dit de le rouvrir.
#[covers("UI.TIMING.08")]
#[test]
fn a_rewritten_file_is_stale() {
    let t = on_demand();
    let (s, video) = open(&t, &drifting());
    std::fs::write(t.files.path().join("t.ts"), two_bases()).expect("fichier");
    let deadline = Instant::now() + WAIT;
    let v = loop {
        let v = view(&t, s, video);
        let going = matches!(v.timing, PassState::Waiting | PassState::Running { .. });
        if !going || Instant::now() > deadline {
            break v;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(
        matches!(v.timing, PassState::Failed { .. }),
        "{:?}",
        v.timing
    );
    assert_eq!((v.stale, v.verdict), (true, Verdict::Pending));
    assert_eq!(v.episodes, []);
}

// ------------------------------------------------------------------ réglages

fn requests(server: &TestServer) -> usize {
    let mut n = server.requests().len();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = server.requests().len();
        if now == n {
            return n;
        }
        n = now;
    }
}

/// Requêtes de contenu depuis la `from`e : hors contrôle que le fichier n'a pas changé.
fn content(server: &TestServer, from: usize) -> Vec<String> {
    let all = server.requests().into_iter().skip(from);
    all.filter(|r| r.0 != "HEAD")
        .map(|r| format!("{r:?}"))
        .collect()
}

/// Un autre seuil refait les messages sans relire le fichier.
#[covers("TIME.MARGIN.02")]
#[test]
fn threshold_change_updates_messages_without_reading() {
    let t = engine(|_| {});
    let bytes = drifting();
    std::fs::write(t.files.path().join("t.ts"), bytes).expect("fichier");
    let server = TestServer::start(t.files.path().to_owned());
    let s = t.open_url(server.url("/t.ts").as_str()).expect("ouverture");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let v = done(&t, s, VIDEO);
    assert_eq!(v.rules.threshold_ms, 40);
    let low = |v: &TimingView| {
        let mut of = v.episodes.iter().filter(|e| e.id == "tim-margin-low");
        of.next().map(|e| e.first_idx)
    };
    let first = low(&v).expect("sous 40 ms");
    let read = requests(&server);

    configure(&t, |c| c.drift_threshold_ms = 80);
    let v = done(&t, s, VIDEO);
    assert_eq!(v.rules.threshold_ms, 80);
    assert!(low(&v).expect("sous 80 ms") < first);
    configure(&t, |c| c.drift_threshold_ms = 0);
    let v = done(&t, s, VIDEO);
    assert_eq!((v.rules.threshold_ms, low(&v)), (0, None));
    assert!(!said(&t, s).contains(&"tim-margin-low".to_owned()));
    assert!(curve(&v, CurveName::Margin).available);
    let count = jobs(&t, s).len();
    // Un réglage sans rapport ne relance rien.
    configure(&t, |_| {});
    assert_eq!(jobs(&t, s).len(), count);
    assert_eq!(content(&server, read), Vec::<String>::new());
}

/// Sous-famille coupée : ni message, ni verdict ; la courbe reste.
#[covers("UI.TIMING.08")]
#[test]
fn sub_family_off_no_message() {
    let t = engine(|c| c.timing = false);
    let (s, video) = open(&t, &drifting());
    let v = checked(&t, s, video);
    let own = |id: &String| id.starts_with("tim-");
    assert!(!said(&t, s).iter().any(own));
    assert_eq!((v.episodes.len(), v.verdict), (0, Verdict::Ok));
    assert!(curve(&v, CurveName::Margin).available);
    // Plus aucune règle : rien n'a été jugé, donc rien n'est conforme.
    configure(&t, |c| c.buffer = false);
    let v = checked(&t, s, video);
    assert!(!v.rules.timing && !v.rules.buffer);
    assert_eq!(v.verdict, Verdict::NotApplicable);
}

// ------------------------------------------------------------------ séries

#[covers("UI.TIMING.08")]
#[test]
fn series_window_and_stats() {
    use CurveName::{Av, Cadence, Margin};
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let v = done(&t, s, video);
    let whole = ask(&t, s, query(&[Cadence, Margin, Av], 0, v.duration, 50)).expect("séries");
    assert_eq!((whole.from, whole.to), (0, v.duration));
    assert_eq!(whole.complete_to, None);
    let ids: Vec<_> = whole.series.iter().map(|x| x.curve).collect();
    assert_eq!(ids, [Cadence, Margin, Av]);
    assert!(whole.series[2].points.is_empty() && whole.series[2].stats.is_none());
    let margin = &whole.series[1];
    assert!((30..=50).contains(&margin.points.len()));
    assert!(margin.points.is_sorted_by_key(|p| p.t));
    let stats = margin.stats.expect("chiffres");
    let low = margin.points.iter().filter_map(|p| p.min).min();
    assert_eq!(low, Some(stats.min));
    // 22 ticks de 90 kHz par image de 40 ms.
    let slope = stats.slope_ms_per_hour.expect("pente");
    assert!((slope + 22_000.0).abs() < 500.0, "{slope}");

    // Une partie : ses propres extrêmes, la même pente.
    let (from, to) = (4_000 * MS, 16_000 * MS);
    let part = ask(&t, s, query(&[Margin], from, to, 4_000)).expect("séries");
    let points = &part.series[0].points;
    assert!(points.iter().all(|p| (from..to).contains(&p.t)));
    let part = part.series[0].stats.expect("chiffres");
    assert!(part.min > stats.min && part.max < stats.max, "{part:?}");
    let slope = part.slope_ms_per_hour.expect("pente");
    assert!((slope + 22_000.0).abs() < 1_000.0, "{slope}");
    assert!(part.max_step.expect("marche").abs() < 10 * MS, "{part:?}");
    // Moins de 10 s : pas de pente.
    let short = ask(&t, s, query(&[Margin], from, from + 5_000 * MS, 10)).expect("séries");
    assert_eq!(
        short.series[0].stats.expect("chiffres").slope_ms_per_hour,
        None
    );

    for (q, field) in [
        (query(&[Margin], 0, 1, 0), RequestField::Points),
        (
            query(&[Margin], 0, 1, MAX_CURVE_POINTS + 1),
            RequestField::Points,
        ),
        (query(&[], 0, 1, 1), RequestField::Curves),
        (query(&[Margin; 9], 0, 1, 1), RequestField::Curves),
        (query(&[Margin], 1, 1, 1), RequestField::To),
        (
            SeriesQuery {
                audio: Some(AUDIO_PID.into()),
                ..query(&[Margin], 0, 1, 1)
            },
            RequestField::Audio,
        ),
    ] {
        let e = ask(&t, s, q.clone());
        assert_eq!(e, Err(ApiError::InvalidRequest { field }), "{q:?}");
    }
    let wide = ask(&t, s, query(&[Margin], i64::MIN, i64::MAX, 50)).expect("séries");
    assert_eq!(wide.series[0].stats, Some(stats));
    let after = ask(&t, s, query(&[Margin], v.duration, i64::MAX, 50)).expect("séries");
    assert_eq!(after.series[0].points, []);
}

/// Une rupture coupe la courbe, à toute échelle.
#[covers("UI.TIMING.08")]
#[test]
fn break_yields_null() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &two_bases());
    let v = checked(&t, s, video);
    let [cut] = &v.breaks[..] else {
        panic!("{:?}", v.breaks);
    };
    assert_eq!(cut.cause, BreakCauseName::PcrDiscontinuity);
    assert_eq!(cut.first_idx, 300);
    assert!(cut.cadence.is_some());
    assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);
    for points in [2, 30, 4_000] {
        let asked = query(&[CurveName::Cadence], 0, v.duration, points);
        let read = ask(&t, s, asked).expect("séries");
        let nulls: Vec<_> = read.series[0]
            .points
            .iter()
            .filter(|p| p.min.is_none())
            .collect();
        assert_eq!(nulls.len(), 1, "{points}");
        assert_eq!(
            (nulls[0].t, nulls[0].max, nulls[0].idx),
            (cut.at, None, None)
        );
    }
}

/// Le point qui contient une rupture est marqué, quelle que soit la largeur des points, et lui seul ; aucun
/// autre ne porte de valeur de l'autre côté.
#[covers("UI.TIMING.08")]
#[test]
fn a_point_holding_a_break_is_marked() {
    let t = engine(|_| {});
    let mut aus = plain(600, at_25);
    // Décalée d'une demi-tranche : la rupture tombe dans une tranche, jamais à son début.
    for (i, au) in (0..).zip(&mut aus).skip(301) {
        au.pts = 9_000_000 + (i - 301) * 3_600;
    }
    let bytes = mux(aus)
        .discontinuity_at(packet_at(12_640), 9_000_000 - 54_000)
        .build()
        .0;
    let (s, video) = open(&t, &bytes);
    let v = done(&t, s, video);
    let [cut] = &v.breaks[..] else {
        panic!("{:?}", v.breaks);
    };
    assert_ne!(cut.at % (100 * MS), 0);
    // De 1 à 240 tranches par point, largeurs inégales comprises.
    for points in [1, 2, 7, 50, 90, 170, 4_000] {
        let asked = query(&[CurveName::Margin], 0, v.duration, points);
        let read = ask(&t, s, asked).expect("séries");
        let list: Vec<_> = read.series[0].points.iter().collect();
        let marked: Vec<_> = list.iter().filter(|p| p.broken).collect();
        assert_eq!(marked.len(), 1, "{points}");
        let after = list.iter().filter(|p| p.t > marked[0].t && p.min.is_some());
        let end = after.map(|p| p.t).next().unwrap_or(v.duration);
        assert!(marked[0].t < cut.at && cut.at < end, "{points}");
    }
    // Rupture juste hors de la fenêtre, mais dans la tranche de son bord.
    let slice = 100 * MS;
    let at = cut.at / slice * slice;
    for (from, to) in [
        (at - 10 * slice, cut.at - MS),
        (cut.at + MS, at + 10 * slice),
    ] {
        let read = ask(&t, s, query(&[CurveName::Margin], from, to, 4_000)).expect("séries");
        let marked = read.series[0].points.iter().filter(|p| p.broken);
        assert_eq!(marked.map(|p| p.t).collect::<Vec<_>>(), [at]);
    }
}

/// Instant de l'image elle-même sur l'axe, pas celui de sa tranche ; il manque tant que l'analyse n'a pas fini.
#[covers("UI.TIMING.08")]
#[test]
fn a_picture_has_its_own_axis_time() {
    let t = on_demand();
    let (s, video) = open(&t, &two_bases());
    assert_eq!(picture_of(&t, s, 3).expect("image").at, None);
    assert!(jobs(&t, s).is_empty(), "lire une image ne lance rien");
    let v = done(&t, s, video);
    for idx in [0, 1, 2, 3, 299] {
        let at = picture_of(&t, s, idx).expect("image").at;
        assert_eq!(at, Some(i64::from(idx) * 40 * MS), "{idx}");
    }
    let cut = v.breaks[0].at;
    for idx in [300, 301, 599] {
        let at = picture_of(&t, s, idx).expect("image").at;
        assert_eq!(at, Some(cut + i64::from(idx - 300) * 40 * MS), "{idx}");
    }

    // Le début d'un défaut est l'instant de sa première image.
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let e = done(&t, s, video).episodes[0].clone();
    assert_eq!(
        picture_of(&t, s, e.first_idx).expect("image").at,
        Some(e.start)
    );

    // Des DTS qui reculent : l'axe, lui, ne recule pas. L'instant n'est plus sûr, donc pas donné.
    let t = engine(|_| {});
    let mut aus = plain(100, at_25);
    aus[50].pts = at_25(40);
    let (s, video) = open(&t, &mux(aus).build().0);
    done(&t, s, video);
    assert_eq!(picture_of(&t, s, 49).expect("image").at, Some(49 * 40 * MS));
    assert_eq!(picture_of(&t, s, 50).expect("image").at, None);
    assert_eq!(picture_of(&t, s, 60).expect("image").at, None);
}

/// Pente absente : la raison.
#[covers("UI.TIMING.08")]
#[test]
fn a_missing_slope_has_its_reason() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let v = done(&t, s, video);
    let why = |s, from, to| {
        let read = ask(&t, s, query(&[CurveName::Margin], from, to, 50)).expect("séries");
        let stats = read.series[0].stats.expect("chiffres");
        assert_eq!(stats.slope_ms_per_hour.is_none(), stats.no_slope.is_some());
        stats.no_slope
    };
    assert_eq!(why(s, 0, v.duration), None);
    assert_eq!(why(s, 0, 5_000 * MS), Some(NoSlope::Short));
    // Fichier entier de moins de 10 s : la raison vient aussi, sans être rangée en base.
    let (s, video) = open(&t, &mux(plain(100, at_25)).build().0);
    let v = done(&t, s, video);
    assert_eq!(why(s, 0, v.duration), Some(NoSlope::Short));
}

/// Vidéos dont l'analyse est lancée, avec sa tâche, choisies ou non.
#[covers("UI.TIMING.08")]
#[test]
fn launched_timings_are_listed_by_video() {
    let t = on_demand();
    let (s, video) = open(&t, &drifting());
    let listed = || t.analyses(s).expect("analyses").value.timings;
    assert_eq!(listed(), None);
    done(&t, s, video);
    let job = jobs(&t, s)[0].job;
    assert_eq!(listed(), Some(vec![TimingJob { video, job }]));
}

#[covers("UI.TIMING.08")]
#[test]
fn picture_timing_values() {
    let t = engine(|_| {});
    let (s, _) = open(&t, &drifting());
    let p = picture_of(&t, s, 100).expect("image");
    assert_eq!((p.video, p.decode_idx), (VIDEO, 100));
    let (dts, margin) = (p.dts.expect("dts"), p.margin.expect("marge"));
    assert!(p.dts_derived && p.pts == p.dts);
    assert_eq!(dts - p.arrival_last.expect("arrivée"), margin);
    // 130 ms à la 1re image, 22 ticks de 90 kHz de moins par image.
    let want = 130 * MS - 100 * 22 * 300;
    assert!((margin - want).abs() < 9 * MS, "{margin} {want}");
    assert!(p.arrival_first <= p.arrival_last);
    assert!(p.size > 0 && p.pes.is_some_and(|pes| pes % 188 == 0));
    assert_eq!((p.margin_reason, p.eb_delay), (None, None));
    assert!(!p.late);
    let frame = FrameIndex::Decode { decode_idx: 9_999 };
    assert_eq!(
        picture_of(&t, s, 9_999),
        Err(ApiError::UnknownFrame {
            video: VIDEO,
            frame
        })
    );
}

/// Après un saut de PCR que les DTS n'ont pas suivi, chaque image est en retard ; une marge qui ne se juge pas n'en
/// accuse aucune.
#[covers("UI.TIMING.07")]
#[test]
fn a_late_picture_is_said() {
    let t = engine(|_| {});
    let (s, _) = open_path(&t, &corpus_file("tr_pcr"));
    let mut late = Vec::new();
    for idx in 295..305 {
        let p = picture_of(&t, s, idx).expect("image");
        let behind = p
            .margin
            .is_some_and(|m| m < -i64::from(ma_core::STAMP_TOLERANCE));
        assert_eq!(p.late, behind && p.margin_reason.is_none(), "{p:?}");
        late.extend(p.late.then_some(idx));
    }
    assert_eq!(late, [300, 301, 302, 303, 304]);
}

/// Le détail d'un message de timing donne la clé de sa piste de solution ; les autres n'en ont pas.
#[covers("RPT.HINT.01")]
#[test]
fn message_detail_carries_hint() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    done(&t, s, video);
    let rows = report(&t, s);
    let low = rows.iter().find(|r| r.description.id == "tim-margin-low");
    let low = low.expect("message");
    assert_eq!(low.family, FamilyName::Video);
    assert_eq!(low.hint.as_deref(), Some("tim-margin-low-hint"));
    for r in &rows {
        let timing = ["timing", "buffer"].contains(&r.sub_family.as_str());
        assert_eq!(r.hint.is_some(), timing, "{r:?}");
    }
}

// ------------------------------------------------------------------ verdict

/// Bords d'une capture : dits, comptés, sans empêcher « conforme » ; une perte l'empêche.
#[covers("UI.TIMING.08")]
#[test]
fn only_normal_edges_leave_the_green() {
    let t = engine(|_| {});
    // Capture commencée au milieu d'un GOP.
    let clean = || {
        let mut aus = plain(600, at_25);
        for (i, au) in (50..).zip(&mut aus) {
            au.bytes = picture(i % 100);
        }
        mux(aus)
    };
    let (s, video) = open(&t, &clean().build().0);
    let v = checked(&t, s, video);
    assert_eq!((v.verdict, v.episodes_total), (Verdict::Ok, 0), "{v:#?}");
    let mut all = v.unjudged.iter();
    assert!(all.all(|u| u.edge && u.count > 0), "{v:?}");
    let early = |u: &TimingUnjudged| u.why == TimingReason::BeforeAccess && u.count == 50;
    assert!(v.unjudged.iter().any(early), "{:?}", v.unjudged);

    let (s, video) = open(&t, &clean().drop_packets(900..930).build().0);
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::NotApplicable, "{:?}", v.episodes);
    assert!(v.breaks.iter().any(|b| b.cause == BreakCauseName::Loss));
    let lost = v.unjudged.iter().find(|u| u.why == TimingReason::Loss);
    assert!(lost.is_some_and(|u| !u.edge && u.count > 0), "{v:?}");
}

/// Une image au début perdu empêche « conforme » ; coupée par le début de la capture, elle est dite et comptée
/// sans l'empêcher (décision R16 du porteur).
#[covers("LOST.ANA.01")]
#[test]
fn not_green_with_a_lost_picture() {
    let t = engine(|_| {});
    let ts = split_heads(
        &std::fs::read(corpus_file("h264_720p_nob")).unwrap(),
        VIDEO_PID,
    );
    let map = picture_map(&ts, VIDEO_PID);
    let long = |p: &&SourcePicture| p.packets.len() > 3;

    let (s, video) = open(&t, &ts);
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);

    let at = map[map.len() / 8..].iter().find(long).unwrap().packets[2];
    let (s, video) = open(&t, &cut_before(&ts, at));
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);
    let mut edge = (v.unjudged.iter()).filter(|u| u.why == TimingReason::CaptureStart);
    assert!(edge.any(|u| u.edge && u.count == 1), "{:?}", v.unjudged);

    let lost = map[map.len() / 2..].iter().find(long).unwrap();
    let (s, video) = open(&t, &drop_packets(&ts, &lost.packets[1..=2]));
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::NotApplicable, "{:?}", v.episodes);
    let lost: Vec<_> = (v.unjudged.iter())
        .filter(|u| u.why == TimingReason::StartLost)
        .collect();
    assert!(!lost.is_empty(), "{:?}", v.unjudged);
    assert!(lost.iter().all(|u| !u.edge && u.count > 0), "{lost:?}");
}

/// Une image perdue sans horodatage lu en tête d'un tronçon : elle n'a pas d'instant, les images lues d'après
/// gardent le leur, celui des courbes.
#[covers("UI.TIMING.02", "LOST.ANA.01")]
#[test]
fn a_lost_picture_at_a_break_leaves_the_others_their_time() {
    let t = engine(|_| {});
    let once = std::fs::read(corpus_file("h264_720p_nob")).unwrap();
    let map = picture_map(&once, VIDEO_PID);
    let len = u32::try_from(map.len()).unwrap();
    let at = |s, video, idx| {
        let r = t.timing_picture(s, video, idx, false).expect("image");
        let p = value(&t, s, r, JobResult::into_timing_picture).expect("image");
        (p.at, p.dts)
    };
    let steps = |s, video, from: u32, to: u32| {
        let all: Vec<_> = (from..to).map(|i| at(s, video, i)).collect();
        for w in all.windows(2) {
            let [(Some(at), Some(dts)), (Some(next), Some(next_dts))] = [w[0], w[1]] else {
                panic!("instant inconnu : {w:?}");
            };
            assert_eq!(next - at, next_dts - dts, "{w:?}");
        }
        all[0].0.unwrap()
    };
    // Deux fichiers joints : le compteur et l'horloge changent, une case de nombre inconnu.
    let (s, video) = open(&t, &[&once[..], &once[..]].concat());
    let breaks = done(&t, s, video).breaks;
    let joint = breaks.iter().find(|b| b.first_idx == len).expect("rupture");
    assert_eq!(at(s, video, len), (None, None));
    // La case prend la durée d'une image sur l'axe.
    let after = steps(s, video, len + 1, len + 20);
    assert_eq!(after, joint.at + 40 * MS);
    let near = query(&[CurveName::Margin], joint.at, joint.at + 1_000 * MS, 4_000);
    let near = ask(&t, s, near).expect("séries");
    let points = &near.series[0].points;
    let own = points.iter().find(|p| p.idx == Some(len + 5));
    assert_eq!(own.expect("point").t, after + 160 * MS, "{points:?}");

    // Capture commencée au milieu d'une image.
    let cut = map[5].packets[map[5].packets.len() / 2];
    let (s, video) = open(&t, &cut_before(&once, cut));
    done(&t, s, video);
    assert_eq!(at(s, video, 0).0, None);
    assert_eq!(steps(s, video, 1, 20), 40 * MS);
}

/// Mode « trick » : les règles d'arrivée sont sans objet, et ne passent pas pour conformes.
#[covers("UI.TIMING.08")]
#[test]
fn trick_mode_is_not_applicable() {
    let t = engine(|_| {});
    let mut aus = plain(600, at_25);
    for au in &mut aus {
        au.stamps = au.stamps.with(StampFlags::TRICK);
    }
    let (s, video) = open(&t, &mux(aus).build().0);
    let v = checked(&t, s, video);
    for rule in ["buf-late", "tim-margin-low"] {
        let u = v.unjudged.iter().find(|u| u.rule == rule && u.exempt);
        let u = u.unwrap_or_else(|| panic!("{rule} {:?}", v.unjudged));
        assert_eq!((u.why, u.partial), (TimingReason::TrickMode, false));
    }
    // Les autres règles ont tout jugé.
    assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);
}

/// Faible délai déclaré : les mêmes règles sont sans objet, même pour des images en retard.
#[covers("UI.TIMING.08")]
#[test]
fn low_delay_is_not_applicable() {
    for low_delay in [false, true] {
        let t = engine(|_| {});
        let mut aus = plain(600, at_25);
        for (i, au) in (0..).zip(&mut aus) {
            au.bytes = picture_in(i % 100, low_delay);
        }
        let (s, video) = open(&t, &mux(aus).build().0);
        let v = checked(&t, s, video);
        assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);
        for rule in ["buf-late", "tim-margin-low"] {
            let u = v.unjudged.iter().find(|u| u.rule == rule && u.exempt);
            let why = u.map(|u| (u.why, u.partial));
            assert_eq!(why, low_delay.then_some((TimingReason::LowDelay, false)));
        }
    }
}

/// Le premier point d'accès : un bord normal en 10 s au plus ; au-delà, plus de vert, et la vue dit quand il
/// vient.
#[covers("UI.TIMING.08")]
#[test]
fn a_late_access_point_prevents_the_green() {
    for (n, verdict) in [(250, Verdict::Ok), (251, Verdict::NotApplicable)] {
        let t = engine(|_| {});
        let mut aus = plain(n + 200, at_25);
        for (i, au) in (0..).zip(&mut aus) {
            au.bytes = picture(if i < n { 1 + i } else { (i - n) % 100 });
        }
        let (s, video) = open(&t, &mux(aus).build().0);
        let v = checked(&t, s, video);
        assert_eq!(
            (v.verdict, v.episodes_total),
            (verdict, 0),
            "{:?}",
            v.unjudged
        );
        let late = v.unjudged.iter().any(|u| u.why == TimingReason::AccessLate);
        assert_eq!(late, n == 251);
        assert_eq!(v.first_access, late.then_some(251 * 40 * MS));
        // Une seule image : sa place suffit à le dire.
        let p = picture_of(&t, s, 10).expect("image");
        assert_eq!(p.margin_reason, Some(TimingReason::BeforeAccess));
    }
}

/// Un flux sans aucun point d'accès : la vue le dit, tout reste jugé, et le verdict ne change pas.
#[covers("UI.TIMING.06")]
#[test]
fn a_stream_without_access_point_says_so() {
    for none in [false, true] {
        // Les numéros d'images de ce flux sautent, ce que le DPB ne juge pas : timing seul.
        let t = engine(|c| c.buffer = false);
        let mut aus = plain(600, at_25);
        for (i, au) in (0..).zip(&mut aus) {
            au.bytes = picture(if none { 1 + i % 99 } else { i % 100 });
            // Rafraîchissement progressif : les paramètres sont là, sans image intra.
            if none && i % 100 == 0 {
                au.bytes.splice(6..6, sets(false));
            }
        }
        let (s, video) = open(&t, &mux(aus).build().0);
        let v = done(&t, s, video);
        assert_eq!((v.no_access, v.first_access), (none, None));
        assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);
    }
}

/// Un ES n'a pas d'horodatage : rien n'est jugé, la raison est dite, rien n'est vert.
#[test]
fn nothing_judged_is_never_green() {
    let t = engine(|_| {});
    let (s, video) = open_path(&t, &corpus_file("es_h264"));
    let v = done(&t, s, video);
    assert_eq!(v.verdict, Verdict::NotApplicable);
    assert_eq!((v.episodes_total, v.audio.len()), (0, 0));
    let no_stamps = Some(TimingReason::NoTimestamps);
    assert!(
        v.curves
            .iter()
            .all(|c| !c.available && c.reason == no_stamps)
    );
    let p = t.timing_picture(s, video, 0, false).expect("image");
    let p = value(&t, s, p, JobResult::into_timing_picture).expect("image");
    assert_eq!((p.dts, p.pts, p.margin), (None, None, None));
    assert_eq!(p.margin_reason, no_stamps);
}

// ------------------------------------------------------------------ pistes

/// La vidéo suivante a son analyse ; celle d'avant garde la sienne.
#[covers("UI.TIMING.08")]
#[test]
fn second_video_keeps_first() {
    let t = engine(|_| {});
    let (s, first) = open_path(&t, &corpus_file("ts_two_videos"));
    let one = done(&t, s, first);
    let videos = t.session().file.expect("fichier").videos;
    let second = videos.iter().find(|v| v.video != first).expect("2e").video;
    t.select_video(s, second).expect("choix");
    assert_eq!(jobs(&t, s).len(), 2, "lancée par le choix");
    let two = done(&t, s, second);
    assert_eq!((one.video, two.video), (first, second));
    t.select_video(s, first).expect("choix");
    assert_eq!(view(&t, s, first), one);
    assert_eq!(jobs(&t, s).len(), 2, "rien n'est refait");
}

/// Une autre piste audio refait l'analyse, qui garde ce choix ; redemander la même ne refait rien.
#[covers("UI.TIMING.08")]
#[test]
fn another_audio_track_is_compared() {
    let t = engine(|_| {});
    let file = std::fs::read(corpus_file("ts_ref")).expect("corpus");
    let (s, video) = open(&t, &file);
    let first = done(&t, s, video);
    let compared = |v: &TimingView| -> Vec<bool> { v.audio.iter().map(|a| a.compared).collect() };
    assert_eq!(compared(&first), [true, false]);
    for (track, launched) in [(0, 1), (1, 2), (1, 2)] {
        let av = SeriesQuery {
            audio: Some(first.audio[track].track),
            ..query(&[CurveName::Av], 0, first.duration, 100)
        };
        ask(&t, s, av).expect("séries");
        assert_eq!(jobs(&t, s).len(), launched, "piste {track}");
        let now = done(&t, s, video);
        assert!(compared(&now)[track], "{:?}", now.audio);
        assert!(curve(&now, CurveName::Av).available, "{:?}", now.curves);
    }
}

/// Un MP4 distant : l'index suffit, rien d'autre n'est téléchargé ; la marge dit pourquoi elle manque.
#[covers("UI.TIMING.08")]
#[test]
fn remote_mp4_timing_runs_without_reading() {
    let path = corpus_file("conf_level");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let t = on_demand();
    let name = path.file_name().unwrap().to_str().unwrap();
    let url = server.url(&format!("/{name}"));
    let s = t.open_url(url.as_str()).expect("ouverture");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let read = requests(&server);
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    let v = done(&t, s, video);
    let margin = curve(&v, CurveName::Margin);
    assert_eq!(margin.reason, Some(TimingReason::NoArrival));
    assert!(curve(&v, CurveName::Cadence).available, "{:?}", v.curves);
    assert_eq!(content(&server, read), Vec::<String>::new());
}

// ------------------------------------------------------------------ passe des buffers

/// Vue lue par l'onglet ouvert.
fn opened(t: &Engine, s: SessionId, video: u32) -> TimingView {
    let r = t.timing_view(s, video, true).expect("vue");
    value(t, s, r, JobResult::into_timing_view).expect("vue")
}

/// Relit la vue, sans ouvrir l'onglet, jusqu'à `ready`.
fn until(t: &Engine, s: SessionId, video: u32, ready: impl Fn(&TimingView) -> bool) -> TimingView {
    let deadline = Instant::now() + WAIT;
    loop {
        let v = view(t, s, video);
        if ready(&v) {
            return v;
        }
        assert!(Instant::now() < deadline, "{:?}", v.buffers);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Vue des deux analyses finies, onglet ouvert.
fn checked(t: &Engine, s: SessionId, video: u32) -> TimingView {
    opened(t, s, video);
    until(t, s, video, |v| {
        let failed = matches!(v.buffers, PassState::Failed { .. });
        assert!(!failed, "{:?}", v.buffers);
        v.timing == PassState::Done && v.buffers == PassState::Done
    })
}

fn passes(t: &Engine, s: SessionId) -> Vec<JobInfo> {
    jobs_of(t, s, JobKind::Buffers)
}

fn cancelled(v: &TimingView) -> bool {
    matches!(v.buffers, PassState::Cancelled { .. })
}

fn start_buffers(t: &Engine, s: SessionId) -> JobId {
    let kinds = vec![AnalysisKind::Buffers];
    t.start_analysis(s, kinds).expect("lancement").value.jobs[0]
}

/// Réglage par défaut : ni l'ouverture du fichier, ni la lecture de la vue par la LED ne lancent la passe ;
/// l'onglet ouvert, si.
#[covers("BUF.PASS.01")]
#[test]
fn not_started_until_view_opened() {
    use CurveName::{Av, Cadence, Cpb, Dpb, Eb, Margin, Mb, Tb};
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let v = done(&t, s, video);
    assert_eq!(v.buffers, PassState::Off);
    assert_eq!(v.buffers_wait, Some(AnalysisWait::OnDemand));
    assert!(v.curves.iter().all(|c| c.id != CurveName::Eb));
    assert_eq!(passes(&t, s), []);
    let state = status(&t, s, AnalysisKind::Buffers);
    let wait = Some(AnalysisWait::OnDemand);
    assert_eq!(
        (state.available, state.auto, state.wait),
        (true, Some(false), wait)
    );

    let v = checked(&t, s, video);
    assert_eq!((v.buffers_wait, v.buffers_behind), (None, None));
    let ids: Vec<_> = v.curves.iter().map(|c| c.id).collect();
    assert_eq!(ids, [Margin, Cadence, Av, Tb, Mb, Eb, Cpb, Dpb]);
    for (id, unit) in [
        (Tb, CurveUnit::Bytes),
        (Eb, CurveUnit::Bytes),
        (Dpb, CurveUnit::Pictures),
    ] {
        let c = curve(&v, id);
        assert!(c.available && !c.estimated && c.max > Some(0), "{c:?}");
        assert_eq!((c.unit, c.max_least, c.cadence), (unit, None, None));
    }
    assert_eq!(curve(&v, Tb).max, Some(512));
    let cpb = curve(&v, Cpb);
    assert_eq!(
        (cpb.available, cpb.reason),
        (false, Some(TimingReason::NoHrd))
    );
    let state = t.analyses(s).expect("analyses").value;
    let job = passes(&t, s)[0].job;
    assert_eq!(state.buffers, Some(vec![TimingJob { video, job }]));
}

/// Réglage « après l'indexation » : elle part seule, derrière le contrôle vidéo ; à la demande, elle attend
/// l'onglet.
#[covers("BUF.PASS.01")]
#[test]
fn after_index_setting() {
    let t = engine(|c| c.buffers = BuffersLaunch::AfterIndex);
    let (s, video) = open(&t, &drifting());
    let v = until(&t, s, video, |v| v.buffers == PassState::Done);
    assert!(curve(&v, CurveName::Eb).available);
    let syntax = jobs_of(&t, s, JobKind::SyntaxCheck)[0].job;
    assert!(passes(&t, s)[0].job > syntax);
    let a = status(&t, s, AnalysisKind::Buffers);
    assert_eq!((a.auto, a.wait), (Some(true), None));

    let t = on_demand();
    configure(&t, |c| c.buffers = BuffersLaunch::AfterIndex);
    let (s, video) = open(&t, &drifting());
    let v = done(&t, s, video);
    assert_eq!(v.buffers_wait, Some(AnalysisWait::OnDemand));
    assert_eq!(passes(&t, s), []);
    checked(&t, s, video);
}

/// Onglet ouvert pendant l'indexation : elle attend, et le dit, puis part après elle.
#[covers("BUF.PASS.01")]
#[test]
fn opened_while_indexing_waits_for_the_index() {
    let t = engine_with_hooks(slow_index());
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    let v = opened(&t, s, video);
    assert_eq!(v.buffers, PassState::Waiting);
    assert_eq!(v.buffers_behind, Some(JobKind::Index));
    wait_index(&t, &t.rx);
    until(&t, s, video, |v| v.buffers == PassState::Done);
}

#[covers("BUF.PASS.01")]
#[test]
fn reopen_does_not_rerun() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let first = checked(&t, s, video);
    let again = opened(&t, s, video);
    assert_eq!(first, again);
    assert_eq!(passes(&t, s).len(), 1);
}

/// Une autre vidéo choisie : la passe de la première s'arrête, sa courbe reste ; elle repart quand l'onglet y
/// revient.
#[covers("BUF.PASS.01")]
#[test]
fn switch_video_mid_pass() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, first) = open_path(&t, &corpus_file("ts_two_videos"));
    done(&t, s, first);
    opened(&t, s, first);
    gate.step();
    until(&t, s, first, |v| {
        matches!(v.buffers, PassState::Running { .. })
    });
    let videos = t.session().file.expect("fichier").videos;
    let second = videos.iter().find(|v| v.video != first).expect("2e").video;
    t.select_video(s, second).expect("choix");
    gate.allow(u64::MAX);
    until(&t, s, first, cancelled);
    assert_eq!(view(&t, s, second).buffers, PassState::Off);
    // Une vidéo qui n'est plus choisie ne relance rien.
    assert!(cancelled(&opened(&t, s, first)));
    let two = checked(&t, s, second);
    assert_eq!((two.video, two.buffers), (second, PassState::Done));
    t.select_video(s, first).expect("choix");
    assert!(cancelled(&view(&t, s, first)));
    checked(&t, s, first);
    assert_eq!(view(&t, s, second).buffers, PassState::Done);
    assert_eq!(passes(&t, s).len(), 3);
}

/// Annulée en route, en moins de 500 ms : ce qui est fait reste, marqué partiel, sans verdict de buffer ; elle ne
/// repart que sur demande, et va alors au bout.
#[covers("BUF.PASS.01")]
#[test]
fn partial_series_has_complete_to() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &mux(plain(9_000, at_25)).build().0);
    done(&t, s, video);
    opened(&t, s, video);
    // Tenue dès que des points sont écrits.
    let store = Arc::clone(t.test_media(s).expect("média").store());
    let going = loop {
        gate.step();
        store.flush().expect("base");
        let v = view(&t, s, video);
        if v.curves.iter().any(|c| c.id == CurveName::Eb) {
            break v;
        }
    };
    assert!(matches!(going.buffers, PassState::Running { .. }));
    let eb = curve(&going, CurveName::Eb);
    assert_eq!((eb.available, eb.max, eb.reason), (true, None, None));
    let all = |id| ask(&t, s, query(&[id], 0, i64::MAX, 100)).expect("séries");
    let part = all(CurveName::Eb);
    assert!(part.complete_to > Some(0) && part.complete_to < Some(going.duration));
    assert!(part.series[0].stats.is_some());
    // Celles de l'autre analyse sont complètes.
    assert_eq!(all(CurveName::Margin).complete_to, None);

    let t0 = Instant::now();
    let job = passes(&t, s)[0].job;
    t.cancel_job(s, job).expect("annulation");
    gate.allow(u64::MAX);
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
    let v = opened(&t, s, video);
    assert!(cancelled(&v), "{:?}", v.buffers);
    assert!(curve(&v, CurveName::Eb).max > Some(0));
    assert!(
        v.episodes
            .iter()
            .all(|e| !e.id.starts_with("buf-") || e.id == "buf-late")
    );
    let kept = all(CurveName::Eb);
    let end = kept.complete_to.expect("partielle");
    assert!(
        end >= part.complete_to.unwrap() && end < v.duration,
        "{end}"
    );
    assert!(kept.series[0].points.last().expect("point").t < end);
}

#[covers("BUF.PASS.01")]
#[test]
fn restart_after_cancel() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &drifting());
    done(&t, s, video);
    opened(&t, s, video);
    gate.step();
    t.cancel_job(s, passes(&t, s)[0].job).expect("annulation");
    gate.allow(u64::MAX);
    until(&t, s, video, cancelled);
    assert!(cancelled(&opened(&t, s, video)), "relancée sans demande");
    assert_eq!(passes(&t, s).len(), 1);
    finished(&t, start_buffers(&t, s));
    assert_eq!(view(&t, s, video).buffers, PassState::Done);
}

/// Rien n'est déclaré : la courbe est estimée, avec ses hypothèses ; un flux élémentaire a l'axe des buffers.
#[covers("BUF.EST.01")]
#[test]
fn estimated_flag_and_assumptions() {
    let t = engine(|_| {});
    let (s, video) = open_path(&t, &corpus_file("es_h264"));
    let v = checked(&t, s, video);
    let c = curve(&v, CurveName::CpbEstimated);
    assert!(c.available && c.estimated);
    assert_eq!((c.max, c.unit), (Some(21_000_000 / 8), CurveUnit::Bytes));
    let given = c.assumptions.expect("hypothèses");
    assert_eq!(
        (given.size, given.declared, given.varies),
        (21_000_000, false, false)
    );
    assert!(given.rate > 0 && given.start_delay > 0);
    assert!(
        v.curves
            .iter()
            .all(|c| c.estimated == c.assumptions.is_some())
    );
    assert_eq!(
        curve(&v, CurveName::Eb).reason,
        Some(TimingReason::NoArrival)
    );
    assert!(v.duration > 0);
}

/// MP4 distant : ni l'onglet ni le réglage ne la lancent ; une demande, si.
#[covers("BUF.PASS.01")]
#[test]
fn remote_mp4_waits_for_request() {
    let path = corpus_file("conf_level");
    let server = TestServer::start(path.parent().unwrap().to_owned());
    let t = engine(|c| c.buffers = BuffersLaunch::AfterIndex);
    let name = path.file_name().unwrap().to_str().unwrap();
    let url = server.url(&format!("/{name}"));
    let s = t.open_url(url.as_str()).expect("ouverture");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    done(&t, s, video);
    let v = opened(&t, s, video);
    assert_eq!(v.buffers, PassState::Off);
    assert_eq!(v.buffers_wait, Some(AnalysisWait::RemoteMedia));
    assert_eq!(passes(&t, s), []);
    let a = status(&t, s, AnalysisKind::Buffers);
    assert_eq!(a.wait, Some(AnalysisWait::RemoteMedia));

    finished(&t, start_buffers(&t, s));
    let v = view(&t, s, video);
    assert_eq!((v.buffers, v.buffers_wait), (PassState::Done, None));
    // Sous-famille coupée : rien n'est relu sans demande, et la vue dit que les règles ne sont plus les mêmes.
    configure(&t, |c| c.buffer = false);
    let v = done(&t, s, video);
    assert_eq!(passes(&t, s).len(), 1);
    let kept = BuffersRulesView {
        timing: true,
        buffer: true,
    };
    assert_eq!((v.rules.buffer, v.buffers_rules), (false, Some(kept)));
    assert_ne!(v.verdict, Verdict::Ok);
}

/// Une seule passe de fichier à la fois : elle dit laquelle elle attend, même demandée par l'utilisateur.
#[covers("BUF.PASS.01")]
#[test]
fn waits_for_slot_and_says_so() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        // L'analyse de timing, tenue, garde le créneau des passes.
        serial_analyses: true,
        timing_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &drifting());
    let deadline = Instant::now() + WAIT;
    while !jobs(&t, s).iter().any(|j| j.state == JobState::Running) {
        assert!(Instant::now() < deadline, "timing pas parti");
        std::thread::sleep(Duration::from_millis(5));
    }
    let job = start_buffers(&t, s);
    // Le temps que la tâche d'indexation rende la main.
    let v = until(&t, s, video, |v| v.buffers_behind == Some(JobKind::Timing));
    assert_eq!(v.buffers, PassState::Waiting);
    gate.allow(u64::MAX);
    finished(&t, job);
    let v = view(&t, s, video);
    assert_eq!((v.buffers, v.buffers_behind), (PassState::Done, None));
}

/// Flux élémentaire sans cadence déclarée : ses images n'ont pas d'instant, donc rien n'est vert.
#[covers("BUF.EST.01")]
#[test]
fn not_green_with_unjudged() {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    for v in [0, 0, 0, 2, 1] {
        w.ue(v);
    }
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    // Sans VUI.
    w.u(4, 0b1100);
    let bare = nal(0x67, w);
    let full = sets(false);
    let pps = full
        .windows(5)
        .position(|w| w == [0, 0, 0, 1, 0x68])
        .unwrap();
    let mut es = Vec::new();
    for i in 0..200 {
        let au = picture(i % 100);
        match au.windows(5).position(|w| w == [0, 0, 0, 1, 0x67]) {
            Some(at) => {
                es.extend(&au[..at]);
                es.extend(&bare);
                es.extend(&au[at + pps..]);
            }
            None => es.extend(au),
        }
    }
    let t = engine(|_| {});
    let path = t.files.path().join("t.h264");
    std::fs::write(&path, es).expect("fichier");
    let (s, video) = open_path(&t, &path);
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::NotApplicable, "{:?}", v.unjudged);
    let estimated = curve(&v, CurveName::CpbEstimated);
    assert_eq!(
        (estimated.available, estimated.reason),
        (false, Some(TimingReason::NoRate))
    );
    let left = v
        .unjudged
        .iter()
        .find(|u| u.rule == "buf-estimated-underflow");
    assert_eq!(left.expect("dit").why, TimingReason::NoRate);
}

/// Fenêtre d'une seconde au plus : points exacts, images et leur type ; plus large : tranches. Une image a le
/// temps qu'elle passe dans EB.
#[covers("BUF.CURVE.01")]
#[test]
fn short_window_is_exact() {
    const SECOND: i64 = 1_000 * MS;
    let t = engine(|_| {});
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    let v = checked(&t, s, video);
    let eb =
        |from, to, points| ask(&t, s, query(&[CurveName::Eb], from, to, points)).expect("séries");
    let near = eb(5 * SECOND, 5 * SECOND + SECOND / 2, 4_000);
    assert_eq!(near.complete_to, None);
    let one = &near.series[0];
    assert!(one.exact);
    // Chaque retrait : deux points au même instant, à celui de son image.
    let pictures = near.pictures.as_deref().expect("images");
    assert!((12..=13).contains(&pictures.len()), "{}", pictures.len());
    for p in pictures {
        let at: Vec<_> = one.points.iter().filter(|x| x.t == p.t).collect();
        assert!(at.len() >= 2 && at[0].min > at[at.len() - 1].min, "{at:?}");
        assert_eq!(at[0].idx, Some(p.decode_idx));
    }
    let few = eb(5 * SECOND, 5 * SECOND + SECOND / 2, 10);
    assert!(!few.series[0].exact && few.series[0].points.len() <= 10);
    let top = |s: &TimingSeries| s.series[0].points.iter().filter_map(|p| p.max).max();
    assert_eq!(top(&few), top(&near));
    let wide = eb(0, v.duration, 1_000);
    assert!(!wide.series[0].exact && wide.pictures.is_none());
    let stats = wide.series[0].stats.expect("chiffres");
    assert_eq!((stats.slope_ms_per_hour, stats.no_slope), (None, None));

    let idx = pictures[3].decode_idx;
    let ask = |with| {
        let r = t.timing_picture(s, video, idx, with).expect("image");
        value(&t, s, r, JobResult::into_timing_picture).expect("image")
    };
    assert_eq!(ask(false).eb_delay, None);
    let p = ask(true);
    assert_eq!(p.at, Some(pictures[3].t));
    let delay = p.eb_delay.expect("temps dans EB");
    // Au plus depuis son arrivée, au moins sa marge après son dernier octet.
    let since = p.dts.unwrap() - p.arrival_first.unwrap();
    assert!(delay > 0 && delay <= since, "{delay} {since}");
    assert!(
        delay + 10 * MS > p.margin.unwrap(),
        "{delay} {:?}",
        p.margin
    );
}

/// Une règle changée ne relit jamais le fichier : la vue dit selon quelles règles la passe a jugé, sans vert, et
/// une demande la refait. Les règles d'avant rétablies, son résultat vaut à nouveau.
#[covers("BUF.PASS.01")]
#[test]
fn changed_rules_never_rerun_the_pass() {
    for launch in [BuffersLaunch::OnOpen, BuffersLaunch::AfterIndex] {
        let t = engine(|c| (c.buffer, c.buffers) = (false, launch));
        let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
        let v = checked(&t, s, video);
        assert!(curve(&v, CurveName::Eb).available);
        assert!(!said(&t, s).iter().any(|id| id.starts_with("buf-")));
        assert_eq!(v.verdict, Verdict::Ok, "{:?}", v.unjudged);

        configure(&t, |c| c.buffer = true);
        done(&t, s, video);
        let v = opened(&t, s, video);
        assert_eq!((v.buffers, passes(&t, s).len()), (PassState::Done, 1));
        let old = BuffersRulesView {
            timing: true,
            buffer: false,
        };
        assert_eq!(v.buffers_rules, Some(old));
        assert_eq!(v.verdict, Verdict::NotApplicable);

        configure(&t, |c| c.buffer = false);
        let v = done(&t, s, video);
        assert_eq!((v.buffers_rules, v.verdict), (None, Verdict::Ok));
        assert_eq!(passes(&t, s).len(), 1);

        configure(&t, |c| c.buffer = true);
        done(&t, s, video);
        finished(&t, start_buffers(&t, s));
        let v = view(&t, s, video);
        assert_eq!((v.buffers_rules, v.verdict), (None, Verdict::Ok));
        assert!(said(&t, s).contains(&"buf-no-hrd".to_owned()));
        let hinted = report(&t, s)
            .into_iter()
            .find(|r| r.description.id == "buf-no-hrd");
        assert_eq!(hinted.unwrap().hint.as_deref(), Some("buf-no-hrd-hint"));
    }
}

/// Règles de buffer actives : « conforme » seulement une fois qu'elles ont jugé.
#[covers("BUF.PASS.01")]
#[test]
fn green_needs_the_buffer_pass() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    let v = done(&t, s, video);
    let verdict = |v: &TimingView| (v.verdict, v.episodes_total);
    assert_eq!(v.buffers, PassState::Off);
    assert_eq!(verdict(&v), (Verdict::NotApplicable, 0));
    opened(&t, s, video);
    gate.step();
    let v = until(&t, s, video, |v| {
        matches!(v.buffers, PassState::Running { .. })
    });
    assert_eq!(verdict(&v), (Verdict::NotApplicable, 0));
    t.cancel_job(s, passes(&t, s)[0].job).expect("annulation");
    gate.allow(u64::MAX);
    let v = until(&t, s, video, cancelled);
    assert_eq!(verdict(&v), (Verdict::NotApplicable, 0));
    finished(&t, start_buffers(&t, s));
    assert_eq!(verdict(&view(&t, s, video)), (Verdict::Ok, 0));
}

/// Tant que le mode de décodage est inconnu, l'analyse du transport ne sait pas si elle part : les buffers
/// l'attendent et le disent, puis passent après elle. Une demande n'attend pas.
#[covers("BUF.PASS.01")]
#[test]
fn never_ahead_of_the_transport_analysis() {
    use std::sync::atomic::{AtomicBool, Ordering};
    for (launch, ask_for_it) in [
        (BuffersLaunch::AfterIndex, false),
        (BuffersLaunch::OnOpen, false),
        (BuffersLaunch::OnOpen, true),
    ] {
        let known = Arc::new(AtomicBool::new(false));
        let mode = Arc::clone(&known);
        let t = engine_with_hooks(TestHooks {
            decode_mode: Some(Arc::new(move || {
                if mode.load(Ordering::Acquire) {
                    DecodeModeName::Hardware
                } else {
                    DecodeModeName::Unknown
                }
            })),
            ..TestHooks::default()
        });
        configure(&t, |c| c.buffers = launch);
        let (s, video) = open(&t, &drifting());
        done(&t, s, video);
        let v = opened(&t, s, video);
        assert_eq!(passes(&t, s), [], "{launch:?}");
        assert_eq!(v.buffers, PassState::Waiting);
        assert_eq!(v.buffers_wait, Some(AnalysisWait::DecodeMode));
        let a = status(&t, s, AnalysisKind::Buffers);
        let after = launch == BuffersLaunch::AfterIndex;
        assert_eq!(a.auto, (!after).then_some(false));
        if ask_for_it {
            finished(&t, start_buffers(&t, s));
            let v = view(&t, s, video);
            assert_eq!((v.buffers, v.buffers_wait), (PassState::Done, None));
            continue;
        }
        known.store(true, Ordering::Release);
        let v = until(&t, s, video, |v| v.buffers == PassState::Done);
        assert_eq!(v.buffers_wait, None);
        let transport = jobs_of(&t, s, JobKind::Transport)[0].job;
        let [pass] = &passes(&t, s)[..] else {
            panic!("une seule passe");
        };
        assert!(pass.job > transport, "{launch:?}");
    }
}

/// Fabrique dont aucun décodeur ne s'ouvre.
struct NoDecoder;

impl DecoderFactory for NoDecoder {
    fn open(&self, _: Codec, _: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        Err(DecodeError {
            kind: DecodeErrorKind::Unsupported,
            detail: "codec refusé (test)".into(),
        })
    }
}

/// Décodeur refusé à la première image : le mode est décidé (indisponible), donc les buffers n'attendent plus.
#[covers("BUF.PASS.01")]
#[test]
fn a_refused_decoder_does_not_hold_the_pass() {
    let t = engine_custom(
        Arc::new(NoDecoder),
        Arc::new(FsResolver),
        TestHooks::default(),
    );
    let (s, video) = open(&t, &drifting());
    done(&t, s, video);
    let v = opened(&t, s, video);
    assert_eq!(v.buffers_wait, Some(AnalysisWait::DecodeMode));
    t.request_frame(
        s,
        FrameRequest {
            video,
            pres_idx: 0,
            region: None,
            out_width: 64,
            out_height: 36,
        },
    )
    .expect("demande d'image");
    let v = until(&t, s, video, |v| v.buffers == PassState::Done);
    assert_eq!(v.buffers_wait, None);
}

/// Un défaut de buffer va jusqu'à la vue : épisode, groupe, verdict.
#[covers("BUF.PASS.01")]
#[test]
fn a_buffer_fault_reaches_the_view() {
    let t = engine(|_| {});
    let (s, video) = open_path(&t, &corpus_file("mpeg2_576i_closed"));
    let v = done(&t, s, video);
    assert_eq!((v.episodes_total, v.verdict), (0, Verdict::NotApplicable));
    let v = checked(&t, s, video);
    assert_eq!(v.verdict, Verdict::Error);
    let e = v.episodes.iter().find(|e| e.id == "buf-mb-overflow");
    let e = e.expect("épisode");
    assert_eq!(
        (e.severity, &*e.hint),
        (Severity::Error, "buf-mb-overflow-hint")
    );
    assert!(e.message.is_some() && e.count > 0);
    let groups = v.groups.as_deref().expect("groupes");
    let of = groups.iter().find(|g| g.id == e.id).expect("groupe");
    assert_eq!(of.severity, Severity::Error);
    assert!(of.episodes >= 1 && u64::from(of.listed) == of.episodes);
    assert!(v.episodes_total >= of.episodes);
}

/// Fichier réécrit après l'analyse de timing : la passe échoue, et la vue dit de le rouvrir.
#[covers("BUF.PASS.01")]
#[test]
fn a_file_rewritten_before_the_pass_is_stale() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    done(&t, s, video);
    std::fs::write(t.files.path().join("t.ts"), two_bases()).expect("fichier");
    opened(&t, s, video);
    let v = until(&t, s, video, |v| {
        matches!(v.buffers, PassState::Failed { .. })
    });
    assert_eq!((v.timing, v.stale), (PassState::Done, true));
    assert_eq!(v.verdict, Verdict::NotApplicable);
}

/// Le même, règles de buffer coupées : la passe n'est pas attendue, mais ce fichier n'est plus celui jugé.
#[covers("BUF.PASS.01")]
#[test]
fn a_rewritten_file_is_never_green_without_buffer_rules() {
    let t = engine(|c| c.buffer = false);
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    assert_eq!(done(&t, s, video).verdict, Verdict::Ok);
    std::fs::write(t.files.path().join("t.ts"), two_bases()).expect("fichier");
    opened(&t, s, video);
    let v = until(&t, s, video, |v| {
        matches!(v.buffers, PassState::Failed { .. })
    });
    assert_eq!((v.stale, v.verdict), (true, Verdict::NotApplicable));
}

/// Un flux dont seul un contrôle de buffer ne peut rien dire (niveau inconnu) : pas de vert, et la raison.
#[covers("BUF.EST.01")]
#[test]
fn one_unjudged_buffer_rule_prevents_the_green() {
    let mut aus = plain(500, at_25);
    for au in &mut aus {
        let sps = [0x67, 0x4D, 0x00, 0x28];
        if let Some(at) = au.bytes.windows(4).position(|w| w == sps) {
            au.bytes[at + 3] = 7;
        }
    }
    let t = engine(|_| {});
    let (s, video) = open(&t, &mux(aus).build().0);
    let v = checked(&t, s, video);
    let blocking: Vec<_> = (v.unjudged.iter())
        .filter(|u| !u.exempt && !u.edge)
        .collect();
    assert_ne!(blocking.len(), 0);
    for u in blocking {
        assert!(u.rule.starts_with("buf-"), "{u:?}");
        assert_eq!(u.why, TimingReason::UnknownLevel, "{u:?}");
    }
    assert_eq!((v.verdict, v.episodes_total), (Verdict::NotApplicable, 0));
}

/// Arrêtée par l'utilisateur, puis une autre vidéo choisie avant que son travail ait rendu : elle ne repart pas
/// au retour.
#[covers("BUF.PASS.01")]
#[test]
fn a_stopped_pass_stays_stopped_after_a_switch() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, first) = open_path(&t, &corpus_file("ts_two_videos"));
    done(&t, s, first);
    opened(&t, s, first);
    gate.step();
    t.cancel_job(s, passes(&t, s)[0].job).expect("annulation");
    let videos = t.session().file.expect("fichier").videos;
    let second = videos.iter().find(|v| v.video != first).expect("2e").video;
    t.select_video(s, second).expect("choix");
    t.select_video(s, first).expect("choix");
    gate.allow(u64::MAX);
    until(&t, s, first, cancelled);
    assert!(cancelled(&opened(&t, s, first)), "relancée sans demande");
    assert_eq!(passes(&t, s).len(), 1);
}

/// Points exacts illisibles (fichier réécrit depuis) : les tranches de la base les remplacent, et les autres
/// courbes ne sont pas perdues.
#[covers("BUF.CURVE.01")]
#[test]
fn an_unreadable_window_falls_back_to_slices() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    checked(&t, s, video);
    let near = query(
        &[CurveName::Margin, CurveName::Eb],
        5_000 * MS,
        5_500 * MS,
        100,
    );
    let before = ask(&t, s, near.clone()).expect("séries");
    assert!(before.series[1].exact);
    std::fs::write(t.files.path().join("t.ts"), two_bases()).expect("fichier");
    let after = ask(&t, s, near).expect("séries");
    assert_eq!(after.series[0], before.series[0]);
    assert!(!after.series[1].exact && !after.series[1].points.is_empty());
    assert_eq!(after.pictures, None);
    let r = t.timing_picture(s, video, 130, true).expect("image");
    let p = value(&t, s, r, JobResult::into_timing_picture).expect("image");
    assert!(p.margin.is_some() && p.eb_delay.is_none());
}

// ------------------------------------------------------------------ export

const TS_COLUMNS: &str =
    "decode_index,picture_type,arrival_ms,dts_ms,pts_ms,margin_ms,cadence_gap_ms,av_gap_ms";

fn whole(video: u32) -> ExportedView {
    ExportedView::Timing {
        video,
        audio: None,
        from: None,
        to: None,
    }
}

fn ask_export(
    t: &TestEngine,
    s: SessionId,
    view: ExportedView,
    format: ExportFormat,
) -> Result<(std::path::PathBuf, JobId), ApiError> {
    let path = t.files.path().join("export.out");
    let _ = std::fs::remove_file(&path);
    let req = ViewExport {
        path: path.to_str().expect("chemin").to_owned(),
        format,
        lang: Some(Locale::En),
        view,
    };
    t.export_view(s, req).map(|a| (path, a.value.job))
}

fn exported(t: &TestEngine, s: SessionId, view: ExportedView, format: ExportFormat) -> String {
    let (path, job) = ask_export(t, s, view, format).expect("export");
    finished(t, job);
    std::fs::read_to_string(path).expect("fichier")
}

fn table(text: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let mut lines = text.lines().map(|l| l.split(',').collect::<Vec<_>>());
    let header = lines.next().expect("en-tête");
    (header, lines.collect())
}

/// Rapport en texte, en anglais.
fn exported_report(t: &TestEngine, s: SessionId) -> String {
    let path = t.files.path().join("report.txt");
    let req = ReportExport {
        path: path.to_str().expect("chemin").to_owned(),
        format: ExportFormat::Text,
        filter: ReportFilter::default(),
        lang: Some(Locale::En),
    };
    let job = t.export_report(s, req).expect("export").value.job;
    finished(t, job);
    std::fs::read_to_string(path).expect("fichier")
}

/// Millisecondes exactes d'un nombre de ticks, à 6 décimales.
fn ms6(ticks: i64) -> String {
    let nanos = (i128::from(ticks.abs()) * 2_000 + 27) / 54;
    let sign = if ticks < 0 { "-" } else { "" };
    format!("{sign}{}.{:06}", nanos / 1_000_000, nanos % 1_000_000)
}

#[covers("EXP.TIMING.01")]
#[test]
fn csv_header_and_rows() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let v = checked(&t, s, video);
    let text = exported(&t, s, whole(video), ExportFormat::Csv);
    let (header, rows) = table(&text);
    assert_eq!(
        header.join(","),
        format!("{TS_COLUMNS},tb_bits,mb_bits,eb_bits,dpb_pictures")
    );
    assert_eq!(rows.len(), 500);
    for idx in [0, 1, 250, 499] {
        let p = picture_of(&t, s, idx).expect("image");
        let row = &rows[idx as usize];
        assert_eq!(row[0], idx.to_string());
        assert_eq!(row[1], if idx % 100 == 0 { "I" } else { "P" });
        assert_eq!(row[2], ms6(p.arrival_last.unwrap()));
        assert_eq!(row[3], ms6(p.dts.or(p.pts).unwrap()));
        assert_eq!(row[4], ms6(p.pts.unwrap()));
        assert_eq!(row[5], ms6(p.margin.unwrap()));
        assert_eq!(row[7], "", "aucune piste audio");
        assert!(row[8..].iter().all(|v| v.parse::<u64>().is_ok()), "{row:?}");
    }

    // Une fenêtre : ses images seulement, et le remplissage juste avant leur retrait.
    let (from, to) = (5_000 * MS, 5_500 * MS);
    let store = Arc::clone(t.test_media(s).expect("média").store());
    let screen = store.lane_reads(ma_store::ReadLane::Query);
    for format in [ExportFormat::Csv, ExportFormat::Text] {
        exported(&t, s, whole(video), format);
    }
    let after = store.lane_reads(ma_store::ReadLane::Query);
    assert_eq!(after, screen, "voie des requêtes de l'écran");
    let near = ask(&t, s, query(&[CurveName::Eb], from, to, 4_000)).expect("séries");
    let part = ExportedView::Timing {
        video,
        audio: None,
        from: Some(from),
        to: Some(to),
    };
    let text = exported(&t, s, part, ExportFormat::Csv);
    let (_, rows) = table(&text);
    let marks = near.pictures.as_deref().expect("images");
    let marks: Vec<_> = marks.iter().filter(|p| p.t < to).collect();
    assert!(marks.len() >= 12 && marks.len() == rows.len());
    for (p, row) in marks.iter().zip(&rows) {
        assert_eq!(row[0], p.decode_idx.to_string());
        let mut at = near.series[0].points.iter().filter(|x| x.t == p.t);
        let before = at.next().expect("point").max.expect("octets");
        assert_eq!(row[10], (before * 8).to_string());
    }
    assert!(v.duration > to);
}

#[covers("EXP.TIMING.01")]
#[test]
fn csv_estimated_suffix() {
    let t = engine(|_| {});
    let (s, video) = open_path(&t, &corpus_file("es_h264"));
    let bare = exported(&t, s, whole(video), ExportFormat::Csv);
    let (header, all) = table(&bare);
    assert_eq!(header.join(","), format!("{TS_COLUMNS},dpb_pictures"));
    assert!(all.iter().all(|r| r[2..].iter().all(|v| v.is_empty())));

    checked(&t, s, video);
    let text = exported(&t, s, whole(video), ExportFormat::Csv);
    let (header, rows) = table(&text);
    assert_eq!(header.last(), Some(&"cpb_bits_estimated"));
    assert_eq!(rows.len(), all.len());
    let last = header.len() - 1;
    for r in &rows {
        assert!(r[2..8].iter().all(|v| v.is_empty()), "{r:?}");
        assert!(r[last].parse::<u64>().is_ok(), "{r:?}");
    }
}

/// Un MP4 ne garde pas la taille d'origine des images : le CPB NAL n'y est qu'estimé, et sa colonne le dit.
#[covers("EXP.TIMING.01")]
#[test]
fn csv_nal_cpb_of_an_mp4_is_estimated() {
    for (name, wanted) in [
        ("h264_hrd_cbr_mp4", "cpb_nal_0_bits_estimated"),
        ("h264_hrd_cbr", "cpb_nal_0_bits"),
    ] {
        let t = engine(|_| {});
        let (s, video) = open_path(&t, &corpus_file(name));
        let v = checked(&t, s, video);
        for c in v.curves.iter().filter(|c| c.id == CurveName::Cpb) {
            // La vue le dit comme la colonne, et ne tient pas le débit pour une hypothèse.
            let nal = c.cpb.is_some_and(|c| !c.vcl);
            let sizes = (name.ends_with("mp4") && nal && c.available).then_some(true);
            assert_eq!((c.sizes_estimated, c.estimated), (sizes, false), "{c:?}");
        }
        let text = exported(&t, s, whole(video), ExportFormat::Csv);
        let (header, rows) = table(&text);
        let cpb: Vec<_> = (0..header.len())
            .filter(|&i| header[i].starts_with("cpb_"))
            .collect();
        assert!(cpb.iter().any(|&i| header[i] == wanted), "{header:?}");
        for i in cpb {
            let estimated = name.ends_with("mp4") && header[i].contains("nal");
            assert_eq!(header[i].ends_with("_estimated"), estimated, "{header:?}");
            assert!(rows.iter().filter(|r| !r[i].is_empty()).count() > 50);
        }
    }
}

/// Passe pas faite : colonnes vides, jamais 0. Passe en cours : l'export l'attend, et a tout.
#[covers("EXP.TIMING.01")]
#[test]
fn csv_without_a_pass_is_blank_and_waits_for_a_running_one() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &drifting());
    done(&t, s, video);
    let text = exported(&t, s, whole(video), ExportFormat::Csv);
    let (header, rows) = table(&text);
    assert_eq!(
        header[8..],
        ["tb_bits", "mb_bits", "eb_bits", "dpb_pictures"]
    );
    assert_eq!(rows.len(), 500);
    assert!(rows.iter().all(|r| r[8..].iter().all(|v| v.is_empty())));
    assert!(rows.iter().all(|r| !r[5].is_empty()));

    opened(&t, s, video);
    gate.step();
    let (path, job) = ask_export(&t, s, whole(video), ExportFormat::Csv).expect("export");
    let state = |id| {
        let all = jobs_of(&t, s, JobKind::Export);
        all.into_iter().find(|j| j.job == id).expect("tâche").state
    };
    assert_eq!(state(job), JobState::Pending);
    gate.allow(u64::MAX);
    finished(&t, job);
    let text = std::fs::read_to_string(path).expect("fichier");
    let (_, rows) = table(&text);
    assert!(rows.iter().all(|r| r[8..].iter().all(|v| !v.is_empty())));
}

#[covers("EXP.TIMING.01", "RPT.HINT.01")]
#[test]
fn text_export_has_hints() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let v = checked(&t, s, video);
    assert!(v.episodes_total > 0);
    let text = exported(&t, s, whole(video), ExportFormat::Text);
    let (head, body) = text.split_once("\n\n").expect("en-tête");
    assert!(
        head.contains(&format!("Defects found: {}", v.episodes_total)),
        "{head}"
    );
    let mut lines = body.lines();
    let titles = lines.next().expect("titres");
    assert!(titles.ends_with("Description\tPossible fix"), "{titles}");
    let mut count = 0;
    for l in lines {
        let cells: Vec<_> = l.split('\t').collect();
        assert_eq!(cells.len(), 7, "{l}");
        assert!(!cells[5].is_empty() && !cells[6].is_empty(), "{l}");
        // La piste n'est jamais dans le message.
        assert!(!cells[5].contains(cells[6]), "{l}");
        assert!(!l.contains("-hint"), "texte manquant : {l}");
        count += 1;
    }
    assert_eq!(count, v.episodes_total);

    // Au rapport, tout message qui a une piste, et lui seul.
    let hints = report(&t, s).iter().filter(|r| r.hint.is_some()).count();
    let text = exported_report(&t, s);
    let hinted = text.lines().filter(|l| l.contains("Possible fix: "));
    assert!(hints as u64 >= v.episodes_total);
    assert_eq!(hinted.count(), hints, "{text}");
}

/// Un export long s'annule en moins de 500 ms, ne laisse rien, et n'arrête pas les autres requêtes.
#[covers("EXP.TIMING.01")]
#[test]
fn export_cancel() {
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let on = Arc::clone(&armed);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        export_point: Some(Arc::new(move |p| {
            if p == ExportPoint::PageWritten && on.load(std::sync::atomic::Ordering::SeqCst) {
                hold.wait();
            }
        })),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &mux(plain(9_000, at_25)).build().0);
    checked(&t, s, video);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let (path, job) = ask_export(&t, s, whole(video), ExportFormat::Csv).expect("export");
    gate.step();
    let asked = Instant::now();
    view(&t, s, video);
    ask(&t, s, query(&[CurveName::Margin], 0, 1_000 * MS, 10)).expect("séries");
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );

    let t0 = Instant::now();
    t.cancel_job(s, job).expect("annulation");
    gate.allow(u64::MAX);
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    assert!(
        t0.elapsed() < Duration::from_millis(500),
        "{:?}",
        t0.elapsed()
    );
    assert!(!path.exists());
    let left = std::fs::read_dir(t.files.path()).expect("dossier");
    let left: Vec<_> = left.map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, ["t.ts"]);
}

/// Les deux exports en texte disent ce qui n'a pas été contrôlé, et pourquoi.
#[covers("EXP.TIMING.01")]
#[test]
fn text_export_says_pass_not_done() {
    let both = |t: &TestEngine, s, video| {
        [
            exported(t, s, whole(video), ExportFormat::Text),
            exported_report(t, s),
        ]
    };
    let gate = Arc::new(Gate::default());
    let hold = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Software)),
        buffers_step: Some(Arc::new(move || hold.wait())),
        ..TestHooks::default()
    });
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    done(&t, s, video);
    for text in both(&t, s, video) {
        assert!(
            text.contains("Buffer check: not run (started on demand)"),
            "{text}"
        );
        assert!(!text.contains("Timing analysis"), "faite : {text}");
    }
    opened(&t, s, video);
    gate.step();
    for text in both(&t, s, video) {
        assert!(
            text.contains("Buffer check: running at export time ("),
            "{text}"
        );
    }
    t.cancel_job(s, passes(&t, s)[0].job).expect("annulation");
    gate.allow(u64::MAX);
    until(&t, s, video, cancelled);
    for text in both(&t, s, video) {
        assert!(text.contains("Buffer check: stopped at "), "{text}");
        assert!(text.contains("%, defects not searched for"), "{text}");
    }

    let t = engine(|_| {});
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    done(&t, s, video);
    std::fs::write(t.files.path().join("t.ts"), two_bases()).expect("fichier");
    opened(&t, s, video);
    until(&t, s, video, |v| {
        matches!(v.buffers, PassState::Failed { .. })
    });
    for text in both(&t, s, video) {
        assert!(text.contains("Buffer check: failed at "), "{text}");
        assert!(
            text.contains("File rewritten since it was opened"),
            "{text}"
        );
    }
    let (_, job) = ask_export(&t, s, whole(video), ExportFormat::Csv).expect("export");
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Failed);

    // Règles coupées, puis règles sans jugement : dites aussi.
    let t = engine(|c| {
        c.buffer = false;
        c.drift_threshold_ms = 0;
    });
    let (s, video) = open(&t, &mux(plain(500, at_25)).build().0);
    done(&t, s, video);
    for text in both(&t, s, video) {
        assert!(
            text.contains("Buffer rules turned off in the settings"),
            "{text}"
        );
        assert!(text.contains("Drift threshold at 0"), "{text}");
    }
    let t = engine(|_| {});
    let lost = mux(plain(600, at_25)).drop_packets(900..930);
    let (s, video) = open(&t, &lost.build().0);
    checked(&t, s, video);
    for text in both(&t, s, video) {
        assert!(text.contains("Judged in part: "), "{text}");
        assert!(text.contains("PTS step"), "{text}");
        assert!(!text.contains("tim-") && !text.contains("buf-"), "{text}");
    }
}

#[covers("EXP.TIMING.01")]
#[test]
fn text_export_names_video() {
    let t = engine(|_| {});
    let (s, first) = open_path(&t, &corpus_file("ts_two_videos"));
    done(&t, s, first);
    let pid = format!("(PID 0x{first:04X})");
    let text = exported(&t, s, whole(first), ExportFormat::Text);
    assert!(text.lines().next().unwrap().contains(&pid), "{text}");
    let report = exported_report(&t, s);
    let said: Vec<_> = report
        .lines()
        .filter(|l| l.starts_with("Buffer check"))
        .collect();
    assert_eq!(said.len(), 2, "{report}");
    assert!(
        said[0].contains("(PID 0x") && said[0] != said[1],
        "{said:?}"
    );
}

/// Une fenêtre vide, une piste audio inconnue, une vidéo inconnue : refusées d'emblée.
#[covers("EXP.TIMING.01")]
#[test]
fn a_bad_timing_export_is_refused() {
    let t = engine(|_| {});
    let (s, video) = open(&t, &drifting());
    let refused = |video, audio, from, to| {
        let v = ExportedView::Timing {
            video,
            audio,
            from,
            to,
        };
        ask_export(&t, s, v, ExportFormat::Csv).expect_err("refus")
    };
    let field = |field| ApiError::InvalidRequest { field };
    assert_eq!(
        refused(video, None, Some(5), Some(5)),
        field(RequestField::To)
    );
    assert_eq!(
        refused(video, Some(7), None, None),
        field(RequestField::Audio)
    );
    assert_eq!(
        refused(0x1ABC, None, None, None),
        ApiError::UnknownVideo { video: 0x1ABC }
    );
}
