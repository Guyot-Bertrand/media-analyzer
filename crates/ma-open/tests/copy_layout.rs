//! Disposition d'une copie locale (M8g, `COPY.NAME.01`, `COPY.SAFE.01`, `COPY.TABLE.01`,
//! `COPY.PATH.01`) : plan, exécution, et ouverture de ce qu'elle écrit. Serveur de test local,
//! dossiers temporaires.

use std::collections::BTreeSet;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_io::NotCopied;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::NET_CONNECTIONS;
use ma_open::ott::copy::dir::CopyDir;
use ma_open::ott::copy::names::{CopyDate, CopyName, LocalName, Names};
use ma_open::ott::copy::open::{Found, State, find};
use ma_open::ott::copy::table::{Entry, Read, TABLE, Table, Why, read};
use ma_open::ott::copy::{
    CopyChoice, CopyError, CopyOutcome, CopyPlan, CopyTarget, DashCopyChoice, LocationCause,
    ManifestKind, MissingReason, PathRisk, REFUSED_URI, check_destination, plan_dash, plan_hls,
    run_copy,
};
use ma_testkit::dash::{DashFixture, DashSpec};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;
use url::Url;

const NO_LIMIT: u64 = 1 << 40;
const ALL: CopyChoice = CopyChoice {
    variants: None,
    audio: true,
    iframe: true,
};

fn client() -> HttpClient {
    HttpClient::new(HttpConfig::default()).unwrap()
}

fn plan(url: &Url, choice: &CopyChoice) -> CopyPlan {
    plan_hls(
        &client(),
        url,
        choice,
        Names::new(),
        true,
        &AtomicBool::new(false),
    )
    .expect("plan")
}

fn plan_mpd(url: &Url) -> CopyPlan {
    let choice = DashCopyChoice {
        reps: None,
        audio: true,
        text: true,
        images: true,
    };
    plan_dash(
        &client(),
        url,
        &choice,
        Names::new(),
        &AtomicBool::new(false),
    )
    .expect("plan")
}

fn target(url: &Url) -> CopyTarget {
    CopyTarget::New(CopyName::new(url, &CopyDate::parse("2026-12-30").unwrap()))
}

fn try_run(
    plan: &CopyPlan,
    dest: &Path,
    target: &CopyTarget,
    budget: u64,
    cancel: &AtomicBool,
) -> Result<CopyOutcome, CopyError> {
    run_copy(
        &client(),
        plan,
        dest,
        target,
        NET_CONNECTIONS,
        &budget,
        cancel,
        &|_| {},
    )
}

fn run(plan: &CopyPlan, dest: &Path) -> CopyOutcome {
    let none = AtomicBool::new(false);
    try_run(plan, dest, &target(&plan.origin), NO_LIMIT, &none).expect("copie")
}

/// Fichiers sous `dir`, relatifs à lui, triés ; dossiers vides compris, avec un « / » final.
fn walk(dir: &Path) -> Vec<String> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        let mut empty = true;
        for e in std::fs::read_dir(&d).unwrap() {
            empty = false;
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                let p = e.path();
                out.push(p.strip_prefix(dir).unwrap().to_str().unwrap().to_owned());
            }
        }
        if empty && d != dir {
            out.push(format!("{}/", d.strip_prefix(dir).unwrap().display()));
        }
    }
    out.sort();
    out
}

fn table(folder: &Path) -> Table {
    let file = std::fs::File::open(folder.join(TABLE)).unwrap();
    match read(BufReader::new(file)) {
        Read::Good(t) => t,
        other => panic!("{other:?}"),
    }
}

/// Ligne de `url` dans la table.
fn entry<'t>(t: &'t Table, url: &Url) -> &'t Entry {
    let is = |e: &&Entry| {
        let (Entry::Copied { url: u, .. }
        | Entry::Absent { url: u, .. }
        | Entry::Expected { url: u, .. }
        | Entry::Uncopiable { url: u }
        | Entry::Remote { url: u }) = e
        else {
            return false;
        };
        u == url
    };
    t.entries.iter().find(is).expect("ligne de la table")
}

/// Serveur des fichiers `files` ; un nom est le chemin tel qu'écrit dans l'URL.
fn serve(files: &[(&str, &[u8])]) -> (TestServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in files {
        let p = dir.path().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    (TestServer::start(dir.path().to_path_buf()), dir)
}

/// Paquets TS nuls.
fn ts(packets: usize) -> Vec<u8> {
    let mut one = [0xFFu8; 188];
    one[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    one.repeat(packets)
}

fn media(uris: &[&str]) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
    for u in uris {
        out.extend(["#EXTINF:2.000,\n", u, "\n"]);
    }
    out + "#EXT-X-ENDLIST\n"
}

/// Deux variantes et un rendu audio : la liste exacte des fichiers, et des dossiers qui gardent leur
/// rang quel que soit le choix.
#[covers("COPY.NAME.01")]
#[test]
fn copy_has_the_expected_layout() {
    let spec = HlsSpec {
        audio_rendition: Some("fr".to_owned()),
        ..HlsSpec::new("ts_ref", 2, 2)
    };
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let url = server.url(fx.master());
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan(&url, &ALL), dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let name = format!("127.0.0.1-{}-2026-12-30", server.port());
    let root = std::fs::canonicalize(dest.path()).unwrap();
    assert_eq!(out.folder, root.join(&name));
    assert_eq!(out.manifest, out.folder.join("master.m3u8"));
    // Le rendu cite les segments de la première variante : une seule fois, dans `v1`.
    let want = [
        ".verrou",
        "a1/index.m3u8",
        "correspondance.txt",
        "master.m3u8",
        "origine/a1-index.m3u8",
        "origine/master.m3u8",
        "origine/v1-index.m3u8",
        "origine/v2-index.m3u8",
        "v1/index.m3u8",
        "v1/seg-00001.ts",
        "v1/seg-00002.ts",
        "v2/index.m3u8",
        "v2/seg-00001.ts",
        "v2/seg-00002.ts",
    ];
    assert_eq!(walk(&out.folder), want);
    let audio = std::fs::read_to_string(out.folder.join("a1/index.m3u8")).unwrap();
    assert!(audio.contains("\n../v1/seg-00001.ts\n"), "{audio}");
    let t = table(&out.folder);
    assert!(t.head.done);
    assert_eq!(t.head.url, url);
    assert_eq!(t.head.manifests[0].local.as_str(), "master.m3u8");
    assert_eq!(t.head.manifests.len(), 4);
    for e in &t.entries {
        let Entry::Copied {
            local,
            len,
            url,
            last,
        } = e
        else {
            panic!("{e:?}")
        };
        assert_eq!(url, last);
        let at = fx.dir().join(url.path().trim_start_matches('/'));
        let bytes = std::fs::read(out.folder.join(local.as_str())).unwrap();
        assert_eq!(bytes, std::fs::read(at).unwrap());
        assert_eq!(*len, bytes.len() as u64);
    }

    // fMP4, une seule variante : elle garde son dossier, et le nom du jour est pris.
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let second = CopyChoice {
        variants: Some(vec![1]),
        ..CopyChoice::default()
    };
    let p = plan(&server.url(fx.master()), &second);
    let first = run(&p, dest.path()).folder;
    let out = run(&p, dest.path());
    assert_eq!(
        out.folder.to_str().unwrap(),
        format!("{}-2", first.display())
    );
    let v2: Vec<String> = walk(&out.folder)
        .into_iter()
        .filter(|f| f.contains('/'))
        .collect();
    let want = [
        "origine/master.m3u8",
        "origine/v2-index.m3u8",
        "v2/index.m3u8",
        "v2/init.mp4",
        "v2/seg-00001.m4s",
        "v2/seg-00002.m4s",
    ];
    assert_eq!(v2, want);
}

/// Originaux gardés octet pour octet, quel que soit leur encodage ; le MPD réécrit est en UTF-8.
#[covers("COPY.NAME.01", "COPY.TABLE.01")]
#[test]
fn originals_are_byte_for_byte() {
    let seg = ts(1);
    let text = media(&["a.ts"]).replace("\n#EXT-X-END", "\n# d\u{e9}but\n#EXT-X-END");
    let latin1: Vec<u8> = text
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect();
    let bom = [b"\xef\xbb\xbf", text.as_bytes()].concat();
    let (server, _dir) = serve(&[("latin1.m3u8", &latin1), ("bom.m3u8", &bom), ("a.ts", &seg)]);
    for (name, bytes) in [("latin1.m3u8", &latin1), ("bom.m3u8", &bom)] {
        let dest = tempfile::tempdir().unwrap();
        let out = run(&plan(&server.url(name), &ALL), dest.path());
        assert_eq!(out.manifest, out.folder.join("index.m3u8"));
        let kept = std::fs::read(out.folder.join("origine/index.m3u8")).unwrap();
        assert_eq!(kept, *bytes, "{name}");
        std::fs::read_to_string(&out.manifest).expect("UTF-8");
    }

    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let utf8 = std::fs::read_to_string(&fx.mpd).unwrap();
    let text = utf8.replace("encoding=\"utf-8\"", "encoding=\"UTF-16\"");
    let mut wide = vec![0xFF, 0xFE];
    wide.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&fx.mpd, &wide).unwrap();
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan_mpd(&server.url("manifest.mpd")), dest.path());
    let kept = std::fs::read(out.folder.join("origine/manifest.mpd")).unwrap();
    assert_eq!(kept, wide);
    let written = std::fs::read_to_string(&out.manifest).expect("UTF-8");
    assert!(
        ma_dash::parse_str(&written, &server.url("x")).is_ok(),
        "{written}"
    );
}

/// Premier segment retenu par le serveur : la table est là, en cours, toutes ses lignes attendues.
#[covers("COPY.TABLE.01")]
#[test]
fn table_is_written_before_the_first_segment() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server.url(fx.master()), &ALL);
    for k in 0..3 {
        server.fault(&fx.segment(0, k), Fault::Hold);
    }
    let dest = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let run = s.spawn(|| try_run(&p, dest.path(), &target(&p.origin), NO_LIMIT, &cancel));
        let t0 = Instant::now();
        while server
            .requests()
            .iter()
            .filter(|r| r.1.contains("/seg"))
            .count()
            < 4
        {
            assert!(
                t0.elapsed() < Duration::from_secs(20),
                "aucun segment demandé"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let folder = std::fs::read_dir(dest.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let t = table(&folder.path());
        assert!(!t.head.done);
        assert_eq!(t.head.manifests.len(), 2);
        assert_eq!(t.entries.len(), 3);
        assert!(
            t.entries
                .iter()
                .all(|e| matches!(e, Entry::Expected { .. }))
        );
        assert!(folder.path().join("origine/v1-index.m3u8").is_file());
        assert!(!folder.path().join("master.m3u8").exists());
        cancel.store(true, Ordering::SeqCst);
        assert!(matches!(run.join().unwrap(), Err(CopyError::Net(_))));
        // Annulée : la table reste en cours.
        assert!(!table(&folder.path()).head.done);
    });
}

/// Aucun nom du serveur sur le disque : chaque nom écrit est de l'alphabet, et rien n'est hors de la
/// copie.
#[covers("COPY.SAFE.01", "COPY.NAME.01")]
#[test]
fn hostile_names_never_reach_the_disk() {
    let long = "l".repeat(251) + ".ts";
    let names = [
        "a%23b.ts",
        "a%3Fb.ts",
        "a&amp;b.ts",
        "a&b;.ts",
        "a$$b.ts",
        "$Number$.ts",
        "%E2%80%AEt%C3%A9.ts",
        "%2e%2e%2fx.ts",
        "..%5C..%5Cx.ts",
        "CON.ts",
        ".verrou",
        "correspondance.txt",
        "x.ts.part",
        long.as_str(),
    ];
    let mut refs: Vec<&str> = names.to_vec();
    refs.extend([
        "../../../../haut.ts",
        "/abs//double.ts",
        "file:///etc/passwd",
        "a.ts?v=1&w=2",
    ]);
    let list = media(&refs);
    let seg = ts(1);
    let mut files: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|n| (format!("d/e/{n}"), seg.clone()))
        .collect();
    files.push(("d/e/a.ts".into(), seg.clone()));
    files.push(("haut.ts".into(), seg.clone()));
    files.push(("d/e/index.m3u8".into(), list.into_bytes()));
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    let (server, _dir) = serve(&files);
    let outer = tempfile::tempdir().unwrap();
    let dest = outer.path().join("choisi");
    std::fs::create_dir(&dest).unwrap();
    let out = run(&plan(&server.url("d/e/index.m3u8"), &ALL), &dest);
    let folder = out.folder.file_name().unwrap().to_str().unwrap();
    assert!(CopyName::parse(folder).is_some(), "{folder}");
    assert_eq!(std::fs::read_dir(outer.path()).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1);
    for f in walk(&out.folder) {
        assert!(
            LocalName::parse(&f).is_some() || f == ".verrou" || f == TABLE,
            "{f}"
        );
    }
    let gone: BTreeSet<&str> = out.missing.iter().map(|m| m.url.path()).collect();
    assert_eq!(gone, ["/abs//double.ts", "/etc/passwd"].into());
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    for uri in text.lines().filter(|l| !l.starts_with('#')) {
        assert!(uri == REFUSED_URI || uri.starts_with("seg-"), "{uri}");
    }
    // L'adresse refusée a sa ligne : la copie rouverte en dit la cause.
    let t = table(&out.folder);
    let local = entry(&t, &Url::parse("file:///etc/passwd").unwrap());
    assert!(
        matches!(local, Entry::Absent { why: Why::Net(k), .. } if *k == ma_net::NetErrorKind::Refused),
        "{local:?}"
    );
}

/// Une playlist et le dossier de ses segments du même nom : plus rien ne s'y oppose.
#[covers("COPY.NAME.01")]
#[test]
fn playlist_and_folder_of_the_same_name_are_copied() {
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nflux/v\n";
    let list = media(&["v/1.ts"]);
    let seg = ts(2);
    // Le serveur de test sert des fichiers : le dossier homonyme y est un second serveur.
    let (cdn, _a) = serve(&[("flux/v/1.ts", &seg)]);
    let list = list.replace("v/1.ts", cdn.url("flux/v/1.ts").as_str());
    let (server, _b) = serve(&[("m.m3u8", master.as_bytes()), ("flux/v", list.as_bytes())]);
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan(&server.url("m.m3u8"), &ALL), dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!(
        std::fs::read(out.folder.join("v1/seg-00001.ts")).unwrap(),
        seg
    );
}

/// De l'ADTS servi en `.ts` est rangé en `.aac` ; sans sonde, l'extension vient de l'adresse.
#[covers("COPY.NAME.01")]
#[test]
fn extension_follows_the_content() {
    let adts = [0xFF, 0xF1, 0x50, 0x80, 0x01, 0x7F, 0xFC, 0x00].repeat(100);
    let list = media(&["a.ts", "b.ts"]);
    let (server, _dir) = serve(&[
        ("m.m3u8", list.as_bytes()),
        ("a.ts", &adts),
        ("b.ts", &adts),
    ]);
    let url = server.url("m.m3u8");
    let names = |p: &CopyPlan| {
        let names = p.items.iter().map(|i| i.name.as_str().to_owned());
        names.collect::<Vec<_>>()
    };
    let p = plan(&url, &ALL);
    assert_eq!(names(&p), ["seg-00001.aac", "seg-00002.aac"]);
    // Une seule requête, courte.
    let asked: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|r| r.1 != "/m.m3u8")
        .collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].2.as_deref(), Some("bytes=0-511"));
    let before = server.requests().len();
    let none = AtomicBool::new(false);
    let p = plan_hls(&client(), &url, &ALL, Names::new(), false, &none).unwrap();
    assert_eq!(names(&p), ["seg-00001.ts", "seg-00002.ts"]);
    assert_eq!(server.requests().len(), before + 1);
}

fn cause(e: Result<Vec<PathRisk>, CopyError>) -> LocationCause {
    match e {
        Err(CopyError::Location { cause }) => cause,
        other => panic!("{other:?}"),
    }
}

#[covers("COPY.PATH.01")]
#[test]
fn hash_and_question_mark_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    for (name, c) in [
        ("a#b", '#'),
        ("a?b", '?'),
        ("a\\b", '\\'),
        ("a\u{7}b", '\u{7}'),
    ] {
        let dest = dir.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        for f in [ManifestKind::Hls, ManifestKind::Dash] {
            assert_eq!(
                cause(check_destination(f, &dest)),
                LocationCause::Character(c)
            );
        }
    }
    for name in ["%2e%2e", "%2E"] {
        let dest = dir.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        for f in [ManifestKind::Hls, ManifestKind::Dash] {
            assert_eq!(cause(check_destination(f, &dest)), LocationCause::Dots);
        }
    }
    for name in ["$Number$", "$Num&ber$", "$RepresentationID$x"] {
        let dest = dir.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        assert_eq!(
            cause(check_destination(ManifestKind::Dash, &dest)),
            LocationCause::Identifier
        );
        assert_eq!(check_destination(ManifestKind::Hls, &dest).unwrap(), []);
    }
}

/// « &…; », et un « & » dont le retrait ne laisse rien : refusés, et rien n'est écrit ni demandé.
#[covers("COPY.PATH.01")]
#[test]
fn ampersand_entity_stays_refused() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server.url(fx.master()), &ALL);
    let mpd = DashFixture::build(&DashSpec::new("dash_template_number"));
    let dash = TestServer::start(mpd.dir.path().to_path_buf());
    let q = plan_mpd(&dash.url("manifest.mpd"));
    let before = (server.requests().len(), dash.requests().len());
    let dir = tempfile::tempdir().unwrap();
    for name in ["a&amp;b", "x & y;", "&", ".&.", "&."] {
        let dest = dir.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        for f in [ManifestKind::Hls, ManifestKind::Dash] {
            assert_eq!(
                cause(check_destination(f, &dest)),
                LocationCause::Character('&'),
                "{name}"
            );
        }
        for p in [&p, &q] {
            let none = AtomicBool::new(false);
            let e = try_run(p, &dest, &target(&p.origin), NO_LIMIT, &none);
            assert!(matches!(e, Err(CopyError::Location { .. })), "{name}");
        }
        assert_eq!(walk(&dest), [""; 0], "{name}");
    }
    assert_eq!((server.requests().len(), dash.requests().len()), before);
}

#[covers("COPY.PATH.01")]
#[test]
fn ampersand_warns_for_dash_only() {
    let mpd = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(mpd.dir.path().to_path_buf());
    let p = plan_mpd(&server.url("manifest.mpd"));
    let dir = tempfile::tempdir().unwrap();
    for (name, risks) in [
        ("Tom & Jerry", vec![PathRisk::Ampersand]),
        ("R&D", vec![PathRisk::Ampersand]),
        ("a$$b", vec![PathRisk::Dollars]),
        ("a$$b & c", vec![PathRisk::Ampersand, PathRisk::Dollars]),
        ("simple", vec![]),
    ] {
        let dest = dir.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        assert_eq!(check_destination(ManifestKind::Dash, &dest).unwrap(), risks);
        assert_eq!(check_destination(ManifestKind::Hls, &dest).unwrap(), []);
        let out = run(&p, &dest);
        assert!(out.missing.is_empty(), "{name} : {:?}", out.missing);
        assert!(out.manifest.is_file());
    }
}

/// Une copie tenue par une autre instance est refusée, jamais doublée en silence.
#[covers("COPY.SAFE.01")]
#[test]
fn second_instance_is_busy() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server.url(fx.master()), &ALL);
    let dest = tempfile::tempdir().unwrap();
    let folder = run(&p, dest.path()).folder;
    let before = walk(dest.path());
    let held = CopyDir::open(&folder).unwrap();
    let lock = held.lock().unwrap();
    let again = CopyTarget::Existing(folder.clone());
    let none = AtomicBool::new(false);
    match try_run(&p, dest.path(), &again, NO_LIMIT, &none) {
        Err(CopyError::Busy { path }) => assert_eq!(path, folder),
        other => panic!("{other:?}"),
    }
    assert_eq!(walk(dest.path()), before);
    drop(lock);
    try_run(&p, dest.path(), &again, NO_LIMIT, &none).expect("libre");
}

/// Échec avant le premier fichier : il ne reste pas de dossier. Annulée ensuite : ce qui est complet
/// reste, avec la table.
#[covers("COPY.SAFE.01")]
#[test]
fn failure_before_the_first_file_leaves_nothing() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server.url(fx.master()), &ALL);
    let dest = tempfile::tempdir().unwrap();
    let t = target(&p.origin);
    for budget in [0, 4096, 3 * 4096, 5 * 4096] {
        let e = try_run(&p, dest.path(), &t, budget, &AtomicBool::new(false));
        assert!(matches!(e, Err(CopyError::NoSpace { .. })), "{e:?}");
        assert_eq!(walk(dest.path()), [""; 0], "{budget}");
        assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
    }
    let e = try_run(&p, dest.path(), &t, NO_LIMIT, &AtomicBool::new(true));
    assert!(matches!(e, Err(CopyError::Net(_))), "{e:?}");
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
}

/// `EXT-X-GAP`, clé et variante non choisie : lacune, distante, sans ligne ; un 404 a la sienne.
#[covers("COPY.TABLE.01")]
#[test]
fn table_says_why_a_resource_is_not_there() {
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nm.m3u8\n\
                  #EXT-X-STREAM-INF:BANDWIDTH=2000\nn.m3u8\n\
                  #EXT-X-STREAM-INF:BANDWIDTH=3000\nperdue.m3u8\n";
    let list = media(&["a.ts", "b.ts", "c.ts"])
        .replace("#EXTINF:2.000,\nb.ts", "#EXT-X-GAP\n#EXTINF:2.000,\nb.ts")
        .replace(
            "#EXTINF:2.000,\nc.ts",
            "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"cle\"\n#EXTINF:2.000,\nc.ts",
        );
    let (server, _dir) = serve(&[
        ("x.m3u8", master.as_bytes()),
        ("m.m3u8", list.as_bytes()),
        ("n.m3u8", media(&["z.ts"]).as_bytes()),
        ("a.ts", &ts(1)),
    ]);
    let choice = CopyChoice {
        variants: Some(vec![0, 2]),
        ..CopyChoice::default()
    };
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan(&server.url("x.m3u8"), &choice), dest.path());
    let missing: Vec<_> = out
        .missing
        .iter()
        .map(|m| (m.url.path(), &m.reason))
        .collect();
    let gone = MissingReason::Unreachable(ma_net::NetErrorKind::Status(404));
    assert_eq!(missing, [("/perdue.m3u8", &gone), ("/c.ts", &gone)]);
    let t = table(&out.folder);
    let of = |p: &str| entry(&t, &server.url(p));
    let name = |s: &str| LocalName::parse(s).unwrap();
    assert!(matches!(of("a.ts"), Entry::Copied { .. }));
    assert!(
        matches!(of("b.ts"), Entry::Absent { why: Why::Gap, local, .. } if *local == name("v1/seg-00002.ts"))
    );
    assert!(
        matches!(of("c.ts"), Entry::Absent { why: Why::Net(_), local, .. } if *local == name("v1/seg-00003.ts"))
    );
    assert!(matches!(of("cle"), Entry::Remote { .. }));
    assert!(
        matches!(of("perdue.m3u8"), Entry::Absent { local, .. } if *local == name("v3/index.m3u8"))
    );
    assert_eq!(t.entries.len(), 5, "{:?}", t.entries);
    let text = std::fs::read_to_string(&out.manifest).unwrap();
    assert!(text.contains(server.url("n.m3u8").as_str()), "{text}");
    assert!(text.contains("\nv3/index.m3u8\n"), "{text}");
}

/// Adresse finale d'un segment redirigé : dans la table ; trop longue, elle ne rend pas la table
/// illisible.
#[covers("COPY.TABLE.01")]
#[test]
fn final_addresses_are_kept_and_bounded() {
    let list = media(&["a.ts", "b.ts"]);
    let (server, _dir) = serve(&[("m.m3u8", list.as_bytes()), ("vrai.ts", &ts(1))]);
    let near = server.url("vrai.ts?jeton=1");
    let far = server.url(&format!("vrai.ts?jeton={}", "x".repeat(10_000)));
    server.fault("/a.ts", Fault::Redirect(near.to_string()));
    server.fault("/b.ts", Fault::Redirect(far.to_string()));
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan(&server.url("m.m3u8"), &ALL), dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let t = table(&out.folder);
    assert!(matches!(entry(&t, &server.url("a.ts")), Entry::Copied { last, .. } if *last == near));
    let b = server.url("b.ts");
    assert!(matches!(entry(&t, &b), Entry::Copied { last, .. } if *last == b));
}

/// Adresse demandée trop longue pour la table : dit avant d'écrire quoi que ce soit.
#[covers("COPY.TABLE.01")]
#[test]
fn an_address_too_long_for_the_table_is_told_first() {
    let (server, _dir) = serve(&[("m.m3u8", media(&["a.ts"]).as_bytes())]);
    let url = server.url(&format!("m.m3u8?{}", "x".repeat(10_000)));
    let none = AtomicBool::new(false);
    let e = plan_hls(&client(), &url, &ALL, Names::new(), true, &none);
    assert!(matches!(e, Err(CopyError::ManifestBudget { .. })), "{e:?}");
}

/// Lien posé à la place d'un sous-dossier pendant la copie : rien n'est écrit derrière.
#[covers("COPY.SAFE.01")]
#[test]
fn a_link_put_during_the_copy_is_not_followed() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server.url(fx.master()), &ALL);
    for k in 0..2 {
        server.fault(
            &fx.segment(0, k),
            Fault::Latency(Duration::from_millis(400)),
        );
    }
    let outer = tempfile::tempdir().unwrap();
    let (dest, away) = (outer.path().join("d"), outer.path().join("ailleurs"));
    std::fs::create_dir(&dest).unwrap();
    std::fs::create_dir(&away).unwrap();
    let none = AtomicBool::new(false);
    let got = std::thread::scope(|s| {
        let run = s.spawn(|| try_run(&p, &dest, &target(&p.origin), NO_LIMIT, &none));
        let folder = loop {
            let first = std::fs::read_dir(&dest).unwrap().next();
            if let Some(Ok(d)) = first
                && d.path().join(TABLE).exists()
            {
                break d.path();
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        std::os::unix::fs::symlink(&away, folder.join("v1")).unwrap();
        run.join().unwrap()
    });
    match got {
        Err(CopyError::Link { path, outside }) => {
            assert!(path.ends_with("v1"), "{path:?}");
            assert!(outside);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(walk(&away), [""; 0]);
}

/// Une copie faite pour de vrai se rouvre : le dossier choisi peut avoir un nom quelconque.
#[covers("COPY.OPEN.01")]
#[test]
fn a_written_copy_is_found_by_its_table() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan(&server.url(fx.master()), &ALL), dest.path());
    for file in ["master.m3u8", "v2/index.m3u8", "origine/v1-index.m3u8"] {
        let path: PathBuf = out.folder.join(file);
        assert!(matches!(find(&path), Ok(Found::Copy(_))), "{file}");
    }
}

/// Une Representation que le MPD réécrit ne pourrait pas désigner (init rangé avec une autre) : sa vraie
/// cause au bilan, et dans la table, que la réouverture relit.
#[covers("COPY.TABLE.01")]
#[covers("COPY.OPEN.01")]
#[test]
fn an_uncopiable_representation_says_so() {
    let init = "<Initialization sourceURL=\"i.mp4\"/>";
    let mpd = format!(
        "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
         mediaPresentationDuration=\"PT2S\" minBufferTime=\"PT1S\" \
         profiles=\"urn:mpeg:dash:profile:full:2011\">\n<Period>\n\
         <AdaptationSet mimeType=\"video/mp4\">\n\
         <Representation id=\"a\" bandwidth=\"1000\" codecs=\"avc1.42c01e\">\
         <SegmentList duration=\"2\">{init}<SegmentURL media=\"1.m4s\"/></SegmentList></Representation>\n\
         <Representation id=\"b\" bandwidth=\"2000\" codecs=\"avc1.42c01e\">\
         <BaseURL>f1.mp4</BaseURL><SegmentBase>{init}</SegmentBase></Representation>\n\
         </AdaptationSet>\n</Period>\n</MPD>\n"
    );
    let (server, _dir) = serve(&[
        ("m.mpd", mpd.as_bytes()),
        ("i.mp4", b"init"),
        ("1.m4s", b"segment"),
        ("f1.mp4", b"fichier"),
    ]);
    let dest = tempfile::tempdir().unwrap();
    let out = run(&plan_mpd(&server.url("m.mpd")), dest.path());
    let file = server.url("f1.mp4");
    let missing: Vec<_> = out.missing.iter().map(|m| (&m.url, &m.reason)).collect();
    assert_eq!(missing, [(&file, &MissingReason::Uncopiable)]);
    let Ok(Found::Copy(copy)) = find(&out.manifest) else {
        panic!("copie attendue");
    };
    assert_eq!(copy.state(&file), State::NotCopied(NotCopied::Uncopiable));
    // L'init partagé est à la première.
    for kept in ["i.mp4", "1.m4s"] {
        let state = copy.state(&server.url(kept));
        assert!(matches!(state, State::Local(..)), "{kept} : {state:?}");
    }
}
