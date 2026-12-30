//! Copie locale ouverte par le moteur (M8g, `COPY.OPEN.01`) : un média local, sans aucune requête,
//! du manifeste aux analyses. Copies écrites à la main ; serveur de test local, jamais Internet.

mod common;

#[path = "../../ma-open/tests/common/copies.rs"]
mod copies;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_hooks, wait_index, wait_state};
use copies::Made;
use ma_dash::{DateTime, parse_datetime};
use ma_engine::TestHooks;
use ma_engine::api::{
    AnalysisKind, AnalysisStatus, AnalysisWait, ApiError, DecodeModeName, Event, JobResult,
    LaunchPolicy, ManifestRef, Reply, RunState, SegmentPage, SessionId, SessionState,
};
use ma_io::NetErrorKind;
use ma_open::ott::DashClock;
use ma_open::ott::copy::table::Why;
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::TestServer;
use ma_trace::covers;

/// Horloge arrêtée, bien après la copie.
struct Late;

impl DashClock for Late {
    fn now(&self) -> DateTime {
        parse_datetime("2030-01-01T00:00:00Z").unwrap()
    }
}

fn engine() -> TestEngine {
    let t = engine_with_hooks(TestHooks {
        decode_mode: Some(Arc::new(|| DecodeModeName::Hardware)),
        dash_clock: Some(Arc::new(Late)),
        ..TestHooks::default()
    });
    let mut st = t.settings();
    st.analysis.launch = LaunchPolicy::Always;
    t.set_settings(st).expect("réglages");
    t
}

fn value<T>(t: &TestEngine, r: Result<Reply<T>, ApiError>, into: fn(JobResult) -> Option<T>) -> T {
    match r.expect("réponse") {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(session, job) {
                    Ok(a) => return into(a.value).expect("genre du résultat"),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

/// Variante 0 de la copie `path`, indexée.
fn variant(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    analyzed(t, s)
}

fn analyzed(t: &TestEngine, from: SessionId) -> SessionId {
    let s = t.analyze_variant(from, Some(0)).expect("variante");
    while wait_state(&t.rx, SessionState::Ready, WAIT).expect("prête") != s {}
    wait_index(t, &t.rx);
    s
}

fn statuses(t: &TestEngine, s: SessionId) -> Vec<AnalysisStatus> {
    t.analyses(s).expect("analyses").value.analyses
}

/// État de l'analyse vidéo et de celle des buffers, une fois leur lancement décidé.
fn decided(t: &TestEngine, s: SessionId) -> [AnalysisStatus; 2] {
    let video = t.session().file.expect("fichier").video.expect("vidéo");
    t.timing_view(s, video, true).expect("vue");
    let deadline = Instant::now() + WAIT;
    loop {
        let all = statuses(t, s);
        let of = |k| *all.iter().find(|a| a.kind == k).expect("genre");
        let both = [of(AnalysisKind::Syntax), of(AnalysisKind::Buffers)];
        // Décidée : une cause d'attente, ou une passe finie.
        let done = |a: &AnalysisStatus| {
            a.wait == Some(AnalysisWait::RemoteMedia)
                || a.current
                    .as_ref()
                    .is_some_and(|r| r.state == RunState::Complete)
        };
        if both.iter().all(done) {
            return both;
        }
        assert!(Instant::now() < deadline, "jamais décidé : {both:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// MP4 fragmenté copié : aucune analyse n'attend une demande, tout se lit sur le disque. Le même, en
/// ligne, attend.
#[covers("COPY.OPEN.01")]
#[test]
fn copied_mp4_is_local() {
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let made = copies::hls(&fx, &[0], |p| server.url(p));
    let t = engine();
    let s = variant(&t, &made.done());
    for a in decided(&t, s) {
        assert_eq!(a.wait, None, "{a:?}");
    }
    assert_eq!(server.requests(), []);

    let s = t.open_url(server.url(fx.master()).as_str()).unwrap();
    while wait_state(&t.rx, SessionState::Ready, WAIT).expect("prête") != s {}
    let s = analyzed(&t, s);
    for a in decided(&t, s) {
        assert_eq!(a.wait, Some(AnalysisWait::RemoteMedia), "{a:?}");
    }
}

fn dash(edits: Vec<MpdEdit>) -> (TestServer, DashFixture) {
    let mut spec = DashSpec::new("dash_template_number");
    spec.edits = edits;
    let fx = DashFixture::build(&spec);
    (TestServer::start(fx.dir.path().to_path_buf()), fx)
}

fn copied(server: &TestServer, fx: &DashFixture, segments: std::ops::RangeInclusive<u32>) -> Made {
    let at = parse_datetime("2026-12-30T00:00:09Z").unwrap();
    copies::dash(fx, &[0], segments, at.unix_ns, |p| server.url(p))
}

fn segments(t: &TestEngine, s: SessionId) -> SegmentPage {
    value(t, t.segments(s, 0, 100), JobResult::into_segments)
}

/// Copie d'un direct DASH, ouverte des années plus tard : le manifeste reçu, et la fenêtre de
/// l'heure de la copie. Une perte garde sa cause.
#[covers("COPY.OPEN.01")]
#[test]
fn copied_live_mpd_keeps_its_window() {
    let (server, fx) = dash(vec![MpdEdit::Replace {
        from: "type=\"static\"\n\tmediaPresentationDuration=\"PT12.0S\"".into(),
        to: "type=\"dynamic\"\n\tavailabilityStartTime=\"2026-12-30T00:00:00Z\" timeShiftBufferDepth=\"PT4S\"".into(),
    }]);
    let mut made = copied(&server, &fx, 3..=4);
    made.table.head.live = true;
    made.absent("v1/seg-00004.m4s", Why::Net(NetErrorKind::Status(404)));
    let t = engine();
    let s = variant(&t, &made.done());
    let page = segments(&t, s);
    let rows: Vec<_> = page
        .rows
        .iter()
        .map(|r| (r.uri.rsplit('/').next().unwrap(), r.error.as_deref()))
        .collect();
    assert_eq!(rows, [("seg-0-3.m4s", None), ("seg-0-4.m4s", Some("404"))]);
    let text = t.manifest_text(s, ManifestRef::Master, false);
    let text = value(&t, text, JobResult::into_manifest_text);
    let line = text
        .lines
        .iter()
        .any(|l| l.text.contains("timeShiftBufferDepth"));
    assert!(line, "manifeste reçu attendu");
    assert_eq!(server.requests(), []);
}

/// Une table refusée fait échouer l'ouverture, avec sa cause : jamais un repli sur le manifeste seul.
#[covers("COPY.TABLE.01")]
#[test]
fn refused_table_fails_the_opening() {
    let (server, fx) = dash(Vec::new());
    let made = copied(&server, &fx, 1..=6);
    let root = made.done();
    std::fs::write(made.root.join("origine/manifest.mpd"), "<MPD/>").unwrap();
    let t = engine();
    let s = t.open(&root, None);
    let deadline = Instant::now() + WAIT;
    let error = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session,
            state: SessionState::Failed,
            error,
        } = t.rx.recv_timeout(left).expect("échec attendu")
        {
            assert_eq!(session, Some(s));
            break error;
        }
    };
    let Some(ApiError::Manifest { message }) = error else {
        panic!("{error:?}");
    };
    assert_eq!(message.id, "open-copy-table");
    assert_eq!(server.requests(), []);
}
