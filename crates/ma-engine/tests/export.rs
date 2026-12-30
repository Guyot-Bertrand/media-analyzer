//! Export du rapport (RPT.EXPORT.01) : CSV machine identique en toute langue, texte lisible qui
//! suit la langue, échappement CSV, aucun fichier partiel laissé (dossier absent, droits,
//! annulation), annulation sous 500 ms, mémoire bornée à 5 M de messages, progression. Export du
//! contenu d'une vue (structure, arbre syntaxique, données Séquence et Image, résumé TR 101 290,
//! débits) : CSV identique en toute langue, texte rendu, voie des analyses, annulation, refus.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use common::{
    TestEngine, WAIT, engine_with_fake_hooks, engine_with_ffmpeg, fake_file, wait_index, wait_job,
    wait_state,
};
use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity as CoreSeverity};
use ma_decode::fake::FakeSource;
use ma_engine::api::{
    AnalysisKind, ApiError, Event, ExportFormat, ExportedView, IoKind, JobInfo, JobKind, JobResult,
    JobState, LaunchPolicy, Locale, NotReadyReason, Reply, ReportCounts, ReportExport,
    ReportFilter, RequestField, SessionId, SessionState, Severity, StructureNode, TrIndicatorCode,
    UnsupportedReason, ViewExport,
};
use ma_engine::{ExportHook, ExportPoint, TestHooks};
use ma_testkit::dash::{DashFixture, DashSpec};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::{corpus_annex, corpus_file};

/// En-tête fixe du CSV.
const CSV_HEADER: &str = concat!(
    "seq,run,severity,family,sub_family,video,decode_idx,offset,",
    "pid,packet,program,arrival_s,id,params,arrival_source"
);

/// Message synthétique (identifiant hors catalogue : seul l'export le lit).
const SYNTH: MsgDef = MsgDef {
    id: "test-export",
    params: &["n"],
};

// ------------------------------------------------------------------------------ outils

fn open_indexed(t: &TestEngine, name: &str) -> SessionId {
    let s = t.open(&corpus_file(name), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

/// `tr_cc` indexé, TR 101 290 fini (messages de l'indexation et de l'analyse).
fn tr_cc() -> (TestEngine, SessionId) {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_cc");
    let jobs = t
        .start_analysis(s, vec![AnalysisKind::Tr101290])
        .expect("lancement")
        .value
        .jobs;
    for job in jobs {
        assert_eq!(wait_job(&t.rx, job, WAIT * 2).state, JobState::Done);
    }
    (t, s)
}

fn counts(t: &TestEngine, s: SessionId, filter: ReportFilter) -> ReportCounts {
    match t.report_counts(s, filter).expect("compteurs") {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { job, .. } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Ok(a) => match a.value {
                        JobResult::ReportCounts { value } => return value,
                        other => panic!("résultat inattendu : {other:?}"),
                    },
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("compteurs différés : {e:?}"),
                }
            }
        }
    }
}

fn request(
    path: &Path,
    format: ExportFormat,
    filter: ReportFilter,
    lang: Option<Locale>,
) -> ReportExport {
    ReportExport {
        path: path.to_str().expect("chemin UTF-8").to_owned(),
        format,
        filter,
        lang,
    }
}

/// Lance l'export et attend sa fin ; rend son dernier état.
fn export(t: &TestEngine, s: SessionId, req: ReportExport) -> JobInfo {
    export_within(t, s, req, EXPORT_WAIT)
}

/// Attente de la fin d'un export ordinaire.
const EXPORT_WAIT: Duration = Duration::from_secs(4 * WAIT.as_secs());

/// Attente de la fin de l'export de 5 M de messages (`export_memory_is_bounded`) : ~55 s en
/// build de développement seul, ~110 à 120 s dans la build instrumentée de la couverture
/// (`cargo xtask ci`) chargée par les autres tests ; large marge pour ne pas dépendre de ce
/// ralentissement (le test mesure la mémoire, pas la durée).
const MILLIONS_EXPORT_WAIT: Duration = Duration::from_secs(16 * WAIT.as_secs());

/// Lance l'export `req` et attend sa fin au plus `wait`.
fn export_within(t: &TestEngine, s: SessionId, req: ReportExport, wait: Duration) -> JobInfo {
    let a = t.export_report(s, req).expect("export");
    assert_eq!(a.session, s);
    let end = wait_job(&t.rx, a.value.job, wait);
    assert_eq!(end.kind, JobKind::Export);
    end
}

/// Lecteur CSV de test (RFC 4180, fin de ligne `\n`) : lignes de champs.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
        } else {
            match c {
                '"' => quoted = true,
                ',' => row.push(std::mem::take(&mut field)),
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                _ => field.push(c),
            }
        }
    }
    assert!(
        !quoted && field.is_empty() && row.is_empty(),
        "CSV non terminé"
    );
    rows
}

/// `.part` laissés dans `dir`.
fn parts(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| Path::new(n).extension().is_some_and(|e| e == "part"))
        .collect()
}

/// Moteur factice dont la base n'a ni sourdine (`report.mute_after = 0`) ni index de recherche
/// (écriture plus rapide), analyses à la demande ; session indexée.
fn synthetic_engine() -> (TestEngine, SessionId) {
    synthetic_engine_with(None)
}

/// [`synthetic_engine`] avec le crochet des exports `hook`.
fn synthetic_engine_with(hook: Option<ExportHook>) -> (TestEngine, SessionId) {
    let src = FakeSource::closed_gops(1, 5, 0);
    let t = engine_with_fake_hooks(
        &src,
        true,
        TestHooks {
            store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| {
                o.renderer = None;
            })),
            export_point: hook,
            ..TestHooks::default()
        },
    );
    let mut st = t.settings();
    st.report.mute_after = 0;
    st.analysis.launch = LaunchPolicy::OnDemand;
    t.set_settings(st).expect("réglages");
    let path = fake_file(t.files.path(), &src);
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    (t, s)
}

/// Retenue d'un export au point `at` : armée (`arm`), elle tient l'export au `n`-ième passage
/// (le premier pour `Hold::new`) jusqu'à `release`, après avoir signalé `reached` ; désarmée, elle laisse tout passer.
struct Hold {
    armed: Arc<AtomicBool>,
    /// Passages par le point depuis le dernier `arm`.
    seen: Arc<AtomicUsize>,
    reached: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}

impl Hold {
    fn new(at: ExportPoint) -> (Hold, ExportHook) {
        Hold::nth(at, 1)
    }

    /// Tient l'export au `n`-ième passage par `at` après `arm`.
    fn nth(at: ExportPoint, n: usize) -> (Hold, ExportHook) {
        let armed = Arc::new(AtomicBool::new(false));
        let (reached_tx, reached) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let flag = Arc::clone(&armed);
        let seen = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&seen);
        let hook: ExportHook = Arc::new(move |point| {
            if point != at || !flag.load(Ordering::SeqCst) {
                return;
            }
            if counted.fetch_add(1, Ordering::SeqCst) + 1 == n && flag.swap(false, Ordering::SeqCst)
            {
                let _ = reached_tx.send(());
                let _ = release_rx.lock().unwrap().recv_timeout(WAIT);
            }
        });
        (
            Hold {
                armed,
                seen,
                reached,
                release,
            },
            hook,
        )
    }

    fn arm(&self) {
        self.seen.store(0, Ordering::SeqCst);
        self.armed.store(true, Ordering::SeqCst);
    }

    /// Attend que l'export soit tenu.
    fn wait(&self) {
        self.reached.recv_timeout(WAIT).expect("export jamais tenu");
    }

    fn release(&self) {
        self.release.send(()).unwrap();
    }
}

/// Écrit `n` messages synthétiques dans la base de la session (`test_media`), puis les valide.
fn synthesize(t: &TestEngine, s: SessionId, n: u64) {
    let media = t.test_media(s).expect("média");
    let store = media.store();
    let mut sink = store.message_sink();
    for i in 0..n {
        let severity = [
            CoreSeverity::Error,
            CoreSeverity::Warning,
            CoreSeverity::Info,
        ][usize::try_from(i % 3).unwrap()];
        sink.push(
            Message::new(&SYNTH, severity, Family::Transport, "synth")
                .param("n", Param::UInt(i))
                .pid(0x1FF0),
        );
    }
    sink.flush().expect("puits");
    store.flush().expect("validation");
}

/// Attend un `Event::Job` de `job` en cours, avec une progression non nulle.
fn wait_running(t: &TestEngine, job: ma_engine::api::JobId) {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = t.rx.recv_timeout(left).expect("export jamais en cours");
        if let Event::Job { job: info } = e
            && info.job == job
        {
            assert!(
                matches!(info.state, JobState::Pending | JobState::Running),
                "{info:?}"
            );
            if info.state == JobState::Running && info.progress.is_some_and(|p| p > 0.0) {
                return;
            }
        }
    }
}

// ------------------------------------------------------------------------------ tests

#[test]
#[ma_trace::covers("RPT.EXPORT.01")]
fn csv_has_one_line_per_filtered_message_in_any_language() {
    let (t, s) = tr_cc();
    let filter = ReportFilter {
        severities: vec![Severity::Error],
        ..ReportFilter::default()
    };
    let errors = counts(&t, s, filter.clone()).errors;
    assert!(errors > 0, "tr_cc sans erreur");
    let mut files = Vec::new();
    for lang in [Locale::Fr, Locale::En] {
        let path = t.files.path().join(format!("rapport-{lang:?}.csv"));
        let end = export(
            &t,
            s,
            request(&path, ExportFormat::Csv, filter.clone(), Some(lang)),
        );
        assert_eq!(end.state, JobState::Done, "{end:?}");
        files.push(std::fs::read(&path).unwrap());
    }
    assert_eq!(files[0], files[1], "CSV différent selon la langue");
    let text = String::from_utf8(files.remove(0)).expect("UTF-8");
    assert!(!text.starts_with('\u{feff}'), "BOM");
    assert!(!text.contains('\r'));
    let rows = parse_csv(&text);
    assert_eq!(rows[0].join(","), CSV_HEADER);
    let header: Vec<&str> = CSV_HEADER.split(',').collect();
    let data = &rows[1..];
    assert_eq!(data.len() as u64, errors);
    let arrival = header.iter().position(|h| *h == "arrival_s").unwrap();
    let mut with_arrival = 0;
    for r in data {
        assert_eq!(r.len(), header.len(), "{r:?}");
        assert_eq!(r[2], "error", "{r:?}");
        // 1.4 ne dépend pas de l'heure d'arrivée : `arrival_source` (dernière colonne) vide.
        assert_eq!(r.last().map(String::as_str), Some(""), "{r:?}");
        let a = &r[arrival];
        if !a.is_empty() {
            with_arrival += 1;
            assert!(a.contains('.') && !a.contains(','), "{a}");
            assert_eq!(a.split('.').nth(1).unwrap().len(), 9, "{a}");
        }
    }
    assert!(with_arrival > 0, "aucun instant d'arrivée exporté");
}

#[test]
#[ma_trace::covers("RPT.EXPORT.01")]
fn text_export_follows_the_language() {
    let (t, s) = tr_cc();
    let mut texts = Vec::new();
    for lang in [Locale::Fr, Locale::En] {
        let path = t.files.path().join(format!("rapport-{lang:?}.txt"));
        let end = export(
            &t,
            s,
            request(
                &path,
                ExportFormat::Text,
                ReportFilter::default(),
                Some(lang),
            ),
        );
        assert_eq!(end.state, JobState::Done, "{end:?}");
        texts.push(std::fs::read_to_string(&path).unwrap());
    }
    let (fr, en) = (&texts[0], &texts[1]);
    assert!(
        fr.contains("Rupture du compteur de continuité sur le PID\u{a0}257\u{a0}: attendu"),
        "{fr}"
    );
    assert!(
        fr.contains("\tTransport\t") && fr.contains("Erreur\t"),
        "{fr}"
    );
    assert!(
        en.contains("Continuity counter break on PID 257: expected"),
        "{en}"
    );
    assert!(!en.contains("Rupture du compteur"), "{en}");
    for text in [fr, en] {
        let date = text.lines().nth(1).expect("2e ligne");
        let stamp = date.rsplit(' ').next().unwrap();
        let b = stamp.as_bytes();
        let digits = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
        assert!(
            b.len() == 20
                && digits.iter().all(|&i| b[i].is_ascii_digit())
                && b[4] == b'-'
                && b[7] == b'-'
                && b[10] == b'T'
                && b[13] == b':'
                && b[16] == b':'
                && b[19] == b'Z',
            "date : {date}"
        );
        // TS : 5e ligne de l'en-tête, l'origine de l'heure d'arrivée (RPT.ARRIVAL.01).
        let arrival = text.lines().nth(4).expect("5e ligne");
        assert!(
            arrival == "Heure d'arrivée\u{a0}: estimée d'après les PCR"
                || arrival == "Arrival time: estimated from the PCRs",
            "{arrival}"
        );
        // Contrôle de conformité pas fini : dit avant la ligne vide.
        let check = text.lines().nth(5).expect("6e ligne");
        let said = [
            "Contrôle de conformité vidéo\u{a0}: ",
            "Video conformance check: ",
        ];
        let mut after = 5 + usize::from(said.iter().any(|x| check.starts_with(x)));
        // La passe des buffers aussi, qui attend l'onglet Timing ; l'analyse de timing peut courir encore.
        let passes = [
            "Analyse de timing\u{a0}: ",
            "Timing analysis: ",
            "Contrôle des buffers\u{a0}: pas fait",
            "Buffer check: not run",
            "Jugé en partie\u{a0}: ",
            "Judged in part: ",
        ];
        let begins = |n| {
            let l: &str = text.lines().nth(n).unwrap_or_default();
            passes.iter().any(|x| l.starts_with(x))
        };
        assert!(begins(after), "{text}");
        while begins(after) {
            after += 1;
        }
        assert_eq!(
            text.lines().nth(after),
            Some(""),
            "ligne vide après l'en-tête"
        );
    }
    // Sans langue : celle des réglages.
    let mut st = t.settings();
    st.ui.language = ma_engine::api::Language::En;
    t.set_settings(st).expect("réglages");
    let path = t.files.path().join("rapport-reglages.txt");
    let end = export(
        &t,
        s,
        request(&path, ExportFormat::Text, ReportFilter::default(), None),
    );
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("Continuity counter break on PID 257"),
        "{text}"
    );
}

#[test]
fn csv_escapes_special_characters() {
    const SPECIAL: MsgDef = MsgDef {
        id: "test-special",
        params: &["v", "w"],
    };
    let (t, s) = synthetic_engine();
    let media = t.test_media(s).expect("média");
    let mut sink = media.store().message_sink();
    sink.push(
        Message::new(&SPECIAL, CoreSeverity::Warning, Family::File, "a,b")
            .param("v", Param::Text("a,\"b\"\nc".to_owned()))
            .param("w", Param::Text("a;b=c%".to_owned())),
    );
    sink.flush().unwrap();
    media.store().flush().unwrap();
    let path = t.files.path().join("special.csv");
    let filter = ReportFilter {
        ids: vec!["test-special".to_owned()],
        ..ReportFilter::default()
    };
    let end = export(&t, s, request(&path, ExportFormat::Csv, filter, None));
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.contains(",\"v=a,\"\"b\"\"\nc;w=a%3Bb%3Dc%25\",\n"),
        "{text}"
    );
    assert!(text.contains(",\"a,b\","), "{text}");
    let rows = parse_csv(&text);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1][4], "a,b");
    // `params`, puis `arrival_source` (dernière colonne, vide : message sans heure d'arrivée).
    let params = &rows[1][rows[1].len() - 2];
    assert_eq!(rows[1].last().map(String::as_str), Some(""));
    assert_eq!(params, "v=a,\"b\"\nc;w=a%3Bb%3Dc%25");
    // Relu comme un lecteur : `;`, premier `=`, valeur décodée ⇒ deux paramètres.
    let decoded: Vec<(&str, String)> = params
        .split(';')
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            let v = v
                .replace("%3B", ";")
                .replace("%3D", "=")
                .replace("%25", "%");
            (k, v)
        })
        .collect();
    assert_eq!(
        decoded,
        [("v", "a,\"b\"\nc".to_owned()), ("w", "a;b=c%".to_owned())]
    );
    assert_eq!(rows[1].len(), CSV_HEADER.split(',').count());
}

#[test]
fn relative_path_is_refused() {
    let (t, s) = synthetic_engine();
    let r = t.export_report(
        s,
        ReportExport {
            path: "rapport.csv".to_owned(),
            format: ExportFormat::Csv,
            filter: ReportFilter::default(),
            lang: None,
        },
    );
    assert_eq!(
        r,
        Err(ApiError::InvalidRequest {
            field: RequestField::Path
        })
    );
    assert!(
        t.jobs(s)
            .unwrap()
            .value
            .jobs
            .iter()
            .all(|j| j.kind != JobKind::Export)
    );
    assert_eq!(
        t.export_report(
            SessionId(99),
            request(
                Path::new("/tmp/x.csv"),
                ExportFormat::Csv,
                ReportFilter::default(),
                None
            )
        ),
        Err(ApiError::SessionClosed {
            session: SessionId(99)
        })
    );
}

/// Le contenu ouvert n'est remplacé par aucun export, ici par un lien dur : rapport, vue, onglet Timing.
#[test]
fn no_export_replaces_the_open_file() {
    let t = common::engine_with_ffmpeg();
    let ts = std::fs::read(ma_testkit::corpus_file("h264_720p_closed")).unwrap();
    let file = t.files.path().join("ouvert.ts");
    std::fs::write(&file, &ts).unwrap();
    let hard = t.files.path().join("dur.csv");
    std::fs::hard_link(&file, &hard).unwrap();
    let s = t.open(&file, None);
    common::wait_index(&t, &t.rx);
    let timing = ExportedView::Timing {
        video: 0x100,
        audio: None,
        from: None,
        to: None,
    };
    for format in [ExportFormat::Csv, ExportFormat::Text] {
        let report = request(&hard, format, ReportFilter::default(), None);
        let view = |v| view_request(&hard, format, v, None);
        for end in [
            export(&t, s, report),
            export_view(&t, s, view(ExportedView::Structure)),
            export_view(&t, s, view(timing.clone())),
        ] {
            assert_eq!(end.state, JobState::Failed, "{end:?}");
            let refused = ApiError::Io {
                kind: IoKind::OpenedMedia,
                net: None,
            };
            assert_eq!(end.error, Some(refused));
            let kept = std::fs::read(&hard).unwrap() == ts;
            assert!(kept, "{end:?}");
        }
    }
}

/// Rapport exporté sur `path`, et ce qu'il doit donner : un refus, `path` intact.
fn assert_refused(t: &TestEngine, s: SessionId, path: &Path) {
    let what = path.display();
    let before = std::fs::read(path).unwrap();
    let end = export(
        t,
        s,
        request(path, ExportFormat::Csv, ReportFilter::default(), None),
    );
    let refused = ApiError::Io {
        kind: IoKind::OpenedMedia,
        net: None,
    };
    assert_eq!(end.error, Some(refused), "{what} : {end:?}");
    assert!(std::fs::read(path).unwrap() == before, "{what}");
    let dir = std::fs::read_dir(path.parent().unwrap()).unwrap();
    let parts = dir.filter(|e| {
        let name = e.as_ref().unwrap().file_name();
        Path::new(&name).extension().is_some_and(|x| x == "part")
    });
    assert_eq!(parts.count(), 0, "{what}");
}

/// Fichier renommé depuis l'ouverture : il reste le contenu ouvert, sous son nouveau nom.
#[ma_trace::covers("DIAG.EXPORT.01")]
#[test]
fn no_export_replaces_the_open_file_once_renamed() {
    let t = engine_with_ffmpeg();
    let file = t.files.path().join("ouvert.ts");
    std::fs::copy(corpus_file("h264_720p_closed"), &file).unwrap();
    let s = t.open(&file, None);
    wait_index(&t, &t.rx);
    let moved = t.files.path().join("deplace.ts");
    std::fs::rename(&file, &moved).unwrap();
    assert_refused(&t, s, &moved);
    // L'ancien nom ne désigne plus le contenu ouvert.
    let old = request(&file, ExportFormat::Csv, ReportFilter::default(), None);
    assert_eq!(export(&t, s, old).state, JobState::Done);
}

/// Le contenu ouvert vient à la destination pendant l'écriture : vu juste avant le renommage.
#[ma_trace::covers("DIAG.EXPORT.01")]
#[test]
fn the_destination_is_checked_again_before_it_is_replaced() {
    let paths: Arc<Mutex<Option<(PathBuf, PathBuf)>>> = Arc::default();
    let moving = Arc::clone(&paths);
    let hook: ExportHook = Arc::new(move |point| {
        if point == ExportPoint::PageWritten
            && let Some((from, to)) = moving.lock().unwrap().take()
        {
            std::fs::rename(from, to).unwrap();
        }
    });
    let (t, s) = synthetic_engine_with(Some(hook));
    synthesize(&t, s, 10);
    let file = PathBuf::from(t.session().file.expect("fichier").path);
    let kept = std::fs::read(&file).unwrap();
    let dest = t.files.path().join("rapport.csv");
    *paths.lock().unwrap() = Some((file, dest.clone()));
    let end = export(
        &t,
        s,
        request(&dest, ExportFormat::Csv, ReportFilter::default(), None),
    );
    let refused = ApiError::Io {
        kind: IoKind::OpenedMedia,
        net: None,
    };
    assert_eq!(end.error, Some(refused), "{end:?}");
    let intact = std::fs::read(&dest).unwrap() == kept;
    assert!(intact);
}

/// Manifeste local : ses playlists, segments et inits, de toutes ses variantes, sont le contenu ouvert.
#[ma_trace::covers("DIAG.EXPORT.01")]
#[test]
fn no_export_replaces_a_file_of_the_open_manifest() {
    let t = engine_with_ffmpeg();
    let mut spec = HlsSpec::fmp4("hls_cmaf", 2, 3);
    spec.audio_rendition = None;
    spec.variants[1].key = Some(HlsKeySpec {
        method: "AES-128".into(),
        keyformat: None,
    });
    let fx = HlsFixture::build(&spec);
    std::fs::write(fx.dir().join("key.bin"), [0x5A; 16]).unwrap();
    let s = t.open(&fx.dir().join(fx.master()), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    for name in [
        fx.master().to_owned(),
        fx.media(0),
        fx.media(1),
        fx.segment(0, 2),
        fx.segment(1, 0),
        fx.init(1, 0),
        "key.bin".to_owned(),
    ] {
        assert_refused(&t, s, &fx.dir().join(name));
    }
    let free = fx.dir().join("rapport.csv");
    std::fs::write(&free, "ancien").unwrap();
    let end = export(
        &t,
        s,
        request(&free, ExportFormat::Csv, ReportFilter::default(), None),
    );
    assert_eq!(end.state, JobState::Done, "{end:?}");

    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let s = t.open(&fx.mpd, None);
    while wait_state(&t.rx, SessionState::Ready, WAIT).expect("prête") != s {}
    let mut files = Vec::new();
    files_in(fx.dir.path(), &mut files);
    assert!(files.len() > 4, "{files:?}");
    for path in files {
        assert_refused(&t, s, &path);
    }
}

/// Fragment seul rouvert avec l'init désigné : l'un et l'autre sont le contenu ouvert, sans manifeste.
#[ma_trace::covers("DIAG.EXPORT.01", "MP4.FRAG.01")]
#[test]
fn no_export_replaces_the_chosen_init() {
    let t = engine_with_ffmpeg();
    let [frag, init] = ["seul.m4s", "init.mp4"].map(|n| t.files.path().join(n));
    std::fs::copy(corpus_file("frag_lone"), &frag).unwrap();
    std::fs::copy(corpus_annex("frag_lone", "frag_lone_init.mp4"), &init).unwrap();
    let s = t.open(&frag, None);
    wait_index(&t, &t.rx);
    let s = t.set_init_segment(s, init.to_str().unwrap()).expect("init");
    while wait_state(&t.rx, SessionState::Ready, WAIT).expect("prête") != s {}
    wait_index(&t, &t.rx);
    for path in [&init, &frag] {
        assert_refused(&t, s, path);
    }
}

fn files_in(dir: &Path, files: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            files_in(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// Review Focus 3 : un export en échec ou annulé ne laisse rien au chemin demandé ; réussi, il
/// le remplace en entier.
#[test]
fn failed_or_cancelled_export_leaves_the_path_untouched() {
    let (hold, hook) = Hold::new(ExportPoint::PageWritten);
    let (t, s) = synthetic_engine_with(Some(hook));
    synthesize(&t, s, 10_000);
    let dir = t.files.path().join("sortie");
    std::fs::create_dir(&dir).unwrap();
    // Dossier absent.
    let missing = t.files.path().join("absent").join("rapport.csv");
    let end = export(
        &t,
        s,
        request(&missing, ExportFormat::Csv, ReportFilter::default(), None),
    );
    assert_eq!(end.state, JobState::Failed, "{end:?}");
    assert_eq!(
        end.error,
        Some(ApiError::Io {
            kind: IoKind::NotFound,
            net: None
        })
    );
    assert!(!t.files.path().join("absent").exists());
    // Destination qui est un dossier : refusée, le dossier reste tel quel.
    let end = export(
        &t,
        s,
        request(&dir, ExportFormat::Csv, ReportFilter::default(), None),
    );
    assert_eq!(end.state, JobState::Failed, "{end:?}");
    assert_eq!(
        end.error,
        Some(ApiError::Io {
            kind: IoKind::IsDirectory,
            net: None
        })
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    // Dossier en lecture seule.
    let locked = t.files.path().join("verrou");
    std::fs::create_dir(&locked).unwrap();
    let mut perm = std::fs::metadata(&locked).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o555);
    std::fs::set_permissions(&locked, perm.clone()).unwrap();
    if std::fs::write(locked.join("essai"), "").is_ok() {
        eprintln!("droits ignorés (super-utilisateur) : cas « lecture seule » non vérifié");
    } else {
        let end = export(
            &t,
            s,
            request(
                &locked.join("rapport.csv"),
                ExportFormat::Csv,
                ReportFilter::default(),
                None,
            ),
        );
        assert_eq!(end.state, JobState::Failed, "{end:?}");
        assert_eq!(
            end.error,
            Some(ApiError::Io {
                kind: IoKind::AccessDenied,
                net: None
            })
        );
        assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
    }
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
    std::fs::set_permissions(&locked, perm).unwrap();
    // Chemin occupé, export annulé à mi-course : tenu après sa première page, annulé, relâché.
    let path = dir.join("rapport.csv");
    std::fs::write(&path, "ancien").unwrap();
    hold.arm();
    let job = t
        .export_report(
            s,
            request(&path, ExportFormat::Csv, ReportFilter::default(), None),
        )
        .expect("export")
        .value
        .job;
    hold.wait();
    assert_eq!(parts(&dir).len(), 1, "temporaire en cours d'écriture");
    t.cancel_job(s, job).expect("annulation");
    hold.release();
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ancien");
    assert_eq!(parts(&dir), Vec::<String>::new());
    // Export réussi sur le chemin occupé : remplacé en entier.
    let end = export(
        &t,
        s,
        request(&path, ExportFormat::Csv, ReportFilter::default(), None),
    );
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(CSV_HEADER), "{}", &text[..64]);
    assert_eq!(text.lines().count(), 10_001);
    assert_eq!(parts(&dir), Vec::<String>::new());
}

#[test]
fn export_is_cancellable_under_500ms() {
    let (t, s) = synthetic_engine();
    synthesize(&t, s, 600_000);
    let path = t.files.path().join("annule.csv");
    let job = t
        .export_report(
            s,
            request(
                &path,
                ExportFormat::Text,
                ReportFilter::default(),
                Some(Locale::Fr),
            ),
        )
        .expect("export")
        .value
        .job;
    wait_running(&t, job);
    let asked = Instant::now();
    t.cancel_job(s, job).expect("annulation");
    let end = wait_job(&t.rx, job, WAIT);
    let took = asked.elapsed();
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    eprintln!("annulation de l'export : {took:?}");
    assert!(took < Duration::from_millis(500), "annulation en {took:?}");
    assert!(!path.exists());
    assert_eq!(parts(t.files.path()), Vec::<String>::new());
}

#[test]
fn export_memory_is_bounded() {
    const MESSAGES: u64 = 5_000_000;
    let (t, s) = synthetic_engine();
    let filled = Instant::now();
    synthesize(&t, s, MESSAGES);
    eprintln!("écriture de {MESSAGES} messages : {:?}", filled.elapsed());
    // Le pic de mémoire résidente est remis au niveau courant : seul l'export le relève.
    ma_testkit::reset_vm_hwm();
    let before = ma_testkit::vm_hwm();
    let path: PathBuf = t.files.path().join("cinq-millions.csv");
    let started = Instant::now();
    let end = export_within(
        &t,
        s,
        request(&path, ExportFormat::Csv, ReportFilter::default(), None),
        MILLIONS_EXPORT_WAIT,
    );
    let took = started.elapsed();
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let grown = ma_testkit::vm_hwm().saturating_sub(before);
    eprintln!(
        "export CSV de {MESSAGES} messages : {took:?}, VmHWM +{} Mio ({} → {} Mio)",
        grown >> 20,
        before >> 20,
        (before + grown) >> 20
    );
    assert!(grown < 64 << 20, "VmHWM +{} Mio", grown >> 20);
    let lines =
        std::io::BufRead::lines(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
            .count();
    assert_eq!(lines as u64, MESSAGES + 1);
}

/// Progression vue de bout en bout, par les événements : elle croît, passe par des valeurs
/// intermédiaires, et la tâche finie est à 1 (portée par l'ordonnanceur). Le dernier
/// `Event::Job` en cours peut précéder la fin de plus d'une page (au plus 10 rendus par seconde
/// et par tâche, la fin remplace une progression en attente, `events.rs`) : l'avancement rendu
/// par l'export lui-même (dernière page à 1, puis `Finishing`) est vérifié dans la crate
/// (`export::tests::pages_report_monotonic_progress_ending_at_one_before_finishing`).
#[test]
fn export_progress_reaches_one() {
    let (t, s) = synthetic_engine();
    synthesize(&t, s, 100_000);
    let path = t.files.path().join("progression.csv");
    let job = t
        .export_report(
            s,
            request(&path, ExportFormat::Csv, ReportFilter::default(), None),
        )
        .expect("export")
        .value
        .job;
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    let end = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = t.rx.recv_timeout(left).expect("export jamais fini");
        if let Event::Job { job: info } = e
            && info.job == job
        {
            if info.state == JobState::Running {
                seen.push(info.progress.expect("tâche mesurée"));
            } else if info.state != JobState::Pending {
                break info;
            }
        }
    };
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert!(end.progress.is_some_and(|p| p >= 0.99), "{end:?}");
    assert!(seen.is_sorted(), "{seen:?}");
    assert!(seen.iter().all(|p| (0.0..=1.0).contains(p)), "{seen:?}");
    assert!(
        seen.iter().any(|p| *p > 0.0 && *p < 1.0),
        "aucune progression intermédiaire : {seen:?}"
    );
    let a = t.job_result(s, job).expect("résultat");
    assert_eq!(a.value, JobResult::Unit);
}

/// L'export ne lit jamais la voie des requêtes de l'écran : pages, compteurs et images des
/// messages (`frame_at` des messages situés par leur position) passent par la voie des
/// analyses.
#[test]
fn export_never_reads_the_query_lane() {
    let (t, s) = tr_cc();
    let media = t.test_media(s).expect("média");
    let store = Arc::clone(media.store());
    for format in [ExportFormat::Csv, ExportFormat::Text] {
        let path = t.files.path().join(format!("voie-{format:?}"));
        let query = store.lane_reads(ma_store::ReadLane::Query);
        let analysis = store.lane_reads(ma_store::ReadLane::Analysis);
        let end = export(
            &t,
            s,
            request(&path, format, ReportFilter::default(), Some(Locale::Fr)),
        );
        assert_eq!(end.state, JobState::Done, "{end:?}");
        assert_eq!(
            store.lane_reads(ma_store::ReadLane::Query),
            query,
            "{format:?} : lecture sur la voie des requêtes"
        );
        assert!(store.lane_reads(ma_store::ReadLane::Analysis) > analysis);
    }
}

/// L'annulation est consultée juste après le comptage : un export filtré annulé pendant qu'il
/// compte finit `Cancelled` sans rien créer.
#[test]
fn filtered_export_cancelled_after_the_count_creates_nothing() {
    let (hold, hook) = Hold::new(ExportPoint::Counted);
    let (t, s) = synthetic_engine_with(Some(hook));
    synthesize(&t, s, 3_000);
    let filter = ReportFilter {
        severities: vec![Severity::Warning],
        ..ReportFilter::default()
    };
    let path = t.files.path().join("filtre.csv");
    hold.arm();
    let job = t
        .export_report(s, request(&path, ExportFormat::Csv, filter.clone(), None))
        .expect("export")
        .value
        .job;
    hold.wait();
    t.cancel_job(s, job).expect("annulation");
    hold.release();
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert!(!path.exists());
    assert_eq!(parts(t.files.path()), Vec::<String>::new());
    // Annulé après le comptage, l'export ne va pas jusqu'à créer le fichier : vers un dossier
    // absent, il finit `Cancelled`, pas `Failed(NotFound)`.
    let missing = t.files.path().join("absent").join("filtre.csv");
    hold.arm();
    let job = t
        .export_report(
            s,
            request(&missing, ExportFormat::Csv, filter.clone(), None),
        )
        .expect("export")
        .value
        .job;
    hold.wait();
    t.cancel_job(s, job).expect("annulation");
    hold.release();
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    // Sans annulation, le même export filtré : un message sur trois.
    let end = export(&t, s, request(&path, ExportFormat::Csv, filter, None));
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let rows = parse_csv(&std::fs::read_to_string(&path).unwrap());
    assert_eq!(rows.len(), 1 + 1_000);
    assert!(rows[1..].iter().all(|r| r[2] == "warning"));
}

// ------------------------------------------------------------------------------ vues

/// En-têtes fixes du CSV de chaque vue.
const STRUCTURE_HEADER: &str = "depth,id,kind,pid,program,stream_type,codec,state,errors,warnings";
const SYNTAX_HEADER: &str =
    "tree,unit,depth,name,idx,bit_offset,bit_len,value,interp,fault_id,fault_clause";
const FRAME_DATA_HEADER: &str = "scope,key,value";
const TR_SUMMARY_HEADER: &str = concat!(
    "indicator,pid,program,state,checks,total,",
    "first_packet,first_offset,last_packet,last_offset"
);
const BITRATES_HEADER: &str = "pid,packets,share,mean_bps,min_bps,max_bps";

/// `tr_cc` indexé, TR 101 290 et débits finis.
fn tr_cc_full() -> (TestEngine, SessionId) {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "tr_cc");
    let jobs = t
        .start_analysis(s, vec![AnalysisKind::Tr101290, AnalysisKind::Bitrate])
        .expect("lancement")
        .value
        .jobs;
    for job in jobs {
        assert_eq!(wait_job(&t.rx, job, WAIT * 2).state, JobState::Done);
    }
    (t, s)
}

fn shown(t: &TestEngine) -> u32 {
    t.session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée")
}

/// Valeur d'une réponse, prise par `job_result` si elle est différée.
fn ready<T>(t: &TestEngine, s: SessionId, reply: Reply<T>, take: fn(JobResult) -> Option<T>) -> T {
    match reply {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { job, .. } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Ok(a) => return take(a.value).expect("résultat d'une autre requête"),
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("réponse différée : {e:?}"),
                }
            }
        }
    }
}

fn view_request(
    path: &Path,
    format: ExportFormat,
    view: ExportedView,
    lang: Option<Locale>,
) -> ViewExport {
    ViewExport {
        path: path.to_str().expect("chemin UTF-8").to_owned(),
        format,
        view,
        lang,
    }
}

/// Lance l'export de la vue et attend sa fin ; rend son dernier état.
fn export_view(t: &TestEngine, s: SessionId, req: ViewExport) -> JobInfo {
    let a = t.export_view(s, req).expect("export de la vue");
    assert_eq!(a.session, s);
    let end = wait_job(&t.rx, a.value.job, WAIT * 2);
    assert_eq!(end.kind, JobKind::Export);
    end
}

/// Exporte la vue et rend le fichier produit.
fn view_file(
    t: &TestEngine,
    s: SessionId,
    name: &str,
    format: ExportFormat,
    view: ExportedView,
    lang: Option<Locale>,
) -> String {
    let path = t.files.path().join(name);
    let end = export_view(t, s, view_request(&path, format, view, lang));
    assert_eq!(end.state, JobState::Done, "{name} : {end:?}");
    std::fs::read_to_string(&path).unwrap()
}

/// Les cinq vues de `tr_cc` (arbre syntaxique et données sur l'image 0) et leur en-tête CSV.
fn five_views(video: u32) -> [(ExportedView, &'static str); 5] {
    [
        (ExportedView::Structure, STRUCTURE_HEADER),
        (
            ExportedView::SyntaxTree {
                video,
                decode_idx: 0,
            },
            SYNTAX_HEADER,
        ),
        (
            ExportedView::FrameData {
                video,
                decode_idx: 0,
            },
            FRAME_DATA_HEADER,
        ),
        (
            ExportedView::TrSummary { pids: Vec::new() },
            TR_SUMMARY_HEADER,
        ),
        (ExportedView::Bitrates { window_ms: 1_000 }, BITRATES_HEADER),
    ]
}

/// Colonne `name` de la ligne `row` d'un CSV d'en-tête `rows[0]`.
fn col<'a>(rows: &'a [Vec<String>], row: &'a [String], name: &str) -> &'a str {
    let i = rows[0]
        .iter()
        .position(|h| h == name)
        .unwrap_or_else(|| panic!("colonne {name} absente"));
    &row[i]
}

#[test]
#[ma_trace::covers("RPT.EXPORT.01")]
fn view_exports_are_language_independent_in_csv() {
    let (t, s) = tr_cc_full();
    let video = shown(&t);
    for (i, (view, header)) in five_views(video).into_iter().enumerate() {
        let fr = view_file(
            &t,
            s,
            &format!("vue-{i}-fr.csv"),
            ExportFormat::Csv,
            view.clone(),
            Some(Locale::Fr),
        );
        let en = view_file(
            &t,
            s,
            &format!("vue-{i}-en.csv"),
            ExportFormat::Csv,
            view.clone(),
            Some(Locale::En),
        );
        assert_eq!(fr, en, "{view:?} : CSV différent selon la langue");
        assert!(
            !fr.starts_with('\u{feff}') && !fr.contains('\r'),
            "{view:?}"
        );
        let rows = parse_csv(&fr);
        assert_eq!(rows[0].join(","), header, "{view:?}");
        assert!(rows.len() > 1, "{view:?} : aucune ligne");
        assert!(
            rows.iter().all(|r| r.len() == rows[0].len()),
            "{view:?} : nombre de colonnes"
        );
    }
}

/// Nœuds de l'arbre en préordre : identifiant, profondeur, erreurs, avertissements.
fn walk(n: &StructureNode, depth: usize, out: &mut Vec<(String, usize, u64, u64)>) {
    out.push((n.id.clone(), depth, n.errors, n.warnings));
    for c in &n.children {
        walk(c, depth + 1, out);
    }
}

#[test]
fn structure_export_matches_the_tree() {
    let (t, s) = tr_cc_full();
    let tree = ready(
        &t,
        s,
        t.structure(s).expect("structure"),
        JobResult::into_structure,
    );
    let mut nodes = Vec::new();
    walk(&tree.root, 0, &mut nodes);
    let csv = view_file(
        &t,
        s,
        "structure.csv",
        ExportFormat::Csv,
        ExportedView::Structure,
        None,
    );
    let rows = parse_csv(&csv);
    assert_eq!(rows.len() - 1, nodes.len());
    for (r, (id, depth, errors, warnings)) in rows[1..].iter().zip(&nodes) {
        assert_eq!(col(&rows, r, "id"), id);
        assert_eq!(col(&rows, r, "depth"), depth.to_string(), "{r:?}");
        assert_eq!(col(&rows, r, "errors"), errors.to_string(), "{r:?}");
        assert_eq!(col(&rows, r, "warnings"), warnings.to_string(), "{r:?}");
        assert!(
            ["error", "warning", "ok", "pending"].contains(&col(&rows, r, "state")),
            "{r:?}"
        );
    }
    // Un flux porte son PID, son programme et la nature de son flux.
    let video = rows[1..]
        .iter()
        .find(|r| col(&rows, r, "kind") == "video")
        .expect("flux vidéo");
    assert_eq!(
        col(&rows, video, "id"),
        format!("pid:{}", col(&rows, video, "pid"))
    );
    assert!(!col(&rows, video, "program").is_empty(), "{video:?}");
    assert_eq!(col(&rows, video, "codec"), "h264", "{video:?}");
    // Un programme porte son numéro et le PID de sa PMT.
    let program = rows[1..]
        .iter()
        .find(|r| col(&rows, r, "kind") == "program")
        .expect("programme");
    let pmt_pid = tree_pmt_pid(&tree.root).expect("PMT de l'arbre");
    assert_eq!(
        col(&rows, program, "pid"),
        pmt_pid.to_string(),
        "{program:?}"
    );
    assert!(!col(&rows, program, "program").is_empty(), "{program:?}");
}

/// PID de la PMT du 1er programme de l'arbre.
fn tree_pmt_pid(n: &StructureNode) -> Option<u16> {
    if let ma_engine::api::NodeKind::Program { pmt_pid, .. } = n.kind {
        return Some(pmt_pid);
    }
    n.children.iter().find_map(tree_pmt_pid)
}

#[test]
fn syntax_export_lists_every_node_with_its_fault() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "syn_sps_reserved");
    let video = shown(&t);
    let frame = ready(
        &t,
        s,
        t.syntax_frame(s, video, 0).expect("syntaxe"),
        JobResult::into_syntax_frame,
    );
    let nodes: usize = frame
        .active
        .iter()
        .flat_map(|a| a.trees.iter().map(|u| u.tree.nodes.len()))
        .chain(frame.units.iter().map(|u| u.tree.nodes.len()))
        .sum();
    let csv = view_file(
        &t,
        s,
        "syntaxe.csv",
        ExportFormat::Csv,
        ExportedView::SyntaxTree {
            video,
            decode_idx: 0,
        },
        None,
    );
    let rows = parse_csv(&csv);
    assert_eq!(rows.len() - 1, nodes);
    let leaf = rows[1..]
        .iter()
        .find(|r| {
            col(&rows, r, "name") == "reserved_zero_2bits" && !col(&rows, r, "fault_id").is_empty()
        })
        .expect("ligne de reserved_zero_2bits fautive");
    assert_eq!(col(&rows, leaf, "fault_id"), "syn-h264-sps-reserved-zero");
    assert_eq!(col(&rows, leaf, "fault_clause"), "H.264 §7.4.2.1.1");
    assert_eq!(col(&rows, leaf, "tree"), "active");
    assert_eq!(col(&rows, leaf, "value"), "3");
    // Ligne par ligne, dans l'ordre de `syntax_frame` (jeux actifs, puis unités de l'image) :
    // arbre, rang, nom, et profondeur exacte = nombre de nœuds dont le sous-arbre (`children`)
    // contient le nœud.
    let trees = frame
        .active
        .iter()
        .flat_map(|a| a.trees.iter().map(|u| &u.tree))
        .enumerate()
        .map(|(k, t)| ("active", k, t))
        .chain(
            frame
                .units
                .iter()
                .enumerate()
                .map(|(k, u)| ("picture", k, &u.tree)),
        );
    let mut expected = Vec::new();
    for (tree, unit, t) in trees {
        for (j, n) in t.nodes.iter().enumerate() {
            let j = u32::try_from(j).unwrap();
            let depth = t
                .nodes
                .iter()
                .filter(|p| p.children.0 <= j && j < p.children.1)
                .count();
            expected.push((
                tree.to_owned(),
                unit.to_string(),
                n.name.clone(),
                depth.to_string(),
            ));
        }
    }
    let got: Vec<_> = rows[1..]
        .iter()
        .map(|r| {
            (
                col(&rows, r, "tree").to_owned(),
                col(&rows, r, "unit").to_owned(),
                col(&rows, r, "name").to_owned(),
                col(&rows, r, "depth").to_owned(),
            )
        })
        .collect();
    assert_eq!(got, expected);
    assert!(got.iter().any(|r| r.3 != "0"));
    assert!(got.iter().any(|r| r.0 == "picture"));
}

#[test]
fn tr_summary_export_matches_the_dashboard() {
    let (t, s) = tr_cc_full();
    let dash = ready(
        &t,
        s,
        t.tr_dashboard(s, Vec::new()).expect("tableau de bord"),
        JobResult::into_tr_dashboard,
    );
    let cc: Vec<_> = dash
        .summary
        .iter()
        .filter(|r| r.indicator == TrIndicatorCode::Continuity)
        .collect();
    assert!(!cc.is_empty(), "tr_cc sans résumé 1.4");
    let csv = view_file(
        &t,
        s,
        "tr.csv",
        ExportFormat::Csv,
        ExportedView::TrSummary { pids: Vec::new() },
        None,
    );
    let rows = parse_csv(&csv);
    for summary in cc {
        let pid = summary.pid.map(|p| p.to_string()).unwrap_or_default();
        let lines: Vec<_> = rows[1..]
            .iter()
            .filter(|r| col(&rows, r, "indicator") == "1.4" && col(&rows, r, "pid") == pid)
            .collect();
        assert!(!lines.is_empty(), "1.4 sur le PID {pid} absent");
        for r in lines {
            assert_eq!(col(&rows, r, "total"), summary.total.to_string(), "{r:?}");
            assert_eq!(
                col(&rows, r, "first_offset"),
                summary.first.offset.to_string()
            );
        }
    }
    // Une ligne par état d'indicateur au moins.
    assert!(rows.len() > dash.states.len());
}

#[test]
fn bitrate_export_uses_a_decimal_point() {
    let (t, s) = tr_cc_full();
    let view = ExportedView::Bitrates { window_ms: 1_000 };
    let csv = view_file(&t, s, "debits.csv", ExportFormat::Csv, view.clone(), None);
    let rows = parse_csv(&csv);
    assert_eq!(col(&rows, &rows[1], "pid"), "", "1re ligne : le multiplex");
    assert!(rows.len() > 2, "aucun PID");
    for r in &rows[2..] {
        let share = col(&rows, r, "share");
        let (int, frac) = share.split_once('.').unwrap_or_else(|| panic!("{share}"));
        assert_eq!(int, "0", "{share}");
        assert!(
            !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()),
            "{share}"
        );
        let mean = col(&rows, r, "mean_bps");
        assert!(mean.contains('.') && !mean.contains(','), "{mean}");
    }
    let fr = view_file(
        &t,
        s,
        "debits-fr.txt",
        ExportFormat::Text,
        view.clone(),
        Some(Locale::Fr),
    );
    let en = view_file(
        &t,
        s,
        "debits-en.txt",
        ExportFormat::Text,
        view,
        Some(Locale::En),
    );
    // En-tête : titre, date, ligne vide, titres ; puis le multiplex et les PID.
    let shares = |text: &str| -> Vec<String> {
        text.lines()
            .skip(5)
            .map(|l| l.split('\t').nth(2).expect("colonne Part").to_owned())
            .collect()
    };
    assert!(
        shares(&fr)
            .iter()
            .all(|v| v.starts_with("0,") && !v.contains('.')),
        "{fr}"
    );
    assert!(
        shares(&en)
            .iter()
            .all(|v| v.starts_with("0.") && !v.contains(',')),
        "{en}"
    );
    assert!(
        fr.lines().nth(4).unwrap().starts_with("Multiplex\t"),
        "{fr}"
    );
}

#[test]
fn view_export_of_an_uncommitted_frame_fails_typed() {
    // L'écrivain ne publie aucune validation pendant le test (attente d'une heure, interrompue
    // par la fermeture de la base) : la dernière entrée publiée n'est jamais validée, quel que
    // soit le temps que prend le test.
    let t = common::engine_with_hooks(TestHooks {
        store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| {
            o.commit_delay = Duration::from_secs(3_600);
        })),
        ..TestHooks::default()
    });
    let s = t.open(&corpus_file("es_h264"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let video = shown(&t);
    let last = t.test_media(s).unwrap().source(video).unwrap().len() - 1;
    for view in [
        ExportedView::SyntaxTree {
            video,
            decode_idx: last,
        },
        ExportedView::FrameData {
            video,
            decode_idx: last,
        },
    ] {
        let path = t.files.path().join("non-valide.csv");
        let end = export_view(
            &t,
            s,
            view_request(&path, ExportFormat::Csv, view.clone(), None),
        );
        assert_eq!(end.state, JobState::Failed, "{view:?} : {end:?}");
        assert_eq!(
            end.error,
            Some(ApiError::NotReady {
                reason: NotReadyReason::NotCommitted
            }),
            "{view:?}"
        );
        assert!(!path.exists());
        assert_eq!(parts(t.files.path()), Vec::<String>::new());
    }
}

#[test]
#[ma_trace::covers("RPT.EXPORT.01")]
fn text_view_export_is_readable_in_both_languages() {
    let (t, s) = tr_cc_full();
    let video = shown(&t);
    for (i, (view, csv_header)) in five_views(video).into_iter().enumerate() {
        let fr = view_file(
            &t,
            s,
            &format!("vue-{i}-fr.txt"),
            ExportFormat::Text,
            view.clone(),
            Some(Locale::Fr),
        );
        let en = view_file(
            &t,
            s,
            &format!("vue-{i}-en.txt"),
            ExportFormat::Text,
            view.clone(),
            Some(Locale::En),
        );
        let csv = view_file(
            &t,
            s,
            &format!("vue-{i}.csv"),
            ExportFormat::Csv,
            view.clone(),
            None,
        );
        for text in [&fr, &en] {
            assert_eq!(text.lines().nth(2), Some(""), "{view:?} : {text}");
            // Une ligne par ligne du CSV (en-tête compris), après le titre, la date et la ligne
            // vide.
            assert_eq!(text.lines().count() - 3, csv.lines().count(), "{view:?}");
        }
        let (h_fr, h_en) = (fr.lines().nth(3).unwrap(), en.lines().nth(3).unwrap());
        assert_ne!(h_fr, h_en, "{view:?} : titres identiques");
        assert_ne!(
            h_fr.replace('\t', ","),
            csv_header,
            "{view:?} : titres non rendus"
        );
        assert!(!h_fr.contains("export-view-") && !h_en.contains("export-view-"));
        assert!(
            !fr.contains("export-view-") && !en.contains("export-view-"),
            "{fr}{en}"
        );
    }
    // Structure : arbre indenté de deux espaces par niveau, valeurs rendues.
    let fr = view_file(
        &t,
        s,
        "structure-fr.txt",
        ExportFormat::Text,
        ExportedView::Structure,
        Some(Locale::Fr),
    );
    let en = view_file(
        &t,
        s,
        "structure-en.txt",
        ExportFormat::Text,
        ExportedView::Structure,
        Some(Locale::En),
    );
    assert!(
        fr.lines()
            .nth(4)
            .unwrap()
            .starts_with("ts\tFlux de transport\t"),
        "{fr}"
    );
    assert!(
        en.lines()
            .nth(4)
            .unwrap()
            .starts_with("ts\tTransport stream\t"),
        "{en}"
    );
    assert!(fr.lines().any(|l| l.starts_with("  pat\tPAT\t")), "{fr}");
    assert!(
        fr.lines()
            .any(|l| l.starts_with("    pid:") && l.contains("\tVidéo\t")),
        "{fr}"
    );
    assert!(
        fr.lines()
            .nth(3)
            .unwrap()
            .starts_with("Identifiant\tNature\tPID\t"),
        "{fr}"
    );
    assert!(
        en.lines()
            .nth(3)
            .unwrap()
            .starts_with("Identifier\tKind\tPID\t"),
        "{en}"
    );
    assert!(fr.starts_with("Structure\u{a0}: "), "{fr}");
    assert!(en.starts_with("Structure: "), "{en}");
}

/// L'export d'une vue ne lit jamais la voie des requêtes de l'écran : base sur la voie des
/// analyses pour les cinq vues.
#[test]
fn view_export_never_reads_the_query_lane() {
    let (t, s) = tr_cc_full();
    let video = shown(&t);
    let media = t.test_media(s).expect("média");
    let store = Arc::clone(media.store());
    for (i, (view, _)) in five_views(video).into_iter().enumerate() {
        for format in [ExportFormat::Csv, ExportFormat::Text] {
            let path = t.files.path().join(format!("voie-{i}-{format:?}"));
            let query = store.lane_reads(ma_store::ReadLane::Query);
            let analysis = store.lane_reads(ma_store::ReadLane::Analysis);
            let end = export_view(
                &t,
                s,
                view_request(&path, format, view.clone(), Some(Locale::Fr)),
            );
            assert_eq!(end.state, JobState::Done, "{end:?}");
            assert_eq!(
                store.lane_reads(ma_store::ReadLane::Query),
                query,
                "{view:?} {format:?} : lecture sur la voie des requêtes"
            );
            assert!(
                store.lane_reads(ma_store::ReadLane::Analysis) > analysis,
                "{view:?} {format:?}"
            );
        }
    }
}

/// Annulation déterministe : tenue après la lecture des données (rien n'est créé) ou après le
/// premier bloc écrit (le chemin occupé reste intact) ; aucun temporaire laissé.
#[test]
fn cancelled_view_export_leaves_the_path_untouched() {
    for at in [ExportPoint::Counted, ExportPoint::PageWritten] {
        let (hold, hook) = Hold::new(at);
        let t = common::engine_with_hooks(TestHooks {
            export_point: Some(hook),
            ..TestHooks::default()
        });
        let s = open_indexed(&t, "syn_sps_reserved");
        let video = shown(&t);
        let path = t.files.path().join("occupe.csv");
        std::fs::write(&path, "ancien").unwrap();
        hold.arm();
        let job = t
            .export_view(
                s,
                view_request(
                    &path,
                    ExportFormat::Text,
                    ExportedView::SyntaxTree {
                        video,
                        decode_idx: 0,
                    },
                    Some(Locale::Fr),
                ),
            )
            .expect("export")
            .value
            .job;
        hold.wait();
        t.cancel_job(s, job).expect("annulation");
        hold.release();
        let end = wait_job(&t.rx, job, WAIT);
        assert_eq!(end.state, JobState::Cancelled, "{at:?} : {end:?}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "ancien", "{at:?}");
        assert_eq!(parts(t.files.path()), Vec::<String>::new(), "{at:?}");
    }
}

/// Export des données d'une image tenu en plein parcours de POC (crochet `Reading`, dans le
/// verrou du parcours de son accès) : une demande `frame_data` de l'écran répond pendant qu'il
/// est tenu (l'export a son propre accès de fond, jamais celui de l'écran).
#[test]
fn screen_frame_data_is_not_blocked_by_a_held_export_walk() {
    let (hold, hook) = Hold::nth(ExportPoint::Reading, 2);
    let t = common::engine_with_hooks(TestHooks {
        export_point: Some(hook),
        ..TestHooks::default()
    });
    let s = open_indexed(&t, "es_h264");
    let video = shown(&t);
    let data = |n| {
        ready(
            &t,
            s,
            t.frame_data(s, video, n).expect("données"),
            JobResult::into_frame_data,
        )
    };
    let expected = data(4);
    hold.arm();
    let path = t.files.path().join("image.csv");
    let job = t
        .export_view(
            s,
            view_request(
                &path,
                ExportFormat::Csv,
                ExportedView::FrameData {
                    video,
                    decode_idx: 6,
                },
                None,
            ),
        )
        .expect("export")
        .value
        .job;
    hold.wait();
    let started = Instant::now();
    assert_eq!(data(4), expected);
    let took = started.elapsed();
    let running = t
        .jobs(s)
        .unwrap()
        .value
        .jobs
        .iter()
        .any(|j| j.job == job && j.state == JobState::Running);
    assert!(running, "export plus tenu quand l'écran a répondu");
    assert!(took < WAIT / 3, "écran retenu {took:?}");
    hold.release();
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Done);
    assert!(path.exists());
}

/// Copie du fichier de corpus `name` ouverte et indexée ; rend la session, la piste montrée et
/// le chemin de la copie.
fn open_copy(t: &TestEngine, name: &str) -> (SessionId, u32, PathBuf) {
    let src = corpus_file(name);
    let path = t
        .files
        .path()
        .join("modifie")
        .with_extension(src.extension().expect("extension du corpus"));
    std::fs::copy(&src, &path).unwrap();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    (s, shown(t), path)
}

/// Date de modification de `path` changée, contenu gardé : ses octets restent lisibles et
/// égaux, seule la vérification de l'identité du fichier (un `stat`) le voit modifié.
fn touch(path: &Path) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
}

/// Exports de l'arbre syntaxique et des données d'image de l'entrée 0 : chacun finit
/// `Failed(Io { Modified })` sans rien créer.
fn assert_view_exports_fail_modified(t: &TestEngine, s: SessionId, video: u32, name: &str) {
    for view in [
        ExportedView::SyntaxTree {
            video,
            decode_idx: 0,
        },
        ExportedView::FrameData {
            video,
            decode_idx: 0,
        },
    ] {
        let out = t.files.path().join("modifie.csv");
        let end = export_view(
            t,
            s,
            view_request(&out, ExportFormat::Csv, view.clone(), None),
        );
        assert_eq!(end.state, JobState::Failed, "{name} {view:?} : {end:?}");
        assert_eq!(
            end.error,
            Some(ApiError::Io {
                kind: IoKind::Modified,
                net: None
            }),
            "{name} {view:?}"
        );
        assert!(!out.exists(), "{name} {view:?}");
    }
}

/// Fichier vu modifié par la navigation (état partagé par les sources du fichier, TS et ES
/// brut) : l'export de l'arbre syntaxique et des données d'image, lus par l'accès de fond, finit
/// `Failed(Io { Modified })` sans rien créer, alors que ses propres lectures réussiraient
/// (contenu inchangé, seule la date a changé).
#[test]
fn view_export_of_a_modified_file_fails_typed() {
    for name in ["ts_ref", "es_h264"] {
        let t = engine_with_ffmpeg();
        let (s, video, path) = open_copy(&t, name);
        touch(&path);
        // La navigation revalide le fichier toutes les `REVALIDATE_EVERY` lectures : la
        // vérification qui suit le changement de date le marque modifié.
        let src = t.test_media(s).unwrap().source(video).unwrap();
        let mut buf = Vec::new();
        let marked = (0..=2 * ma_ts::REVALIDATE_EVERY).any(|_| src.read_au(0, &mut buf).is_err());
        assert!(marked, "{name} : modification jamais constatée");
        assert_view_exports_fail_modified(&t, s, video, name);
    }
}

/// Fichier modifié que rien n'a encore vu (aucune lecture de la navigation depuis) : l'export
/// d'une vue lue dans le fichier revalide son identité au début (un `stat`, sur son fil) et
/// finit `Failed(Io { Modified })`, jamais un export fait d'octets d'un autre fichier.
#[test]
fn view_export_revalidates_the_file_first() {
    for name in ["ts_ref", "es_h264"] {
        let t = engine_with_ffmpeg();
        let (s, video, path) = open_copy(&t, name);
        touch(&path);
        assert_view_exports_fail_modified(&t, s, video, name);
    }
}

/// Refus sur le fil appelant, sans tâche : chemin relatif, piste inconnue, vue de transport sur
/// un ES brut, session inconnue ; dossier absent : tâche `Failed(Io NotFound)`.
#[test]
fn view_export_requests_are_checked() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "es_h264");
    let dir = t.files.path();
    let abs = |n: &str| dir.join(n);
    let req = |p: &Path, view| view_request(p, ExportFormat::Csv, view, None);
    assert_eq!(
        t.export_view(s, req(Path::new("vue.csv"), ExportedView::Structure)),
        Err(ApiError::InvalidRequest {
            field: RequestField::Path
        })
    );
    assert_eq!(
        t.export_view(
            s,
            req(
                &abs("x.csv"),
                ExportedView::SyntaxTree {
                    video: 0xFFFF,
                    decode_idx: 0
                }
            )
        ),
        Err(ApiError::UnknownVideo { video: 0xFFFF })
    );
    for view in [
        ExportedView::TrSummary { pids: Vec::new() },
        ExportedView::Bitrates { window_ms: 1_000 },
    ] {
        assert_eq!(
            t.export_view(s, req(&abs("x.csv"), view)),
            Err(ApiError::Unsupported {
                reason: UnsupportedReason::NoTransport
            })
        );
    }
    assert!(matches!(
        t.export_view(
            SessionId(s.0 + 1),
            req(&abs("x.csv"), ExportedView::Structure)
        ),
        Err(ApiError::SessionClosed { .. })
    ));
    assert!(
        t.jobs(s)
            .unwrap()
            .value
            .jobs
            .iter()
            .all(|j| j.kind != JobKind::Export)
    );
    let missing = dir.join("absent").join("vue.csv");
    let end = export_view(&t, s, req(&missing, ExportedView::Structure));
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(
        end.error,
        Some(ApiError::Io {
            kind: IoKind::NotFound,
            net: None
        })
    );
}

/// ES brut : structure (une racine) ; données d'image dont chaque clé est un chemin de
/// `FrameData`.
#[test]
fn raw_es_view_exports_follow_their_queries() {
    let t = engine_with_ffmpeg();
    let s = open_indexed(&t, "es_h264");
    let video = shown(&t);
    let csv = view_file(
        &t,
        s,
        "es.csv",
        ExportFormat::Csv,
        ExportedView::Structure,
        None,
    );
    let rows = parse_csv(&csv);
    assert_eq!(rows.len(), 2, "{csv}");
    assert_eq!(col(&rows, &rows[1], "kind"), "raw_es");
    let csv = view_file(
        &t,
        s,
        "es-data.csv",
        ExportFormat::Csv,
        ExportedView::FrameData {
            video,
            decode_idx: 0,
        },
        None,
    );
    let rows = parse_csv(&csv);
    let get = |key: &str| {
        rows[1..]
            .iter()
            .find(|r| r[1] == key)
            .map_or_else(|| panic!("clé {key} absente"), |r| r[2].clone())
    };
    assert_eq!(get("entry.decode_idx"), "0");
    assert_eq!(get("sequence.codec"), "h264");
    assert!(get("sequence.width").parse::<u32>().unwrap() > 0);
    // Chaque clé est le chemin d'un champ de `FrameData` (serde) ; un nombre a la même valeur.
    let data = ready(
        &t,
        s,
        t.frame_data(s, video, 0).expect("données"),
        JobResult::into_frame_data,
    );
    let json = serde_json::to_value(&data).unwrap();
    for r in &rows[1..] {
        let pointer = format!("/{}", r[1].replace('.', "/"));
        let v = json
            .pointer(&pointer)
            .unwrap_or_else(|| panic!("clé {} hors de FrameData", r[1]));
        if v.is_number() {
            assert_eq!(v.to_string(), r[2], "{}", r[1]);
        }
    }
}
