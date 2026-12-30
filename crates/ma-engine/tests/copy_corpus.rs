//! Acceptation de la copie locale (M8g, `COPY.OPEN.01`) : chaque manifeste du corpus, copié en entier par
//! le moteur puis ouvert serveur éteint, donne ce qu'il donnait en ligne. Serveur de test local.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_options, wait_index};
use ma_dash::DateTime;
use ma_engine::TestHooks;
use ma_engine::api::{
    AnalysisKind, ApiError, DashCopyChoiceView, DownloadDest, DownloadRequest, DownloadState,
    Event, FrameItem, FrameRequest, HlsCopyChoice, JobResult, LaunchPolicy, NavMode, ParamValue,
    Reply, ReportFilter, ReportFrom, RunState, SessionId, SessionState,
};
use ma_open::ott::DashClock;
use ma_open::ott::copy::table::{Read, TABLE, read_head};
use ma_store::{RunKind, RunStatus};
use ma_testkit::corpus_file;
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::TestServer;
use ma_testkit::traced;
use ma_trace::covers;

/// Les manifestes du corpus, y compris ceux à défauts.
const MANIFESTS: [&str; 15] = [
    "hls_ts_ref",
    "hls_ts_faults",
    "hls_ts_window",
    "hls_cmaf",
    "dash_template_number",
    "dash_template_time",
    "dash_timeline_number",
    "dash_single_file",
    "dash_list",
    "dash_events",
    "dash_faults",
    "dash_ts",
    "dash_multiperiod",
    "dash_protected",
    "dash_dynamic",
];

/// Seules différences admises, avec leur raison. Liste fermée.
const ONLY_IN_THE_COPY: [&str; 2] = [
    // La copie dit qu'elle en est une.
    "ott-local-copy",
    // Et que son direct est un instantané.
    "ott-local-copy-live",
];

/// Horloge du moteur, mise à l'heure de la copie avant l'ouverture en ligne.
#[derive(Default)]
struct At(Mutex<Option<DateTime>>);

impl DashClock for At {
    fn now(&self) -> DateTime {
        self.0.lock().unwrap().expect("heure de la copie")
    }
}

/// Analyses à la demande, lancées par l'essai des deux côtés : un fMP4 en ligne ne les lance pas seul. Aucune
/// reconstitution : une copie n'en fait pas.
fn engine(downloads: &Path, clock: &Arc<At>) -> TestEngine {
    let t = engine_with_options(|o| {
        o.downloads_dir = Some(downloads.to_owned());
        o.test = TestHooks {
            dash_clock: Some(Arc::clone(clock) as Arc<dyn DashClock>),
            ..TestHooks::default()
        };
    });
    let mut st = t.settings();
    st.analysis.launch = LaunchPolicy::OnDemand;
    st.ott.get_or_insert_default().reconstruct = false;
    t.set_settings(st).expect("réglages");
    t
}

fn value<T>(t: &TestEngine, r: Result<Reply<T>, ApiError>, into: fn(JobResult) -> Option<T>) -> T {
    let (session, job) = match r.expect("réponse") {
        Reply::Ready { value, .. } => return value,
        Reply::Deferred { session, job } => (session, job),
    };
    let deadline = Instant::now() + WAIT;
    loop {
        match t.job_result(session, job) {
            Ok(a) => return into(a.value).expect("genre du résultat"),
            Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("résultat différé : {e:?}"),
        }
    }
}

/// Tout le contenu de `url`, copié ; rend le manifeste racine de la copie.
fn copied(t: &TestEngine, url: &str) -> PathBuf {
    let dash = Path::new(url).extension().is_some_and(|e| e == "mpd");
    let request = DownloadRequest {
        url: url.to_owned(),
        dest: DownloadDest::Downloads,
        hls: (!dash).then_some(HlsCopyChoice {
            variants: None,
            audio: true,
            iframe: true,
        }),
        dash: dash.then_some(DashCopyChoiceView {
            reps: None,
            audio: true,
            text: true,
            images: true,
        }),
        folder: None,
    };
    let id = t.download_start(request).expect("copie lancée");
    let deadline = Instant::now() + WAIT;
    loop {
        let info = t.download_info(id).expect("copie");
        match info.state {
            DownloadState::Done => return info.path.expect("manifeste").into(),
            DownloadState::Running => assert!(Instant::now() < deadline, "copie sans fin"),
            _ => panic!("copie en échec : {info:?}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Heure écrite dans la table de la copie.
fn copied_at(manifest: &Path) -> DateTime {
    let table = std::fs::File::open(manifest.with_file_name(TABLE)).expect("table");
    match read_head(std::io::BufReader::new(table)) {
        Read::Good(head) => head.at,
        other => panic!("{other:?}"),
    }
}

/// Attend que `s` soit prête, ou rend la cause de son échec.
fn settled(t: &TestEngine, s: SessionId) -> Result<(), String> {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session,
            state,
            error,
        } = t.rx.recv_timeout(left).expect("session jamais prête")
            && session == Some(s)
        {
            match state {
                SessionState::Ready => return Ok(()),
                SessionState::Failed => return Err(format!("{error:?}")),
                _ => {}
            }
        }
    }
}

/// Lance toutes les analyses de `s` et attend leur fin, contrôle du manifeste compris ; rend leurs genres.
fn analyzed(t: &TestEngine, s: SessionId) -> Vec<AnalysisKind> {
    let all = t.analyses(s).expect("analyses").value.analyses;
    let kinds: Vec<_> = all
        .iter()
        .filter(|a| a.available && a.kind != AnalysisKind::Manifest)
        .map(|a| a.kind)
        .collect();
    if !kinds.is_empty() {
        t.start_analysis(s, kinds.clone()).expect("lancement");
    }
    let deadline = Instant::now() + WAIT;
    loop {
        let now = t.analyses(s).expect("analyses").value.analyses;
        let state = |k: AnalysisKind| {
            let a = now.iter().find(|a| a.kind == k).expect("genre");
            a.current.map(|r| r.state)
        };
        let wanted = kinds.iter().copied().chain([AnalysisKind::Manifest]);
        let states: Vec<_> = wanted.map(|k| (k, state(k))).collect();
        // Le contrôle est fini avant que ses derniers messages soient dans la base de la session.
        let media = t.test_media(s).expect("média");
        let run = media.store().run_info(RunKind::Manifest).expect("base");
        let written = run.is_some_and(|r| r.status == RunStatus::Complete);
        if written && states.iter().all(|s| s.1 == Some(RunState::Complete)) {
            media.store().flush().expect("base");
            return kinds;
        }
        let ended =
            |s: &Option<RunState>| matches!(s, Some(RunState::Failed | RunState::Cancelled));
        assert!(!states.iter().any(|s| ended(&s.1)), "{states:?}");
        assert!(Instant::now() < deadline, "analyses sans fin : {states:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Messages du rapport, sans leur rang ni leur numéro d'analyse, triés : les passes finissent dans un ordre
/// quelconque.
fn messages(t: &TestEngine, s: SessionId) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = ReportFrom::Start;
    loop {
        let page = t.report_page(s, ReportFilter::default(), from, 500);
        let rows = value(t, page, JobResult::into_report_page).rows;
        let Some(last) = rows.last() else { break };
        from = ReportFrom::After { seq: last.seq };
        for mut row in rows {
            (row.seq, row.run) = (0, 0);
            // L'ordre des paramètres n'a pas de sens.
            row.description.params.sort_by(|a, b| a.0.cmp(&b.0));
            out.push(serde_json::to_string(&row).expect("ligne"));
        }
    }
    out.sort_unstable();
    out
}

fn images(t: &TestEngine, s: SessionId, video: u32) -> Vec<FrameItem> {
    let mut out: Vec<FrameItem> = Vec::new();
    loop {
        let at = u32::try_from(out.len()).unwrap();
        let window = t.frames_window(s, video, NavMode::All, at, 100);
        let window = value(t, window, JobResult::into_frames_window);
        if window.items.is_empty() {
            assert_eq!(at, window.published, "liste coupée");
            return out;
        }
        out.extend(window.items);
    }
}

/// Empreinte de l'image décodée `pres_idx`, ou la cause de son échec.
fn decoded(t: &TestEngine, s: SessionId, video: u32, pres_idx: u32) -> String {
    let request = FrameRequest {
        video,
        pres_idx,
        region: None,
        out_width: 320,
        out_height: 180,
    };
    let ticket = match t.request_frame(s, request) {
        Ok(a) => a.value,
        Err(e) => return format!("{e:?}"),
    };
    let deadline = Instant::now() + WAIT;
    loop {
        match t.wait_frame(s, ticket, Duration::from_millis(50)) {
            Ok(a) if a.value.is_some() => break,
            Ok(_) => assert!(Instant::now() < deadline, "image sans fin"),
            Err(e) => return format!("{e:?}"),
        }
    }
    let pixels = t.frame_pixels(s, ticket).expect("pixels").expect("gardés");
    let planes = pixels.planes().concat();
    let sha = ma_open::ott::copy::table::fingerprint(&planes);
    format!("{} octets, {sha:02x?}", planes.len())
}

/// Ce qu'une session montre.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    opening: String,
    kinds: Vec<AnalysisKind>,
    messages: Vec<String>,
    images: Vec<FrameItem>,
    decoded: Vec<(u32, String)>,
}

fn shown(t: &TestEngine, s: SessionId) -> Shown {
    if let Err(opening) = settled(t, s) {
        return Shown {
            opening,
            ..Shown::default()
        };
    }
    wait_index(t, &t.rx);
    let kinds = analyzed(t, s);
    let mut out = Shown {
        kinds,
        messages: messages(t, s),
        ..Shown::default()
    };
    if let Some(video) = t.session().file.and_then(|f| f.video) {
        out.images = images(t, s, video);
        let last = u32::try_from(out.images.len()).unwrap().checked_sub(1);
        for at in last.map_or(vec![], |last| vec![0, last / 2, last]) {
            out.decoded.push((at, decoded(t, s, video, at)));
        }
    }
    out
}

/// Tout ce que montre un manifeste : lui-même, chaque variante ou Representation, chaque rendu.
fn whole(t: &TestEngine, open: SessionId) -> BTreeMap<String, Shown> {
    let mut all = BTreeMap::from([("manifeste".to_owned(), shown(t, open))]);
    let summary = value(t, t.variants(open), JobResult::into_variants);
    let mut from = open;
    for v in &summary.variants {
        from = t.analyze_variant(from, Some(v.variant)).expect("variante");
        all.insert(format!("variante {}", v.variant), shown(t, from));
    }
    for r in &summary.renditions {
        from = t.analyze_rendition(from, r.rendition).expect("rendu");
        all.insert(format!("rendu {}", r.rendition), shown(t, from));
    }
    all
}

/// Ce que `these` a de plus que `others`, chaque message comptant autant de fois qu'il est là.
fn more(these: &[String], others: &[String]) -> Vec<String> {
    let mut left = others.to_vec();
    let mut out = these.to_vec();
    out.retain(|m| match left.iter().position(|o| o == m) {
        Some(at) => {
            left.swap_remove(at);
            false
        }
        None => true,
    });
    out
}

/// Écarts entre le contenu en ligne et sa copie, un par ligne.
fn gaps(
    name: &str,
    online: &BTreeMap<String, Shown>,
    copy: &BTreeMap<String, Shown>,
) -> Vec<String> {
    let mut out = Vec::new();
    let names = |m: &BTreeMap<String, Shown>| m.keys().cloned().collect::<Vec<_>>();
    if names(online) != names(copy) {
        out.push(format!("{name} : {:?} / {:?}", names(online), names(copy)));
    }
    for (part, a) in online {
        let Some(b) = copy.get(part) else { continue };
        let at = format!("{name}, {part}");
        if (&a.opening, &a.kinds) != (&b.opening, &b.kinds) {
            out.push(format!(
                "{at} : {:?} {:?} / {:?} {:?}",
                a.opening, a.kinds, b.opening, b.kinds
            ));
        }
        for (side, these, others) in [
            ("en ligne", &a.messages, &b.messages),
            ("copie", &b.messages, &a.messages),
        ] {
            let more = more(these, others).into_iter();
            out.extend(more.map(|m| format!("{at}, {side} seulement : {m}")));
        }
        if a.images.len() != b.images.len() {
            out.push(format!(
                "{at} : {} images / {}",
                a.images.len(),
                b.images.len()
            ));
        }
        let differing = a.images.iter().zip(&b.images).find(|(x, y)| x != y);
        out.extend(differing.map(|(x, y)| format!("{at} : {x:?} / {y:?}")));
        if a.decoded != b.decoded {
            out.push(format!("{at} : {:?} / {:?}", a.decoded, b.decoded));
        }
    }
    out
}

/// Manifeste `master` en ligne, puis sa copie serveur éteint : les écarts, et ce qui a été comparé.
fn compared(name: &str, master: &Path) -> (Vec<String>, BTreeMap<String, Shown>) {
    let server = TestServer::start(master.parent().unwrap().to_owned());
    let url = server.url(master.file_name().unwrap().to_str().unwrap());
    let dest = tempfile::tempdir().unwrap();
    let clock = Arc::new(At::default());
    let t = engine(dest.path(), &clock);
    let root = copied(&t, url.as_str());
    *clock.0.lock().unwrap() = Some(copied_at(&root));

    let s = t.open_url(url.as_str()).expect("ouverture en ligne");
    let online = whole(&t, s);
    drop(server);
    // Une copie ne lit pas l'horloge du moteur : la sienne est dans sa table.
    *clock.0.lock().unwrap() = None;
    let s = t.open(&root, None);
    let mut copy = whole(&t, s);
    // Admises, donc exigées : la copie se dit copie, et instantané si le contenu est en direct.
    // `hls_ts_faults` a une playlist sans `EXT-X-ENDLIST`, donc en direct pour l'application.
    let live = [
        "hls_ts_window",
        "hls_ts_faults",
        "dash_dynamic",
        STARTED_NOW,
    ]
    .contains(&name);
    for (part, shown) in &mut copy {
        for (id, expected) in ONLY_IN_THE_COPY.into_iter().zip([true, live]) {
            let of = |m: &String| m.contains(&format!("\"id\":\"{id}\""));
            let said = shown.messages.iter().any(of);
            assert_eq!(said, expected, "{name}, {part} : {id}");
            shown.messages.retain(|m| !of(m));
        }
    }
    (gaps(name, &online, &copy), online)
}

/// `dash_dynamic` commencé il y a 20 s, l'âge auquel son MPD a été publié : ses fenêtres dépendent de l'heure.
const STARTED_NOW: &str = "dash_dynamic, en cours";

fn started_now() -> DashFixture {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap();
    let start = i128::try_from(now.as_nanos()).unwrap() - 20_000_000_000;
    let start = ma_dash::format_datetime(DateTime { unix_ns: start });
    let mut spec = DashSpec::new("dash_dynamic");
    spec.edits = vec![MpdEdit::Replace {
        from: "availabilityStartTime=\"2026-01-01T00:00:00Z\"".into(),
        to: format!("availabilityStartTime=\"{start}\""),
    }];
    DashFixture::build(&spec)
}

/// Manifestes dont une vidéo s'ouvre d'office avec eux ; les autres ne montrent d'images que par variante.
const OPENS_A_VIDEO: [&str; 3] = ["dash_multiperiod", "dash_protected", "hls_ts_window"];

/// L'essai a porté sur des images décodées, toutes les analyses de la vidéo faites, pour chaque variante. Un
/// rendu est de l'audio, sans image : ses messages seuls sont comparés.
fn worth_comparing(name: &str, online: &BTreeMap<String, Shown>) {
    assert!(online.len() >= 2, "{name} : {:?}", online.keys());
    for (part, s) in online {
        let pictures = match part.split(' ').next() {
            Some("rendu") => false,
            Some("manifeste") => OPENS_A_VIDEO.contains(&name),
            _ => true,
        };
        assert_eq!(!s.images.is_empty(), pictures, "{name}, {part}");
        if !pictures {
            continue;
        }
        assert!(!s.messages.is_empty() || name == "hls_cmaf", "{name}");
        for kind in [
            AnalysisKind::Syntax,
            AnalysisKind::Timing,
            AnalysisKind::Buffers,
        ] {
            assert!(
                s.kinds.contains(&kind) || name == "dash_protected",
                "{name} : {:?}",
                s.kinds
            );
        }
        let seen: BTreeSet<_> = s.decoded.iter().map(|d| &d.1).collect();
        let pictures = seen.iter().filter(|d| d.contains(" octets, ")).count();
        // Chiffrées, aucune ne se décode ; sinon trois images différentes.
        let expected = if name == "dash_protected" { 0 } else { 3 };
        assert_eq!(pictures, expected, "{name} : {:?}", s.decoded);
    }
}

/// Pour chaque manifeste du corpus, l'ouverture en ligne et celle de sa copie, serveur éteint, donnent les
/// mêmes messages, les mêmes images et les mêmes pixels, pour chaque variante et chaque rendu.
#[covers("COPY.OPEN.01")]
#[test]
fn every_corpus_manifest_gives_the_same_result() {
    let now = started_now();
    let mut all = MANIFESTS.map(|name| (name, corpus_file(name))).to_vec();
    all.push((STARTED_NOW, now.mpd.clone()));
    let left = Mutex::new(all);
    let out = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let next = left.lock().unwrap().pop();
                    let Some((name, master)) = next else { return };
                    let (gaps, online) = compared(name, &master);
                    worth_comparing(name, &online);
                    out.lock().unwrap().extend(gaps);
                }
            });
        }
    });
    let gaps = out.into_inner().unwrap();
    assert!(
        gaps.is_empty(),
        "{} écarts :\n{}",
        gaps.len(),
        gaps.join("\n")
    );
}

/// Dossier des copies trafiquées que le processus suivi doit ouvrir.
const TAMPERED: &str = "MA_TEST_TAMPERED_COPIES";

/// Ce que dit le moteur de la copie de manifeste `root` : message, et paramètres `fault` et `line`.
fn refused(t: &TestEngine, root: &Path) -> String {
    let s = t.open(root, None);
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = t.rx.recv_timeout(left).expect("issue de l'ouverture");
        match e {
            Event::Session {
                session,
                state: SessionState::Failed,
                error,
            } if session == Some(s) => {
                let message = error.expect("cause").message();
                let of = |key: &str| {
                    let value = message.params.iter().find(|p| p.0 == key).map(|p| &p.1);
                    match value {
                        Some(ParamValue::Text(v)) => v.clone(),
                        Some(ParamValue::UInt(v)) => v.to_string(),
                        other => format!("{other:?}"),
                    }
                };
                return format!("{} {} {}", message.id, of("fault"), of("line"));
            }
            Event::Session {
                session,
                state: SessionState::Ready,
                ..
            } if session == Some(s) => return "ouverte".to_owned(),
            _ => {}
        }
    }
}

/// Copie de la copie `good`, sa table remplacée par `table`.
fn tampered(good: &Path, dir: &Path, table: &str) {
    for sub in ["", "origine", "v1", "v2"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
        for f in std::fs::read_dir(good.join(sub)).unwrap() {
            let f = f.unwrap();
            if f.file_type().unwrap().is_file() {
                std::fs::copy(f.path(), dir.join(sub).join(f.file_name())).unwrap();
            }
        }
    }
    std::fs::write(dir.join(TABLE), table).unwrap();
}

/// Range dans `cases` une copie par défaut de table, chacun menant à un témoin de `outside` quand il le peut ;
/// rend ce que le moteur doit en dire.
fn tampered_copies(good: &Path, cases: &Path, outside: &Path) -> BTreeSet<String> {
    let text = std::fs::read_to_string(good.join(TABLE)).unwrap();
    // Témoins : les vrais fichiers, qui s'ouvriraient sans erreur s'ils étaient suivis.
    for (from, to) in [
        ("v1/seg-00001.ts", "seg-00001.ts"),
        ("origine/master.m3u8", "master.m3u8"),
        (TABLE, TABLE),
    ] {
        std::fs::copy(good.join(from), outside.join(to)).unwrap();
    }
    let line = |of: &str| 1 + text[..text.find(of).expect(of)].matches('\n').count();
    let seg = "\tv1/seg-00001.ts\t";
    let original = "\torigine/master.m3u8\t";
    let first = text.lines().find(|l| l.contains(seg)).unwrap();
    let address = first.split('\t').nth(3).unwrap();
    let at = line(first);
    let shown = outside.display();
    let long = format!(
        "distant\t-\t-\thttp://exemple.invalid/{}\t=\n",
        "a".repeat(10_000)
    );
    let changed = |from: &str, to: &str| text.replacen(from, to, 1);
    let witness = first.replace(address, &format!("file://{shown}/seg-00001.ts"));
    let mut expected = BTreeSet::new();
    for (name, table, fault, line) in [
        (
            "version",
            changed("correspondance 1", "correspondance 2"),
            "version",
            0,
        ),
        ("longue", text.clone() + &long, "too_large", 0),
        ("ligne", changed(first, &witness), "line", at),
        (
            "nom",
            changed(seg, "\t../../dehors/seg-00001.ts\t"),
            "name",
            at,
        ),
        (
            "absolu",
            changed(seg, &format!("\t{shown}/seg-00001.ts\t")),
            "name",
            at,
        ),
        (
            "original",
            changed(original, "\t../../dehors/master.m3u8\t"),
            "name",
            line(original),
        ),
        (
            "double",
            changed(seg, "\tv1/seg-00002.ts\t"),
            "duplicate",
            at + 1,
        ),
        ("empreinte", text.clone(), "fingerprint", 0),
        ("lien", text.clone(), "link", 0),
        ("droits", text.clone(), "denied", 0),
    ] {
        tampered(good, &cases.join(name), &table);
        expected.insert(format!("{name} open-copy-table {fault} {line}"));
    }
    // Un original et une table remplacés par un lien vers leur jumeau ; une table illisible.
    for (at, to) in [
        ("empreinte/origine/master.m3u8", "master.m3u8"),
        ("lien/correspondance.txt", TABLE),
    ] {
        std::fs::remove_file(cases.join(at)).unwrap();
        std::os::unix::fs::symlink(outside.join(to), cases.join(at)).unwrap();
    }
    let table = cases.join("droits").join(TABLE);
    std::fs::set_permissions(&table, std::fs::Permissions::from_mode(0o0)).unwrap();
    if std::fs::File::open(&table).is_ok() {
        // Droits sans effet (root) : ce cas ne se produit pas.
        std::fs::remove_dir_all(cases.join("droits")).unwrap();
        expected.retain(|e| !e.starts_with("droits "));
    }
    tampered(good, &cases.join("bonne"), &text);
    expected.insert("bonne ouverte".to_owned());
    expected
}

/// Chaque défaut d'une table refuse l'ouverture, avec sa cause, et rien de ce qu'elle désigne hors de la copie n'est
/// ouvert ni essayé : le moteur tourne dans un processus suivi par `strace`.
#[covers("COPY.TABLE.01")]
#[test]
fn tampered_table_through_the_engine() {
    if let Some(dir) = std::env::var_os(TAMPERED) {
        let t = engine(Path::new(&dir), &Arc::new(At::default()));
        for case in std::fs::read_dir(&dir).unwrap() {
            let case = case.unwrap();
            let said = refused(&t, &case.path().join("master.m3u8"));
            println!("CAS {} {said}", case.file_name().display());
        }
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let tmp = tmp.path().canonicalize().unwrap();
    let [cases, outside, dest] = ["cas", "dehors", "copie"].map(|n| tmp.join(n));
    for dir in [&cases, &outside, &dest] {
        std::fs::create_dir(dir).unwrap();
    }
    let master = corpus_file("hls_ts_ref");
    let server = TestServer::start(master.parent().unwrap().to_owned());
    let t = engine(&dest, &Arc::new(At::default()));
    let good = copied(&t, server.url("master.m3u8").as_str());
    let expected = tampered_copies(good.parent().unwrap(), &cases, &outside);

    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "tampered_table_through_the_engine",
            "--nocapture",
        ])
        .env(TAMPERED, &cases);
    let done = traced(&child, WAIT).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(done.status.success(), "{}", done.output);
    let said: BTreeSet<String> = (done.output.lines())
        .filter_map(|l| l.split_once("CAS ").map(|c| c.1.to_owned()))
        .collect();
    assert_eq!(said, expected);
    // `strace` a vu chaque table demandée (le lien, lui, est reconnu sans être ouvert), et la bonne copie
    // ouverte ; jamais un témoin.
    let asked = |p: &PathBuf| {
        done.trace
            .tried
            .iter()
            .chain(&done.trace.opened)
            .any(|t| t == p)
    };
    for case in std::fs::read_dir(&cases).unwrap() {
        let table = case.unwrap().path().join(TABLE);
        let seen = asked(&table) || table.is_symlink();
        assert!(seen, "{}", table.display());
    }
    assert!(asked(&cases.join("bonne/origine/master.m3u8")));
    let out = done.trace.outside(&outside, Path::new("/absent"));
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(done.trace.connected, []);
}
