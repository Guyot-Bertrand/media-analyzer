//! Copie locale d'un contenu HLS (`ma_open::ott::copy`, M8c, `NET.DL.02`) contre le serveur de
//! test local (`ma_testkit::http`) sur des fixtures `ma_testkit::hls`. Aucune requête ne sort de
//! la machine ; chaque copie est écrite dans un dossier temporaire supprimé à la fin.

// Tailles de tests bornées par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::assert_is_empty,
    clippy::similar_names,
    clippy::case_sensitive_file_extension_comparisons
)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use ma_core::Severity;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyChoice, CopyError, CopyKind, CopyOutcome, CopyPlan, CopyProgress,
    DISK_BLOCK, LocationCause, MAX_MISSING_LISTED, MAX_REL_DEPTH, MAX_URI_BYTES, MissingReason,
    ORIGIN_SUFFIX, PlanLimits, REFUSED_URI, plan_hls, plan_hls_with, read_origin, rewrite_playlist,
    run_copy, safe_rel,
};
use ma_open::ott::{
    ControlEvent, ControlOptions, MAX_MANIFEST_SEGMENTS, MAX_MEDIA_PLAYLISTS, MAX_SEGMENT_BYTES,
    ManifestControl, NET_CONNECTIONS, NetResolver, OttManifest, VariantInput, VariantRef,
    open_manifest,
};
use ma_open::{FsResolver, Location, OpenError, Resolver};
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

/// Issue de l'ouverture de `which` dans la copie `m`.
fn open_copied(m: &Arc<OttManifest>, which: VariantRef) -> Result<(), OpenError> {
    let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
    let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
    let input = VariantInput {
        resolver: Arc::new(FsResolver),
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(AtomicBool::new(false)),
        workspace: ws,
        reconstructed: None,
        dash_indexes: None,
    };
    ma_open::Registry::mvp()
        .open_variant(m, which, input, store)
        .map(|media| media.close())
}

/// Budget d'octets sans effet (copies de quelques Mio).
const NO_LIMIT: u64 = 1 << 40;

fn copy(plan: &CopyPlan, dest: &Path) -> CopyOutcome {
    try_copy(plan, dest, NO_LIMIT).expect("copie")
}

fn try_copy(plan: &CopyPlan, dest: &Path, budget: u64) -> Result<CopyOutcome, CopyError> {
    run_copy(
        &client(),
        plan,
        dest,
        NET_CONNECTIONS,
        &budget,
        &AtomicBool::new(false),
        &|_| {},
    )
}

/// URL des ressources absentes.
fn missing_urls(out: &CopyOutcome) -> Vec<Url> {
    out.missing.iter().map(|m| m.url.clone()).collect()
}

/// Raison de l'absence de `url`.
fn reason(out: &CopyOutcome, url: &Url) -> MissingReason {
    out.missing
        .iter()
        .find(|m| m.url == *url)
        .unwrap_or_else(|| panic!("{url} absent de {:?}", out.missing))
        .reason
        .clone()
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

/// Copie d'une variante sur deux, rouverte sans serveur puis avec : la variante et le rendu non
/// copiés sont une information, ni une erreur ni une lecture en ligne (T-I4).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn partial_copy_does_not_go_back_to_the_server() {
    let mut spec = HlsSpec::new("ts_ref", 2, 2);
    spec.audio_rendition = Some("fr".into());
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let choice = CopyChoice {
        variants: Some(vec![0]),
        audio: false,
        iframe: false,
    };
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&plan(&server, fx.master(), &choice), dest.path());
    let before = server.requests().len();
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::local(
        Arc::new(client()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let m = open_manifest(
        &Location::File(out.manifest.clone()),
        &resolver,
        &AtomicBool::new(false),
    )
    .expect("copie rouverte");
    let mut msgs = m.finding_messages();
    ManifestControl::run(
        &m,
        &ControlOptions::default(),
        &resolver,
        &AtomicBool::new(false),
        &mut |e| {
            if let ControlEvent::Message(m) = e {
                msgs.push(m);
            }
        },
    );
    assert!(m.variants.iter().all(|v| v.error.is_none()));
    assert!(
        !msgs.iter().any(|m| m.severity == Severity::Error),
        "{msgs:?}"
    );
    let skipped: Vec<_> = msgs
        .iter()
        .filter(|m| m.id == "hls-playlist-not-copied")
        .map(|m| {
            (
                m.severity,
                m.params.iter().find(|p| p.0 == "playlist").cloned(),
            )
        })
        .collect();
    let at = |s: &str| {
        (
            Severity::Info,
            Some(("playlist", ma_core::Param::Text(s.into()))),
        )
    };
    assert_eq!(skipped, [at("variant:1"), at("rendition:0")]);
    // Les ouvrir dit la vraie raison, pas « introuvable ».
    assert!(open_copied(&m, VariantRef::Variant(0)).is_ok());
    for which in [VariantRef::Variant(1), VariantRef::Rendition(0)] {
        let e = open_copied(&m, which).expect_err("pas copiée");
        assert!(matches!(e, OpenError::NotCopied), "{which:?} : {e:?}");
    }
    let e = open_copied(&m, VariantRef::Variant(9)).expect_err("inconnue");
    assert!(matches!(e, OpenError::NotFound), "{e:?}");
    assert_eq!(server.requests().len(), before, "aucune requête");
}

/// Rendu à l'`URI` illisible, dans une copie : écartée à la lecture avec un constat à sa ligne ; le
/// rendu n'a alors pas de playlist, il n'est jamais dit « non copié ».
#[ma_trace::covers("NET.DL.02")]
#[test]
fn rendition_with_a_bad_uri_is_not_said_not_copied() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let choice = CopyChoice {
        variants: None,
        audio: true,
        iframe: false,
    };
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&plan(&server, fx.master(), &choice), dest.path());
    let mut text = std::fs::read_to_string(&out.manifest).unwrap();
    text.push_str("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"fr\",URI=\"http://[\"\n");
    std::fs::write(&out.manifest, text).unwrap();
    let m = open_manifest(
        &Location::File(out.manifest),
        &(Arc::new(FsResolver) as Arc<dyn Resolver>),
        &AtomicBool::new(false),
    )
    .expect("copie rouverte");
    assert!(m.local_copy.is_some());
    let msgs = m.finding_messages();
    assert!(msgs.iter().any(|m| m.id == "hls-invalid-uri"), "{msgs:?}");
    assert_eq!(m.renditions[0].uri, None);
    let e = open_copied(&m, VariantRef::Rendition(0)).expect_err("sans playlist");
    assert!(matches!(e, OpenError::NotFound), "{e:?}");
}

/// Segment `EXT-X-GAP` : ni demandé ni compté absent de la copie (z2-I6).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn declared_gap_is_not_copied_nor_missing() {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.tags.push((1, "#EXT-X-GAP".into()));
    spec.removed = vec![(0, 1)];
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    assert_eq!(count(&p, CopyKind::Segment), 3);
    let dest = tempfile::tempdir().unwrap();
    assert_eq!(missing_urls(&copy(&p, dest.path())), []);
}

/// Init employé seulement par des segments `EXT-X-GAP` : ni copié, ni demandé au serveur quand la
/// copie est rouverte (relecture du lot 2, I2).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_does_not_fetch_the_init_of_declared_gaps() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    spec.tags = vec![(3, "#EXT-X-GAP".into()), (4, "#EXT-X-GAP".into())];
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    // Adresse absolue : la copie ne peut pas la rendre locale.
    let media = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&media).unwrap();
    let init = server.url(&fx.init(0, 1));
    let absolute = text.replace("URI=\"init1.mp4\"", &format!("URI=\"{init}\""));
    assert_ne!(absolute, text);
    std::fs::write(&media, absolute).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let out = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert_eq!(missing_urls(&out), []);
    let before = server.requests().len();
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::local(
        Arc::new(client()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    let m = open_manifest(
        &Location::File(out.manifest.clone()),
        &resolver,
        &AtomicBool::new(false),
    )
    .expect("copie rouverte");
    let mut errors = Vec::new();
    ManifestControl::run(
        &m,
        &ControlOptions::default(),
        &resolver,
        &AtomicBool::new(false),
        &mut |e| {
            if let ControlEvent::Message(m) = e
                && m.severity == Severity::Error
            {
                errors.push(m);
            }
        },
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(server.requests().len(), before, "aucune requête");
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
    assert_eq!(missing_urls(&out), [server.url(&fx.segment(0, 2))]);
    assert_eq!(
        reason(&out, &server.url(&fx.segment(0, 2))),
        MissingReason::Unreachable(ma_io::NetErrorKind::Status(404))
    );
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
            let r = run_copy(&client(), p, dest, NET_CONNECTIONS, &NO_LIMIT, &c, &|pr| {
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
            e => panic!("{e:?}"),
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
    let before = gets(&server).len();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    let again = gets(&server)[before..].to_vec();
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
        safe_rel(&Url::parse("http://user:pw@h.test:8080/a%20b.ts#f").unwrap()),
        Some(PathBuf::from("h.test:8080/a b.ts"))
    );
    // Requête : nom distinct (empreinte), extension gardée.
    let q = safe_rel(&Url::parse("http://h.test/a%20b.ts?x=1").unwrap())
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(q.starts_with("h.test/a b~") && q.ends_with(".ts"), "{q}");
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
    for u in ["file:///etc/passwd", "file:///etc/hostname"] {
        assert_eq!(
            reason(&out, &Url::parse(u).unwrap()),
            MissingReason::Refused
        );
    }
    assert_eq!(reason(&out, &server.url("x.ts")), MissingReason::Refused);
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

/// Point 7 (suite) : URI hostiles dans les balises du maître (`EXT-X-MEDIA`,
/// `EXT-X-I-FRAME-STREAM-INF`), barre oblique inverse, `%2e%2e`, `EXT-X-BYTERANGE` sur une URI
/// refusée ; les variantes hors du plan restent distantes (absolues), les refusées reçoivent
/// `REFUSED_URI`.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hostile_master_tags_and_unplanned_variants() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let master = fx.dir().join(fx.master());
    let mut text = std::fs::read_to_string(&master).unwrap();
    text = text.replacen(
        "#EXT-X-VERSION:3\n",
        "#EXT-X-VERSION:3\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"file:///etc/passwd\"\n",
        1,
    );
    text.push_str("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1000,URI=\"../../../i.m3u8\"\n");
    std::fs::write(&master, &text).unwrap();
    let media = fx.dir().join(fx.media(1));
    let m = std::fs::read_to_string(&media)
        .unwrap()
        .replacen("seg0.ts", "a\\..\\..\\v1\\seg0.ts", 1)
        .replacen(
            "#EXTINF:2.000,\nseg1.ts",
            "#EXTINF:2.000,\n%2e%2e/%2e%2e/%2e%2e/x.ts\n#EXTINF:2.000,\n#EXT-X-BYTERANGE:10@0\nfile:///etc/passwd\n#EXTINF:2.000,\nseg1.ts",
            1,
        );
    std::fs::write(&media, &m).unwrap();
    let server = TestServer::start(fx.dir().to_path_buf());
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("dest");
    std::fs::create_dir_all(&dest).unwrap();
    let p = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: Some(vec![1]),
            audio: true,
            iframe: true,
        },
    );
    let out = copy(&p, &dest);
    assert_eq!(
        reason(&out, &Url::parse("file:///etc/passwd").unwrap()),
        MissingReason::Refused
    );
    assert_eq!(reason(&out, &server.url("i.m3u8")), MissingReason::Refused);
    assert_eq!(reason(&out, &server.url("x.ts")), MissingReason::Refused);
    assert!(!gets(&server).iter().any(|g| g == "/i.m3u8" || g == "/x.ts"));
    let host = host_dir(&dest, &server);
    let lm = std::fs::read_to_string(host.join(fx.master())).unwrap();
    assert_eq!(lm.lines().count(), text.lines().count());
    // Variante 0, hors du plan : distante ; variante 1 : locale.
    assert!(
        lm.lines().any(|l| l == server.url(&fx.media(0)).as_str()),
        "{lm}"
    );
    assert!(lm.lines().any(|l| l == fx.media(1)), "{lm}");
    assert!(lm.contains(&format!("URI=\"{REFUSED_URI}\"")), "{lm}");
    assert!(!lm.contains("file:") && !lm.contains("../../../"), "{lm}");
    let lv = std::fs::read_to_string(host.join(fx.media(1))).unwrap();
    assert_eq!(lv.lines().count(), m.lines().count());
    // Chaque URI locale reste sous la destination.
    for (local, txt) in [(host.join(fx.master()), &lm), (host.join(fx.media(1)), &lv)] {
        let base = Url::from_file_path(&local).unwrap();
        for l in txt.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let r = base.join(l).unwrap();
            if r.scheme() == "file" {
                let path = r.to_file_path().unwrap();
                assert!(path.starts_with(&dest), "{l} ⇒ {}", path.display());
            }
        }
    }
    for f in walk(dir.path()) {
        assert!(f.starts_with(&dest), "{}", f.display());
    }
}

/// Point d'attention I1 : budget d'octets de la copie (place libre ou borne de l'espace) tenu
/// pendant la copie, ressource lue par plages comprise ; les fichiers complets restent.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_stops_at_byte_budget() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 4));
    let server = TestServer::start(fx.dir().to_path_buf());
    let sizes = fx.segment_sizes(0).to_vec();
    let budget = sizes[0] + sizes[1] / 2;
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let r = run_copy(
        &client(),
        &p,
        dest.path(),
        1,
        &budget,
        &AtomicBool::new(false),
        &|_| {},
    );
    match r {
        // Segment 1 annoncé au-delà du reste du budget : refusé dès ses en-têtes.
        Err(CopyError::NoSpace { written, limit }) => {
            assert_eq!(limit, budget);
            assert!(written <= budget, "{written}");
        }
        r => panic!("{r:?}"),
    }
    let host = host_dir(dest.path(), &server);
    assert_eq!(
        std::fs::read(host.join(fx.segment(0, 0))).unwrap(),
        std::fs::read(fx.dir().join(fx.segment(0, 0))).unwrap()
    );
    let files = walk(dest.path());
    assert_eq!(files, [host.join(fx.segment(0, 0))], "{files:?}");
    // Ressource entière d'une playlist à plages : jamais au-delà du budget.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("all.ts"), vec![0x47u8; 300_000]).unwrap();
    std::fs::write(
        dir.path().join("media.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n\
         #EXTINF:2.000,\n#EXT-X-BYTERANGE:188@0\nall.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let srv = TestServer::start(dir.path().to_path_buf());
    let p = plan(&srv, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    assert!(matches!(
        try_copy(&p, dest.path(), 100_000),
        Err(CopyError::NoSpace { limit: 100_000, .. })
    ));
    assert_eq!(walk(dest.path()), Vec::<PathBuf>::new());
}

/// Point d'attention I3 : un segment au-delà du plafond d'un segment est absent (raison
/// `TooLarge`), la copie continue ; jamais « place insuffisante ».
#[ma_trace::covers("NET.DL.02")]
#[test]
fn oversized_segment_is_missing_not_no_space() {
    let dir = tempfile::tempdir().unwrap();
    // Fichier creux : aucun octet écrit sur le disque.
    let big = std::fs::File::create(dir.path().join("big.ts")).unwrap();
    big.set_len(MAX_SEGMENT_BYTES + 1).unwrap();
    drop(big);
    std::fs::write(dir.path().join("small.ts"), vec![0x47u8; 188]).unwrap();
    std::fs::write(
        dir.path().join("media.m3u8"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\nbig.ts\n#EXTINF:2.000,\nsmall.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(
        reason(&out, &server.url("big.ts")),
        MissingReason::TooLarge {
            limit: MAX_SEGMENT_BYTES
        }
    );
    let host = host_dir(dest.path(), &server);
    assert!(host.join("small.ts").is_file());
    assert!(!host.join("big.ts").exists());
}

/// Point d'attention I4 : deux URL qui ne diffèrent que par la requête donnent deux fichiers
/// distincts (nom déterministe, lignes réécrites, même nombre de lignes) ; deux URL qui
/// donneraient le même nom local sont signalées, jamais confondues.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn query_urls_get_distinct_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("get.ts"), vec![0x47u8; 376]).unwrap();
    std::fs::write(dir.path().join("a.ts"), vec![0x47u8; 188]).unwrap();
    let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n\
                #EXTINF:2.000,\nget.ts?seq=1\n#EXTINF:2.000,\nget.ts?seq=2#frag\n\
                #EXTINF:2.000,\na.ts\n#EXTINF:2.000,\na%2Ets\n#EXT-X-ENDLIST\n";
    std::fs::write(dir.path().join("media.m3u8"), text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let p2 = plan(&server, "media.m3u8", &CopyChoice::default());
    assert_eq!(p.rewrites, p2.rewrites, "noms déterministes");
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(
        reason(&out, &server.url("a%2Ets")),
        MissingReason::NameCollision
    );
    assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
    let host = host_dir(dest.path(), &server);
    let local = host.join("media.m3u8");
    let lt = std::fs::read_to_string(&local).unwrap();
    assert_eq!(lt.lines().count(), text.lines().count());
    let base = Url::from_file_path(&local).unwrap();
    let uris: Vec<&str> = lt
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let q1 = base.join(uris[0]).unwrap().to_file_path().unwrap();
    let q2 = base.join(uris[1]).unwrap().to_file_path().unwrap();
    assert_ne!(q1, q2);
    assert!(q1.is_file() && q2.is_file(), "{lt}");
    assert!(q1.starts_with(&host) && q2.starts_with(&host));
    assert_eq!(uris[2], "a.ts");
    // L'URL confondue reste distante.
    assert_eq!(uris[3], server.url("a%2Ets").as_str());
}

/// Défense en profondeur (S10) : un corps de playlist ou de MPD servi comme segment ou init
/// n'est jamais rangé ; il est absent (raison `NotMedia`).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn playlist_served_as_segment_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s0.ts"), vec![0x47u8; 188]).unwrap();
    std::fs::write(
        dir.path().join("s1.ts"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nfile:///etc/passwd\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("init.mp4"),
        "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"></MPD>\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("media.m3u8"),
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MAP:URI=\"init.mp4\"\n\
         #EXTINF:2.000,\ns0.ts\n#EXTINF:2.000,\ns1.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(reason(&out, &server.url("s1.ts")), MissingReason::NotMedia);
    assert_eq!(
        reason(&out, &server.url("init.mp4")),
        MissingReason::NotMedia
    );
    let host = host_dir(dest.path(), &server);
    assert!(host.join("s0.ts").is_file());
    assert!(!host.join("s1.ts").exists());
    assert!(!host.join("init.mp4").exists());
    assert!(
        !walk(dest.path())
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "part"))
    );
}

fn write_master(dir: &Path, uris: &[String]) {
    let mut m = String::from("#EXTM3U\n");
    for u in uris {
        m.push_str("#EXT-X-STREAM-INF:BANDWIDTH=1000\n");
        m.push_str(u);
        m.push('\n');
    }
    std::fs::write(dir.join("master.m3u8"), m).unwrap();
}

fn media_text(n: usize) -> String {
    let mut t = String::with_capacity(n * 16 + 64);
    t.push_str("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for _ in 0..n {
        t.push_str("#EXTINF:1,\ns.ts\n");
    }
    t.push_str("#EXT-X-ENDLIST\n");
    t
}

/// Plan sous des bornes de lecture `limits`.
fn plan_with(
    server: &TestServer,
    path: &str,
    choice: &CopyChoice,
    limits: &PlanLimits,
) -> Result<CopyPlan, CopyError> {
    plan_hls_with(
        &client(),
        &server.url(path),
        choice,
        &AtomicBool::new(false),
        limits,
    )
}

/// Point d'attention I2 et revue S14 : budget de lecture du manifeste (Ruling 14), à petites
/// bornes injectées : au-delà des playlists choisies, du texte lu, des segments ou des octets
/// réécrits, le plan échoue (`ManifestBudget`), sans dégradation silencieuse ; en deçà, il
/// réussit.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn manifest_budget_is_typed() {
    let small = PlanLimits {
        media_playlists: 4,
        text_bytes: 1 << 20,
        segments: 20,
        rewrite_bytes: 1 << 20,
        plan_bytes: 1 << 30,
        dirs: 1000,
        ..PlanLimits::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let uris: Vec<String> = (0..5).map(|i| format!("v{i}.m3u8")).collect();
    for u in &uris {
        std::fs::write(dir.path().join(u), media_text(5)).unwrap();
    }
    write_master(dir.path(), &uris);
    let server = TestServer::start(dir.path().to_path_buf());
    let all = CopyChoice::default();
    // Trop de playlists choisies : aucune n'est demandée.
    let r = plan_with(&server, "master.m3u8", &all, &small);
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    assert_eq!(gets(&server).len(), 1, "{:?}", gets(&server));
    let four = CopyChoice {
        variants: Some(vec![0, 1, 2, 3]),
        ..CopyChoice::default()
    };
    // Trop de segments (4 × 5 = 20 : dans la borne ; 5 × 5 au-delà).
    let segs = PlanLimits {
        media_playlists: 8,
        ..small
    };
    assert!(plan_with(&server, "master.m3u8", &four, &segs).is_ok());
    let r = plan_with(&server, "master.m3u8", &all, &segs);
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    // Trop de texte lu.
    let master_len = std::fs::metadata(dir.path().join("master.m3u8"))
        .unwrap()
        .len();
    let text = PlanLimits {
        text_bytes: master_len + media_text(5).len() as u64,
        ..small
    };
    let r = plan_with(&server, "master.m3u8", &four, &text);
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    // Trop d'octets réécrits : chaque URI de clé (« k ») devient absolue.
    let mut keys = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for _ in 0..200 {
        keys.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:1,\ns.ts\n");
    }
    keys.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(dir.path().join("keys.m3u8"), &keys).unwrap();
    let grow = PlanLimits {
        segments: 1000,
        rewrite_bytes: keys.len() as u64 + 100,
        ..small
    };
    let r = plan_with(&server, "keys.m3u8", &all, &grow);
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    let room = PlanLimits {
        rewrite_bytes: 4 * keys.len() as u64,
        ..grow
    };
    let p = plan_with(&server, "keys.m3u8", &all, &room).unwrap();
    assert!(p.rewrites[0].1.len() > keys.len());
}

/// Bornes réelles du produit (`MAX_MEDIA_PLAYLISTS`, `MAX_MANIFEST_SEGMENTS`) : même chemin que
/// [`manifest_budget_is_typed`], à pleine taille.
#[ma_trace::covers("NET.DL.02")]
#[test]
#[ignore = "lent (~15 s en debug : 1,25 M segments analysés) ; bornes réduites dans manifest_budget_is_typed"]
fn manifest_budget_real_constants() {
    let dir = tempfile::tempdir().unwrap();
    let uris: Vec<String> = (0..=MAX_MEDIA_PLAYLISTS)
        .map(|i| format!("v{i}.m3u8"))
        .collect();
    for u in &uris {
        std::fs::write(dir.path().join(u), media_text(1)).unwrap();
    }
    write_master(dir.path(), &uris);
    let server = TestServer::start(dir.path().to_path_buf());
    let r = plan_hls(
        &client(),
        &server.url("master.m3u8"),
        &CopyChoice::default(),
        &AtomicBool::new(false),
    );
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    assert!(gets(&server).len() <= MAX_MEDIA_PLAYLISTS + 1);
    let dir = tempfile::tempdir().unwrap();
    let per = usize::try_from(MAX_MANIFEST_SEGMENTS / 4).unwrap() + 1;
    let uris: Vec<String> = (0..5).map(|i| format!("v{i}.m3u8")).collect();
    let text = media_text(per);
    for u in &uris {
        std::fs::write(dir.path().join(u), &text).unwrap();
    }
    write_master(dir.path(), &uris);
    let server = TestServer::start(dir.path().to_path_buf());
    let r = plan_hls(
        &client(),
        &server.url("master.m3u8"),
        &CopyChoice::default(),
        &AtomicBool::new(false),
    );
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
}

/// Revue S14 : une URI plus longue que `MAX_URI_BYTES` est refusée (jamais demandée, comptée
/// absente).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn long_uri_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("ok.ts"), vec![0x47u8; 188]).unwrap();
    let long = format!("{}.ts", "a".repeat(MAX_URI_BYTES));
    std::fs::write(
        dir.path().join("media.m3u8"),
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\n{long}\n\
             #EXTINF:2.000,\nok.ts\n#EXT-X-ENDLIST\n"
        ),
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    let local = std::fs::read_to_string(host_dir(dest.path(), &server).join("media.m3u8")).unwrap();
    assert!(!local.contains(&long));
    assert!(local.contains(REFUSED_URI), "{local}");
    assert!(
        out.missing
            .iter()
            .any(|m| m.reason == MissingReason::Refused),
        "{:?}",
        out.missing
    );
    assert!(!gets(&server).iter().any(|g| g.len() > MAX_URI_BYTES));
}

/// Revue S14 : les playlists écrites (et leurs `.orig`) comptent dans le budget d'octets :
/// au-delà, `NoSpace` avant toute écriture de playlist, sans origine. Revue finale I-1 : chaque
/// fichier compte un bloc du disque de plus que son corps, chaque dossier créé un bloc.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn playlists_count_in_byte_budget() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    std::fs::write(
        dir.path().join("media.m3u8"),
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\n{}\n#EXT-X-ENDLIST\n",
            server.url("s.ts")
        ),
    )
    .unwrap();
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    // Segment (corps et un bloc) et dossier de l'hôte : la place des playlists manque.
    let segment = 188 + 2 * DISK_BLOCK;
    match try_copy(&p, dest.path(), segment + 10) {
        Err(CopyError::NoSpace { written, limit }) => {
            assert_eq!(limit, segment + 10);
            assert!(written > limit, "{written}");
        }
        r => panic!("{r:?}"),
    }
    let host = host_dir(dest.path(), &server);
    assert_eq!(walk(dest.path()), [host.join("s.ts")]);
    // Avec la place des playlists (corps et un bloc chacune) : copie complète.
    let (text, orig) = (&p.rewrites[0].1, &p.rewrites[0].2);
    let need = segment + (text.len() + orig.len()) as u64 + 2 * DISK_BLOCK;
    let dest = tempfile::tempdir().unwrap();
    let out = try_copy(&p, dest.path(), need).expect("copie");
    assert!(out.missing.is_empty());
    assert!(read_origin(&out.manifest).is_some());
    let dest = tempfile::tempdir().unwrap();
    assert!(matches!(
        try_copy(&p, dest.path(), need - 1),
        Err(CopyError::NoSpace { .. })
    ));
}

/// Budget dont la mesure faite pour les playlists (la 2e demande) est interrompue par une
/// annulation : il rend alors sa permission précédente, trop petite pour elles.
struct CancelledWhileMeasured<'a> {
    asked: AtomicBool,
    cancel: &'a AtomicBool,
}

impl CopyBudget for CancelledWhileMeasured<'_> {
    fn allow(&self, _: u64, _: u64) -> u64 {
        if self.asked.swap(true, Ordering::SeqCst) {
            self.cancel.store(true, Ordering::SeqCst);
            return 0;
        }
        NO_LIMIT
    }

    fn ceiling(&self) -> u64 {
        NO_LIMIT
    }
}

/// Une annulation pendant la mesure de la place des playlists est une annulation, jamais une
/// place insuffisante ; segments complets gardés, ni playlist ni origine.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn cancel_while_measuring_playlists_is_a_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    std::fs::write(
        dir.path().join("media.m3u8"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\ns.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let budget = CancelledWhileMeasured {
        asked: AtomicBool::new(false),
        cancel: &cancel,
    };
    let r = run_copy(&client(), &p, dest.path(), 1, &budget, &cancel, &|_| {});
    assert!(cancel.load(Ordering::SeqCst), "playlists mesurées");
    assert!(
        matches!(r, Err(CopyError::Net(ref e)) if e.kind == ma_io::NetErrorKind::Cancelled),
        "{r:?}"
    );
    let host = host_dir(dest.path(), &server);
    assert_eq!(walk(dest.path()), [host.join("s.ts")]);
}

/// Budget sans borne qui note le sort de chaque fichier créé.
#[derive(Default)]
struct FileLog(Mutex<Vec<(&'static str, PathBuf)>>);

impl FileLog {
    fn note(&self, what: &'static str, part: &Path) {
        self.0.lock().unwrap().push((what, part.to_owned()));
    }

    /// Fichiers `what`, triés.
    fn of(&self, what: &str) -> Vec<PathBuf> {
        let log = self.0.lock().unwrap();
        let mut v: Vec<PathBuf> = log
            .iter()
            .filter(|(w, _)| *w == what)
            .map(|(_, p)| p.clone())
            .collect();
        v.sort();
        v
    }
}

impl CopyBudget for FileLog {
    fn allow(&self, _: u64, _: u64) -> u64 {
        u64::MAX
    }

    fn ceiling(&self) -> u64 {
        u64::MAX
    }

    fn opened(&self, part: &Path, file: &std::fs::File) {
        assert_eq!(file.metadata().unwrap().len(), 0, "prévenu avant d'écrire");
        self.note("opened", part);
    }

    fn kept(&self, part: &Path) {
        self.note("kept", part);
    }

    fn removed(&self, part: &Path) {
        assert!(!part.exists(), "prévenu une fois supprimé");
        self.note("removed", part);
    }
}

/// Le budget apprend le sort de chaque fichier que la copie crée : vide à sa création, puis gardé
/// ou supprimé, une fois (segment, segment absent, playlist réécrite et son `.orig`).
#[ma_trace::covers("NET.DL.02")]
#[test]
fn budget_learns_the_fate_of_every_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    std::fs::write(
        dir.path().join("media.m3u8"),
        format!(
            "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\n{}\n#EXTINF:2.000,\nabsent.ts\n#EXT-X-ENDLIST\n",
            server.url("s.ts")
        ),
    )
    .unwrap();
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let log = FileLog::default();
    let out = run_copy(
        &client(),
        &p,
        dest.path(),
        NET_CONNECTIONS,
        &log,
        &AtomicBool::new(false),
        &|_| {},
    )
    .expect("copie");
    assert_eq!(out.missing.len(), 1);
    let (kept, removed) = (log.of("kept"), log.of("removed"));
    assert_eq!((kept.len(), removed.len()), (3, 1), "{kept:?} {removed:?}");
    let mut ended = [kept, removed].concat();
    ended.sort();
    assert_eq!(log.of("opened"), ended);
}

/// Revue N1 : des fils parallèles qui franchissent ensemble le budget d'octets ne rendent
/// jamais une copie « finie » incomplète : `NoSpace`, sans origine ni `.part`, et rien de validé
/// au-delà du budget.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn parallel_workers_crossing_budget_fail() {
    const SEG: u64 = 18_800;
    let dir = tempfile::tempdir().unwrap();
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
    for k in 0..4 {
        std::fs::write(
            dir.path().join(format!("s{k}.ts")),
            vec![0x47u8; SEG as usize],
        )
        .unwrap();
        text.push_str("#EXTINF:2.000,\ns");
        text.push_str(&k.to_string());
        text.push_str(".ts\n");
    }
    text.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(dir.path().join("media.m3u8"), &text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    // Les quatre lectures partent ensemble : chacune voit tout le budget devant elle.
    server.fault("*", Fault::Latency(Duration::from_millis(100)));
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let budget = 3 * SEG + SEG / 2;
    let dest = tempfile::tempdir().unwrap();
    let r = run_copy(
        &client(),
        &p,
        dest.path(),
        4,
        &budget,
        &AtomicBool::new(false),
        &|_| {},
    );
    assert!(
        matches!(r, Err(CopyError::NoSpace { limit, .. }) if limit == budget),
        "{r:?}"
    );
    let files = walk(dest.path());
    let kept: u64 = files
        .iter()
        .map(|f| std::fs::metadata(f).unwrap().len())
        .sum();
    assert!(kept <= budget, "{kept} > {budget} : {files:?}");
    assert!(
        !files.iter().any(|f| {
            let n = f.to_string_lossy();
            n.ends_with(".part") || n.ends_with(ORIGIN_SUFFIX)
        }),
        "{files:?}"
    );
}

/// Revue S12 (et M3, M5) : des noms du serveur qui coïncident avec les noms dérivés de la copie
/// (`v.m3u8` + `v.m3u8.orig`, `x.ts` + `x.ts.part`, origine plantée) sont rangés sous un nom
/// marqué : aucun n'est écrasé ni supprimé par un `.orig`, un `.part` ou l'origine ; une origine
/// servie ne fait jamais passer une copie annulée pour finie ; un `.orig` d'une copie
/// précédente qui ne vaut plus est retiré.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn server_names_never_collide_with_derived_names() {
    let dir = tempfile::tempdir().unwrap();
    let srv = dir.path().join("srv");
    std::fs::create_dir_all(&srv).unwrap();
    let server = TestServer::start(srv.clone());
    let planted = format!("{}\nvod\n", server.url("ailleurs.m3u8"));
    let files: [(&str, Vec<u8>); 4] = [
        ("x.ts", vec![0x47u8; 188]),
        ("x.ts.part", vec![0x47u8; 376]),
        ("v.m3u8.orig", vec![0x47u8; 564]),
        (
            "master.m3u8.media-analyzer-origin",
            planted.clone().into_bytes(),
        ),
    ];
    for (n, b) in &files {
        std::fs::write(srv.join(n), b).unwrap();
    }
    // `v.m3u8` change à la copie (URL absolue) : son original va dans `v.m3u8.orig`.
    let v = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\n{}\n\
         #EXTINF:2.000,\nx.ts.part\n#EXTINF:2.000,\nv.m3u8.orig\n\
         #EXTINF:2.000,\nmaster.m3u8.media-analyzer-origin\n#EXT-X-ENDLIST\n",
        server.url("x.ts")
    );
    std::fs::write(srv.join("v.m3u8"), &v).unwrap();
    std::fs::write(
        srv.join("master.m3u8"),
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nv.m3u8\n",
    )
    .unwrap();
    let mut p = plan(&server, "master.m3u8", &CopyChoice::default());
    // Dossier de l'application ; ailleurs, l'ancien `.orig` ferait échouer la copie.
    p.replace = true;
    let dest = dir.path().join("dest");
    let host = host_dir(&dest, &server);
    // M3 : `.orig` d'une copie précédente du maître (copié tel quel) : retiré.
    std::fs::create_dir_all(&host).unwrap();
    std::fs::write(host.join("master.m3u8.orig"), b"ancien").unwrap();
    // M5 : annulée après la 1re playlist écrite : pas d'origine, même servie.
    let cancel = AtomicBool::new(false);
    let r = run_copy(
        &client(),
        &p,
        &dest,
        NET_CONNECTIONS,
        &NO_LIMIT,
        &cancel,
        &|pr| {
            if pr.files_done + 1 >= pr.files_total {
                cancel.store(true, Ordering::SeqCst);
            }
        },
    );
    assert!(
        matches!(&r, Err(CopyError::Net(e)) if e.kind == ma_io::NetErrorKind::Cancelled),
        "{r:?}"
    );
    assert_eq!(read_origin(&host.join("master.m3u8")), None);
    let out = copy(&p, &dest);
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!(
        read_origin(&out.manifest).map(|o| o.url),
        Some(server.url("master.m3u8"))
    );
    assert!(!host.join("master.m3u8.orig").exists());
    assert_eq!(
        std::fs::read_to_string(host.join("v.m3u8.orig")).unwrap(),
        v
    );
    // Chaque ressource : ses octets, sous un nom que la copie ne dérive jamais.
    let local = host.join("v.m3u8");
    let lt = std::fs::read_to_string(&local).unwrap();
    let base = Url::from_file_path(&local).unwrap();
    let got: Vec<Vec<u8>> = lt
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| std::fs::read(base.join(l).unwrap().to_file_path().unwrap()).unwrap())
        .collect();
    let want: Vec<Vec<u8>> = files.iter().map(|(_, b)| b.clone()).collect();
    assert_eq!(got, want, "{lt}");
    assert_confined(&local, &dest);
    assert_confined(&out.manifest, &dest);
}

/// URI émises par une playlist : lignes d'URI et attributs `URI` des balises `#EXT`.
fn emitted_uris(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with('#') {
            for a in ma_hls::tag_attributes(line) {
                if a.name == "URI" {
                    out.push(line[a.value].to_string());
                }
            }
        } else {
            out.push(t.to_string());
        }
    }
    out
}

/// Toute URI émise par la playlist locale `local`, résolue depuis son emplacement `file://`,
/// se résout, et ne désigne un fichier local que sous `dest` (un fichier écrit par la copie).
fn assert_confined(local: &Path, dest: &Path) {
    let text = std::fs::read_to_string(local).unwrap();
    let base = Url::from_file_path(local).unwrap();
    for u in emitted_uris(&text) {
        let r = base
            .join(&u)
            .unwrap_or_else(|e| panic!("{u:?} ne se résout pas ({e}) dans\n{text}"));
        if r.scheme() == "file" {
            let path = r.to_file_path().unwrap_or_else(|()| panic!("{u:?} ⇒ {r}"));
            // Sous la destination, et un fichier écrit par la copie s'il existe (une ressource
            // du plan non téléchargée n'existe pas : rien n'est lu).
            assert!(
                path.starts_with(dest) && (path.is_file() || !path.exists()),
                "{u:?} ⇒ {} hors de la copie\n{text}",
                path.display()
            );
        }
    }
}

/// Revue S13 : une URI que la résolution `http` rejette (`///etc/passwd`…) mais qu'une base
/// `file://` résoudrait vers un fichier local n'est jamais laissée telle quelle : refusée
/// (`REFUSED_URI`), comptée absente, dans les lignes d'URI et dans les attributs `URI` de
/// `EXT-X-MAP`, `EXT-X-MEDIA`, `EXT-X-KEY`, `EXT-X-I-FRAME-STREAM-INF` et la ligne d'une
/// `EXT-X-STREAM-INF`. Les variantes à barres obliques inverses que la résolution `http`
/// accepte (`\\\etc\passwd` : hôte `etc`) désignent une ressource distante, rangée sous la
/// destination ; aucune ne reste telle quelle.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn unresolvable_uris_fail_closed() {
    let hostile = [
        "///etc/passwd",
        "///%20/../etc/passwd",
        "///%2fetc/passwd",
        "file:/etc/passwd",
        "\\\\\\etc\\passwd",
        "/\\/etc/passwd",
        "\\/%20/..\\etc\\passwd",
    ];
    for (i, h) in hostile.into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let srv = dir.path().join("srv");
        std::fs::create_dir_all(&srv).unwrap();
        std::fs::write(srv.join("ok.ts"), vec![0x47u8; 188]).unwrap();
        std::fs::write(srv.join("init.mp4"), b"\0\0\0\x08free").unwrap();
        std::fs::write(
            srv.join("v.m3u8"),
            format!(
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n\
                 #EXT-X-KEY:METHOD=AES-128,URI=\"{h}\"\n#EXTINF:2.000,\n{h}\n\
                 #EXT-X-KEY:METHOD=NONE\n#EXT-X-MAP:URI=\"{h}\"\n#EXTINF:2.000,\nok.ts\n\
                 #EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2.000,\nok.ts\n#EXT-X-ENDLIST\n"
            ),
        )
        .unwrap();
        std::fs::write(
            srv.join("master.m3u8"),
            format!(
                "#EXTM3U\n\
                 #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"{h}\"\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=1000,AUDIO=\"a\"\nv.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=2000,AUDIO=\"a\"\n{h}\n\
                 #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=500,URI=\"{h}\"\n"
            ),
        )
        .unwrap();
        let server = TestServer::start(srv.clone());
        let dest = dir.path().join("dest");
        std::fs::create_dir_all(&dest).unwrap();
        let p = plan(
            &server,
            "master.m3u8",
            &CopyChoice {
                variants: None,
                audio: true,
                iframe: true,
            },
        );
        let out = copy(&p, &dest);
        let host = host_dir(&dest, &server);
        let rejected = server.url("master.m3u8").join(h).is_err() || h.starts_with("file:");
        // Les quatre premières : rejetées par la résolution `http` (ou `file:`).
        assert!(rejected || i >= 4, "{h:?}");
        for name in ["master.m3u8", "v.m3u8"] {
            let local = host.join(name);
            let text = std::fs::read_to_string(&local).unwrap();
            assert!(!text.contains(h), "{h:?} laissée telle quelle :\n{text}");
            if rejected {
                assert!(text.contains(REFUSED_URI), "{h:?} :\n{text}");
            }
            assert_confined(&local, &dest);
        }
        if rejected {
            assert!(
                out.missing
                    .iter()
                    .any(|m| m.reason == MissingReason::Refused),
                "{h:?} : {:?}",
                out.missing
            );
        }
        assert!(host.join("ok.ts").is_file());
        for f in walk(dir.path()) {
            assert!(
                f.starts_with(&dest) || f.starts_with(&srv),
                "{}",
                f.display()
            );
        }
    }
}

/// Revue S15 : une ligne à très nombreux attributs `URI` (balise inconnue, chaque `a` rendu
/// absolu) n'est jamais reconstruite en entier : `ManifestBudget`, vite.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn many_uri_attributes_on_one_line_fail_fast() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-FOO:");
    for _ in 0..100_000 {
        text.push_str("URI=\"a\",");
    }
    text.push_str("\n#EXTINF:2.000,\ns.ts\n#EXT-X-ENDLIST\n");
    std::fs::write(dir.path().join("media.m3u8"), &text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let t0 = Instant::now();
    let r = plan_hls(
        &client(),
        &server.url("media.m3u8"),
        &CopyChoice::default(),
        &AtomicBool::new(false),
    );
    assert!(matches!(r, Err(CopyError::ManifestBudget { .. })), "{r:?}");
    assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
}

/// Playlist média de `n` segments refusés (`<scheme>:<i>`, schéma non web), puis un segment
/// valable.
fn refused_media(n: usize, scheme: &str) -> String {
    let mut t = String::with_capacity(n * 20 + 128);
    t.push_str("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for i in 0..n {
        t.push_str("#EXTINF:1,\n");
        t.push_str(scheme);
        t.push(':');
        t.push_str(&i.to_string());
        t.push('\n');
    }
    t.push_str("#EXTINF:1,\ns.ts\n#EXT-X-ENDLIST\n");
    t
}

/// Copie d'un maître à deux playlists de `per` segments refusés chacune (et un segment
/// valable) : temps borné, `MAX_MISSING_LISTED` absents listés, chaque URI refusée comptée une
/// fois.
fn refused_uris_bounded(per: usize, bound: Duration) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    for v in 0..2 {
        std::fs::write(
            dir.path().join(format!("v{v}.m3u8")),
            refused_media(per, &format!("x{v}")),
        )
        .unwrap();
    }
    write_master(dir.path(), &["v0.m3u8".to_string(), "v1.m3u8".to_string()]);
    let server = TestServer::start(dir.path().to_path_buf());
    let t0 = Instant::now();
    let p = plan(&server, "master.m3u8", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    let took = t0.elapsed();
    assert!(took < bound, "{took:?}");
    assert_eq!(out.missing.len(), MAX_MISSING_LISTED);
    assert_eq!(
        out.missing.len() as u64 + out.missing_more,
        2 * per as u64,
        "chaque URI refusée comptée une fois"
    );
    assert!(
        out.missing
            .iter()
            .all(|m| m.reason == MissingReason::Refused)
    );
    assert!(host_dir(dest.path(), &server).join("s.ts").is_file());
}

/// Revue S16 : 100 000 URI refusées se traitent en temps borné (quadratique avant : plusieurs
/// minutes) ; la liste des absents est bornée, le surplus compté.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn many_refused_uris_bounded() {
    refused_uris_bounded(50_000, Duration::from_secs(20));
}

/// Revue S16, à pleine taille : un million d'URI refusées (deux playlists sous la borne de
/// segments d'une playlist, `ma_hls::MAX_SEGMENTS_PER_PLAYLIST`).
#[ma_trace::covers("NET.DL.02")]
#[test]
#[ignore = "lent (~15 s en debug : 1 M segments analysés) ; 100 000 dans many_refused_uris_bounded"]
fn million_refused_uris_bounded() {
    refused_uris_bounded(
        ma_hls::MAX_SEGMENTS_PER_PLAYLIST - 1,
        Duration::from_secs(120),
    );
}

/// Tous les dossiers sous `dir` (chemins complets), récursivement.
fn walk_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                out.push(p.clone());
                stack.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Revue finale I-1 : une playlist hostile ne fait créer aucun dossier pour ce qui n'est pas
/// copié. Chemin plus profond que `MAX_REL_DEPTH` : refusé dès le plan ; ressources absentes
/// (404), larges et profondes : aucun dossier, aucun `.part` ; seuls les dossiers des fichiers
/// copiés restent.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hostile_deep_wide_plan_creates_no_directories() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("ok")).unwrap();
    std::fs::write(dir.path().join("ok/s.ts"), vec![0x47u8; 188]).unwrap();
    let deep = format!("{}s.ts", "d/".repeat(MAX_REL_DEPTH));
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    writeln!(text, "#EXTINF:1,\n{deep}").unwrap();
    for k in 0..50 {
        writeln!(text, "#EXTINF:1,\nk{k}/a/a/a/a/a/a/a/s.ts").unwrap();
    }
    text.push_str("#EXTINF:1,\nok/s.ts\n#EXT-X-ENDLIST\n");
    std::fs::write(dir.path().join("media.m3u8"), &text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    assert_eq!(
        reason_in(&p.missing, &server.url(&deep)),
        Some(MissingReason::Refused)
    );
    assert_eq!(count(&p, CopyKind::Segment), 51);
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(out.missing.len(), 51, "{:?}", out.missing);
    let host = host_dir(dest.path(), &server);
    assert_eq!(walk_dirs(dest.path()), [host.clone(), host.join("ok")]);
    let files = walk(dest.path());
    assert!(
        files
            .iter()
            .all(|f| !f.to_string_lossy().ends_with(".part")),
        "{files:?}"
    );
    assert!(host.join("ok/s.ts").is_file());
    // Bornes du plan : dossiers distincts (petite borne injectée).
    let few = PlanLimits {
        dirs: 20,
        ..PlanLimits::default()
    };
    let r = plan_with(&server, "media.m3u8", &CopyChoice::default(), &few);
    assert!(
        matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Dirs,
                master: false
            })
        ),
        "{r:?}"
    );
    assert!(!r.unwrap_err().fewer_variants_help());
}

/// Raison de l'absence de `url` dans `missing`, si elle y est.
fn reason_in(missing: &[ma_open::ott::copy::Missing], url: &Url) -> Option<MissingReason> {
    missing
        .iter()
        .find(|m| m.url == *url)
        .map(|m| m.reason.clone())
}

/// Revue finale I-2 : taille du plan bornée (URL et chemin local de chaque ressource), même
/// quand l'URL de la playlist est longue et ses lignes courtes ; `ManifestBudget` (`Plan`) sous
/// une petite borne injectée, plan complet au-dessus.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn plan_size_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let long = "l".repeat(200);
    std::fs::create_dir_all(dir.path().join(&long)).unwrap();
    let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
    for k in 0..200 {
        writeln!(text, "#EXTINF:1,\n{k}.ts").unwrap();
    }
    text.push_str("#EXT-X-ENDLIST\n");
    let path = format!("{long}/media.m3u8");
    std::fs::write(dir.path().join(&path), &text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, &path, &CopyChoice::default());
    let size: u64 = p
        .items
        .iter()
        .map(|i| (i.url.as_str().len() + i.rel.as_os_str().len()) as u64)
        .sum();
    // Chaque segment pèse plus de 400 octets de plan (URL longue et chemin) pour 12 de texte.
    assert!(size > 200 * 400, "{size}");
    let tight = PlanLimits {
        plan_bytes: size - 1,
        ..PlanLimits::default()
    };
    let r = plan_with(&server, &path, &CopyChoice::default(), &tight);
    assert!(
        matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Plan,
                ..
            })
        ),
        "{r:?}"
    );
    let exact = PlanLimits {
        plan_bytes: size,
        ..PlanLimits::default()
    };
    assert!(plan_with(&server, &path, &CopyChoice::default(), &exact).is_ok());
}

/// Cause d'une copie refusée pour l'emplacement d'une playlist, et si elle vient de la destination.
fn misplaced<T: std::fmt::Debug>(r: Result<T, CopyError>) -> (LocationCause, bool) {
    match r {
        Err(CopyError::Location {
            cause, destination, ..
        }) => (cause, destination),
        r => panic!("emplacement refusé attendu : {r:?}"),
    }
}

/// Dossier `srv` : maître dont une variante, un rendu ou une playlist I-frame est rangé sous `odd`,
/// et playlist média `odd/c/d/p.m3u8` qui remonte à `secret.ts`.
fn serve_odd(srv: &Path, odd: &str) {
    std::fs::create_dir_all(srv.join(odd).join("c/d")).unwrap();
    std::fs::create_dir_all(srv.join("v")).unwrap();
    std::fs::write(srv.join("secret.ts"), b"public").unwrap();
    let media = |uri: &str| {
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n{uri}\n#EXT-X-ENDLIST\n")
    };
    std::fs::write(
        srv.join(odd).join("c/d/p.m3u8"),
        media("../../../secret.ts"),
    )
    .unwrap();
    std::fs::write(srv.join("v/p.m3u8"), media("../secret.ts")).unwrap();
    let odd = format!("{odd}/c/d/p.m3u8");
    let master = |tail: &str| {
        format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv/p.m3u8\n{tail}\n")
    };
    for (name, tail) in [
        ("variant", format!("#EXT-X-STREAM-INF:BANDWIDTH=2\n{odd}")),
        (
            "audio",
            format!("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"{odd}\""),
        ),
        (
            "iframe",
            format!("#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1,URI=\"{odd}\""),
        ),
    ] {
        std::fs::write(srv.join(format!("{name}.m3u8")), master(&tail)).unwrap();
    }
}

/// Playlist demandée, variante, rendu audio ou playlist I-frame dans un dossier que des lecteurs
/// coupent ou réduisent : refus dès le plan, avant de la demander. Non choisie, elle ne gêne pas.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn playlists_in_ambiguous_folders_are_refused_at_plan() {
    for (odd, cause) in [
        ("x%3Fy", LocationCause::Character('?')),
        ("x%23y", LocationCause::Character('#')),
        ("x%5Cy", LocationCause::Character('\\')),
        ("x%0Ay", LocationCause::Character('\n')),
        ("%252e%252e", LocationCause::Dots),
    ] {
        let dir = tempfile::tempdir().unwrap();
        serve_odd(dir.path(), odd);
        let server = TestServer::start(dir.path().to_path_buf());
        let try_plan = |path: &str, choice: &CopyChoice| {
            let cancel = AtomicBool::new(false);
            plan_hls(&client(), &server.url(path), choice, &cancel)
        };
        let all = CopyChoice {
            variants: None,
            audio: true,
            iframe: true,
        };
        let r = try_plan(&format!("{odd}/c/d/p.m3u8"), &all);
        assert_eq!(misplaced(r), (cause, false), "{odd}");
        assert_eq!(gets(&server), Vec::<String>::new());
        for name in ["variant", "audio", "iframe"] {
            let r = try_plan(&format!("{name}.m3u8"), &all);
            assert_eq!(misplaced(r), (cause, false), "{odd}, {name}");
            assert_eq!(gets(&server).last(), Some(&format!("/{name}.m3u8")));
            let first = CopyChoice {
                variants: Some(vec![0]),
                ..CopyChoice::default()
            };
            let dest = tempfile::tempdir().unwrap();
            let out = copy(
                &try_plan(&format!("{name}.m3u8"), &first).unwrap(),
                dest.path(),
            );
            assert_eq!(out.missing, []);
        }
    }
}

/// Destination que des lecteurs coupent, ou plan dont une playlist autre que le manifeste est mal
/// rangée : refus avant toute requête et toute écriture ; une destination ordinaire convient.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_into_ambiguous_places_is_refused_first() {
    let srv = tempfile::tempdir().unwrap();
    serve_odd(srv.path(), "x");
    let server = TestServer::start(srv.path().to_path_buf());
    let good = plan(&server, "variant.m3u8", &CopyChoice::default());
    let mut odd = good.clone();
    let at = odd.rewrites.last_mut().unwrap();
    at.0 = PathBuf::from("h.test/x?y/c/d/p.m3u8");
    let seen = server.requests().len();
    for (name, plan, want) in [
        ("copie #1", &good, Some(('#', true))),
        ("copie ?", &good, Some(('?', true))),
        ("copie", &odd, Some(('?', false))),
        ("Tom & Jerry (été) l'a", &good, None),
    ] {
        let outer = tempfile::tempdir().unwrap();
        let dest = outer.path().join(name);
        std::fs::create_dir(&dest).unwrap();
        let r = try_copy(plan, &dest, NO_LIMIT);
        let Some((c, destination)) = want else {
            assert_eq!(r.unwrap().missing, []);
            continue;
        };
        assert_eq!(misplaced(r), (LocationCause::Character(c), destination));
        assert_eq!(walk(outer.path()), Vec::<PathBuf>::new());
        assert_eq!(server.requests().len(), seen);
    }
}

/// Dossier de l'adresse à « & » (`R&B/`) : copié, HLS n'étant jamais relu comme du XML ; la
/// destination garde sa règle.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn ampersand_folders_are_copied() {
    for odd in ["R&B;x", "a%26b", ".&."] {
        let srv = tempfile::tempdir().unwrap();
        serve_odd(srv.path(), odd);
        let server = TestServer::start(srv.path().to_path_buf());
        let own = format!("{odd}/c/d/p.m3u8");
        for name in ["variant.m3u8", &own] {
            let p = plan(&server, name, &CopyChoice::default());
            let outer = tempfile::tempdir().unwrap();
            let out = copy(&p, outer.path());
            assert_eq!(out.missing, []);
            let bad = outer.path().join("x & y;");
            std::fs::create_dir(&bad).unwrap();
            let cause = LocationCause::Character('&');
            assert_eq!(misplaced(try_copy(&p, &bad, NO_LIMIT)), (cause, true));
        }
    }
}

/// `Location` nomme la playlist en cause, telle que demandée ; ses identifiants ne sont masqués que
/// dans la forme de journal.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn misplaced_playlist_is_named() {
    let srv = tempfile::tempdir().unwrap();
    serve_odd(srv.path(), "x%3Fy");
    let server = TestServer::start(srv.path().to_path_buf());
    let mut master = server.url("variant.m3u8");
    master.set_username("moi").unwrap();
    master.set_password(Some("secret")).unwrap();
    let odd = master.join("x%3Fy/c/d/p.m3u8").unwrap();
    let cancel = AtomicBool::new(false);
    let choose = |ranks| CopyChoice {
        variants: Some(ranks),
        ..CopyChoice::default()
    };
    let named = |r: Result<CopyError, String>| {
        let e = r.unwrap();
        let shown = format!("{e:?}");
        assert!(
            !shown.contains("secret") && shown.contains("x%3Fy"),
            "{shown}"
        );
        match e {
            CopyError::Location { url, .. } => url.0,
            e => panic!("{e:?}"),
        }
    };
    let r = plan_hls(&client(), &master, &choose(vec![0, 1]), &cancel);
    assert_eq!(named(r.err().ok_or_else(String::new)), odd);
    // Au moment de la copie : la playlist, et non le manifeste.
    let mut p = plan_hls(&client(), &master, &choose(vec![0]), &cancel).unwrap();
    let rel = PathBuf::from("h.test/x?y/c/d/p.m3u8");
    let variant = p.items.iter_mut().rfind(|i| i.kind == CopyKind::Manifest);
    let variant = variant.unwrap();
    (variant.rel, variant.url) = (rel.clone(), odd.clone());
    p.rewrites.last_mut().unwrap().0 = rel;
    let dest = tempfile::tempdir().unwrap();
    let r = try_copy(&p, dest.path(), NO_LIMIT);
    assert_eq!(named(r.err().ok_or_else(String::new)), odd);
}

/// Attaque de la relecture : `x?q` prend la place du dossier de `x~<empreinte>/y`, qui n'est pas
/// écrit ; son URI, remplacée au dernier moment, allonge la ligne du maître, que `FFmpeg` coupe à
/// 4095 octets. Aucune longueur ne laisse la coupe finir sur l'original d'une playlist.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn late_refusal_never_moves_the_cut_onto_an_original() {
    let srv = tempfile::tempdir().unwrap();
    let server = TestServer::start(srv.path().to_path_buf());
    let file = safe_rel(&server.url("x?q")).unwrap();
    let file = file.file_name().unwrap().to_str().unwrap();
    let under = format!("{file}/y");
    std::fs::write(srv.path().join("x"), b"un").unwrap();
    std::fs::create_dir(srv.path().join(file)).unwrap();
    std::fs::write(srv.path().join(&under), b"deux").unwrap();
    let media = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n../../secret.ts\n\
         #EXTINF:2,\nx?q\n#EXTINF:2,\n{under}\n#EXT-X-ENDLIST\n"
    );
    for name in ["v.m3u8", "v.m3u8.orig"] {
        std::fs::write(srv.path().join(name), &media).unwrap();
    }
    let head = "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"";
    let tail = format!("\",URI=\"{under}\",URI=\"v.m3u8.orig~\"");
    let mut cut = Vec::new();
    for total in 4086..4100 {
        let long = "n".repeat(total - head.len() - tail.len());
        let master = format!(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2\nv.m3u8.orig\n{head}{long}{}\n",
            tail.replace(".orig~", ".orig")
        );
        std::fs::write(srv.path().join("m.m3u8"), master).unwrap();
        let dest = tempfile::tempdir().unwrap();
        let p = plan(&server, "m.m3u8", &CopyChoice::default());
        let out = run_copy(
            &client(),
            &p,
            dest.path(),
            1,
            &NO_LIMIT,
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();
        assert_eq!(reason(&out, &server.url(&under)), MissingReason::Unwritable);
        assert!(host_dir(dest.path(), &server).join("v.m3u8.orig").is_file());
        let text = std::fs::read(&out.manifest).unwrap();
        for line in text.split(|b| *b == b'\n') {
            if line[..line.len().min(4095)].ends_with(b".orig") {
                cut.push((total, line.len()));
            }
        }
    }
    assert_eq!(cut, []);
}

/// Relecture z1-I2 : copie relancée après un réencodage sous les mêmes noms. Le segment dont la
/// taille a changé sur le serveur est repris ; les autres sont gardés sans être redemandés.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn relaunched_copy_replaces_a_segment_of_another_size() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    let mut p = plan(&server, fx.master(), &CopyChoice::default());
    p.replace = true;
    let dest = tempfile::tempdir().unwrap();
    copy(&p, dest.path());
    let mut new = std::fs::read(fx.dir().join(fx.segment(0, 1))).unwrap();
    new.truncate(new.len() - 188);
    new[4] ^= 0xFF;
    std::fs::write(fx.dir().join(fx.segment(0, 1)), &new).unwrap();
    let before = gets(&server).len();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let host = host_dir(dest.path(), &server);
    assert_eq!(std::fs::read(host.join(fx.segment(0, 1))).unwrap(), new);
    assert_eq!(gets(&server)[before..], [format!("/{}", fx.segment(0, 1))]);
    assert_eq!((out.replaced, out.unverified), (1, 0));
    // Rien n'a changé depuis : rien n'est repris.
    let out = copy(&p, dest.path());
    assert_eq!((out.replaced, out.unverified), (0, 0));
}

/// Relecture z1-I2 : une taille que le serveur ne donne pas (`HEAD` refusé, sans longueur, muet) ne
/// fait rien retélécharger ; les fichiers gardés sont comptés non vérifiés. Un serveur muet n'est
/// pas attendu à chaque fichier.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn relaunched_copy_keeps_files_of_unknown_size() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 12));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    copy(&p, dest.path());
    let heads = || {
        let r = server.requests();
        r.iter().filter(|(m, _, _)| m == "HEAD").count()
    };
    let quick = HttpClient::new(HttpConfig {
        read_timeout: Duration::from_millis(200),
        ..HttpConfig::default()
    })
    .unwrap();
    for (fault, asked) in [
        (Fault::Status(403), 12),
        (Fault::NoLength, 12),
        // Au plus 3 échecs d'affilée, et ceux partis en même temps.
        (Fault::Stall, 3 + NET_CONNECTIONS - 1),
    ] {
        for k in 0..12 {
            server.clear_faults(&fx.segment(0, k));
            server.fault(&fx.segment(0, k), Fault::OnHead(Box::new(fault.clone())));
        }
        let (g, h) = (gets(&server).len(), heads());
        let out = run_copy(
            &quick,
            &p,
            dest.path(),
            NET_CONNECTIONS,
            &NO_LIMIT,
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap();
        assert!(out.missing.is_empty(), "{fault:?}");
        assert_eq!((out.replaced, out.unverified), (0, 12), "{fault:?}");
        assert_eq!(gets(&server).len(), g, "{fault:?}");
        assert!(heads() - h <= asked, "{fault:?} : {}", heads() - h);
    }
}

/// Relecture z1-I2 : une ressource dont la taille a changé puis dont la lecture échoue est absente :
/// l'ancien fichier, que le manifeste copié désignerait, est retiré. Une copie arrêtée le garde.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn stale_file_is_removed_when_its_resource_is_missing() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let mut p = plan(&server, fx.master(), &CopyChoice::default());
    p.replace = true;
    let dest = tempfile::tempdir().unwrap();
    copy(&p, dest.path());
    let seg = fx.segment(0, 1);
    let local = host_dir(dest.path(), &server).join(&seg);
    let old = std::fs::read(&local).unwrap();
    std::fs::write(fx.dir().join(&seg), &old[..old.len() / 2]).unwrap();
    // Place insuffisante : la copie s'arrête, l'ancien fichier reste.
    try_copy(&p, dest.path(), 8192).unwrap_err();
    assert_eq!(std::fs::read(&local).unwrap(), old);
    server.fault(&seg, Fault::OnGet(Box::new(Fault::NotFound)));
    let out = copy(&p, dest.path());
    assert_eq!(missing_urls(&out), [server.url(&seg)]);
    assert_eq!((out.replaced, out.unverified), (0, 0));
    assert!(!local.exists());
    assert!(
        !walk(dest.path())
            .iter()
            .any(|p| p.extension().is_some_and(|e| e == "part"))
    );
}

/// Relecture z1-I2 : une copie relancée se laisse annuler pendant qu'elle demande une taille.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn cancel_while_asking_a_size() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    copy(&p, dest.path());
    server.fault("*", Fault::OnHead(Box::new(Fault::Stall)));
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let h = s.spawn(|| run_copy(&client(), &p, dest.path(), 4, &NO_LIMIT, &cancel, &|_| {}));
        let deadline = Instant::now() + WAIT;
        while !server.requests().iter().any(|(m, _, _)| m == "HEAD") {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let at = Instant::now();
        cancel.store(true, Ordering::SeqCst);
        let r = h.join().unwrap();
        assert!(at.elapsed() < Duration::from_millis(500));
        assert!(matches!(r, Err(CopyError::Net(e)) if e.kind == ma_io::NetErrorKind::Cancelled));
    });
}

/// Relecture z1-I3 : une playlist qui n'est pas en UTF-8 (défaut du serveur) garde ses octets reçus
/// dans `<nom>.orig` ; le texte écrit est celui que le contrôle final a jugé.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn playlists_not_in_utf8_keep_their_received_bytes() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let mut sent = Vec::new();
    for name in [fx.master().to_string(), fx.media(0)] {
        let mut bytes = std::fs::read(fx.dir().join(&name)).unwrap();
        bytes.extend_from_slice(b"# M\xE9t\xE9o\n");
        std::fs::write(fx.dir().join(&name), &bytes).unwrap();
        sent.push((name, bytes));
    }
    let p = plan(&server, fx.master(), &CopyChoice::default());
    assert!(p.manifest_rewritten());
    let dest = tempfile::tempdir().unwrap();
    copy(&p, dest.path());
    let host = host_dir(dest.path(), &server);
    for (name, bytes) in &sent {
        let orig = std::fs::read(host.join(format!("{name}.orig")));
        assert_eq!(&orig.unwrap(), bytes, "{name}");
        let written = std::fs::read(host.join(name)).unwrap();
        assert_eq!(written, String::from_utf8_lossy(bytes).as_bytes());
    }
}

/// Revue de sécurité : un sous-dossier de la destination est un lien vers un dossier extérieur, qui
/// porte déjà des fichiers aux noms de la copie. Rien n'y est lu, écrit, remplacé ni supprimé ; ce
/// qui devrait y aller est inutilisable et le manifeste copié ne le désigne pas.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn linked_subfolder_is_never_written_through() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    // Copie précédente (marque d'origine), dont `v0` est devenu un lien.
    copy(&p, dest.path());
    let host = host_dir(dest.path(), &server);
    let v0 = host.join("v0");
    std::fs::rename(&v0, outside.path().join("v0")).unwrap();
    let real = outside.path().join("v0");
    for f in walk(&real) {
        std::fs::write(f, b"temoin").unwrap();
    }
    std::fs::write(real.join("seg9.ts"), b"temoin").unwrap();
    let before = walk(outside.path());
    std::os::unix::fs::symlink(&real, &v0).unwrap();
    for missing in [false, true] {
        if missing {
            server.fault(&fx.segment(0, 1), Fault::OnGet(Box::new(Fault::NotFound)));
        }
        let out = copy(&p, dest.path());
        assert_eq!(walk(outside.path()), before);
        for f in &before {
            assert_eq!(std::fs::read(f).unwrap(), b"temoin", "{f:?}");
        }
        for name in [fx.media(0), fx.segment(0, 0), fx.segment(0, 1)] {
            let link = MissingReason::Link {
                path: v0.clone(),
                outside: true,
            };
            assert_eq!(reason(&out, &server.url(&name)), link);
        }
        assert_confined(&host.join("master.m3u8"), dest.path());
        let master = std::fs::read_to_string(host.join("master.m3u8")).unwrap();
        assert!(!master.contains("v0/"), "{master}");
        assert!(master.contains("v1/"), "{master}");
    }
    // Le dossier du manifeste lui-même : rien à ouvrir, la copie échoue sans rien écrire.
    let moved = outside.path().join("host");
    std::fs::rename(&host, &moved).unwrap();
    for f in walk(&moved).iter().filter(|f| f.is_file()) {
        if !f.starts_with(moved.join("v0")) {
            std::fs::write(f, b"temoin").unwrap();
        }
    }
    let before = walk(&moved);
    std::os::unix::fs::symlink(&moved, &host).unwrap();
    let e = try_copy(&p, dest.path(), NO_LIMIT).unwrap_err();
    assert!(
        matches!(&e, CopyError::Link { path, outside: true } if *path == host),
        "{e:?}"
    );
    assert_eq!(walk(&moved), before);
    for f in &before {
        assert_eq!(std::fs::read(f).unwrap(), b"temoin", "{f:?}");
    }
}

/// Relecture du lot 1 (I1) : hors de l'espace de travail, un fichier d'une autre taille peut être à
/// l'utilisateur ; il n'est jamais remplacé ni supprimé, même là où une copie est déjà finie, et la
/// raison le nomme.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn unmarked_folder_keeps_its_files() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let first = CopyChoice {
        variants: Some(vec![0]),
        ..CopyChoice::default()
    };
    let one = plan(&server, fx.master(), &first);
    let dest = tempfile::tempdir().unwrap();
    let place = |v, s| host_dir(dest.path(), &server).join(fx.segment(v, s));
    let local = place(0, 1);
    for f in [&local, &place(1, 0)] {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, b"temoin").unwrap();
    }
    let kept = |out: &CopyOutcome, v, s| {
        assert_eq!(std::fs::read(place(v, s)).unwrap(), b"temoin");
        assert_eq!(
            reason(out, &server.url(&fx.segment(v, s))),
            MissingReason::Occupied { path: place(v, s) }
        );
        assert_eq!(out.replaced, 0);
    };
    kept(&copy(&one, dest.path()), 0, 1);
    // Copie finie, puis relancée avec toutes les variantes, puis alors que le serveur ne sert plus
    // le segment.
    let out = copy(&p, dest.path());
    kept(&out, 0, 1);
    kept(&out, 1, 0);
    let gone = Fault::OnGet(Box::new(Fault::NotFound));
    server.fault(&fx.segment(0, 1), gone);
    kept(&copy(&p, dest.path()), 0, 1);
    // Un lien à la place du fichier, vers la copie elle-même : dit, sans le dire « hors ».
    let other = host_dir(dest.path(), &server).join(fx.segment(0, 0));
    std::fs::remove_file(&local).unwrap();
    std::os::unix::fs::symlink(&other, &local).unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(
        reason(&out, &server.url(&fx.segment(0, 1))),
        MissingReason::Link {
            path: local,
            outside: false
        }
    );
}

/// Relecture du lot 1 (m1) : une playlist ou un `.orig` déjà là, hors de toute copie finie, est
/// laissé ; la copie échoue avant toute requête de segment et nomme le fichier.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn foreign_manifest_is_never_overwritten() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let master = fx.master().to_owned();
    for name in [master.clone(), format!("{master}.orig"), fx.media(0)] {
        let dest = tempfile::tempdir().unwrap();
        let path = host_dir(dest.path(), &server).join(&name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"temoin").unwrap();
        let before = gets(&server).len();
        let e = try_copy(&p, dest.path(), NO_LIMIT).unwrap_err();
        assert!(
            matches!(&e, CopyError::Occupied { path: p, folder: false } if *p == path),
            "{name} : {e:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"temoin");
        assert_eq!(gets(&server).len(), before);
        // Retiré : la copie se fait ; relancée, elle réécrit ses propres playlists.
        std::fs::remove_file(&path).unwrap();
        copy(&p, dest.path());
        let main = host_dir(dest.path(), &server).join(&master);
        std::fs::write(&main, b"ancienne version").unwrap();
        copy(&p, dest.path());
        assert_ne!(std::fs::read(&main).unwrap(), b"ancienne version");
        let kept = main.with_file_name(format!("{master}.old-1"));
        assert_eq!(std::fs::read(kept).unwrap(), b"ancienne version");
    }
}

/// Relecture du lot 1 (N1) : hors de l'espace de travail, là où une copie est déjà finie, une playlist
/// ou un `.orig` différent est gardé sous un autre nom libre avant d'être remplacé ; le `.part` d'un
/// autre programme n'est pas touché. Rien de tel quand rien ne change.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn differing_playlists_are_kept_aside_in_a_copied_folder() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let first = CopyChoice {
        variants: Some(vec![0]),
        ..CopyChoice::default()
    };
    let dest = tempfile::tempdir().unwrap();
    let host = host_dir(dest.path(), &server);
    copy(&plan(&server, fx.master(), &first), dest.path());
    let old_master = std::fs::read(host.join(fx.master())).unwrap();
    let media = fx.media(1);
    let file = |end: &str| host.join(format!("{media}{end}"));
    std::fs::create_dir_all(file("").parent().unwrap()).unwrap();
    for (end, text) in [
        ("", "playlist"),
        (".orig", "original"),
        (".part", "partiel"),
        (".old-1", "deja la"),
    ] {
        std::fs::write(file(end), text).unwrap();
    }
    let all = plan(&server, fx.master(), &CopyChoice::default());
    let out = copy(&all, dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let read = |end: &str| std::fs::read_to_string(file(end)).unwrap();
    assert!(read("").starts_with("#EXTM3U"));
    assert_eq!(read(".part"), "partiel");
    assert_eq!(read(".old-1"), "deja la");
    assert_eq!(read(".old-2"), "playlist");
    assert_eq!(read(".orig.old-1"), "original");
    // Le maître de la 1re copie, dont le choix a changé.
    let kept = host.join(format!("{}.old-1", fx.master()));
    assert_eq!(std::fs::read(kept).unwrap(), old_master);
    let before = walk(dest.path());
    copy(&all, dest.path());
    assert_eq!(walk(dest.path()), before);
}

/// Relecture du lot 1 : playlist en direct copiée avec son maître, puis demandée seule après avoir
/// avancé : la copie se fait, l'ancienne est gardée à côté.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn live_variant_copied_with_its_master_can_be_copied_alone() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let served = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&served).unwrap();
    std::fs::write(&served, text.replace("#EXT-X-ENDLIST", "")).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let master = plan(&server, fx.master(), &CopyChoice::default());
    assert!(master.live);
    copy(&master, dest.path());
    let local = host_dir(dest.path(), &server).join(fx.media(0));
    let old = std::fs::read(&local).unwrap();
    std::fs::write(&served, &text).unwrap();
    copy(
        &plan(&server, &fx.media(0), &CopyChoice::default()),
        dest.path(),
    );
    assert_eq!(std::fs::read_to_string(&local).unwrap(), text);
    let kept = local.with_file_name(format!(
        "{}.old-1",
        local.file_name().unwrap().to_str().unwrap()
    ));
    assert_eq!(std::fs::read(kept).unwrap(), old);
}

/// Relecture du lot 1 (n2) : playlist de l'utilisateur identique à celle du serveur, à côté d'un
/// segment à lui : la copie réécrit l'adresse du segment, la playlist d'origine reste à côté.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn identical_playlist_changed_by_the_copy_is_kept_aside() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let dest = tempfile::tempdir().unwrap();
    let host = host_dir(dest.path(), &server);
    let local = host.join(fx.media(0));
    std::fs::create_dir_all(local.parent().unwrap()).unwrap();
    let served = std::fs::read(fx.dir().join(fx.media(0))).unwrap();
    std::fs::write(&local, &served).unwrap();
    std::fs::write(host.join(fx.segment(0, 1)), b"temoin").unwrap();
    copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert_ne!(std::fs::read(&local).unwrap(), served);
    let kept = PathBuf::from(format!("{}.old-1", local.display()));
    assert_eq!(std::fs::read(kept).unwrap(), served);
}

/// Relecture du lot 1 (N2) : playlist et segments servis sous le même nom (`/live/ch1`,
/// `/live/ch1/seg1.ts`). Le dossier des segments n'est jamais déplacé : la copie échoue et le nomme.
/// Même refus, avant tout segment, si le dossier est déjà là.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn folder_in_place_of_a_playlist_is_never_moved() {
    let srv = tempfile::tempdir().unwrap();
    let ch1 = srv.path().join("live/ch1");
    std::fs::create_dir_all(&ch1).unwrap();
    // `/live/ch1` rend `index.html` de ce dossier.
    std::fs::write(
        ch1.join("index.html"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nch1/seg1.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    std::fs::write(ch1.join("seg1.ts"), [0x47u8; 188]).unwrap();
    let server = TestServer::start(srv.path().to_path_buf());
    let p = plan(&server, "live/ch1", &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let local = host_dir(dest.path(), &server).join("live/ch1");
    for _ in 0..2 {
        let before = gets(&server).len();
        let e = try_copy(&p, dest.path(), NO_LIMIT).unwrap_err();
        assert!(
            matches!(&e, CopyError::Occupied { path, folder: true } if *path == local),
            "{e:?}"
        );
        let files: Vec<_> = walk(dest.path())
            .into_iter()
            .filter(|f| f.is_file())
            .collect();
        assert_eq!(files, [local.join("seg1.ts")]);
        // 1re copie : le segment seul ; 2e : aucune requête.
        assert!(gets(&server).len() - before <= 1);
    }
    // Là où une copie est finie aussi.
    let mark = local.with_file_name(format!("autre.m3u8{ORIGIN_SUFFIX}"));
    std::fs::write(&mark, "").unwrap();
    let e = try_copy(&p, dest.path(), NO_LIMIT).unwrap_err();
    assert!(matches!(&e, CopyError::Occupied { path, folder: true } if *path == local));
    assert!(local.join("seg1.ts").is_file());
    assert!(!local.with_file_name("ch1.old-1").exists());
}
