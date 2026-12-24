//! Copie locale d'un contenu HLS (`ma_open::ott::copy`, M8c, `NET.DL.02`) contre le serveur de
//! test local (`ma_testkit::http`) sur des fixtures `ma_testkit::hls`. Aucune requête ne sort de
//! la machine ; chaque copie est écrite dans un dossier temporaire supprimé à la fin.

// Tailles de tests bornées par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::assert_is_empty,
    clippy::similar_names
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ma_core::Severity;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::{
    CopyChoice, CopyError, CopyKind, CopyOutcome, CopyPlan, CopyProgress, ORIGIN_SUFFIX, plan_hls,
    read_origin, rewrite_playlist, run_copy, safe_rel,
};
use ma_open::ott::{NET_CONNECTIONS, open_manifest};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use url::Url;

/// Attente maximale d'un état (copie finie, fichiers faits).
const WAIT: Duration = Duration::from_secs(20);

fn client() -> HttpClient {
    HttpClient::new(HttpConfig::default()).unwrap()
}

fn plan(server: &TestServer, path: &str, choice: &CopyChoice) -> CopyPlan {
    plan_hls(
        &client(),
        &server.url(path),
        choice,
        &AtomicBool::new(false),
    )
    .expect("plan")
}

fn copy(plan: &CopyPlan, dest: &Path) -> CopyOutcome {
    run_copy(
        &client(),
        plan,
        dest,
        NET_CONNECTIONS,
        &AtomicBool::new(false),
        &|_| {},
    )
    .expect("copie")
}

/// Dossier de l'hôte du serveur sous la destination : `<dest>/127.0.0.1:<port>`.
fn host_dir(dest: &Path, server: &TestServer) -> PathBuf {
    dest.join(format!("127.0.0.1:{}", server.port()))
}

fn count(plan: &CopyPlan, kind: CopyKind) -> usize {
    plan.items.iter().filter(|i| i.kind == kind).count()
}

fn rels(plan: &CopyPlan) -> Vec<String> {
    plan.items
        .iter()
        .map(|i| i.rel.to_string_lossy().into_owned())
        .collect()
}

/// Tous les fichiers sous `dir` (chemins complets), récursivement.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn gets(server: &TestServer) -> Vec<String> {
    server
        .requests()
        .into_iter()
        .filter(|(m, _, _)| m == "GET")
        .map(|(_, p, _)| p)
        .collect()
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn plan_lists_master_variants_inits_segments() {
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 2, 5));
    let server = TestServer::start(fx.dir().to_path_buf());
    let all = plan(&server, fx.master(), &CopyChoice::default());
    assert_eq!(count(&all, CopyKind::Manifest), 3, "{:?}", rels(&all));
    assert_eq!(count(&all, CopyKind::Init), 2);
    assert_eq!(count(&all, CopyKind::Segment), 10);
    let host = format!("127.0.0.1:{}", server.port());
    assert_eq!(all.manifest, PathBuf::from(format!("{host}/master.m3u8")));
    assert_eq!(all.origin, server.url(fx.master()));
    assert!(!all.live);
    assert!(all.missing.is_empty());
    // Toutes les variantes sont décrites, choisies ou non.
    assert_eq!(all.variants.len(), 2);
    assert_eq!(all.variants[1].rank, 1);
    assert_eq!(all.variants[1].bandwidth, 2_000_000);
    assert!(all.variants[1].duration_s > 0.0);
    let one = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: Some(vec![1]),
            ..CopyChoice::default()
        },
    );
    assert_eq!(count(&one, CopyKind::Manifest), 2, "{:?}", rels(&one));
    assert_eq!(count(&one, CopyKind::Init), 1);
    assert_eq!(count(&one, CopyKind::Segment), 5);
    assert!(rels(&one).contains(&format!("{host}/{}", fx.init(1, 0))));
    assert!(!rels(&one).iter().any(|r| r.contains("/v0/")));
    assert_eq!(one.variants.len(), 2);
    // Estimation : débit déclaré × durée, en octets, de la seule variante choisie.
    let want = (2_000_000.0 * one.variants[1].duration_s / 8.0).ceil() as u64;
    assert_eq!(one.estimate_bytes, want);
    assert!(all.estimate_bytes > one.estimate_bytes);
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn plan_includes_audio_and_iframe_when_chosen() {
    let spec = HlsSpec {
        audio_rendition: Some("fr".to_string()),
        ..HlsSpec::new("ts_ref", 1, 3)
    };
    let fx = HlsFixture::build(&spec);
    let master = fx.dir().join(fx.master());
    let mut text = std::fs::read_to_string(&master).unwrap();
    text.push_str("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=80000,URI=\"iframe/index.m3u8\"\n");
    std::fs::write(&master, text).unwrap();
    std::fs::create_dir_all(fx.dir().join("iframe")).unwrap();
    std::fs::write(
        fx.dir().join("iframe/index.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n#EXT-X-I-FRAMES-ONLY\n\
         #EXTINF:2.000,\n#EXT-X-BYTERANGE:188@0\n../v0/seg0.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let server = TestServer::start(fx.dir().to_path_buf());
    let host = format!("127.0.0.1:{}", server.port());
    let audio_pl = format!("{host}/a/index.m3u8");
    let iframe_pl = format!("{host}/iframe/index.m3u8");
    let none = plan(&server, fx.master(), &CopyChoice::default());
    assert!(!rels(&none).contains(&audio_pl), "{:?}", rels(&none));
    assert!(!rels(&none).contains(&iframe_pl));
    let both = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: None,
            audio: true,
            iframe: true,
        },
    );
    let r = rels(&both);
    assert!(r.contains(&audio_pl), "{r:?}");
    assert!(r.contains(&iframe_pl), "{r:?}");
    // Segments du rendu (`../v0/seg<k>.ts`), chacun une fois.
    for k in 0..3 {
        let seg = format!("{host}/v0/seg{k}.ts");
        assert_eq!(r.iter().filter(|x| **x == seg).count(), 1, "{r:?}");
    }
    let audio_only = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: None,
            audio: true,
            iframe: false,
        },
    );
    assert!(rels(&audio_only).contains(&audio_pl));
    assert!(!rels(&audio_only).contains(&iframe_pl));
    // La copie entière s'écrit sans réécriture (URI relatives).
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&both, dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert!(
        host_dir(dest.path(), &server)
            .join("iframe/index.m3u8")
            .is_file()
    );
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn relative_playlist_copied_byte_for_byte() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    for name in [fx.master().to_string(), fx.media(0), fx.media(1)] {
        let text = std::fs::read_to_string(fx.dir().join(&name)).unwrap();
        assert_eq!(rewrite_playlist(&text, &server.url(&name)), None, "{name}");
    }
    let dest = tempfile::tempdir().unwrap();
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let out = copy(&p, dest.path());
    let host = host_dir(dest.path(), &server);
    assert_eq!(out.manifest, host.join("master.m3u8"));
    assert!(out.missing.is_empty());
    for name in [
        fx.master().to_string(),
        fx.media(0),
        fx.media(1),
        fx.segment(0, 0),
        fx.segment(1, 2),
    ] {
        assert_eq!(
            std::fs::read(host.join(&name)).unwrap(),
            std::fs::read(fx.dir().join(&name)).unwrap(),
            "{name}"
        );
    }
    assert!(
        !walk(dest.path())
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "orig" || e == "part")),
        "{:?}",
        walk(dest.path())
    );
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn absolute_and_other_host_uris_rewritten() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    let other = TestServer::start(fx.dir().to_path_buf());
    let media = fx.dir().join(fx.media(0));
    let original = std::fs::read_to_string(&media)
        .unwrap()
        .replace("seg0.ts", server.url("v0/seg0.ts").as_str())
        .replace("seg1.ts", other.url("v0/seg1.ts").as_str())
        .replace("seg2.ts", "/v0/seg2.ts");
    std::fs::write(&media, &original).unwrap();
    let base = server.url(&fx.media(0));
    let rewritten = rewrite_playlist(&original, &base).expect("réécrite");
    assert_eq!(rewritten.lines().count(), original.lines().count());
    let other_host = format!("127.0.0.1:{}", other.port());
    let uris: Vec<&str> = rewritten
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert_eq!(
        uris,
        [
            "seg0.ts".to_string(),
            format!("../../{other_host}/v0/seg1.ts"),
            "seg2.ts".to_string()
        ]
    );
    // Les autres lignes ne changent pas.
    for (a, b) in original.lines().zip(rewritten.lines()) {
        if a.starts_with('#') {
            assert_eq!(a, b);
        }
    }
    let dest = tempfile::tempdir().unwrap();
    let out = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let local = host_dir(dest.path(), &server).join(fx.media(0));
    assert_eq!(std::fs::read_to_string(&local).unwrap(), rewritten);
    let orig = PathBuf::from(format!("{}.orig", local.display()));
    assert_eq!(std::fs::read_to_string(orig).unwrap(), original);
    // Le maître, relatif, n'a pas d'original à côté.
    assert!(
        !host_dir(dest.path(), &server)
            .join("master.m3u8.orig")
            .exists()
    );
    assert_eq!(
        std::fs::read(dest.path().join(&other_host).join("v0/seg1.ts")).unwrap(),
        std::fs::read(fx.dir().join(fx.segment(0, 1))).unwrap()
    );
    assert!(host_dir(dest.path(), &server).join("v0/seg2.ts").is_file());
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn byterange_resource_downloaded_once() {
    let dir = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(dir.path().join("all.ts"), &data).unwrap();
    let text = "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n\
                #EXTINF:2.000,\n#EXT-X-BYTERANGE:10000@0\nall.ts\n\
                #EXTINF:2.000,\n#EXT-X-BYTERANGE:10000\nall.ts\n\
                #EXTINF:2.000,\n#EXT-X-BYTERANGE:10000\nall.ts\n#EXT-X-ENDLIST\n";
    std::fs::write(dir.path().join("media.m3u8"), text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    assert_eq!(rewrite_playlist(text, &server.url("media.m3u8")), None);
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    assert_eq!(count(&p, CopyKind::Segment), 1, "{:?}", rels(&p));
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    let host = host_dir(dest.path(), &server);
    assert_eq!(out.manifest, host.join("media.m3u8"));
    assert_eq!(std::fs::read(host.join("all.ts")).unwrap(), data);
    assert_eq!(
        std::fs::read_to_string(host.join("media.m3u8")).unwrap(),
        text
    );
    let all: Vec<_> = server
        .requests()
        .into_iter()
        .filter(|(_, p, _)| p == "/all.ts")
        .collect();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].0, "GET");
    assert_eq!(all[0].2, None, "ressource entière, sans plage");
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn encrypted_segments_copied_keys_left_remote() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].key = Some(HlsKeySpec {
        method: "AES-128".to_string(),
        keyformat: None,
    });
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    assert!(!rels(&p).iter().any(|r| r.ends_with("key.bin")));
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    let host = host_dir(dest.path(), &server);
    for k in 0..3 {
        assert_eq!(
            std::fs::read(host.join(fx.segment(0, k))).unwrap(),
            std::fs::read(fx.dir().join(fx.segment(0, k))).unwrap()
        );
    }
    assert!(!gets(&server).iter().any(|p| p.ends_with("key.bin")));
    assert!(!walk(dest.path()).iter().any(|p| p.ends_with("key.bin")));
    // L'URI de clé, relative, est rendue distante (absolue) : jamais un fichier local.
    let local = std::fs::read_to_string(host.join(fx.media(0))).unwrap();
    let key_line = local
        .lines()
        .find(|l| l.starts_with("#EXT-X-KEY"))
        .expect("EXT-X-KEY gardée");
    assert!(
        key_line.contains(&format!("URI=\"{}\"", server.url("key.bin"))),
        "{key_line}"
    );
}

fn local_copy_messages(manifest: &Path) -> Vec<ma_core::Message> {
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_manifest(
        &Location::File(manifest.to_path_buf()),
        &resolver,
        &AtomicBool::new(false),
    )
    .expect("manifeste local");
    m.finding_messages()
        .into_iter()
        .filter(|m| m.id.starts_with("ott-local-copy"))
        .collect()
}

fn url_param(m: &ma_core::Message) -> String {
    m.params
        .iter()
        .find(|(n, _)| *n == "url")
        .map(|(_, v)| match v {
            ma_core::Param::Text(t) => t.clone(),
            v => panic!("{v:?}"),
        })
        .expect("paramètre url")
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn live_snapshot_warns() {
    let spec = HlsSpec {
        live: true,
        ..HlsSpec::new("ts_ref", 1, 3)
    };
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    assert!(p.live);
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert!(out.live);
    let host = host_dir(dest.path(), &server);
    for k in 0..3 {
        assert!(host.join(fx.segment(0, k)).is_file());
    }
    let origin = read_origin(&out.manifest).expect("origine");
    assert!(origin.live);
    assert_eq!(origin.url, server.url(fx.master()));
    let msgs = local_copy_messages(&out.manifest);
    let ids: Vec<&str> = msgs.iter().map(|m| m.id).collect();
    assert_eq!(ids, ["ott-local-copy", "ott-local-copy-live"], "{msgs:?}");
    assert_eq!(msgs[0].severity, Severity::Info);
    assert_eq!(msgs[1].severity, Severity::Warning);
    for m in &msgs {
        assert_eq!(url_param(m), server.url(fx.master()).as_str());
    }
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn origin_is_per_copy() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let a = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    let b = copy(
        &plan(&server, &fx.media(1), &CopyChoice::default()),
        dest.path(),
    );
    let host = host_dir(dest.path(), &server);
    assert_eq!(a.manifest, host.join("master.m3u8"));
    assert_eq!(b.manifest, host.join(fx.media(1)));
    let origins: Vec<PathBuf> = walk(dest.path())
        .into_iter()
        .filter(|p| p.to_string_lossy().ends_with(ORIGIN_SUFFIX))
        .collect();
    assert_eq!(
        origins,
        [
            PathBuf::from(format!(
                "{}{ORIGIN_SUFFIX}",
                host.join("master.m3u8").display()
            )),
            PathBuf::from(format!(
                "{}{ORIGIN_SUFFIX}",
                host.join(fx.media(1)).display()
            )),
        ]
    );
    let oa = read_origin(&a.manifest).unwrap();
    let ob = read_origin(&b.manifest).unwrap();
    assert_eq!(oa.url, server.url(fx.master()));
    assert_eq!(ob.url, server.url(&fx.media(1)));
    assert!(!oa.live && !ob.live);
    let msgs = local_copy_messages(&a.manifest);
    assert_eq!(
        msgs.iter().map(|m| m.id).collect::<Vec<_>>(),
        ["ott-local-copy"]
    );
    assert_eq!(url_param(&msgs[0]), server.url(fx.master()).as_str());
    assert_eq!(
        url_param(&local_copy_messages(&b.manifest)[0]),
        server.url(&fx.media(1)).as_str()
    );
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn missing_segment_listed_copy_continues() {
    let spec = HlsSpec {
        removed: vec![(0, 2)],
        ..HlsSpec::new("ts_ref", 1, 5)
    };
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let out = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert_eq!(out.missing, [server.url(&fx.segment(0, 2))]);
    let host = host_dir(dest.path(), &server);
    for k in [0, 1, 3, 4] {
        assert!(host.join(fx.segment(0, k)).is_file(), "{k}");
    }
    assert!(!host.join(fx.segment(0, 2)).exists());
    assert!(read_origin(&out.manifest).is_some());
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn cancel_keeps_complete_files_resume_skips_them() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 6));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    for k in 3..6 {
        server.fault(&fx.segment(0, k), Fault::Hold);
    }
    let dest = tempfile::tempdir().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<CopyProgress>();
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::scope(|s| {
        let c = Arc::clone(&cancel);
        let tx = std::sync::Mutex::new(tx);
        let (p, dest) = (&p, dest.path());
        s.spawn(move || {
            let r = run_copy(&client(), p, dest, NET_CONNECTIONS, &c, &|pr| {
                let _ = tx.lock().unwrap().send(pr);
            });
            done_tx.send(r).unwrap();
        });
        // Attente d'état : 3 fichiers faits.
        let deadline = Instant::now() + WAIT;
        loop {
            let pr = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("3 fichiers faits");
            if pr.files_done >= 3 {
                break;
            }
        }
        let t0 = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let r = done_rx.recv_timeout(WAIT).expect("copie finie");
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        match r.expect_err("annulée") {
            CopyError::Net(e) => assert_eq!(e.kind, ma_io::NetErrorKind::Cancelled),
            e @ CopyError::Io(_) => panic!("{e:?}"),
        }
    });
    let host = host_dir(dest.path(), &server);
    for k in 0..3 {
        assert_eq!(
            std::fs::read(host.join(fx.segment(0, k))).unwrap(),
            std::fs::read(fx.dir().join(fx.segment(0, k))).unwrap()
        );
    }
    let files = walk(dest.path());
    assert!(
        !files
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "part")),
        "{files:?}"
    );
    assert!(
        !files
            .iter()
            .any(|p| p.to_string_lossy().ends_with(ORIGIN_SUFFIX)),
        "{files:?}"
    );
    // Relance : les fichiers complets ne sont pas redemandés.
    for k in 3..6 {
        server.clear_faults(&fx.segment(0, k));
    }
    let before = server.requests().len();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    let again: Vec<String> = server.requests()[before..]
        .iter()
        .map(|(_, p, _)| p.clone())
        .collect();
    for k in 0..3 {
        let seg = format!("/{}", fx.segment(0, k));
        assert!(!again.contains(&seg), "{seg} redemandé : {again:?}");
    }
    for k in 3..6 {
        assert!(host.join(fx.segment(0, k)).is_file());
    }
    assert!(read_origin(&out.manifest).is_some());
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn parallel_within_connection_limit() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 6));
    let server = TestServer::start(fx.dir().to_path_buf());
    server.fault("*", Fault::Latency(Duration::from_millis(30)));
    let dest = tempfile::tempdir().unwrap();
    let out = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert!(out.missing.is_empty());
    let n = server.max_in_flight();
    assert!(n <= NET_CONNECTIONS, "{n}");
    assert!(n >= 2, "copie parallèle attendue : {n}");
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn no_path_escapes_destination() {
    assert_eq!(safe_rel(&Url::parse("file:///etc/passwd").unwrap()), None);
    assert_eq!(
        safe_rel(&Url::parse("http://h.test/a/%2e%2e/b.ts").unwrap()),
        Some(PathBuf::from("h.test/b.ts"))
    );
    assert_eq!(
        safe_rel(&Url::parse("http://h.test/a/%2F/b.ts").unwrap()),
        None
    );
    assert_eq!(safe_rel(&Url::parse("http://h.test/dir/").unwrap()), None);
    assert_eq!(
        safe_rel(&Url::parse("http://user:pw@h.test:8080/a%20b.ts?x=1").unwrap()),
        Some(PathBuf::from("h.test:8080/a b.ts"))
    );
    let dir = tempfile::tempdir().unwrap();
    let served = dir.path().join("srv");
    std::fs::create_dir_all(served.join("h")).unwrap();
    std::fs::write(served.join("x.ts"), b"hors").unwrap();
    std::fs::write(served.join("h/ok.ts"), b"ok").unwrap();
    std::fs::write(served.join("y.ts"), b"autre").unwrap();
    let server = TestServer::start(served.clone());
    let other = TestServer::start(served.clone());
    let text = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n\
         #EXTINF:2.000,\n../../x.ts\n\
         #EXTINF:2.000,\nfile:///etc/passwd\n\
         #EXTINF:2.000,\n{}\n\
         #EXT-X-MAP:URI=\"file:///etc/hostname\"\n\
         #EXTINF:2.000,\nok.ts\n#EXT-X-ENDLIST\n",
        other.url("y.ts")
    );
    std::fs::write(served.join("h/index.m3u8"), &text).unwrap();
    let dest = dir.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let p = plan(&server, "h/index.m3u8", &CopyChoice::default());
    let out = copy(&p, &dest);
    // Refusées : comptées absentes, jamais demandées.
    assert!(
        out.missing
            .contains(&Url::parse("file:///etc/passwd").unwrap())
    );
    assert!(
        out.missing
            .contains(&Url::parse("file:///etc/hostname").unwrap())
    );
    assert!(
        out.missing.contains(&server.url("x.ts")),
        "{:?}",
        out.missing
    );
    assert!(!gets(&server).contains(&"/x.ts".to_string()));
    // Rien hors de la destination : le dossier parent ne contient que `srv` et `dest`.
    let mut top: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    top.sort();
    assert_eq!(top, ["dest", "srv"]);
    for f in walk(&dest) {
        assert!(f.starts_with(&dest));
    }
    // La playlist locale ne désigne aucun fichier hors de la destination.
    let local = host_dir(&dest, &server).join("h/index.m3u8");
    let lt = std::fs::read_to_string(&local).unwrap();
    assert_eq!(lt.lines().count(), text.lines().count());
    let base = Url::from_file_path(&local).unwrap();
    let mut uris: Vec<String> = lt
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect();
    uris.extend(lt.lines().filter_map(|l| {
        l.strip_prefix("#EXT-X-MAP:URI=\"")
            .map(|r| r.trim_end_matches('"').to_string())
    }));
    for u in &uris {
        let r = base.join(u).unwrap();
        if r.scheme() == "file" {
            let path = r.to_file_path().unwrap();
            assert!(path.starts_with(&dest), "{u} ⇒ {}", path.display());
        }
    }
    assert!(
        dest.join(format!("127.0.0.1:{}", other.port()))
            .join("y.ts")
            .is_file()
    );
    assert!(host_dir(&dest, &server).join("h/ok.ts").is_file());
}
