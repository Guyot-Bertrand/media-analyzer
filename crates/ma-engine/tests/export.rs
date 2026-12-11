//! Export du rapport (RPT.EXPORT.01) : CSV machine identique en toute langue, texte lisible qui
//! suit la langue, échappement CSV, aucun fichier partiel laissé (dossier absent, droits,
//! annulation), annulation sous 500 ms, mémoire bornée à 5 M de messages, progression.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use common::{
    TestEngine, WAIT, engine_with_fake_hooks, engine_with_ffmpeg, fake_file, wait_index, wait_job,
    wait_state,
};
use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity as CoreSeverity};
use ma_decode::fake::FakeSource;
use ma_engine::api::{
    AnalysisKind, ApiError, Event, ExportFormat, IoKind, JobInfo, JobKind, JobResult, JobState,
    LaunchPolicy, Locale, NotReadyReason, Reply, ReportCounts, ReportExport, ReportFilter,
    RequestField, SessionId, SessionState, Severity,
};
use ma_engine::{ExportHook, ExportPoint, TestHooks};
use ma_testkit::corpus_file;

/// En-tête fixe du CSV.
const CSV_HEADER: &str = concat!(
    "seq,run,severity,family,sub_family,video,decode_idx,offset,",
    "pid,packet,program,arrival_s,id,params"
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
    let a = t.export_report(s, req).expect("export");
    assert_eq!(a.session, s);
    let end = wait_job(&t.rx, a.value.job, WAIT * 4);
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

/// Retenue d'un export au point `at` : armée (`arm`), elle tient le premier export qui y passe
/// jusqu'à `release`, après avoir signalé `reached` ; désarmée, elle laisse tout passer.
struct Hold {
    armed: Arc<AtomicBool>,
    reached: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}

impl Hold {
    fn new(at: ExportPoint) -> (Hold, ExportHook) {
        let armed = Arc::new(AtomicBool::new(false));
        let (reached_tx, reached) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let flag = Arc::clone(&armed);
        let hook: ExportHook = Arc::new(move |point| {
            if point == at && flag.swap(false, Ordering::SeqCst) {
                let _ = reached_tx.send(());
                let _ = release_rx.lock().unwrap().recv_timeout(WAIT);
            }
        });
        (
            Hold {
                armed,
                reached,
                release,
            },
            hook,
        )
    }

    fn arm(&self) {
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

/// `VmHWM` du processus (pic de mémoire résidente), en octets.
fn vm_hwm() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb: u64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap();
    kb * 1024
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
        fr.contains("Rupture du compteur de continuité sur le PID 257 : attendu"),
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
        assert_eq!(text.lines().nth(4), Some(""), "ligne vide après l'en-tête");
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
        text.contains(",\"v=a,\"\"b\"\"\nc;w=a%3Bb%3Dc%25\"\n"),
        "{text}"
    );
    assert!(text.contains(",\"a,b\","), "{text}");
    let rows = parse_csv(&text);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1][4], "a,b");
    let params = rows[1].last().unwrap();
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
            kind: IoKind::NotFound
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
            kind: IoKind::IsDirectory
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
                kind: IoKind::AccessDenied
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
    std::fs::write("/proc/self/clear_refs", "5")
        .expect("remise à zéro de VmHWM impossible (/proc/self/clear_refs)");
    let before = vm_hwm();
    let path: PathBuf = t.files.path().join("cinq-millions.csv");
    let started = Instant::now();
    let end = export(
        &t,
        s,
        request(&path, ExportFormat::Csv, ReportFilter::default(), None),
    );
    let took = started.elapsed();
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let grown = vm_hwm().saturating_sub(before);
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
