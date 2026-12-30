//! Session du moteur : identifiant, états (`Idle`, `Opening`, `NeedsFormat`, `Ready`, `Failed`,
//! `Closed`), ouverture et fermeture qui ne bloquent pas, erreurs du cycle de vie remontées,
//! association d'extension mémorisée.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    FakeIndexing, TestEngine, WAIT, engine_custom, engine_with_fake, engine_with_fake_hooks,
    engine_with_ffmpeg, engine_with_hooks, fake_file, fake_file_with, wait_index, wait_job,
    wait_state,
};
use ma_core::{Family, Message, MessageSink, MsgDef, Severity as CoreSeverity};
use ma_decode::fake::FakeSource;
use ma_engine::api::EngineRequest as _;
use ma_engine::api::{
    AnalysisKind, ApiError, ArrivalSource, CodecName, Event, FormatChoice, FrameRequest, IoKind,
    JobId, JobKind, JobResult, JobState, MAX_PAGE, NavMode, NotReadyReason, OpenRequest, Reply,
    ReportFilter, ReportFrom, RootInfo, SessionId, SessionState, SetSettingsRequest,
    UnsupportedReason,
};
use ma_engine::events::EventReceiver;
use ma_engine::messages::MESSAGES;
use ma_engine::{Engine, MAX_WINDOW, TestHooks};
use ma_io::{IoError, Source};
use ma_open::{FsResolver, Location, Resolver};
use ma_store::{MessageFilter, ReadLane, StoreError, TempWorkspace, Workspace};
use ma_testkit::{corpus_file, corpus_file_if_present};

const FAST: Duration = Duration::from_millis(100);

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let v = f();
    (v, start.elapsed())
}

/// États de session reçus jusqu'à `target` compris (échoue au-delà de [`WAIT`]).
fn states_until(
    rx: &EventReceiver,
    target: SessionState,
) -> Vec<(Option<SessionId>, SessionState)> {
    let deadline = Instant::now() + WAIT;
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("pas d'état {target:?} ; reçus : {out:?}"));
        if let Event::Session { session, state, .. } = e {
            out.push((session, state));
            if state == target {
                return out;
            }
        }
    }
}

/// Copie `src` dans `dir` sous `name`.
fn copy_as(dir: &Path, src: &Path, name: &str) -> PathBuf {
    let to = dir.join(name);
    std::fs::copy(src, &to).expect("copie du fichier de corpus");
    to
}

fn index_job(engine: &Engine, s: SessionId) -> JobId {
    let jobs = engine.jobs(s).expect("tâches de la session").value.jobs;
    jobs.iter()
        .find(|j| j.kind == JobKind::Index)
        .unwrap_or_else(|| panic!("pas de tâche Index : {jobs:?}"))
        .job
}

fn catalogued(e: &ApiError) -> bool {
    MESSAGES.iter().any(|d| d.id == e.message().id)
}

#[test]
fn starts_idle() {
    let t = engine_with_ffmpeg();
    let info = t.session();
    assert_eq!(info.state, SessionState::Idle);
    assert_eq!(info.session, None);
    assert_eq!(info.file, None);
    assert_eq!(t.jobs(SessionId(1)), Err(ApiError::NoSession));
}

#[test]
fn open_goes_opening_then_ready_and_reports_the_file() {
    let t = engine_with_ffmpeg();
    let (s, took) = timed(|| t.open(&corpus_file("ts_ref"), None));
    assert!(took < FAST, "open a pris {took:?}");
    let states = states_until(&t.rx, SessionState::Ready);
    assert_eq!(
        states,
        vec![
            (Some(s), SessionState::Opening),
            (Some(s), SessionState::Ready)
        ]
    );
    let info = t.session();
    assert_eq!(info.session, Some(s));
    assert_eq!(info.state, SessionState::Ready);
    let file = info.file.expect("fichier décrit");
    assert_eq!(file.name, "ts_ref.ts");
    assert_eq!(
        file.root,
        RootInfo::TransportStream {
            packet_size: 188,
            arrival: ArrivalSource::Estimated,
        }
    );
    assert_eq!(file.videos.len(), 1, "{:?}", file.videos);
    assert_eq!(file.videos[0].codec, CodecName::Hevc);
    assert_eq!(file.video, Some(file.videos[0].video));
    wait_index(&t, &t.rx);
    let file = t.session().file.expect("fichier décrit");
    assert_eq!(file.videos[0].published, 100);
    assert!(file.index.complete);
    assert!(!file.index.cancelled);
    assert_eq!(file.index.bytes_done, file.index.bytes_total);
    assert_eq!(
        file.size,
        std::fs::metadata(corpus_file("ts_ref")).unwrap().len()
    );
}

#[test]
fn session_ids_are_never_reused() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("ts_ref");
    let a = t.open(&path, None);
    let b = t.open(&path, None);
    assert_eq!(
        t.close(SessionId(1)),
        Err(ApiError::SessionClosed {
            session: SessionId(1)
        })
    );
    let c = t.open(&path, None);
    assert_eq!((a, b, c), (SessionId(1), SessionId(2), SessionId(3)));
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(c));
    assert_eq!(t.close(c), Ok(()));
    assert_eq!(t.close(c), Err(ApiError::SessionClosed { session: c }));
    let info = t.session();
    assert_eq!((info.session, info.state), (Some(c), SessionState::Closed));
}

/// Requête tournante : rend la session citée par une réponse `Ok`, ou l'erreur. Chaque tâche de
/// 12 à 17 ajoute ses méthodes à [`racing_requests`].
type Racing = fn(&Engine, SessionId) -> Result<SessionId, ApiError>;

#[expect(
    clippy::too_many_lines,
    reason = "liste des requêtes, une entrée par méthode"
)]
fn racing_requests() -> Vec<(&'static str, Racing)> {
    vec![
        ("test_query", |e, s| {
            e.test_query(s, 300).map(|r| match r {
                Reply::Ready { session, value } => {
                    assert_eq!(value, 300, "contenu d'une autre requête");
                    session
                }
                Reply::Deferred { session, .. } => session,
            })
        }),
        ("jobs", |e, s| {
            e.jobs(s).map(|a| {
                assert!(a.value.jobs.iter().all(|j| j.session == s), "{:?}", a.value);
                a.session
            })
        }),
        ("job_result", |e, s| {
            // Identifiant de la tâche d'indexation de `s` (connue ou non selon le moment).
            let job = e
                .jobs(s)
                .ok()
                .and_then(|a| a.value.jobs.first().map(|j| j.job))
                .unwrap_or(JobId(u64::MAX));
            e.job_result(s, job).map(|a| a.session)
        }),
        ("structure", |e, s| {
            e.structure(s).map(|r| match r {
                Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
            })
        }),
        ("frames_window", |e, s| {
            e.frames_window(s, shown_video(e), NavMode::All, 0, MAX_WINDOW)
                .map(|r| match r {
                    Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
                })
        }),
        ("nav_targets", |e, s| {
            e.nav_targets(s, shown_video(e), NavMode::Intra, 10)
                .map(|a| a.session)
        }),
        ("goto_frame", |e, s| {
            e.goto_frame(s, shown_video(e), 10).map(|a| a.session)
        }),
        ("decode_mode", |e, s| e.decode_mode(s).map(|a| a.session)),
        ("request_frame", |e, s| {
            let req = FrameRequest {
                video: shown_video(e),
                pres_idx: 10,
                region: None,
                out_width: 64,
                out_height: 36,
            };
            let ticket = e.request_frame(s, req)?;
            // L'issue, attendue dans le budget, cite aussi la session.
            e.wait_frame(s, ticket.value, Duration::from_millis(80))
                .map(|a| {
                    assert_eq!(a.session, ticket.session);
                    a.session
                })
        }),
        ("syntax_frame", |e, s| {
            e.syntax_frame(s, shown_video(e), 10).map(|r| match r {
                Reply::Ready { session, value } => {
                    assert_eq!(value.decode_idx, 10, "contenu d'une autre requête");
                    session
                }
                Reply::Deferred { session, .. } => session,
            })
        }),
        ("frame_data", |e, s| {
            e.frame_data(s, shown_video(e), 10).map(|r| match r {
                Reply::Ready { session, value } => {
                    assert_eq!(value.entry.decode_idx, 10, "contenu d'une autre requête");
                    session
                }
                Reply::Deferred { session, .. } => session,
            })
        }),
        ("seq_stats", |e, s| {
            e.seq_stats(s, shown_video(e)).map(|r| match r {
                Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
            })
        }),
        ("video_sequences", |e, s| {
            e.video_sequences(s, shown_video(e)).map(|r| match r {
                Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
            })
        }),
        ("video_sheet", |e, s| {
            e.video_sheet(s, shown_video(e), 0).map(|r| match r {
                Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
            })
        }),
        ("syntax_bytes", |e, s| {
            let video = shown_video(e);
            // Octets gardés par une réponse de `syntax_frame` dans le budget, sinon absents.
            e.syntax_frame(s, video, 10)?;
            e.syntax_bytes(s, video, 10).map(|_| s)
        }),
        ("alignment", |e, s| {
            e.alignment(s, shown_video(e), 10).map(|r| match r {
                Reply::Ready { session, value } => {
                    assert_eq!(value.pres_idx, 10, "contenu d'une autre requête");
                    session
                }
                Reply::Deferred { session, .. } => session,
            })
        }),
        ("analyses", |e, s| e.analyses(s).map(|a| a.session)),
        ("tr_dashboard", |e, s| {
            // Une analyse lancée sur `s` : la réponse la reflète, jamais celle d'un autre fichier.
            let job = e
                .start_analysis(s, vec![AnalysisKind::Tr101290])?
                .value
                .jobs[0];
            e.tr_dashboard(s, Vec::new()).map(|r| match r {
                Reply::Ready { session, value } => {
                    assert_eq!(
                        value.analysis.and_then(|a| a.job),
                        Some(job),
                        "contenu d'une autre requête"
                    );
                    session
                }
                Reply::Deferred { session, .. } => session,
            })
        }),
        ("bitrate_stats", |e, s| {
            e.bitrate_stats(s, 1_000).map(|r| match r {
                Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
            })
        }),
        ("report_page", |e, s| {
            e.report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE)
                .map(|r| match r {
                    Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
                })
        }),
        ("report_counts", |e, s| {
            e.report_counts(s, ReportFilter::default())
                .map(|r| match r {
                    Reply::Ready { session, .. } | Reply::Deferred { session, .. } => session,
                })
        }),
    ]
}

/// Requêtes dont toute erreur causée par la fermeture doit être `SessionClosed`.
const STRICT: &[&str] = &[
    "syntax_frame",
    "frame_data",
    "seq_stats",
    "video_sequences",
    "video_sheet",
    "alignment",
    "syntax_bytes",
    "analyses",
    "tr_dashboard",
    "bitrate_stats",
    "report_page",
    "report_counts",
];

/// Piste montrée de la session courante (peut-être déjà celle du fichier suivant : la requête
/// rend alors `SessionClosed` ou `UnknownVideo`, jamais une réponse pour l'autre fichier).
fn shown_video(e: &Engine) -> u32 {
    e.session().file.and_then(|f| f.video).unwrap_or(u32::MAX)
}

/// Images de la piste montrée publiées avant chaque course : les requêtes visent l'image 10
/// (rang de décodage ou de présentation), avec la marge d'un réordonnancement.
const RACED_FRAMES: u32 = 32;

/// Attend que la piste montrée de la session courante ait publié `n` images (au plus `WAIT`).
fn wait_shown_published(e: &Engine, n: u32) {
    let end = Instant::now() + WAIT;
    loop {
        let published = e.session().file.and_then(|f| {
            let shown = f.video?;
            f.videos
                .iter()
                .find(|v| v.video == shown)
                .map(|v| v.published)
        });
        if published.is_some_and(|p| p >= n) {
            return;
        }
        assert!(Instant::now() < end, "{n} images non publiées en {WAIT:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Review Focus 1 : une requête en cours pendant un changement de fichier ne répond jamais pour
/// un autre fichier.
#[test]
fn request_racing_a_switch_never_answers_for_another_file() {
    let t = Arc::new(engine_with_ffmpeg());
    let (a_path, b_path) = (corpus_file("mpts_3prog"), corpus_file("ts_ref"));
    let requests = racing_requests();
    let mut closed_slow = 0;
    for i in 0..200 {
        let (name, request) = requests[i % requests.len()];
        let a = t.open(&a_path, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(a));
        // Les requêtes visent l'image 10 : publiée avant la course (`Ready` ne promet que la
        // 1re), sinon une requête strict rendrait `UnknownFrame` sans rapport avec la fermeture.
        wait_shown_published(&t, RACED_FRAMES);
        let t2 = Arc::clone(&t);
        let started = Instant::now();
        let racer = std::thread::spawn(move || request(&t2, a));
        std::thread::sleep(Duration::from_millis(20));
        let b = t.open(&b_path, None);
        let switched_after = started.elapsed();
        let got = racer.join().expect("requête");
        match &got {
            Ok(session) => assert_eq!(*session, a, "{name} : réponse d'une autre session"),
            Err(ApiError::SessionClosed { session }) => {
                assert_eq!(*session, a, "{name} : session citée");
                if name == "test_query" {
                    closed_slow += 1;
                }
            }
            Err(e) => {
                assert!(name != "test_query", "{name} : {e:?}");
                // Requêtes de syntaxe : une erreur due au changement de fichier (base supprimée,
                // tâche annulée, lecture interrompue) est toujours rendue `SessionClosed` ; seule
                // une donnée pas encore prête du fichier encore ouvert reste possible.
                if STRICT.contains(&name) {
                    assert!(
                        matches!(
                            e,
                            ApiError::NotReady {
                                reason: NotReadyReason::NotCommitted
                                    | NotReadyReason::NotPublished
                                    | NotReadyReason::AuNotLoaded
                            }
                        ),
                        "{name} : erreur qui n'est pas SessionClosed : {e:?}"
                    );
                }
            }
        }
        if name == "test_query" && switched_after < Duration::from_millis(60) {
            assert_eq!(
                got,
                Err(ApiError::SessionClosed { session: a }),
                "requête ralentie dépassée par le changement de fichier"
            );
        }
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(b));
    }
    assert!(
        closed_slow > 0,
        "aucune requête ralentie n'a croisé de changement"
    );
}

#[test]
fn answers_name_their_session() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("ts_ref");
    let s = t.open(&path, None);
    assert_eq!(t.jobs(s).expect("tâches").session, s);
    let u = t.open(&path, None);
    assert_eq!(t.jobs(u).expect("tâches").session, u);
    assert_eq!(t.jobs(s), Err(ApiError::SessionClosed { session: s }));
    assert_eq!(
        t.job_result(s, JobId(1)),
        Err(ApiError::SessionClosed { session: s })
    );
    assert_eq!(
        t.cancel_job(s, JobId(1)),
        Err(ApiError::SessionClosed { session: s })
    );
    assert_eq!(
        t.test_query(s, 1),
        Err(ApiError::SessionClosed { session: s })
    );
    assert!(t.test_media(s).is_none());
}

/// Résout normalement, sauf `blocked.ts` : bloqué 5 s.
struct BlockingResolver;

impl Resolver for BlockingResolver {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        let Location::File(p) = loc else {
            unreachable!()
        };
        if p.file_name().is_some_and(|n| n == "blocked.ts") {
            std::thread::sleep(Duration::from_secs(5));
        }
        FsResolver.open(loc)
    }
}

#[test]
fn open_and_close_never_block() {
    let t = engine_custom(
        Arc::new(ma_decode::fake::FakeFactory::new(&FakeSource::closed_gops(
            1, 1, 0,
        ))),
        Arc::new(BlockingResolver),
        TestHooks::default(),
    );
    let blocked = copy_as(t.files.path(), &corpus_file("ts_ref"), "blocked.ts");
    let (s, took) = timed(|| t.open(&blocked, None));
    assert!(took < FAST, "open a pris {took:?}");
    std::thread::sleep(Duration::from_millis(50));
    let (r, took) = timed(|| t.close(s));
    assert_eq!(r, Ok(()));
    assert!(took < FAST, "close a pris {took:?}");
    let (s, took) = timed(|| t.open(&corpus_file("ts_ref"), None));
    assert!(took < FAST, "open a pris {took:?}");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));

    // Fermeture pendant une requête de 5 s sur la base : rendue sans l'attendre, la requête
    // interrompue.
    let store = Arc::clone(t.test_media(s).expect("média").store());
    let query = std::thread::spawn(move || timed(|| store.sleep_on(ReadLane::Query, 5_000)));
    std::thread::sleep(Duration::from_millis(50));
    let (r, took) = timed(|| t.close(s));
    assert_eq!(r, Ok(()));
    assert!(took < FAST, "close a pris {took:?}");
    let (r, took) = query.join().expect("requête");
    assert!(matches!(r, Err(StoreError::Discarded)), "{r:?}");
    assert!(took < Duration::from_secs(2), "requête rendue en {took:?}");
}

#[test]
fn failed_open_carries_a_typed_error() {
    let t = engine_with_ffmpeg();
    let missing = t.files.path().join("absent.ts");
    let s = t.open(&missing, None);
    assert_eq!(wait_state(&t.rx, SessionState::Failed, WAIT), Some(s));
    let info = t.session();
    assert_eq!((info.session, info.state), (Some(s), SessionState::Failed));
    let e = info.error.expect("erreur");
    assert_eq!(
        e,
        ApiError::Io {
            kind: IoKind::NotFound,
            net: None
        }
    );
    assert!(catalogued(&e), "{:?}", e.message());

    let zeros = t.files.path().join("zeros.ts");
    std::fs::write(&zeros, vec![0_u8; 64 * 1024]).unwrap();
    let s = t.open(&zeros, None);
    let deadline = Instant::now() + WAIT;
    let error = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session,
            state: SessionState::Failed,
            error,
        } = t.rx.recv_timeout(left).expect("événement Failed")
        {
            assert_eq!(session, Some(s));
            break error;
        }
    };
    let unrecognized = ApiError::Unsupported {
        reason: UnsupportedReason::Unrecognized,
    };
    assert_eq!(error, Some(unrecognized.clone()));
    assert!(catalogued(&unrecognized));
    // Gardée jusqu'à l'ouverture suivante.
    assert_eq!(t.session().error, Some(unrecognized));
    assert_eq!(t.jobs(s).map(|a| a.value.jobs), Ok(Vec::new()));
}

fn settings_on_disk(t: &TestEngine) -> String {
    std::fs::read_to_string(t.config.path().join("settings.toml")).unwrap_or_default()
}

/// Attend que le fichier de réglages contienne `needle` (écriture du fil `ma-settings`).
fn wait_settings_on_disk(t: &TestEngine, needle: &str) -> bool {
    let end = std::time::Instant::now() + WAIT;
    while std::time::Instant::now() < end {
        if settings_on_disk(t).contains(needle) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

#[test]
#[ma_trace::covers("STRUCT.OPEN.05")]
fn unknown_extension_asks_then_remembers() {
    let t = engine_with_ffmpeg();
    let a = copy_as(t.files.path(), &corpus_file("ts_ref"), "a.xyz");
    let s = t.open(&a, None);
    assert_eq!(wait_state(&t.rx, SessionState::NeedsFormat, WAIT), Some(s));
    let info = t.session();
    assert_eq!(info.state, SessionState::NeedsFormat);
    assert_eq!(info.suggested, Some(FormatChoice::Ts));
    assert_eq!(info.file, None, "rien n'est ouvert");
    assert!(!t.settings().formats.extensions.contains_key("xyz"));

    let s = t.open(&a, Some(FormatChoice::Ts));
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    assert_eq!(
        t.settings().formats.extensions.get("xyz"),
        Some(&FormatChoice::Ts)
    );

    let b = copy_as(t.files.path(), &corpus_file("ts_ref"), "b.xyz");
    let s = t.open(&b, None);
    let states = states_until(&t.rx, SessionState::Ready);
    assert!(
        !states.contains(&(Some(s), SessionState::NeedsFormat)),
        "{states:?}"
    );
    assert!(
        wait_settings_on_disk(&t, "xyz = \"ts\""),
        "{}",
        settings_on_disk(&t)
    );
}

/// Extension d'un nom de fichier rangée et cherchée par la même règle que les réglages
/// (`normalize_extension`) : « a.XYZ␣ » se mémorise sous « xyz » et « b.xyz » ne redemande pas son
/// format (ni « a.XYZ␣ » rouvert).
#[test]
fn extension_with_spaces_and_case_is_remembered_and_found_by_the_settings_rule() {
    let t = engine_with_ffmpeg();
    let a = copy_as(t.files.path(), &corpus_file("ts_ref"), "a.XYZ ");
    let s = t.open(&a, None);
    assert_eq!(wait_state(&t.rx, SessionState::NeedsFormat, WAIT), Some(s));
    let s = t.open(&a, Some(FormatChoice::Ts));
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let keys: Vec<String> = t.settings().formats.extensions.keys().cloned().collect();
    assert_eq!(keys, ["xyz"]);
    for path in [a, copy_as(t.files.path(), &corpus_file("ts_ref"), "b.xyz")] {
        let s = t.open(&path, None);
        let states = states_until(&t.rx, SessionState::Ready);
        assert!(
            !states.contains(&(Some(s), SessionState::NeedsFormat)),
            "{path:?} : {states:?}"
        );
    }
}

/// Case « toujours pour cette extension » décochée (`open` avec `remember: false`) : le fichier
/// s'ouvre au format choisi, l'association n'est pas mémorisée, le fichier suivant de même
/// extension redemande son format.
#[test]
fn forced_format_without_remember_is_not_memorized() {
    let t = engine_with_ffmpeg();
    let a = copy_as(t.files.path(), &corpus_file("ts_ref"), "a.xyz");
    let open = |path: &Path, format, remember| {
        OpenRequest {
            path: path.to_str().expect("chemin UTF-8").to_owned(),
            format,
            remember,
        }
        .call(&t.engine)
        .expect("open")
    };
    let s = open(&a, Some(FormatChoice::Ts), Some(false));
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    assert!(!t.settings().formats.extensions.contains_key("xyz"));

    let b = copy_as(t.files.path(), &corpus_file("ts_ref"), "b.xyz");
    let s = open(&b, None, None);
    assert_eq!(wait_state(&t.rx, SessionState::NeedsFormat, WAIT), Some(s));
    // `remember` absent : mémorisée, comme `Engine::open`.
    let s = open(&b, Some(FormatChoice::Ts), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    assert_eq!(
        t.settings().formats.extensions.get("xyz"),
        Some(&FormatChoice::Ts)
    );
}

/// Course de l'interface (Tâche 22) : réglages lus, puis extension mémorisée par une ouverture
/// (`remember`), puis écriture calculée sur la lecture. Conditionnelle (`expected`), elle est
/// refusée (`SettingsChanged`, rien d'appliqué, aucun message) au lieu d'effacer l'association ;
/// refaite sur les réglages relus, elle passe et l'association reste.
#[test]
fn conditional_set_settings_never_erases_a_remembered_extension() {
    let t = engine_with_ffmpeg();
    let call = |settings, expected| SetSettingsRequest { settings, expected }.call(&t.engine);
    let read = t.settings();
    let a = copy_as(t.files.path(), &corpus_file("ts_ref"), "a.xyz");
    let s = OpenRequest {
        path: a.to_str().expect("chemin UTF-8").to_owned(),
        format: Some(FormatChoice::Ts),
        remember: Some(true),
    }
    .call(&t.engine)
    .expect("open");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    assert_eq!(
        t.settings().formats.extensions.get("xyz"),
        Some(&FormatChoice::Ts)
    );
    let clamped = || {
        t.lifecycle()
            .messages
            .iter()
            .filter(|m| m.message.id == "settings-clamped")
            .count()
    };
    assert_eq!(clamped(), 0);

    let mut stale = read.clone();
    stale.ui.hex_uppercase = !read.ui.hex_uppercase;
    stale.video.jump_gops = 9;
    assert_eq!(
        call(stale, Some(read.clone())),
        Err(ApiError::SettingsChanged)
    );
    let now = t.settings();
    assert_eq!(
        now.ui.hex_uppercase, read.ui.hex_uppercase,
        "rien d'appliqué"
    );
    assert_eq!(now.formats.extensions.get("xyz"), Some(&FormatChoice::Ts));
    assert_eq!(clamped(), 0, "aucun message pour une écriture refusée");

    let mut fresh = now.clone();
    fresh.ui.hex_uppercase = !read.ui.hex_uppercase;
    let kept = call(fresh, Some(now)).expect("réglages relus");
    assert_eq!(kept.ui.hex_uppercase, !read.ui.hex_uppercase);
    assert_eq!(kept.formats.extensions.get("xyz"), Some(&FormatChoice::Ts));
    assert_eq!(t.settings(), kept);
    // Sans `expected` : écriture inconditionnelle, comme avant (tout est remplacé).
    let kept = call(read.clone(), None).expect("inconditionnelle");
    assert!(kept.formats.extensions.is_empty());
}

#[test]
fn set_settings_returns_at_once_and_the_write_lands() {
    let t = engine_with_ffmpeg();
    let mut s = t.settings();
    s.report.mute_after = 77;
    let kept = t.set_settings(s).expect("réglages");
    assert_eq!(kept.report.mute_after, 77);
    assert_eq!(
        t.settings().report.mute_after,
        77,
        "en mémoire dès le retour"
    );
    assert!(
        wait_settings_on_disk(&t, "mute_after = 77"),
        "{}",
        settings_on_disk(&t)
    );
}

/// Écriture des réglages retenue sur le fil `ma-settings` : `set_settings` rend la main quand
/// même (en moins de 100 ms) ; libérée après le début du `Drop` du moteur, la dernière valeur est
/// écrite avant que le `Drop` ne rende.
#[test]
fn set_settings_returns_while_the_write_is_held_and_drop_waits_for_it() {
    let (entered, entered_rx) = std::sync::mpsc::channel::<()>();
    let entered = std::sync::Mutex::new(entered);
    let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let held = Arc::clone(&gate);
    let t = engine_with_hooks(TestHooks {
        settings_write: Some(Arc::new(move || {
            let _ = entered.lock().unwrap().send(());
            let (open, wake) = &*held;
            let mut open = open.lock().unwrap();
            while !*open {
                open = wake.wait(open).unwrap();
            }
        })),
        ..TestHooks::default()
    });
    let set = |mute| {
        let mut s = t.settings();
        s.report.mute_after = mute;
        timed(|| t.set_settings(s).expect("réglages"))
    };
    let (_, first) = set(77);
    entered_rx.recv_timeout(WAIT).expect("écriture commencée");
    // Écriture de 77 retenue : 78 attend derrière elle, rendu tout de suite.
    let (kept, second) = set(78);
    assert_eq!(kept.report.mute_after, 78);
    let limit = Duration::from_millis(100);
    assert!(first < limit && second < limit, "{first:?}, {second:?}");
    let file = t.config.path().join("settings.toml");
    let on_disk = || std::fs::read_to_string(&file).unwrap_or_default();
    assert!(!on_disk().contains("mute_after = 78"), "{}", on_disk());
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
    });
    let TestEngine { engine, config, .. } = t;
    drop(engine);
    release.join().expect("libération");
    let written = std::fs::read_to_string(config.path().join("settings.toml")).unwrap();
    assert!(written.contains("mute_after = 78"), "{written}");
}

#[test]
fn a_path_that_is_not_utf8_is_refused_not_mangled() {
    use std::os::unix::ffi::OsStrExt as _;
    let t = engine_with_ffmpeg();
    let to = t
        .files
        .path()
        .join(std::ffi::OsStr::from_bytes(b"ref-\xff.ts"));
    std::fs::copy(corpus_file("ts_ref"), &to).expect("copie du fichier de corpus");
    let s = t.open(&to, None);
    assert_eq!(wait_state(&t.rx, SessionState::Failed, WAIT), Some(s));
    let info = t.session();
    let refused = ApiError::Unsupported {
        reason: UnsupportedReason::PathNotUtf8,
    };
    assert_eq!(info.error, Some(refused.clone()));
    assert!(catalogued(&refused));
    assert_eq!(info.file, None, "rien n'est ouvert");
}

#[test]
fn forced_wrong_format_fails_and_is_not_remembered() {
    let t = engine_with_ffmpeg();
    let c = copy_as(t.files.path(), &corpus_file("es_h264"), "c.qqq");
    let s = t.open(&c, Some(FormatChoice::Ts));
    assert_eq!(wait_state(&t.rx, SessionState::Failed, WAIT), Some(s));
    assert_eq!(
        t.session().error,
        Some(ApiError::Unsupported {
            reason: UnsupportedReason::Unrecognized
        })
    );
    assert!(!t.settings().formats.extensions.contains_key("qqq"));
    assert!(!settings_on_disk(&t).contains("qqq"));
}

fn has(engine: &Engine, id: &str) -> usize {
    engine
        .lifecycle()
        .messages
        .iter()
        .filter(|m| m.message.id == id)
        .count()
}

fn lifecycle_events(rx: &EventReceiver) -> Vec<String> {
    std::iter::from_fn(|| rx.try_recv())
        .filter_map(|e| match e {
            Event::Lifecycle { message } => Some(message.message.id),
            _ => None,
        })
        .collect()
}

#[test]
fn lifecycle_messages_reach_the_caller() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::TempDir::new().unwrap();
    let (remote, fb_parent) = (tmp.path().join("remote"), tmp.path().join("fb"));
    std::fs::create_dir(&remote).unwrap();
    std::fs::create_dir(&fb_parent).unwrap();
    std::fs::set_permissions(&fb_parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    let fb = fb_parent.join("work");
    std::fs::create_dir(&fb).unwrap();
    std::fs::set_permissions(&fb, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Base orpheline d'une instance disparue, déposée avant l'ouverture de l'espace.
    std::fs::write(fb.join("ma-1-ab-0.sqlite"), b"").unwrap();
    let probe = remote.clone();
    let (ws, report) =
        Workspace::open_with_fs(&remote, &|p: &Path| p.starts_with(&probe), &fb).unwrap();
    let config = tempfile::TempDir::new().unwrap();
    std::fs::write(
        config.path().join("settings.toml"),
        "ceci n'est pas du toml [[",
    )
    .unwrap();
    let src = FakeSource::closed_gops(1, 1, 0);
    let (engine, rx) = Engine::start(ma_engine::EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: Some(Arc::new(ws)),
        decoders: Arc::new(ma_decode::fake::FakeFactory::new(&src)),
        resolver: Arc::new(FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks {
            cleanup: Some(report),
            ..TestHooks::default()
        },
    })
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(has(&engine, "store-workdir-remote"), 1);
    assert_eq!(has(&engine, "settings-invalid"), 1);
    let removed: Vec<_> = engine
        .lifecycle()
        .messages
        .into_iter()
        .filter(|m| m.message.id == "lifecycle-cleanup-removed")
        .collect();
    assert_eq!(removed.len(), 1, "{:?}", engine.lifecycle().messages);
    assert_eq!(
        removed[0].message.params,
        vec![("count".to_owned(), ma_engine::api::ParamValue::UInt(1))]
    );
    assert_eq!(removed[0].severity, ma_engine::api::Severity::Info);
    // Numérotés par le journal, dans l'ordre.
    let seqs: Vec<u64> = engine.lifecycle().messages.iter().map(|m| m.seq).collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]) && seqs[0] > 0,
        "{seqs:?}"
    );
    let events = lifecycle_events(&rx);
    for id in [
        "store-workdir-remote",
        "settings-invalid",
        "lifecycle-cleanup-removed",
    ] {
        assert_eq!(
            events.iter().filter(|e| *e == id).count(),
            1,
            "{id} : {events:?}"
        );
    }

    // Écriture des réglages impossible, pour tout processus (privilégié compris) : un dossier
    // non vide a pris le nom du fichier (l'original invalide a été mis de côté). La valeur est
    // gardée, la réponse n'a pas d'erreur d'E/S, l'échec arrive au journal par le fil
    // `ma-settings`.
    let blocker = config.path().join("settings.toml");
    std::fs::create_dir(&blocker).unwrap();
    std::fs::write(blocker.join("x"), b"x").unwrap();
    let mut s = engine.settings();
    s.report.mute_after = 7;
    let r = engine.set_settings(s);
    assert_eq!(r.map(|s| s.report.mute_after), Ok(7));
    assert_eq!(engine.settings().report.mute_after, 7);
    let end = Instant::now() + WAIT;
    let mut failed = false;
    while !failed && Instant::now() < end {
        failed = matches!(
            rx.recv_timeout(Duration::from_millis(10)),
            Some(Event::Lifecycle { message }) if message.message.id == "settings-write-failed"
        );
    }
    assert!(failed, "settings-write-failed attendu");
    assert_eq!(has(&engine, "settings-write-failed"), 1);
}

/// Annule la tâche d'indexation de `path` (ouvert dans `t`) et vérifie la session ensuite.
fn cancel_index_case(t: &TestEngine, path: &Path) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let job = index_job(t, s);
    let before = t.session().file.expect("fichier").index;
    assert!(!before.complete, "indexation déjà finie : test sans objet");
    let (r, took) = timed(|| t.cancel_job(s, job));
    assert_eq!(r, Ok(()));
    assert!(took < FAST, "cancel_job a pris {took:?}");
    let start = Instant::now();
    let info = wait_job(&t.rx, job, WAIT);
    let took = start.elapsed();
    assert_eq!(info.state, JobState::Cancelled);
    assert!(took < Duration::from_millis(500), "annulée en {took:?}");
    let session = t.session();
    assert_eq!(session.state, SessionState::Ready);
    let file = session.file.expect("fichier");
    assert!(file.index.cancelled);
    assert!(!file.index.complete);
    let frames = file.videos.iter().map(|v| v.published).sum::<u32>();
    assert!(frames > 0, "images publiées décrites : {file:?}");
    // Ce qui était lu avant l'arrêt finit d'être publié (au bloc suivant), puis plus rien : les
    // images publiées restent, l'index ne grandit plus et n'est jamais complet.
    let published = || -> (u32, bool) {
        let f = t.session().file.expect("fichier");
        (f.videos.iter().map(|v| v.published).sum(), f.index.complete)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = published();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = published();
        assert!(now.0 >= last.0 && !now.1, "{last:?} puis {now:?}");
        if now == last {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "l'indexation annulée publie encore"
        );
        last = now;
    }
    assert_eq!(t.jobs(s).map(|a| a.session), Ok(s), "session utilisable");
}

#[test]
fn cancelling_the_index_job_keeps_the_session_usable() {
    let src = FakeSource::closed_gops(300, 10, 2);
    let t = engine_with_fake(&src, true);
    let slow = fake_file_with(
        t.files.path(),
        "slow.bin",
        &src,
        FakeIndexing {
            step_frames: 10,
            step_ms: 10,
            fail_at: None,
            // Jamais finie avant l'annulation.
            hold_at: Some(100),
            panic_at: None,
            slow_progress_ms: None,
        },
    );
    cancel_index_case(&t, &slow);
    match corpus_file_if_present("mpts_long") {
        Some(long) => cancel_index_case(&engine_with_ffmpeg(), &long),
        None => eprintln!(
            "mpts_long absent : variante sur fichier réel non exécutée (cargo xtask corpus gen --big)"
        ),
    }
}

/// État de la tâche `job` dans la liste des tâches de `s`.
fn job_state(t: &Engine, s: SessionId, job: JobId) -> Option<JobState> {
    t.jobs(s)
        .expect("tâches de la session")
        .value
        .jobs
        .iter()
        .find(|j| j.job == job)
        .map(|j| j.state)
}

#[test]
fn cancelling_the_pending_index_job_stops_the_index() {
    // Index de `ts_ref` retenu par des validations différées : pas fini pendant le test.
    let t = engine_with_hooks(TestHooks {
        store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| {
            o.commit_delay = Duration::from_secs(60);
        })),
        ..TestHooks::default()
    });
    // Les deux fils `ma-bg` occupés : la tâche d'indexation reste en attente.
    let (release_a, until_a) = std::sync::mpsc::channel::<()>();
    let (release_b, until_b) = std::sync::mpsc::channel::<()>();
    t.test_occupy_background(until_a);
    t.test_occupy_background(until_b);
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let job = index_job(&t, s);
    assert_eq!(job_state(&t, s, job), Some(JobState::Pending));
    let held = t
        .start_analysis(s, vec![AnalysisKind::Tr101290])
        .expect("analyse demandée")
        .value
        .jobs[0];
    assert_eq!(job_state(&t, s, held), Some(JobState::Pending));
    assert!(
        !t.session().file.expect("fichier").index.complete,
        "indexation déjà finie : test sans objet"
    );

    assert_eq!(t.cancel_job(s, job), Ok(()));
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    // Sans jamais avoir tourné, la tâche a arrêté l'indexation et les analyses qui l'attendaient.
    assert_eq!(wait_job(&t.rx, held, WAIT).state, JobState::Cancelled);
    let file = t.session().file.expect("fichier");
    assert!(file.index.cancelled, "{:?}", file.index);
    assert!(!file.index.complete);
    drop((release_a, release_b));
    let published = || -> (u32, bool) {
        let f = t.session().file.expect("fichier");
        (f.videos.iter().map(|v| v.published).sum(), f.index.complete)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = published();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = published();
        assert!(now.0 >= last.0 && !now.1, "{last:?} puis {now:?}");
        if now == last {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "l'indexation annulée publie encore"
        );
        last = now;
    }
    assert_eq!(t.session().state, SessionState::Ready);
}

#[test]
fn a_panicking_index_job_stops_the_index() {
    let src = FakeSource::closed_gops(300, 10, 2);
    let t = engine_with_fake(&src, true);
    let path = fake_file_with(
        t.files.path(),
        "panics.bin",
        &src,
        FakeIndexing {
            step_frames: 10,
            step_ms: 10,
            fail_at: None,
            hold_at: None,
            panic_at: Some(50),
            slow_progress_ms: None,
        },
    );
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let job = index_job(&t, s);
    let info = wait_job(&t.rx, job, WAIT);
    assert_eq!(info.state, JobState::Failed);
    assert!(
        matches!(info.error, Some(ApiError::Internal { .. })),
        "{info:?}"
    );
    // L'indexation, que plus rien ne suit, est arrêtée : l'index ne grandit plus.
    let published = || -> (u32, bool) {
        let f = t.session().file.expect("fichier");
        (f.videos.iter().map(|v| v.published).sum(), f.index.complete)
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = published();
    loop {
        std::thread::sleep(Duration::from_millis(300));
        let now = published();
        assert!(!now.1, "index complet malgré la panique");
        if now == last {
            break;
        }
        assert!(Instant::now() < deadline, "l'indexation publie encore");
        last = now;
    }
    assert!(last.0 < 3_000, "{last:?}");
    assert_eq!(t.session().state, SessionState::Ready);
}

#[test]
fn index_failure_after_ready_fails_the_index_job() {
    let src = FakeSource::closed_gops(30, 10, 2);
    let t = engine_with_fake(&src, true);
    // L'indexation publie 40 images puis s'arrête en erreur (fichier modifié).
    let path = fake_file_with(
        t.files.path(),
        "failing.bin",
        &src,
        FakeIndexing {
            step_frames: 10,
            step_ms: 20,
            fail_at: Some(40),
            hold_at: None,
            panic_at: None,
            slow_progress_ms: None,
        },
    );
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let job = index_job(&t, s);
    let info = wait_job(&t.rx, job, WAIT);
    let modified = Some(ApiError::Io {
        kind: IoKind::Modified,
        net: None,
    });
    assert_eq!(info.state, JobState::Failed);
    assert_eq!(info.error, modified);
    // Visible aussi dans la liste des tâches ; la session reste utilisable sur l'index partiel.
    let listed = t.jobs(s).expect("tâches");
    let listed = listed
        .value
        .jobs
        .iter()
        .find(|j| j.job == job)
        .expect("tâche listée");
    assert_eq!((listed.state, &listed.error), (JobState::Failed, &modified));
    let session = t.session();
    assert_eq!(session.state, SessionState::Ready);
    let file = session.file.expect("fichier");
    assert!(!file.index.complete);
    assert_eq!(file.videos.iter().map(|v| v.published).sum::<u32>(), 40);
}

/// Écrit 20 messages identiques sur un PID dans la base de la session et rend (enregistrés,
/// en sourdine).
fn write_twenty(t: &TestEngine, s: SessionId) -> (u64, u64) {
    const ID: MsgDef = MsgDef {
        id: "api-internal",
        params: &[],
    };
    let media = t.test_media(s).expect("média");
    let store = media.store();
    let mut sink = store.message_sink();
    for _ in 0..20 {
        sink.push(Message::new(&ID, CoreSeverity::Warning, Family::Transport, "test").pid(0x100));
    }
    drop(sink);
    store.flush().expect("validation");
    let c = store
        .message_counts(&MessageFilter::default())
        .expect("compteurs");
    (c.errors + c.warnings + c.infos, c.muted)
}

#[test]
fn mute_setting_is_applied_at_open() {
    let src = FakeSource::closed_gops(1, 5, 0);
    let t = engine_with_fake(&src, true);
    let path = fake_file(t.files.path(), &src);
    for (mute, expected) in [(5, (5, 15)), (0, (20, 0))] {
        let mut s = t.settings();
        s.report.mute_after = mute;
        t.set_settings(s).expect("réglages");
        let s = t.open(&path, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        assert_eq!(write_twenty(&t, s), expected, "mute_after = {mute}");
    }
}

/// M8c : `Engine::registry()` pose `OpenOptions.declared` d'après `mp4` à chaque ouverture
/// (section absente : 10 %) ; une valeur hors bornes est ramenée avant d'arriver à l'ouverture.
#[test]
#[ma_trace::covers("MP4.DECL.05")]
fn mp4_bitrate_tolerance_read_at_each_open() {
    let src = FakeSource::closed_gops(1, 5, 0);
    let seen: Arc<std::sync::Mutex<Vec<u8>>> = Arc::default();
    let registry = common::fake_registry(&src);
    let note = Arc::clone(&seen);
    let t = engine_custom(
        Arc::new(ma_decode::fake::FakeFactory::new(&src)),
        Arc::new(FsResolver),
        TestHooks {
            registry: Some(Arc::new(move |o: ma_open::OpenOptions| {
                note.lock()
                    .expect("tolérances")
                    .push(o.declared.bitrate_tolerance_pct);
                registry(o)
            })),
            ..TestHooks::default()
        },
    );
    let path = fake_file(t.files.path(), &src);
    let open = |t: &TestEngine| {
        let s = t.open(&path, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        seen.lock()
            .expect("tolérances")
            .last()
            .copied()
            .expect("registre construit")
    };
    assert_eq!(t.settings().mp4, None);
    assert_eq!(open(&t), 10);
    for (asked, kept) in [(25, 25), (0, 1), (200, 100)] {
        let mut s = t.settings();
        s.mp4 = Some(ma_engine::api::Mp4Settings {
            bitrate_tolerance_pct: asked,
        });
        let applied = t.set_settings(s).expect("réglages");
        assert_eq!(applied.mp4.map(|m| m.bitrate_tolerance_pct), Some(kept));
        assert_eq!(open(&t), kept, "réglé à {asked}");
    }
}

#[test]
#[ma_trace::covers("RPT.MUTE.02")]
fn mute_setting_change_reaches_the_open_session() {
    let src = FakeSource::closed_gops(1, 5, 0);
    let t = engine_with_fake(&src, true);
    let path = fake_file(t.files.path(), &src);
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let media = t.test_media(s).expect("média");
    let store = media.store();
    assert_eq!(store.mute_after(), Some(1_000));
    for (mute, expected) in [(5, Some(5)), (0, None)] {
        let mut st = t.settings();
        st.report.mute_after = mute;
        t.set_settings(st).expect("réglages");
        assert_eq!(store.mute_after(), expected, "mute_after = {mute}");
    }
}

#[test]
fn test_hooks_reach_the_session() {
    let src = FakeSource::closed_gops(2, 5, 0);
    let t = engine_with_fake_hooks(
        &src,
        true,
        TestHooks {
            store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| {
                o.commit_delay = Duration::from_secs(2);
            })),
            ..TestHooks::default()
        },
    );
    let path = fake_file(t.files.path(), &src);
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let media = t.test_media(s).expect("média");
    let store = Arc::clone(media.store());
    let mut sink = store.message_sink();
    let def = MsgDef {
        id: "api-internal",
        params: &[],
    };
    sink.push(Message::new(
        &def,
        CoreSeverity::Error,
        Family::File,
        "test",
    ));
    drop(sink);
    // La validation n'est publiée (et `flush` rendu) qu'après le délai.
    let (r, took) = timed(|| store.flush());
    r.expect("validation");
    assert!(
        took >= Duration::from_millis(1_800),
        "validation publiée en {took:?}"
    );
    assert_eq!(
        store
            .message_counts(&MessageFilter::default())
            .unwrap()
            .errors,
        1
    );

    wait_index(&t, &t.rx);
    let job = index_job(&t, s);
    let deadline = Instant::now() + WAIT;
    let answer = loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            other => break other.expect("résultat de l'indexation"),
        }
    };
    assert_eq!(answer.session, s);
    assert_eq!(answer.value, JobResult::Unit);
    assert_eq!(t.job_result(s, job), Err(ApiError::UnknownJob { job }));
}

#[test]
fn closing_cancels_jobs_before_discarding() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("ts_cbr25");
    let mut events = Vec::new();
    for _ in 0..100 {
        let s = t.open(&path, None);
        loop {
            let e = t.rx.recv_timeout(WAIT).expect("événement");
            let ready = matches!(
                e,
                Event::Session {
                    session: Some(got),
                    state: SessionState::Ready,
                    ..
                } if got == s
            );
            events.push(e);
            if ready {
                break;
            }
        }
        // Indexation en cours : tâche annulée, puis base supprimée.
        t.close(s).expect("fermeture");
    }
    // Les fins des dernières tâches annulées.
    events.extend(std::iter::from_fn(|| {
        t.rx.recv_timeout(Duration::from_millis(500))
    }));
    let failed: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, Event::Job { job } if job.state == JobState::Failed))
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    let cancelled = events
        .iter()
        .filter(|e| matches!(e, Event::Job { job } if job.state == JobState::Cancelled))
        .count();
    assert!(cancelled > 0, "aucune indexation annulée par la fermeture");
}

/// Revue finale de M5 (B1) : une requête différée annulée pendant sa lecture finit `Cancelled`
/// (événement final et `job_result`), jamais `Done` avec la valeur lue malgré l'annulation.
#[test]
fn cancelled_deferred_query_finishes_cancelled() {
    let t = engine_with_ffmpeg();
    let s = t.open(&corpus_file("ts_ref"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let Reply::Deferred { job, .. } = t.test_query(s, 300).expect("requête") else {
        panic!("requête de 300 ms rendue dans le budget");
    };
    t.cancel_job(s, job).expect("annulation");
    let end = wait_job(&t.rx, job, WAIT);
    assert_eq!(end.state, JobState::Cancelled, "{end:?}");
    assert_eq!(t.job_result(s, job), Err(ApiError::Cancelled));
}

/// Revue finale de M5 (B4) : `session()` n'interroge pas le média (`ma-open`) sous le verrou de
/// la session ; un appel lent du média ne retient pas `close`.
#[test]
fn slow_media_in_session_info_never_holds_close() {
    const SLOW: Duration = Duration::from_millis(400);
    let src = FakeSource::closed_gops(2, 4, 0);
    let t = engine_with_fake(&src, false);
    let path = fake_file_with(
        t.files.path(),
        "lent.bin",
        &src,
        FakeIndexing {
            slow_progress_ms: Some(u64::try_from(SLOW.as_millis()).unwrap()),
            ..FakeIndexing::default()
        },
    );
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    std::thread::scope(|scope| {
        let info = scope.spawn(|| t.session());
        // `session()` est dans l'appel lent du média.
        std::thread::sleep(SLOW / 4);
        let (closed, took) = timed(|| t.close(s));
        assert_eq!(closed, Ok(()));
        assert!(took < FAST, "close retenu {took:?} par session()");
        let _ = info.join().unwrap();
    });
}

/// Revue finale de M5 (B9) : l'arrêt du moteur consigne au journal du cycle de vie
/// (`lifecycle-threads-stuck`, `Event::Lifecycle`, lisible par le récepteur qui survit au
/// moteur) les fils de l'ordonnanceur qui ne se sont pas arrêtés à temps.
#[test]
fn engine_drop_reports_stuck_threads() {
    let t = engine_with_ffmpeg();
    let (release, held) = std::sync::mpsc::channel::<()>();
    t.test_occupy_background(held);
    let common::TestEngine { engine, rx, .. } = t;
    drop(engine);
    drop(release);
    let mut stuck = None;
    while let Some(e) = rx.try_recv() {
        if let Event::Lifecycle { message } = e
            && message.message.id == "lifecycle-threads-stuck"
        {
            stuck = Some(message);
        }
    }
    let m = stuck.expect("fils bloqués non consignés");
    let threads = m
        .message
        .params
        .iter()
        .find(|(k, _)| k == "threads")
        .map(|(_, v)| v.clone());
    assert!(
        matches!(&threads, Some(ma_engine::api::ParamValue::Text(t)) if t.contains("ma-bg")),
        "{threads:?}"
    );
}

/// Bases (`.sqlite`) du dossier `dir`.
fn bases_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "sqlite"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Dossier de repli des espaces ouverts par `logs.work_dir` dans un moteur de [`engine_in`] :
/// sous les fichiers du test, absent tant que le test ne le crée pas (jamais le vrai
/// `/var/tmp/media-analyzer-<uid>/work`).
fn fallback_of(t: &TestEngine) -> PathBuf {
    t.files.path().join("fallback").join("work")
}

/// Moteur sur le lecteur factice, dans l'espace `ws` (dossier par défaut de l'essai) ; dossier
/// de repli : [`fallback_of`].
fn engine_in(ws: &Arc<Workspace>, src: &FakeSource) -> TestEngine {
    let config = tempfile::TempDir::new().unwrap();
    let files = tempfile::TempDir::new().unwrap();
    let fallback = files.path().join("fallback").join("work");
    let (engine, rx) = Engine::start(ma_engine::EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: Some(Arc::clone(ws)),
        decoders: Arc::new(ma_decode::fake::FakeFactory::new(src)),
        resolver: Arc::new(FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks {
            registry: Some(common::fake_registry(src)),
            fallback_dir: Some(fallback),
            ..TestHooks::default()
        },
    })
    .unwrap_or_else(|e| panic!("{e:?}"));
    TestEngine {
        engine,
        rx,
        config,
        files,
        workspace: None,
    }
}

fn set_work_dir(t: &TestEngine, dir: &Path) {
    let mut s = t.settings();
    s.logs = Some(ma_engine::api::LogSettings {
        work_dir: Some(dir.to_str().expect("chemin UTF-8").to_owned()),
        export_format: ma_engine::api::ExportFormat::Csv,
    });
    t.set_settings(s).expect("réglages");
}

#[test]
#[ma_trace::covers("SET.LOG.01")]
fn work_dir_setting_applies_to_the_next_open_only() {
    let src = FakeSource::closed_gops(2, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let b_root = tempfile::TempDir::new().unwrap();
    let b = b_root.path().join("work");
    let file = fake_file(t.files.path(), &src);

    let s = t.open(&file, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let in_a = bases_in(a.dir());
    assert_eq!(in_a.len(), 1, "base de la session dans A : {in_a:?}");

    // Changé pendant la session : rien ne bouge, ni la base courante ni le dossier B.
    set_work_dir(&t, &b);
    assert_eq!(bases_in(a.dir()), in_a, "A garde la base courante");
    assert!(
        !b.exists(),
        "set_settings ne touche pas au système de fichiers"
    );
    assert_eq!(t.session().state, SessionState::Ready);

    t.close(s).expect("fermeture");
    let s = t.open(&file, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let in_b = bases_in(&b);
    assert_eq!(in_b.len(), 1, "base du prochain fichier dans B : {in_b:?}");
    let new_in_a: Vec<_> = bases_in(a.dir())
        .into_iter()
        .filter(|p| !in_a.contains(p))
        .collect();
    assert!(new_in_a.is_empty(), "A ne reçoit plus rien : {new_in_a:?}");

    // Ouverture suivante dans le même dossier : même espace (une base de plus, toujours dans B).
    t.close(s).expect("fermeture");
    let s = t.open(&file, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    assert!(
        bases_in(&b).iter().any(|p| !in_b.contains(p)),
        "nouvelle base dans B"
    );
    assert!(
        bases_in(a.dir()).iter().all(|p| in_a.contains(p)),
        "A ne reçoit toujours rien"
    );
}

#[test]
fn unusable_work_dir_fails_the_open_with_a_workspace_error() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let b = t.files.path().join("not-a-dir");
    std::fs::write(&b, b"x").unwrap();
    let file = fake_file(t.files.path(), &src);
    set_work_dir(&t, &b);
    let s = t.open(&file, None);
    let deadline = Instant::now() + WAIT;
    let error = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session,
            state: SessionState::Failed,
            error,
        } = t.rx.recv_timeout(left).expect("événement Failed")
        {
            assert_eq!(session, Some(s));
            break error.expect("erreur");
        }
    };
    assert!(matches!(error, ApiError::Workspace { .. }), "{error:?}");
    let json = serde_json::to_value(&error).unwrap();
    assert_eq!(json["type"], "workspace", "{json}");
    // Message des catalogues partagés (`open-workspace` de `ma-open`, ou un refus du dossier).
    let id = error.message().id;
    assert!(
        id == "open-workspace" || id.starts_with("store-workdir"),
        "{id}"
    );
    assert!(
        bases_in(a.dir()).is_empty(),
        "rien dans le dossier par défaut"
    );
}

/// Fichiers de verrou d'instance (`.lock`) du dossier `dir`.
fn locks_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |it| {
        it.filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "lock"))
            .count()
    })
}

fn clear_work_dir(t: &TestEngine) {
    let mut s = t.settings();
    s.logs = None;
    t.set_settings(s).expect("réglages");
}

/// Ouvre `file` et attend `Ready`.
fn open_ready(t: &TestEngine, file: &Path) -> SessionId {
    let s = t.open(file, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    s
}

/// Attend `cond` (jusqu'à `WAIT`).
fn eventually(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !cond() {
        assert!(Instant::now() < deadline, "{what} : pas en {WAIT:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn relative_work_dir_fails_the_open_with_a_workspace_error() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let file = fake_file(t.files.path(), &src);
    set_work_dir(&t, Path::new("relatif/work"));
    let s = t.open(&file, None);
    assert_eq!(wait_state_any(&t.rx, SessionState::Failed), Some(s));
    let e = t.session().error.expect("erreur");
    assert!(matches!(e, ApiError::Workspace { .. }), "{e:?}");
    assert!(
        !Path::new("relatif").exists(),
        "rien de créé sous le dossier courant"
    );
    assert_eq!(bases_in(a.dir()), Vec::<PathBuf>::new());
}

/// `Failed` attendu (au contraire de [`wait_state`]).
fn wait_state_any(rx: &EventReceiver, state: SessionState) -> Option<SessionId> {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session,
            state: got,
            ..
        } = rx.recv_timeout(left).expect("événement de session")
            && got == state
        {
            return session;
        }
    }
}

/// Le nettoyage du dossier ouvert par `logs.work_dir` (fichiers d'une instance morte) arrive
/// au journal du cycle de vie, comme celui du démarrage.
#[test]
fn new_work_dir_cleanup_reaches_the_lifecycle_journal() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let b_root = tempfile::TempDir::new().unwrap();
    let b = b_root.path().join("work");
    std::fs::create_dir(&b).unwrap();
    std::fs::write(b.join("ma-1-ab-0.sqlite"), b"").unwrap();
    assert_eq!(has(&t, "lifecycle-cleanup-removed"), 0);
    set_work_dir(&t, &b);
    open_ready(&t, &fake_file(t.files.path(), &src));
    assert!(
        !b.join("ma-1-ab-0.sqlite").exists(),
        "base orpheline supprimée"
    );
    let removed: Vec<_> = t
        .lifecycle()
        .messages
        .into_iter()
        .filter(|m| m.message.id == "lifecycle-cleanup-removed")
        .collect();
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert_eq!(
        removed[0].message.params,
        vec![("count".to_owned(), ma_engine::api::ParamValue::UInt(1))]
    );
}

/// Second chemin du nettoyage (dossier ouvert par `logs.work_dir`) : chaque cause a son message
/// au journal, comme au démarrage. Verrou en 0000 (accès refusé), verrou illisible (un dossier
/// porte son nom), base non supprimable (un dossier non vide porte son nom), dossier de repli
/// en 0755 (non sûr). L'accès refusé n'est pas vérifié sous root (qui lit un fichier en 0000).
#[test]
fn work_dir_cleanup_messages_name_their_cause() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let b_root = tempfile::TempDir::new().unwrap();
    let b = b_root.path().join("work");
    std::fs::create_dir(&b).unwrap();
    let root = std::fs::metadata(&b).unwrap().uid() == 0;
    if root {
        eprintln!("accès refusé non vérifié : root lit un verrou en 0000");
    }
    let refused = b.join("ma-3-ef.lock");
    std::fs::write(&refused, b"").unwrap();
    std::fs::set_permissions(&refused, std::fs::Permissions::from_mode(0o000)).unwrap();
    std::fs::create_dir(b.join("ma-1-ab.lock")).unwrap();
    std::fs::create_dir(b.join("ma-2-cd-0.sqlite")).unwrap();
    std::fs::write(b.join("ma-2-cd-0.sqlite").join("x"), b"").unwrap();
    let fallback = fallback_of(&t);
    std::fs::create_dir_all(&fallback).unwrap();
    std::fs::set_permissions(&fallback, std::fs::Permissions::from_mode(0o755)).unwrap();
    set_work_dir(&t, &b);
    open_ready(&t, &fake_file(t.files.path(), &src));
    let count = |id: &str| -> Vec<_> {
        t.lifecycle()
            .messages
            .into_iter()
            .filter(|m| m.message.id == id)
            .map(|m| (m.severity, m.message.params))
            .collect()
    };
    let one = vec![(
        ma_engine::api::Severity::Warning,
        vec![("count".to_owned(), ma_engine::api::ParamValue::UInt(1))],
    )];
    if !root {
        assert_eq!(count("lifecycle-cleanup-refused"), one);
    }
    assert_eq!(count("lifecycle-cleanup-unreadable"), one);
    assert_eq!(count("lifecycle-cleanup-failed"), one);
    assert_eq!(
        count("lifecycle-cleanup-unsafe"),
        vec![(
            ma_engine::api::Severity::Warning,
            vec![(
                "dir".to_owned(),
                ma_engine::api::ParamValue::Text(fallback.to_string_lossy().into_owned())
            )]
        )]
    );
}

/// Dossier de `logs.work_dir` distant qui retombe sur le dossier de repli, celui de l'espace du
/// démarrage (revue finale M6a R-m11) : le repli est signalé une fois, et le nettoyage de ce
/// dossier, déjà rapporté au démarrage, ne l'est pas une seconde fois.
#[test]
fn remote_work_dir_falling_back_on_the_startup_dir_reports_its_cleanup_once() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let files = tempfile::TempDir::new().unwrap();
    let fb_root = tempfile::TempDir::new().unwrap();
    let fb = fb_root.path().join("work");
    std::fs::create_dir(&fb).unwrap();
    {
        // Repli privé : son dossier et son parent en 0700 (`prepare_fallback`).
        use std::os::unix::fs::PermissionsExt;
        for d in [fb_root.path(), fb.as_path()] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
    }
    // Verrou illisible (un dossier porte son nom) : rapporté par chaque nettoyage du dossier.
    std::fs::create_dir(fb.join("ma-1-ab.lock")).unwrap();
    let (ws, report) =
        Workspace::open_with_fs(&fb, &|_| false, &fb_root.path().join("other")).unwrap();
    assert_eq!(report.unreadable.len(), 1);
    let remote_root = tempfile::TempDir::new().unwrap();
    let remote_dir = remote_root.path().join("work");
    let remote_prefix = remote_root.path().to_owned();
    let config = tempfile::TempDir::new().unwrap();
    let (engine, rx) = Engine::start(ma_engine::EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: Some(Arc::new(ws)),
        decoders: Arc::new(ma_decode::fake::FakeFactory::new(&src)),
        resolver: Arc::new(FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks {
            registry: Some(common::fake_registry(&src)),
            cleanup: Some(report),
            fallback_dir: Some(fb.clone()),
            is_remote: Some(Arc::new(move |p: &Path| p.starts_with(&remote_prefix))),
            ..TestHooks::default()
        },
    })
    .unwrap_or_else(|e| panic!("{e:?}"));
    let t = TestEngine {
        engine,
        rx,
        config,
        files,
        workspace: None,
    };
    set_work_dir(&t, &remote_dir);
    open_ready(&t, &fake_file(t.files.path(), &src));
    let ids: Vec<String> = t
        .lifecycle()
        .messages
        .into_iter()
        .map(|m| m.message.id)
        .collect();
    let count = |id: &str| ids.iter().filter(|i| *i == id).count();
    assert_eq!(count("store-workdir-remote"), 1, "{ids:?}");
    assert_eq!(count("lifecycle-cleanup-unreadable"), 1, "{ids:?}");
    assert!(!remote_dir.exists(), "dossier distant jamais créé");
}

/// Retour au dossier par défaut : l'espace personnalisé est lâché (son verrou d'instance part
/// une fois ses bases fermées), la base suivante revient dans A.
#[test]
fn back_to_the_default_work_dir_releases_the_custom_one() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let b_root = tempfile::TempDir::new().unwrap();
    let b = b_root.path().join("work");
    let file = fake_file(t.files.path(), &src);
    assert!(t.custom_workspace().is_none(), "aucun espace personnalisé");
    set_work_dir(&t, &b);
    let s = open_ready(&t, &file);
    assert_eq!(locks_in(&b), 1);
    // Espace personnalisé rendu au binaire (attente du nettoyage à l'arrêt).
    let custom = t.custom_workspace().expect("espace de B");
    assert_eq!(custom.dir(), b.as_path());
    drop(custom);
    t.close(s).expect("fermeture");
    clear_work_dir(&t);
    let before = bases_in(a.dir());
    open_ready(&t, &file);
    assert!(t.custom_workspace().is_none(), "espace de B lâché");
    assert_eq!(
        bases_in(a.dir()).len(),
        before.len() + 1,
        "base revenue dans A"
    );
    eventually("verrou de B rendu", || locks_in(&b) == 0);
    eventually("bases de B supprimées", || bases_in(&b).is_empty());
}

/// Un lien vers le dossier de l'espace du démarrage (ou un chemin avec `..`) désigne ce
/// dossier : pas de second espace, pas de second verrou d'instance.
#[test]
fn work_dir_naming_the_default_through_a_link_reuses_it() {
    let src = FakeSource::closed_gops(1, 4, 0);
    let a = TempWorkspace::new().unwrap();
    let t = engine_in(&a, &src);
    let file = fake_file(t.files.path(), &src);
    let links = tempfile::TempDir::new().unwrap();
    let link = links.path().join("lien");
    std::os::unix::fs::symlink(a.dir(), &link).unwrap();
    let name = a.dir().file_name().unwrap();
    let dotted = a.dir().join("..").join(name);
    for dir in [link, dotted] {
        set_work_dir(&t, &dir);
        let s = open_ready(&t, &file);
        assert_eq!(locks_in(a.dir()), 1, "{}", dir.display());
        assert_eq!(bases_in(a.dir()).len(), 1, "{}", dir.display());
        t.close(s).expect("fermeture");
        eventually("base fermée supprimée", || bases_in(a.dir()).is_empty());
    }
}
