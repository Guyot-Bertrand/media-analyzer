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
    LaunchPolicy, ManifestRef, NodeState, Reply, RunState, SegmentPage, SessionId, SessionState,
    StructureNode, TimingReason, TimingUnjudged, UnjudgedReason, UnjudgedRule,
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

/// Aucun export ne remplace un fichier de la copie ouverte : manifeste réécrit, original, segment, table,
/// verrou.
#[covers("DIAG.EXPORT.01", "COPY.OPEN.01")]
#[test]
fn no_export_replaces_a_file_of_the_open_copy() {
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let made = copies::hls(&fx, &[0], |p| server.url(p));
    let t = engine();
    let s = variant(&t, &made.done());
    std::fs::write(made.root.join(".verrou"), b"journal").unwrap();
    let mut names = vec!["correspondance.txt".to_owned(), ".verrou".to_owned()];
    for m in &made.table.head.manifests {
        names.extend([m.local.as_str().to_owned(), m.original.as_str().to_owned()]);
    }
    for e in &made.table.entries {
        if let ma_open::ott::copy::table::Entry::Copied { local, .. } = e {
            names.push(local.as_str().to_owned());
        }
    }
    assert!(names.len() > 5, "{names:?}");
    for name in names {
        let path = made.root.join(name);
        let before = std::fs::read(&path).unwrap();
        let req = ma_engine::api::ReportExport {
            path: path.to_str().unwrap().to_owned(),
            format: ma_engine::api::ExportFormat::Csv,
            filter: ma_engine::api::ReportFilter::default(),
            lang: None,
        };
        let job = t.export_report(s, req).unwrap().value.job;
        let end = common::wait_job(&t.rx, job, WAIT);
        let refused = ApiError::Io {
            kind: ma_engine::api::IoKind::OpenedMedia,
            net: None,
        };
        assert_eq!(end.error, Some(refused), "{path:?}");
        assert!(std::fs::read(&path).unwrap() == before, "{path:?}");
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

/// Contrôle du manifeste fini.
fn controlled(t: &TestEngine, s: SessionId) {
    let deadline = Instant::now() + WAIT;
    let done = |a: &AnalysisStatus| {
        a.kind == AnalysisKind::Manifest
            && (a.current).is_some_and(|r| r.state == RunState::Complete)
    };
    while !statuses(t, s).iter().any(done) {
        assert!(Instant::now() < deadline, "contrôle sans fin");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// États de la racine et de chaque variante, rendu ou Representation de l'arbre, par identifiant.
fn tree(t: &TestEngine, s: SessionId) -> Vec<(String, NodeState)> {
    fn walk(n: &StructureNode, out: &mut Vec<(String, NodeState)>) {
        if [
            "manifest",
            "variant:",
            "rendition:",
            "period:",
            "aset:",
            "rep:",
        ]
        .iter()
        .any(|p| n.id.starts_with(p))
        {
            out.push((n.id.clone(), n.state));
        }
        n.children.iter().for_each(|c| walk(c, out));
    }
    let all = value(t, t.structure(s), JobResult::into_structure);
    let mut out = Vec::new();
    walk(&all.root, &mut out);
    out
}

/// Verts de l'arbre et du résumé : identifiants dont l'état est « sans faute ».
fn greens(t: &TestEngine, s: SessionId) -> Vec<String> {
    let mut out: Vec<String> = tree(t, s)
        .into_iter()
        .filter(|(_, s)| *s == NodeState::Ok)
        .map(|(id, _)| id)
        .collect();
    let all = value(t, t.variants(s), JobResult::into_variants);
    let rows = all
        .variants
        .iter()
        .map(|v| ("ligne variant", v.variant, v.led));
    let renditions = all.renditions.iter();
    let rows = rows.chain(renditions.map(|r| ("ligne rendition", r.rendition, r.led)));
    out.extend(
        rows.filter(|r| r.2 == NodeState::Ok)
            .map(|(k, n, _)| format!("{k}:{n}")),
    );
    out
}

/// Ce qui manque à une copie.
type Cut = fn(&mut Made);

/// Copie interrompue, ou finie avec un fichier refusé, ou une variante non choisie : ce dont une
/// partie manque n'est jamais vert, ni accusé ; ce qui est entier l'est.
#[covers("COPY.OPEN.01", "COPY.TABLE.01")]
#[test]
fn incomplete_copy_is_never_green() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 3));
    copies::uneven(&fx, 1);
    let server = TestServer::start(fx.dir().to_owned());
    let cut: [(&str, &[usize], Cut); 5] = [
        ("entière", &[0, 1], |_| ()),
        ("interrompue", &[0, 1], |m| m.expected("v1/seg-00002.ts")),
        ("refusé", &[0, 1], |m| {
            m.absent("v1/seg-00002.ts", Why::NotMedia);
        }),
        ("place", &[0, 1], |m| {
            m.absent("v1/seg-00002.ts", Why::Place);
        }),
        ("non choisie", &[1], |_| ()),
    ];
    for (what, chosen, cut) in cut {
        let mut made = copies::hls(&fx, chosen, |p| server.url(p));
        cut(&mut made);
        let root = made.done();
        let t = engine();
        let s = t.open(&root, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        let s = t
            .analyze_variant(s, Some(u32::from(what == "non choisie")))
            .unwrap();
        while wait_state(&t.rx, SessionState::Ready, WAIT).expect("prête") != s {}
        wait_index(&t, &t.rx);
        controlled(&t, s);
        let whole = [
            "manifest",
            "variant:0",
            "variant:1",
            "ligne variant:0",
            "ligne variant:1",
        ];
        let part = ["variant:1", "ligne variant:1"];
        let expected: &[&str] = if what == "entière" { &whole } else { &part };
        assert_eq!(greens(&t, s), expected, "{what}");
        // Aucune faute n'est imputée au contenu : ni segment perdu, ni débit moyen.
        let all = value(&t, t.variants(s), JobResult::into_variants);
        for v in &all.variants {
            assert_eq!((v.errors, v.warnings), (0, 0), "{what}");
        }
        for (k, row) in segments(&t, s).rows.iter().enumerate() {
            let here = what == "entière" || what == "non choisie" || k != 1;
            assert_eq!(row.led == NodeState::Ok, here, "{what}, segment {k}");
            assert_eq!(
                (row.errors, row.error.is_none()),
                (0, here),
                "{what}, segment {k}"
            );
        }
    }
    assert_eq!(server.requests(), []);
}

/// Onglets Syntaxe et Timing d'une copie incomplète, à qui il manque le milieu ou la fin : leurs passes disent
/// qu'une partie n'est pas jugée, donc aucun des deux n'est vert.
#[covers("COPY.OPEN.01")]
#[test]
fn incomplete_copy_leaves_the_passes_unjudged() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let cut: [(&str, Cut); 3] = [
        ("milieu", |m| m.expected("v1/seg-00002.ts")),
        ("fin", |m| m.expected("v1/seg-00003.ts")),
        ("entière", |_| ()),
    ];
    for (what, cut) in cut {
        let mut made = copies::hls(&fx, &[0], |p| server.url(p));
        cut(&mut made);
        let t = engine();
        let s = variant(&t, &made.done());
        unjudged_part(&t, s, what != "entière", what);
    }
}

/// Le contrôle vidéo et le timing de la session, finis, disent qu'une partie n'est pas dans la copie si `lacks`,
/// et seulement alors ; le timing ne l'impute pas à une perte de paquets.
fn unjudged_part(t: &TestEngine, s: SessionId, lacks: bool, what: &str) {
    decided(t, s);
    let videos = t.analyses(s).unwrap().value.videos.expect("vidéos");
    let left = videos[0].unjudged.as_ref().expect("contrôle fini");
    let missing = |u: &&UnjudgedRule| u.why == UnjudgedReason::SegmentUnreachable;
    let said = left.iter().filter(missing).count();
    assert_eq!(said, usize::from(lacks), "{what}");
    let video = t.session().file.unwrap().video.unwrap();
    let view = value(
        t,
        t.timing_view(s, video, true),
        JobResult::into_timing_view,
    );
    let missing = |u: &&TimingUnjudged| u.why == TimingReason::NotCopied;
    let said: Vec<_> = view.unjudged.iter().filter(missing).collect();
    assert_eq!(!said.is_empty(), lacks, "{what} : {:?}", view.unjudged);
    let gap = |u: &&TimingUnjudged| u.partial && !u.edge && !u.exempt && u.count == 0;
    assert!(said.iter().all(gap), "{what} : {said:?}");
}

/// La variante ouverte continue dans la Period suivante : à qui il en manque un segment, ses contrôles ne
/// jugent pas tout, même si sa première Representation est entière, qui garde son vert.
#[covers("COPY.OPEN.01")]
#[test]
fn second_period_counts_for_the_session() {
    let fx = DashFixture::build(&DashSpec::new("dash_multiperiod"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let last = "v2/seg-00005.m4s";
    for lacks in [false, true] {
        let mut made = copies::dash(&fx, &[0], 1..=6, 0, |p| server.url(p));
        for (local, path) in (1..=5)
            .map(|n| (format!("v2/seg-{n:05}.m4s"), format!("p1/seg-0-{n}.m4s")))
            .chain([("v2/init.mp4".into(), "p1/init-0.m4s".into())])
        {
            let bytes = std::fs::read(fx.dir.path().join(&path)).unwrap();
            made.copied(&local, server.url(&path), &bytes);
        }
        if lacks {
            made.absent(last, Why::Place);
        }
        let t = engine();
        let s = variant(&t, &made.done());
        controlled(&t, s);
        let greens = greens(&t, s);
        let green = |id: &str| greens.iter().any(|g| g == id);
        assert!(green("variant:0") && green("ligne variant:0"), "{greens:?}");
        assert_eq!(green("variant:1"), !lacks, "{greens:?}");
        unjudged_part(&t, s, lacks, "deux Period");
    }
    assert_eq!(server.requests(), []);
}

/// De même pour un MPD, où l'`AdaptationSet` et la Period suivent leurs Representations.
#[covers("COPY.OPEN.01")]
#[test]
fn incomplete_dash_copy_is_never_green() {
    let (server, fx) = dash(Vec::new());
    let mut made = copied(&server, &fx, 1..=6);
    made.absent("v1/seg-00004.m4s", Why::NotMedia);
    let t = engine();
    let s = variant(&t, &made.done());
    controlled(&t, s);
    assert_eq!(greens(&t, s), [""; 0]);
    let errors = tree(&t, s).iter().any(|(_, s)| *s == NodeState::Error);
    assert!(!errors, "{:?}", tree(&t, s));
    let row = &segments(&t, s).rows[3];
    assert_eq!((row.led == NodeState::Ok, row.errors), (false, 0));
    assert_eq!(server.requests(), []);
}
