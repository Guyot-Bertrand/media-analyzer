//! Export de diagnostic (DIAG.EXPORT.01, DIAG.PRIV.01) : aucun nom réel ni octet de charge dans le fichier,
//! même avec des entrées hostiles ; session en échec, en cours d'indexation, sans TS ; paquets décrits autour
//! d'une image ; aucun décodage lancé ; taille bornée ; annulation sans fichier.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use common::{
    FAKE_TRACK, FakeIndexing, TestEngine, WAIT, engine_with_fake, engine_with_fake_hooks,
    engine_with_ffmpeg, engine_with_hooks, fake_file, fake_file_with, wait_index, wait_job,
    wait_state,
};
use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity};
use ma_decode::fake::FakeSource;
use ma_engine::api::{
    ApiError, DIAG_AROUND_PACKETS, DIAG_FIRST_PACKETS, DIAG_MAX_BYTES, DiagnosticExport,
    DiagnosticPicture, Event, FrameRequest, IoKind, JobState, Locale, SessionId, SessionState,
};
use ma_engine::{ExportHook, ExportPoint, TestHooks};
use ma_testkit::corpus_file;
use ma_testkit::cut::{SourcePicture, drop_packets, picture_map, split_heads};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::TestServer;
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_trace::covers;

const VIDEO: u32 = VIDEO_PID as u32;
const PACKET: usize = 188;

// ------------------------------------------------------------------------------ outils

fn request(path: &Path, picture: Option<(u32, u32)>, lang: Locale) -> DiagnosticExport {
    DiagnosticExport {
        path: path.to_str().unwrap().to_owned(),
        picture: picture.map(|(video, pres_idx)| DiagnosticPicture { video, pres_idx }),
        lang: Some(lang),
    }
}

fn export_in(t: &TestEngine, s: SessionId, picture: Option<(u32, u32)>, lang: Locale) -> String {
    let path = t.files.path().join("diagnostic.txt");
    let _ = std::fs::remove_file(&path);
    let a = t
        .export_diagnostic(s, request(&path, picture, lang))
        .unwrap();
    assert_eq!(a.session, s);
    let end = wait_job(&t.rx, a.value.job, WAIT);
    assert_eq!(end.state, JobState::Done, "{end:?}");
    std::fs::read_to_string(path).unwrap()
}

fn export(t: &TestEngine, s: SessionId, picture: Option<(u32, u32)>) -> String {
    export_in(t, s, picture, Locale::Fr)
}

fn open_at(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

fn open(t: &TestEngine, ts: &[u8]) -> SessionId {
    let path = t.files.path().join("t.ts");
    std::fs::write(&path, ts).unwrap();
    open_at(t, &path)
}

fn has(text: &str, what: &str) {
    assert!(
        text.contains(what),
        "« {what} » absent de :\n{}",
        head(text)
    );
}

fn head(text: &str) -> String {
    text.lines().take(80).collect::<Vec<_>>().join("\n")
}

fn hex(bytes: &[u8], sep: &str) -> String {
    let all: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    all.join(sep)
}

/// Parties de `s` en base64 qui ne dépendent pas de ce qui l'entoure, pour chacun des trois cadrages.
fn base64(s: &str) -> Vec<String> {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    (0..3)
        .map(|skip| {
            s.as_bytes()[skip..]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|c| {
                    let v = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
                    [18, 12, 6, 0].map(|k| char::from(ABC[(v >> k) as usize & 63]))
                })
                .collect()
        })
        .collect()
}

/// `witness` n'est dans `text` sous aucune forme : clair, encodé d'URL, hexadécimal, base64.
fn absent(text: &str, witness: &str) {
    let low = text.to_lowercase();
    let mut forms = vec![
        witness.to_lowercase(),
        hex(witness.as_bytes(), ""),
        hex(witness.as_bytes(), " "),
        format!("%{}", hex(witness.as_bytes(), "%")),
    ];
    forms.extend(base64(witness).iter().map(|b| b.to_lowercase()));
    for f in forms {
        let at = low.lines().find(|l| l.contains(&f));
        assert!(at.is_none(), "{witness} ({f}) : {at:?}");
    }
}

/// `word` n'est pas un mot de `text`.
fn no_word(text: &str, word: &str) {
    let found = text
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .any(|w| w.eq_ignore_ascii_case(word));
    assert!(!found, "nom de la machine ou de son utilisateur");
}

fn real_names_absent(text: &str) {
    for f in ["/etc/hostname", "/proc/sys/kernel/hostname"] {
        if let Ok(name) = std::fs::read_to_string(f)
            && name.trim().len() > 1
        {
            no_word(text, name.trim());
        }
    }
    for v in ["USER", "LOGNAME"] {
        if let Ok(name) = std::env::var(v)
            && name.len() > 1
        {
            no_word(text, &name);
        }
    }
    if let Ok(home) = std::env::var("HOME")
        && home.len() > 1
    {
        assert!(!text.contains(&home), "dossier personnel");
    }
}

/// Message hostile : tous les paramètres possibles d'un message d'un manifeste ou d'un flux.
const HOSTILE: MsgDef = MsgDef {
    id: "hls-malformed-attribute",
    params: &["url", "host", "detail", "value", "scheme", "path"],
};

// ---------------------------------------------------------------------------- vie privée

const OPENED_BEFORE: &str = "Temoinancien";
const FOLDER: &str = "Temoindossier";
const FILE: &str = "Temoinfichier";
const PROVIDER: &str = "Temoinfournisseur";
const SERVICE: &str = "Temoinservice";
const RENDITION: &str = "Temoinrendu";
const USER: &str = "Temoinidentifiant";
const PASSWORD: &str = "Temoinpasse";
const TOKEN: &str = "Temoinjeton";
const HOST: &str = "temoinhote";
const JOURNAL: &str = "Temoinjournal";
const WITNESSES: [&str; 11] = [
    OPENED_BEFORE,
    FOLDER,
    FILE,
    PROVIDER,
    SERVICE,
    RENDITION,
    USER,
    PASSWORD,
    TOKEN,
    HOST,
    JOURNAL,
];

fn hostile_engine() -> TestEngine {
    engine_with_hooks(TestHooks {
        cleanup: Some(ma_store::CleanupReport {
            unsafe_dirs: vec![format!("/home/demo/{JOURNAL}").into()],
            ..ma_store::CleanupReport::default()
        }),
        ..TestHooks::default()
    })
}

/// Pousse au rapport des messages dont chaque texte porte des témoins.
fn hostile_messages(t: &TestEngine, s: SessionId) {
    let media = t.test_media(s).unwrap();
    let mut sink = media.store().message_sink();
    let url = format!(
        "https://{USER}:{PASSWORD}@{HOST}.example:81/{FOLDER}/{FILE}.ts?{TOKEN}={TOKEN}#{TOKEN}"
    );
    let mut m = Message::new(&HOSTILE, Severity::Error, Family::Hls, "hls");
    for (name, v) in [
        ("url", url.clone()),
        ("host", format!("{HOST}.example")),
        ("detail", format!("{SERVICE} : {url}")),
        ("value", format!("http://{USER}:{PASSWORD}@[{HOST}/{FILE}")),
        ("scheme", format!("urn:{SERVICE}:{FILE}")),
        ("path", format!("/home/demo/{FOLDER}/{FILE}.ts")),
    ] {
        m = m.param(name, Param::Text(v));
    }
    sink.push(m);
    sink.flush().unwrap();
    media.store().flush().unwrap();
}

/// Témoins dans chaque entrée qui peut porter un nom : fichier et dossier, fichier ouvert avant, tables du
/// flux, manifeste, URL avec identifiants et jeton, messages, journal ; et la machine elle-même.
#[covers("DIAG.PRIV.01")]
#[test]
fn no_real_name_in_the_file() {
    let t = hostile_engine();
    let dir = t.files.path().join(FOLDER);
    std::fs::create_dir(&dir).unwrap();
    let ts = std::fs::read(corpus_file("ts_ref")).unwrap();
    let id = picture_ids(&ts);
    let sdt = ma_ts::testutil::sdt(id, 1, &[(1, PROVIDER, SERVICE)]);
    let ts = ma_ts::testutil::replace_psi(&ts, 0x11, &[sdt]).unwrap();
    let before = dir.join(format!("{OPENED_BEFORE}.ts"));
    std::fs::write(&before, &ts).unwrap();
    open_at(&t, &before);
    let path = dir.join(format!("{FILE}.ts"));
    std::fs::write(&path, &ts).unwrap();
    let s = open_at(&t, &path);
    let shown = format!("{:?}", t.structure(s).unwrap());
    assert!(
        shown.contains(SERVICE) && shown.contains(PROVIDER),
        "{shown}"
    );
    hostile_messages(&t, s);
    let text = export(&t, s, Some((VIDEO, 3)));
    for w in WITNESSES {
        absent(&text, w);
    }
    real_names_absent(&text);
    // Ce qui les remplace, et la même valeur sous le même nom.
    has(&text, "file=dossier-1/fichier-1");
    has(&text, "service=texte-");
    has(&text, "url=https://identifiants@hote-1:port/");
    has(&text, "host=hote-1");
    has(&text, "id=lifecycle-cleanup-unsafe dir=dossier-");

    // Manifeste ouvert par une URL à identifiants et jeton.
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.audio_rendition = Some(RENDITION.to_owned());
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let mut url = server.url(fx.master());
    url.set_username(USER).unwrap();
    url.set_password(Some(PASSWORD)).unwrap();
    url.set_query(Some(&format!("k={TOKEN}")));
    let s = t.open_url(url.as_str()).unwrap();
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    hostile_messages(&t, s);
    let text = export(&t, s, Some((VIDEO, 3)));
    for w in WITNESSES {
        absent(&text, w);
    }
    real_names_absent(&text);
    assert!(!text.contains("127.0.0.1") && !text.contains(&server.port().to_string()));
    has(&text, "rendition=0 kind=audio name=texte-");
    has(&text, "packet=0 ");
}

/// `transport_stream_id` de la PAT de `ts`.
fn picture_ids(ts: &[u8]) -> u16 {
    let pat = ts
        .as_chunks::<PACKET>()
        .0
        .iter()
        .find(|p| p[1] & 0x5F == 0x40 && p[2] == 0)
        .unwrap();
    // Charge sans champ d'adaptation : pointeur, puis table_id, longueur, transport_stream_id.
    u16::from_be_bytes([pat[8], pat[9]])
}

/// Vidéo et son remplis d'un motif : aucune suite de 4 octets n'en ressort, en hexadécimal ni en décimal.
#[covers("DIAG.PRIV.01")]
#[test]
fn no_payload_byte() {
    const PATTERN: [u8; 4] = [0xD7, 0x5C, 0xA3, 0x6E];
    let mut ts = std::fs::read(corpus_file("h264_720p_nob")).unwrap();
    let mut filled = 0;
    for p in ts.as_chunks_mut::<PACKET>().0 {
        let pid = u16::from_be_bytes([p[1] & 0x1F, p[2]]);
        let start = if p[3] & 0x20 != 0 {
            5 + usize::from(p[4])
        } else {
            4
        };
        // Tables et bourrage laissés ; la vidéo garde le début de chaque PES (en-têtes et 1re tranche).
        let first = p[1] & 0x40 != 0;
        if pid < 0x100 || pid == 0x1FFF || pid >= 0x1000 || (first && pid == VIDEO_PID) {
            continue;
        }
        let from = start + if first { 20 } else { 0 };
        for (i, b) in p.iter_mut().enumerate().skip(from) {
            *b = PATTERN[i % 4];
            filled += 1;
        }
    }
    assert!(filled > 100_000);
    let t = engine_with_ffmpeg();
    let s = open(&t, &ts);
    let text = export(&t, s, Some((VIDEO, 40))).to_lowercase();
    has(&text, "packet=0 ");
    for k in 0..4 {
        let run = [0, 1, 2, 3].map(|i| PATTERN[(k + i) % 4]);
        let dec = run.map(|b| b.to_string());
        for f in [
            hex(&run, ""),
            hex(&run, " "),
            hex(&run, ","),
            hex(&run, ":"),
            dec.join(" "),
            dec.join(","),
            u32::from_be_bytes(run).to_string(),
            u32::from_le_bytes(run).to_string(),
        ] {
            assert!(!text.contains(&f), "{f}");
        }
    }
}

// ------------------------------------------------------------------------------- contenu

fn wait_failed(t: &TestEngine, s: SessionId) {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if let Event::Session {
            session: Some(got),
            state: SessionState::Failed,
            ..
        } = t.rx.recv_timeout(left).expect("échec attendu")
            && got == s
        {
            return;
        }
    }
}

/// Fichier sans vidéo, puis URL injoignable à identifiants : l'erreur est dite sans son texte, les paquets
/// du fichier local sont lus ; session fermée ou remplacée : refusé.
#[covers("DIAG.EXPORT.01", "DIAG.PRIV.01")]
#[test]
fn failed_open_still_exports() {
    let t = engine_with_ffmpeg();
    let ts = std::fs::read(corpus_file("ts_ref")).unwrap();
    // Plus de vidéo déclarée : un flux privé à sa place.
    let private = ma_ts::testutil::pmt(1, 1, VIDEO_PID, &[], &[(0x06, VIDEO_PID, &[])]);
    let path = t.files.path().join(format!("{FILE}.ts"));
    std::fs::write(
        &path,
        ma_ts::testutil::replace_psi(&ts, 0x1000, &[private]).unwrap(),
    )
    .unwrap();
    let first = t.open(&path, None);
    wait_failed(&t, first);
    let text = export(&t, first, None);
    has(&text, "state=failed");
    has(&text, "error=unsupported reason=no_video");
    // Quel flux est une vidéo n'est pas connu : ses unités ne sont pas cherchées, et c'est dit.
    has(&text, "units=unavailable reason=not-open");
    has(&text, "packet=0 ");
    absent(&text, FILE);

    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let url = format!("http://{USER}:{PASSWORD}@127.0.0.1:{port}/{FILE}.m3u8?k={TOKEN}");
    let s = t.open_url(&url).unwrap();
    wait_failed(&t, s);
    let path = t.files.path().join("remplacee.txt");
    assert_eq!(
        t.export_diagnostic(first, request(&path, None, Locale::Fr)),
        Err(ApiError::SessionClosed { session: first })
    );
    let text = export(&t, s, None);
    has(&text, "error=io reason=other net=unreachable");
    has(&text, "packets=unavailable reason=not-a-local-file");
    for w in [USER, PASSWORD, FILE, TOKEN, "127.0.0.1"] {
        absent(&text, w);
    }
    let s = t.open(&t.files.path().join(format!("{SERVICE}.ts")), None);
    wait_failed(&t, s);
    let text = export(&t, s, None);
    has(&text, "error=io reason=not_found");
    has(&text, "packets=unavailable reason=not_found");
    absent(&text, SERVICE);
    let relative = DiagnosticExport {
        path: "diagnostic.txt".to_owned(),
        picture: None,
        lang: None,
    };
    assert!(matches!(
        t.export_diagnostic(s, relative),
        Err(ApiError::InvalidRequest { .. })
    ));
    t.close(s).unwrap();
    assert_eq!(
        t.export_diagnostic(s, request(&path, None, Locale::Fr)),
        Err(ApiError::SessionClosed { session: s })
    );
    assert!(!path.exists());
}

/// Le contenu ouvert n'est jamais remplacé par l'export, quel que soit le chemin qui le désigne : même
/// chemin, autre écriture, lien symbolique vers le fichier ou son dossier, lien dur. Rien n'est écrit. Un
/// autre fichier, lui, est remplacé.
#[covers("DIAG.EXPORT.01")]
#[test]
fn never_written_over_the_open_file() {
    let t = engine_with_ffmpeg();
    let ts = std::fs::read(corpus_file("h264_720p_closed")).unwrap();
    let dir = t.files.path().join("captures");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("t.ts");
    std::fs::write(&file, &ts).unwrap();
    let s = open_at(&t, &file);
    let (link, folder, hard) = (dir.join("lien.txt"), dir.join("ici"), dir.join("dur.txt"));
    std::os::unix::fs::symlink(&file, &link).unwrap();
    std::os::unix::fs::symlink(&dir, &folder).unwrap();
    std::fs::hard_link(&file, &hard).unwrap();
    let names = || {
        let names = std::fs::read_dir(&dir).unwrap();
        names
            .map(|e| e.unwrap().file_name())
            .collect::<BTreeSet<_>>()
    };
    let before = names();
    let end = |path: &Path| {
        let a = t.export_diagnostic(s, request(path, None, Locale::Fr));
        wait_job(&t.rx, a.unwrap().value.job, WAIT)
    };
    for path in [
        &file,
        &dir.join("../captures/t.ts"),
        &folder.join("t.ts"),
        &link,
        &hard,
    ] {
        let end = end(path);
        assert_eq!(end.state, JobState::Failed, "{path:?} {end:?}");
        let refused = ApiError::Io {
            kind: IoKind::OpenedMedia,
            net: None,
        };
        assert_eq!(end.error, Some(refused), "{path:?}");
        assert_eq!(names(), before, "{path:?}");
        assert!(link.is_symlink(), "{path:?}");
        for f in [&file, &hard] {
            assert!(std::fs::read(f).unwrap() == ts, "{path:?}");
        }
    }
    let other = dir.join("copie.ts");
    std::fs::copy(&file, &other).unwrap();
    assert_eq!(end(&other).state, JobState::Done);
    assert!(std::fs::read_to_string(&other).is_ok());
}

#[covers("DIAG.EXPORT.01")]
#[test]
fn while_indexing_says_partial() {
    let src = FakeSource::closed_gops(4, 5, 0);
    let t = engine_with_fake(&src, false);
    let held = FakeIndexing {
        step_frames: 5,
        hold_at: Some(10),
        ..FakeIndexing::default()
    };
    let path = fake_file_with(t.files.path(), "fake.bin", &src, held);
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let text = export(&t, s, None);
    has(&text, "index-complete=no");
    let s = open_at(&t, &fake_file(t.files.path(), &src));
    has(&export(&t, s, None), "index-complete=yes");
}

/// Numéros des paquets décrits.
fn packets(text: &str) -> Vec<u64> {
    text.lines()
        .filter_map(|l| l.strip_prefix("packet=")?.split(' ').next()?.parse().ok())
        .collect()
}

fn range(from: u64, to: u64) -> BTreeSet<u64> {
    (from..to).collect()
}

fn first_and_last(p: &SourcePicture) -> (u64, u64) {
    (p.packets[0], *p.packets.last().unwrap())
}

/// Les 500 premiers, et 200 de chaque côté de l'image ; plages fondues quand elles se touchent.
#[covers("DIAG.EXPORT.01")]
#[test]
fn packet_ranges() {
    let ts = split_heads(
        &std::fs::read(corpus_file("h264_720p_nob")).unwrap(),
        VIDEO_PID,
    );
    let map = picture_map(&ts, VIDEO_PID);
    let total = (ts.len() / PACKET) as u64;
    let t = engine_with_ffmpeg();
    let s = open(&t, &ts);
    let around = u64::from(DIAG_AROUND_PACKETS);
    let start = range(0, u64::from(DIAG_FIRST_PACKETS));
    let check = |p: &SourcePicture| {
        let (first, last) = first_and_last(p);
        let mut want = start.clone();
        want.extend(range(
            first.saturating_sub(around),
            (last + around + 1).min(total),
        ));
        let text = export(&t, s, Some((VIDEO, p.pres)));
        let got = packets(&text);
        assert!(
            got.is_sorted_by(|a, b| a < b),
            "paquets en double ou en désordre"
        );
        let got: BTreeSet<u64> = got.into_iter().collect();
        assert_eq!(got, want, "image {}, paquets {first} à {last}", p.pres);
        let line = text
            .lines()
            .find(|l| l.starts_with(&format!("packet={first} ")))
            .unwrap();
        assert!(
            line.contains(" pid=0x0100 ") && line.contains(" pusi"),
            "{line}"
        );
        assert!(
            line.contains(" stream-id=0xE0") && line.contains(" pts="),
            "{line}"
        );
        assert!(
            line.contains(&format!(" offset={} ", first * 188)),
            "{line}"
        );
        has(&text, &format!("entry={} ", p.decode));
        text
    };
    check(&map[0]);
    check(&map[1]);
    check(&map[map.len() / 2]);
    check(map.last().unwrap());
    // Sans image choisie : le début seul.
    let got: BTreeSet<u64> = packets(&export(&t, s, None)).into_iter().collect();
    assert_eq!(got, start);
}

/// Une image perdue : sa case, sa raison, et ce que répond la recherche d'un départ.
#[covers("DIAG.EXPORT.01")]
#[test]
fn a_lost_picture_is_described() {
    let ts = split_heads(
        &std::fs::read(corpus_file("h264_720p_nob")).unwrap(),
        VIDEO_PID,
    );
    let map = picture_map(&ts, VIDEO_PID);
    let p = &map[40];
    let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
    let t = engine_with_ffmpeg();
    let s = open(&t, &drop_packets(&ts, &p.packets[1..=slice]));
    let text = export(&t, s, Some((VIDEO, p.pres)));
    let line = text
        .lines()
        .find(|l| l.starts_with(&format!("entry={} ", p.decode)))
        .unwrap();
    for w in [
        "type=unknown",
        "integrity=start_lost",
        "cause=slice_start",
        "start-for=start_lost",
    ] {
        assert!(line.contains(w), "{w} : {line}");
    }
    has(&text, "id=ts-picture-start-lost");
}

#[covers("DIAG.EXPORT.01")]
#[test]
fn mp4_says_no_packets() {
    let t = engine_with_ffmpeg();
    for name in ["mp4_h264_aac", "es_h264"] {
        let s = open_at(&t, &corpus_file(name));
        let video = t.session().file.unwrap().videos[0].video;
        let text = export(&t, s, Some((video, 3)));
        has(&text, "packets=none reason=not-a-transport-stream");
        assert_eq!(packets(&text), Vec::<u64>::new());
        has(&text, "entry=3 ");
    }
}

/// L'export ne décode rien : une image jamais demandée est dite telle ; demandée, son issue y est.
#[covers("DIAG.EXPORT.01")]
#[test]
fn decoding_never_started() {
    let src = FakeSource::closed_gops(2, 5, 0);
    let t = engine_with_fake(&src, false);
    let s = open_at(&t, &fake_file(t.files.path(), &src));
    let text = export(&t, s, Some((FAKE_TRACK, 4)));
    has(&text, "decode-mode=never-started");
    has(&text, "picture=4 video=256 result=never-requested");
    assert!(t.test_frame_stats(s).is_none(), "décodeur lancé");
    let req = FrameRequest {
        video: FAKE_TRACK,
        pres_idx: 4,
        region: None,
        out_width: 16,
        out_height: 16,
    };
    let ticket = t.request_frame(s, req).unwrap().value;
    t.wait_frame(s, ticket, WAIT).unwrap();
    let text = export(&t, s, Some((FAKE_TRACK, 4)));
    has(&text, "picture=4 video=256 result=rendered");
    has(&text, "picture=5 video=256 result=never-requested");
    assert!(!text.contains("decode-mode=never-started"));
}

#[covers("DIAG.EXPORT.01")]
#[test]
fn size_is_bounded() {
    let src = FakeSource::closed_gops(1, 5, 0);
    let t = engine_with_fake_hooks(
        &src,
        false,
        TestHooks {
            store_options: Some(Arc::new(|o: &mut ma_store::StoreOptions| o.renderer = None)),
            ..TestHooks::default()
        },
    );
    let mut st = t.settings();
    st.report.mute_after = 0;
    t.set_settings(st).unwrap();
    let s = open_at(&t, &fake_file(t.files.path(), &src));
    let media = t.test_media(s).unwrap();
    let mut sink = media.store().message_sink();
    for i in 0..100_000_u32 {
        let long = format!("{i}{}", "x".repeat(200));
        let mut m =
            Message::new(&HOSTILE, Severity::Error, Family::Hls, "hls").pid((i % 8_000) as u16);
        for name in HOSTILE.params {
            m = m.param(name, Param::Text(long.clone()));
        }
        sink.push(m);
    }
    sink.flush().unwrap();
    media.store().flush().unwrap();
    let text = export(&t, s, None);
    assert!(text.len() as u64 <= DIAG_MAX_BYTES, "{}", text.len());
    has(&text, "count=100000 id=hls-malformed-attribute");
    assert_eq!(
        text.lines().filter(|l| l.starts_with("message=")).count(),
        500
    );
    has(&text, "missing-lines=99500");
}

/// L'en-tête dit ce que le fichier contient et ne contient pas ; le reste est le même en toute langue.
#[covers("DIAG.EXPORT.01")]
#[test]
fn header_says_what_is_missing() {
    let t = engine_with_ffmpeg();
    let s = open_at(&t, &corpus_file("ts_ref"));
    let fr = export_in(&t, s, None, Locale::Fr);
    for w in [
        "Contenu",
        "Absent",
        "texte brut des erreurs de FFmpeg",
        "Noms fabriqués",
        "À relire avant l'envoi",
    ] {
        has(&fr, w);
    }
    let en = export_in(&t, s, None, Locale::En);
    for w in [
        "Contents",
        "Left out",
        "raw text of FFmpeg errors",
        "Made-up names",
        "before sending it",
    ] {
        has(&en, w);
    }
    has(&fr, "app=unknown");
    has(&fr, "ffmpeg=unknown");
    has(&fr, "system=");
    has(&fr, &format!("arch={}", std::env::consts::ARCH));
    let body = |text: &str| -> Vec<String> {
        text.lines()
            .skip(6)
            .filter(|l| !l.starts_with("== "))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(body(&fr), body(&en));
}

/// Ligne « Contenu » de l'en-tête.
fn content(text: &str) -> &str {
    text.lines()
        .find(|l| l.starts_with("Contenu") || l.starts_with("Contents"))
        .unwrap()
}

/// L'en-tête n'annonce que ce que la source permet : des paquets pour un TS, un index pour un média ouvert.
#[covers("DIAG.EXPORT.01")]
#[test]
fn header_announces_only_what_the_source_has() {
    const WORDS: [(Locale, &str, &str); 2] = [
        (Locale::Fr, "en-têtes", "index"),
        (Locale::En, "headers", "index"),
    ];
    let t = engine_with_ffmpeg();
    for (name, has_packets) in [
        ("ts_ref", true),
        ("mp4_h264_aac", false),
        ("es_h264", false),
    ] {
        let s = open_at(&t, &corpus_file(name));
        for (lang, packets, index) in WORDS {
            let text = export_in(&t, s, None, lang);
            let line = content(&text);
            assert_eq!(line.contains(packets), has_packets, "{name} : {line}");
            assert!(line.contains(index), "{name} : {line}");
        }
    }
    let s = t.open(&t.files.path().join("absent.ts"), None);
    wait_failed(&t, s);
    for (lang, _, index) in WORDS {
        let text = export_in(&t, s, None, lang);
        let line = content(&text);
        assert!(!line.contains(index), "{line}");
        // Des paquets peuvent être lus, mais d'un TS local seulement.
        let only = ["seulement si", "only if"];
        assert!(only.iter().any(|w| line.contains(w)), "{line}");
    }
}

/// Annulé au milieu de l'écriture : ni fichier, ni reste à côté.
#[covers("DIAG.EXPORT.01")]
#[test]
fn cancel_leaves_no_file() {
    let (reached_tx, reached) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let hook: ExportHook = Arc::new(move |p| {
        if p == ExportPoint::PageWritten && reached_tx.send(()).is_ok() {
            let _ = release_rx.lock().unwrap().recv_timeout(WAIT);
        }
    });
    let t = engine_with_hooks(TestHooks {
        export_point: Some(hook),
        ..TestHooks::default()
    });
    let s = open_at(&t, &corpus_file("ts_ref"));
    let dir = t.files.path().join("sortie");
    std::fs::create_dir(&dir).unwrap();
    let req = request(&dir.join("diagnostic.txt"), None, Locale::Fr);
    let job = t.export_diagnostic(s, req).unwrap().value.job;
    reached.recv_timeout(WAIT).unwrap();
    t.cancel_job(s, job).unwrap();
    drop(reached);
    let started = Instant::now();
    release.send(()).unwrap();
    assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
    assert!(started.elapsed() < Duration::from_millis(500));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

/// Où un fichier `muet.ts` cesse de répondre.
#[derive(Clone, Copy, PartialEq)]
enum Mute {
    Open,
    Head,
}

/// Partage qui ne répond plus : chaque appel sur `muet.ts` se signale, puis attend `release`.
struct MuteShare {
    at: Mute,
    reached: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

struct MuteSource {
    inner: ma_io::FileSource,
    reached: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

/// Attend la fin du test (son émetteur est détruit), 20 s au plus.
fn hang(reached: &mpsc::Sender<()>, release: &Mutex<mpsc::Receiver<()>>) {
    let _ = reached.send(());
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        let got = release.lock().unwrap().try_recv();
        if got == Err(mpsc::TryRecvError::Disconnected) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl std::fmt::Debug for MuteSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MuteSource")
    }
}

impl ma_io::ReadAt for MuteSource {
    fn len(&self) -> u64 {
        self.inner.len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        hang(&self.reached, &self.release);
        self.inner.read_at(offset, buf)
    }
}

impl ma_io::SourceImpl for MuteSource {
    fn check_unchanged(&self) -> Result<(), ma_io::IoError> {
        self.inner.check_unchanged()
    }
    fn locality(&self) -> ma_io::Locality {
        ma_io::Locality::Local
    }
}

impl ma_open::Resolver for MuteShare {
    fn open(&self, loc: &ma_open::Location) -> Result<ma_io::Source, ma_io::IoError> {
        let mute = matches!(loc, ma_open::Location::File(p) if p.ends_with("muet.ts"));
        if mute && self.at == Mute::Open {
            hang(&self.reached, &self.release);
        }
        match ma_open::FsResolver.open(loc)? {
            ma_io::Source::File(inner) if mute && self.at == Mute::Head => {
                Ok(ma_io::Source::Http(Arc::new(MuteSource {
                    inner,
                    reached: self.reached.clone(),
                    release: Arc::clone(&self.release),
                })))
            }
            other => Ok(other),
        }
    }
}

/// Fichier d'un partage qui ne répond plus, session encore « en cours d'ouverture » : les exports annulés
/// finissent tout de suite, sans rien laisser, et les deux fils de fond servent encore.
fn cancel_on_a_mute_share(at: Mute) {
    let (reached_tx, reached) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let share = MuteShare {
        at,
        reached: reached_tx,
        release: Arc::new(Mutex::new(release_rx)),
    };
    let t = common::engine_custom(
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(share),
        TestHooks::default(),
    );
    let mute = t.files.path().join("muet.ts");
    std::fs::copy(corpus_file("ts_ref"), &mute).unwrap();
    let dir = t.files.path().join("sortie");
    std::fs::create_dir(&dir).unwrap();
    let s = t.open(&mute, None);
    // L'ouverture de la session, bloquée la première.
    reached.recv_timeout(WAIT).unwrap();
    assert_eq!(t.session().state, SessionState::Opening);
    for i in 0..2 {
        let req = request(&dir.join(format!("{i}.txt")), None, Locale::Fr);
        let job = t.export_diagnostic(s, req).unwrap().value.job;
        reached.recv_timeout(WAIT).expect("lecture de l'export");
        let started = Instant::now();
        t.cancel_job(s, job).unwrap();
        assert_eq!(wait_job(&t.rx, job, WAIT).state, JobState::Cancelled);
        let took = started.elapsed();
        assert!(took < Duration::from_millis(500), "{took:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
    let s = open_at(&t, &corpus_file("ts_ref"));
    has(&export(&t, s, None), "packet=0 ");
    drop(release);
}

#[covers("DIAG.EXPORT.01")]
#[test]
fn cancel_while_the_open_hangs() {
    cancel_on_a_mute_share(Mute::Open);
}

#[covers("DIAG.EXPORT.01")]
#[test]
fn cancel_while_the_head_read_hangs() {
    cancel_on_a_mute_share(Mute::Head);
}
