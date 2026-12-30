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

#[path = "common/copying.rs"]
mod copying;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use copying::{
    NO_LIMIT, again, client, copy, copy_with, fresh, only_folder, opened, received, table,
    try_copy, walk,
};
use ma_core::Severity;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::names::Names;
use ma_open::ott::copy::open::{Found, find};
use ma_open::ott::copy::table::{Entry, TABLE};
use ma_open::ott::copy::{
    BudgetCause, CopyBudget, CopyChoice, CopyError, CopyKind, CopyOutcome, CopyPlan, CopyProgress,
    CopyTarget, DISK_BLOCK, MAX_MISSING_LISTED, MAX_URI_BYTES, MissingReason, PlanLimits,
    REFUSED_URI, plan_hls_with, run_copy,
};
use ma_open::ott::{
    ControlEvent, ControlOptions, MAX_MANIFEST_SEGMENTS, MAX_MEDIA_PLAYLISTS, MAX_SEGMENT_BYTES,
    ManifestControl, NET_CONNECTIONS, OttManifest, VariantInput, VariantRef,
};
use ma_open::{OpenError, Resolver};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use url::Url;

/// Attente maximale d'un état (copie finie, fichiers faits).
const WAIT: Duration = Duration::from_secs(20);

fn plan(server: &TestServer, path: &str, choice: &CopyChoice) -> CopyPlan {
    try_plan(server, path, choice).expect("plan")
}

fn try_plan(server: &TestServer, path: &str, choice: &CopyChoice) -> Result<CopyPlan, CopyError> {
    plan_with(server, path, choice, &PlanLimits::default())
}

/// Issue de l'ouverture de `which` dans la copie `m`.
fn open_copied(
    m: &Arc<OttManifest>,
    r: &Arc<dyn Resolver>,
    which: VariantRef,
) -> Result<(), OpenError> {
    let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
    let store = ws.create_store(ma_store::StoreOptions::default()).unwrap();
    let input = VariantInput {
        resolver: Arc::clone(r),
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

fn count(plan: &CopyPlan, kind: CopyKind) -> usize {
    plan.items.iter().filter(|i| i.kind == kind).count()
}

/// Noms des ressources du plan.
fn names(plan: &CopyPlan) -> Vec<&str> {
    plan.items.iter().map(|i| i.name.as_str()).collect()
}

/// Noms des manifestes du plan.
fn pages(plan: &CopyPlan) -> Vec<&str> {
    plan.pages.iter().map(|p| p.line.local.as_str()).collect()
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
    let listed = ["master.m3u8", "v1/index.m3u8", "v2/index.m3u8"];
    assert_eq!(pages(&all), listed);
    assert_eq!(all.files(), 15);
    assert_eq!(count(&all, CopyKind::Init), 2);
    assert_eq!(count(&all, CopyKind::Segment), 10);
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
    assert_eq!(pages(&one), ["master.m3u8", "v2/index.m3u8"]);
    assert_eq!(count(&one, CopyKind::Init), 1);
    assert_eq!(count(&one, CopyKind::Segment), 5);
    assert!(names(&one).contains(&"v2/init.mp4"), "{:?}", names(&one));
    assert!(names(&one).iter().all(|r| r.starts_with("v2/")));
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
    let (audio_pl, iframe_pl) = ("a1/index.m3u8", "i1/index.m3u8");
    let none = plan(&server, fx.master(), &CopyChoice::default());
    assert_eq!(pages(&none), ["master.m3u8", "v1/index.m3u8"]);
    let both = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: None,
            audio: true,
            iframe: true,
        },
    );
    let all = ["master.m3u8", "v1/index.m3u8", audio_pl, iframe_pl];
    assert_eq!(pages(&both), all);
    // Segments du rendu (`../v0/seg<k>.ts`), chacun une fois.
    let once = ["v1/seg-00001.ts", "v1/seg-00002.ts", "v1/seg-00003.ts"];
    assert_eq!(names(&both), once);
    let audio_only = plan(
        &server,
        fx.master(),
        &CopyChoice {
            variants: None,
            audio: true,
            iframe: false,
        },
    );
    assert!(pages(&audio_only).contains(&audio_pl));
    assert!(!pages(&audio_only).contains(&iframe_pl));
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&both, dest.path());
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let iframe = std::fs::read_to_string(out.folder.join(iframe_pl)).unwrap();
    assert!(iframe.contains("\n../v1/seg-00001.ts\n"), "{iframe}");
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
    let dest = tempfile::tempdir().unwrap();
    let out = copy(
        &plan(&server, fx.master(), &CopyChoice::default()),
        dest.path(),
    );
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    let text = std::fs::read_to_string(out.folder.join("v1/index.m3u8")).unwrap();
    let want: Vec<&str> = original.lines().collect();
    assert_eq!(text.lines().count(), want.len());
    let mut rank = 0;
    for (got, want) in text.lines().zip(want) {
        if want.starts_with('#') {
            assert_eq!(got, want, "les autres lignes ne changent pas");
            continue;
        }
        rank += 1;
        assert_eq!(got, format!("seg-{rank:05}.ts"));
        let served = std::fs::read(fx.dir().join(fx.segment(0, rank - 1))).unwrap();
        let local = std::fs::read(out.folder.join("v1").join(got)).unwrap();
        assert_eq!(local, served);
    }
    assert_eq!(rank, 3);
    let kept = std::fs::read_to_string(out.folder.join("origine/v1-index.m3u8")).unwrap();
    assert_eq!(kept, original);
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
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    assert_eq!(names(&p), ["seg-00001.ts"]);
    assert!(p.items[0].ranged);
    let before = server.requests().len();
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    let host = &out.folder;
    assert_eq!(std::fs::read(host.join("seg-00001.ts")).unwrap(), data);
    assert_eq!(
        std::fs::read_to_string(host.join("index.m3u8")).unwrap(),
        text.replace("all.ts", "seg-00001.ts")
    );
    let all: Vec<_> = server
        .requests()
        .into_iter()
        .skip(before)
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
    assert_eq!(p.remote, [server.url("key.bin")]);
    assert_eq!(p.items.len(), 3);
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert!(out.missing.is_empty());
    for k in 0..3 {
        assert_eq!(copied(&out.folder, 0, k), served(&fx, 0, k));
    }
    assert!(!gets(&server).iter().any(|p| p.ends_with("key.bin")));
    assert_eq!(received(&out.folder).len(), 3);
    // L'URI de clé, relative, est rendue distante (absolue) : jamais un fichier local.
    let local = std::fs::read_to_string(out.folder.join("v1/index.m3u8")).unwrap();
    let key_line = local
        .lines()
        .find(|l| l.starts_with("#EXT-X-KEY"))
        .expect("EXT-X-KEY gardée");
    assert!(
        key_line.contains(&format!("URI=\"{}\"", server.url("key.bin"))),
        "{key_line}"
    );
}

/// Segment `k` de la variante `v` d'une copie de fixture TS.
fn copied(folder: &Path, v: usize, k: usize) -> Vec<u8> {
    std::fs::read(folder.join(segment(v, k))).unwrap()
}

/// Son nom.
fn segment(v: usize, k: usize) -> String {
    format!("v{}/seg-{:05}.ts", v + 1, k + 1)
}

/// Le même, chez le serveur.
fn served(fx: &HlsFixture, v: usize, k: usize) -> Vec<u8> {
    std::fs::read(fx.dir().join(fx.segment(v, k))).unwrap()
}

fn local_copy_messages(manifest: &Path) -> Vec<ma_core::Message> {
    let (m, _) = opened(manifest).expect("copie ouverte");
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
    assert_eq!(received(&out.folder).len(), 3);
    let head = table(&out.folder).head;
    assert!(head.live && head.done);
    assert_eq!(head.url, server.url(fx.master()));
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
    assert_ne!(a.folder, b.folder);
    assert_eq!(a.manifest, a.folder.join("master.m3u8"));
    assert_eq!(b.manifest, b.folder.join("index.m3u8"));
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
    let (m, resolver) = opened(&out.manifest).expect("copie rouverte");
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
    assert!(open_copied(&m, &resolver, VariantRef::Variant(0)).is_ok());
    for which in [VariantRef::Variant(1), VariantRef::Rendition(0)] {
        let e = open_copied(&m, &resolver, which).expect_err("pas copiée");
        assert!(matches!(e, OpenError::NotCopied), "{which:?} : {e:?}");
    }
    let e = open_copied(&m, &resolver, VariantRef::Variant(9)).expect_err("inconnue");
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
    let master = fx.dir().join(fx.master());
    let mut text = std::fs::read_to_string(&master).unwrap();
    text.push_str("#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"fr\",URI=\"http://[\"\n");
    std::fs::write(&master, text).unwrap();
    let out = copy(&plan(&server, fx.master(), &choice), dest.path());
    let (m, resolver) = opened(&out.manifest).expect("copie rouverte");
    assert!(m.local_copy.is_some());
    let msgs = m.finding_messages();
    assert!(msgs.iter().any(|m| m.id == "hls-invalid-uri"), "{msgs:?}");
    assert_eq!(m.renditions[0].uri, None);
    let e = open_copied(&m, &resolver, VariantRef::Rendition(0)).expect_err("sans playlist");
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
    let (m, resolver) = opened(&out.manifest).expect("copie rouverte");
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
    let want = [0, 1, 3, 4].map(|k| segment(0, k));
    assert_eq!(received(&out.folder), want);
    assert!(table(&out.folder).head.done);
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
            let new = fresh(&p.origin);
            let r = copy_with(p, dest, &new, NET_CONNECTIONS, &NO_LIMIT, &c, &|pr| {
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
    let folder = only_folder(dest.path());
    for k in 0..3 {
        assert_eq!(copied(&folder, 0, k), served(&fx, 0, k));
    }
    assert_eq!(received(&folder).len(), 3, "aucun partiel");
    assert!(!table(&folder).head.done);
    assert!(!folder.join("master.m3u8").exists());
    // Relance : les fichiers complets ne sont pas redemandés.
    for k in 3..6 {
        server.clear_faults(&fx.segment(0, k));
    }
    let before = gets(&server).len();
    let out = again(&p, &folder, NO_LIMIT).expect("reprise");
    assert!(out.missing.is_empty());
    assert_eq!(out.folder, folder);
    let asked = gets(&server)[before..].to_vec();
    for k in 0..3 {
        let seg = format!("/{}", fx.segment(0, k));
        assert!(!asked.contains(&seg), "{seg} redemandé : {asked:?}");
    }
    assert_eq!(received(&folder).len(), 6);
    assert!(table(&folder).head.done);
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
    let dir = tempfile::tempdir().unwrap();
    let served = dir.path().join("srv");
    std::fs::create_dir_all(served.join("h")).unwrap();
    std::fs::write(served.join("x.ts"), b"au-dessus").unwrap();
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
    let out = copy(
        &plan(&server, "h/index.m3u8", &CopyChoice::default()),
        &dest,
    );
    // Refusées : comptées absentes, jamais demandées.
    for u in ["file:///etc/passwd", "file:///etc/hostname"] {
        assert_eq!(
            reason(&out, &Url::parse(u).unwrap()),
            MissingReason::Refused
        );
    }
    assert_eq!(out.missing.len(), 2, "{:?}", out.missing);
    let mut top: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    top.sort();
    assert_eq!(top, ["dest", "srv"]);
    let lt = std::fs::read_to_string(&out.manifest).unwrap();
    assert_eq!(lt.lines().count(), text.lines().count());
    assert_confined(&out.manifest, &out.folder);
    let bodies: Vec<_> = received(&out.folder)
        .iter()
        .map(|f| std::fs::read(out.folder.join(f)).unwrap())
        .collect();
    assert_eq!(bodies, [&b"ok"[..], b"au-dessus", b"autre"]);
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
    // `..` au-delà de la racine s'y arrête : adresse ordinaire, demandée puis absente.
    let gone = MissingReason::Unreachable(ma_io::NetErrorKind::Status(404));
    assert_eq!(reason(&out, &server.url("i.m3u8")), gone);
    assert_eq!(reason(&out, &server.url("x.ts")), gone);
    let lm = std::fs::read_to_string(&out.manifest).unwrap();
    assert_eq!(lm.lines().count(), text.lines().count());
    // Variante 0, hors du plan : distante ; variante 1 : locale.
    assert!(
        lm.lines().any(|l| l == server.url(&fx.media(0)).as_str()),
        "{lm}"
    );
    assert!(lm.lines().any(|l| l == "v2/index.m3u8"), "{lm}");
    assert!(lm.contains(&format!("URI=\"{REFUSED_URI}\"")), "{lm}");
    assert!(!lm.contains("file:") && !lm.contains("../"), "{lm}");
    let local = out.folder.join("v2/index.m3u8");
    let lv = std::fs::read_to_string(&local).unwrap();
    assert_eq!(lv.lines().count(), m.lines().count());
    assert_confined(&out.manifest, &out.folder);
    assert_confined(&local, &out.folder);
}

/// Point d'attention I1 : budget d'octets de la copie (place libre ou borne de l'espace) tenu
/// pendant la copie, ressource lue par plages comprise ; les fichiers complets restent.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_stops_at_byte_budget() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 4));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let budget = occupied_after(&p, 1) + fx.segment_sizes(0)[1] / 2;
    let dest = tempfile::tempdir().unwrap();
    let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
    match copy_with(&p, dest.path(), &new, 1, &budget, &none, &|_| {}) {
        // Segment 1 annoncé au-delà du reste du budget : refusé dès ses en-têtes.
        Err(CopyError::NoSpace { written, limit }) => {
            assert_eq!(limit, budget);
            assert!(written <= budget, "{written}");
        }
        r => panic!("{r:?}"),
    }
    let folder = only_folder(dest.path());
    assert_eq!(copied(&folder, 0, 0), served(&fx, 0, 0));
    assert_eq!(received(&folder), [segment(0, 0)]);
    assert!(!table(&folder).head.done);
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
    assert_eq!(received(&only_folder(dest.path())), [""; 0]);
}

/// Place occupée quand `files` fichiers de `p` sont faits, un à la fois.
fn occupied_after(p: &CopyPlan, files: u32) -> u64 {
    let (dest, seen) = (tempfile::tempdir().unwrap(), Mutex::new(0));
    let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
    copy_with(p, dest.path(), &new, 1, &NO_LIMIT, &none, &|x| {
        let mut seen = seen.lock().unwrap();
        if x.files_done == files && *seen == 0 {
            *seen = x.occupied;
        }
    })
    .unwrap();
    let seen = *seen.lock().unwrap();
    assert!(seen > 0);
    seen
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
    assert_eq!(received(&out.folder), ["seg-00002.ts"]);
}

/// Point d'attention I4 : deux adresses qui ne diffèrent que par la requête ou l'échappement donnent
/// deux fichiers ; le fragment ne compte pas. Noms déterministes, même nombre de lignes.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn query_urls_get_distinct_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("get.ts"), vec![0x47u8; 376]).unwrap();
    std::fs::write(dir.path().join("a.ts"), vec![0x47u8; 188]).unwrap();
    std::fs::write(dir.path().join("a%2Ets"), vec![0x47u8; 564]).unwrap();
    let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n\
                #EXTINF:2.000,\nget.ts?seq=1\n#EXTINF:2.000,\nget.ts?seq=2#frag\n\
                #EXTINF:2.000,\na.ts\n#EXTINF:2.000,\na%2Ets\n\
                #EXTINF:2.000,\nget.ts?seq=2\n#EXT-X-ENDLIST\n";
    std::fs::write(dir.path().join("media.m3u8"), text).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    let p2 = plan(&server, "media.m3u8", &CopyChoice::default());
    assert_eq!(p.pages, p2.pages, "noms déterministes");
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&p, dest.path());
    assert_eq!(out.missing, []);
    let lt = std::fs::read_to_string(&out.manifest).unwrap();
    assert_eq!(lt.lines().count(), text.lines().count());
    let sizes: Vec<_> = lt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| {
            let len = std::fs::metadata(out.folder.join(l)).unwrap().len();
            (l.to_owned(), len)
        })
        .collect();
    let n = |k: u32| format!("seg-{k:05}.ts");
    let want = [
        (n(1), 376),
        (n(2), 376),
        (n(3), 188),
        (n(4), 564),
        (n(2), 376),
    ];
    assert_eq!(sizes, want);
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
    assert_eq!(received(&out.folder), ["seg-00001.m4s"]);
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
        Names::new(),
        true,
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
    assert!(p.pages[0].text.len() > keys.len());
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
    let r = try_plan(&server, "master.m3u8", &CopyChoice::default());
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
    let r = try_plan(&server, "master.m3u8", &CopyChoice::default());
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
    let local = std::fs::read_to_string(&out.manifest).unwrap();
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

/// Revue S14 : les playlists écrites, leurs originaux et la table comptent dans le budget d'octets :
/// au-delà, `NoSpace`, et la table reste en cours. Revue finale I-1 : chaque
/// fichier compte un bloc du disque de plus que son corps, chaque dossier créé un bloc.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn playlists_count_in_byte_budget() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("s.ts"), vec![0x47u8; 188]).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let text = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\ns.ts\n#EXT-X-ENDLIST\n";
    std::fs::write(dir.path().join("media.m3u8"), text).unwrap();
    let p = plan(&server, "media.m3u8", &CopyChoice::default());
    // Dossier, verrou, dossier des originaux, original, table, segment : un bloc chacun, et les corps.
    let segment = occupied_after(&p, 1);
    let bodies = segment - 6 * DISK_BLOCK;
    assert!(
        bodies > 188 + text.len() as u64 && bodies < 1024,
        "{bodies}"
    );
    // Playlist réécrite, puis nouvelle table : écrite avant que l'ancienne disparaisse.
    let page = segment + DISK_BLOCK + p.pages[0].text.len() as u64;
    for (budget, playlist) in [(segment + 10, false), (page - 1, false), (page, true)] {
        let dest = tempfile::tempdir().unwrap();
        match try_copy(&p, dest.path(), budget) {
            Err(CopyError::NoSpace { written, limit }) => {
                assert_eq!(limit, budget);
                assert!(written > limit, "{written}");
            }
            r => panic!("{r:?}"),
        }
        let folder = only_folder(dest.path());
        assert_eq!(received(&folder), ["seg-00001.ts"]);
        assert_eq!(folder.join("index.m3u8").exists(), playlist, "{budget}");
        assert!(!table(&folder).head.done);
    }
    let dest = tempfile::tempdir().unwrap();
    let out = try_copy(&p, dest.path(), page + 2 * DISK_BLOCK).expect("copie");
    assert!(out.missing.is_empty());
    assert!(table(&out.folder).head.done);
}

/// Budget dont une mesure faite une fois armé est interrompue par une annulation : il rend alors une
/// permission trop petite.
struct CancelledWhileMeasured<'a> {
    armed: AtomicBool,
    cancel: &'a AtomicBool,
}

impl CopyBudget for CancelledWhileMeasured<'_> {
    fn allow(&self, written: u64, _: u64) -> u64 {
        if self.armed.load(Ordering::SeqCst) {
            self.cancel.store(true, Ordering::SeqCst);
            return 0;
        }
        // Redemandée à chaque octet écrit.
        written
    }

    fn ceiling(&self) -> u64 {
        NO_LIMIT
    }
}

/// Une annulation pendant la mesure de la place des playlists est une annulation, jamais une
/// place insuffisante ; segments complets gardés, ni playlist ni table finie.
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
        armed: AtomicBool::new(false),
        cancel: &cancel,
    };
    let new = fresh(&p.origin);
    let r = copy_with(&p, dest.path(), &new, 1, &budget, &cancel, &|x| {
        budget.armed.store(x.files_done == 1, Ordering::SeqCst);
    });
    assert!(cancel.load(Ordering::SeqCst), "playlists mesurées");
    assert!(
        matches!(r, Err(CopyError::Net(ref e)) if e.kind == ma_io::NetErrorKind::Cancelled),
        "{r:?}"
    );
    let folder = only_folder(dest.path());
    assert_eq!(received(&folder), ["seg-00001.ts"]);
    assert!(!folder.join("index.m3u8").exists());
    assert!(!table(&folder).head.done);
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
/// ou supprimé, une fois (original, tables, segment, segment absent, playlist réécrite).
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
    let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
    let out =
        copy_with(&p, dest.path(), &new, NET_CONNECTIONS, &log, &none, &|_| {}).expect("copie");
    assert_eq!(out.missing.len(), 1);
    let (kept, removed) = (log.of("kept"), log.of("removed"));
    assert_eq!((kept.len(), removed.len()), (5, 1), "{kept:?} {removed:?}");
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
    // Un bloc par fichier et dossier : cinq avant les segments, un par segment.
    let budget = 3 * SEG + SEG / 2 + 8 * DISK_BLOCK + 1024;
    let dest = tempfile::tempdir().unwrap();
    let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
    let r = copy_with(&p, dest.path(), &new, 4, &budget, &none, &|_| {});
    assert!(
        matches!(r, Err(CopyError::NoSpace { limit, .. }) if limit == budget),
        "{r:?}"
    );
    let folder = only_folder(dest.path());
    let files = walk(&folder);
    let sizes = files
        .iter()
        .map(|f| std::fs::metadata(folder.join(f)).unwrap().len());
    let kept: u64 = sizes.sum();
    assert!(kept <= budget, "{kept} > {budget} : {files:?}");
    assert!(files.iter().all(|f| !f.ends_with(".part")), "{files:?}");
    assert!(received(&folder).len() < 4);
    assert!(!table(&folder).head.done);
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
        let host = &out.folder;
        let rejected = server.url("master.m3u8").join(h).is_err() || h.starts_with("file:");
        // Les quatre premières : rejetées par la résolution `http` (ou `file:`).
        assert!(rejected || i >= 4, "{h:?}");
        for name in ["master.m3u8", "v1/index.m3u8"] {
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
        // `ok.ts`, reçu une fois.
        let bodies = received(host).into_iter();
        let bodies = bodies.map(|f| std::fs::metadata(host.join(f)).unwrap().len());
        assert_eq!(bodies.filter(|n| *n == 188).count(), 1, "{h:?}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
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
    let r = try_plan(&server, "media.m3u8", &CopyChoice::default());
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
    let last = received(&out.folder);
    assert_eq!(last, [p.items[0].name.as_str()]);
    // Chaque adresse refusée a sa ligne.
    assert_eq!(table(&out.folder).entries.len(), 2 * per + 1);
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

/// Revue finale I-1 : un plan hostile ne demande pas plus de dossiers que la borne ; des ressources
/// absentes n'en font créer aucun, ni aucun partiel.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn folders_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let uris: Vec<String> = (0..5).map(|i| format!("v{i}.m3u8")).collect();
    for u in &uris {
        std::fs::write(dir.path().join(u), media_text(5)).unwrap();
    }
    write_master(dir.path(), &uris);
    let server = TestServer::start(dir.path().to_path_buf());
    let all = CopyChoice::default();
    let limits = |dirs| PlanLimits {
        dirs,
        ..PlanLimits::default()
    };
    let r = plan_with(&server, "master.m3u8", &all, &limits(4));
    assert!(
        matches!(
            r,
            Err(CopyError::ManifestBudget {
                cause: BudgetCause::Dirs,
                master: true
            })
        ),
        "{r:?}"
    );
    assert!(r.unwrap_err().fewer_variants_help());
    assert!(plan_with(&server, "master.m3u8", &all, &limits(5)).is_ok());
    // Playlist seule, dont rien n'est servi.
    let dest = tempfile::tempdir().unwrap();
    let out = copy(&plan(&server, "v0.m3u8", &all), dest.path());
    assert_eq!(out.missing.len(), 1);
    let files = [
        ".verrou",
        "correspondance.txt",
        "index.m3u8",
        "origine/index.m3u8",
    ];
    assert_eq!(walk(&out.folder), files);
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
        .map(|i| (i.url.as_str().len() + i.name.as_str().len()) as u64)
        .sum::<u64>()
        + (server.url(&path).as_str().len() + "index.m3u8".len()) as u64;
    // Chaque segment pèse plus de 200 octets de plan (URL longue) pour 12 de texte.
    assert!(size > 200 * 200, "{size}");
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

/// Relecture z1-I2 : copie relancée après un réencodage sous les mêmes noms. Le segment dont la
/// taille a changé sur le serveur est repris ; les autres sont gardés sans être redemandés.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn relaunched_copy_replaces_a_segment_of_another_size() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let folder = copy(&p, dest.path()).folder;
    let mut new = served(&fx, 0, 1);
    new.truncate(new.len() - 188);
    new[4] ^= 0xFF;
    std::fs::write(fx.dir().join(fx.segment(0, 1)), &new).unwrap();
    let before = gets(&server).len();
    let out = again(&p, &folder, NO_LIMIT).unwrap();
    assert!(out.missing.is_empty(), "{:?}", out.missing);
    assert_eq!(copied(&folder, 0, 1), new);
    assert_eq!(gets(&server)[before..], [format!("/{}", fx.segment(0, 1))]);
    assert_eq!((out.replaced, out.unverified), (1, 0));
    let is = |e: &Entry| matches!(e, Entry::Copied { len, .. } if *len == new.len() as u64);
    assert!(is(&table(&folder).entries[1]));
    // Rien n'a changé depuis : rien n'est repris.
    let out = again(&p, &folder, NO_LIMIT).unwrap();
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
    let old = CopyTarget::Existing(copy(&p, dest.path()).folder);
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
            &old,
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
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let folder = copy(&p, dest.path()).folder;
    let seg = fx.segment(0, 1);
    let old = copied(&folder, 0, 1);
    std::fs::write(fx.dir().join(&seg), &old[..old.len() / 2]).unwrap();
    // Place insuffisante : la copie s'arrête, l'ancien fichier reste.
    let e = again(&p, &folder, 8 * DISK_BLOCK).unwrap_err();
    assert!(matches!(e, CopyError::NoSpace { .. }), "{e:?}");
    assert_eq!(copied(&folder, 0, 1), old);
    server.fault(&seg, Fault::OnGet(Box::new(Fault::NotFound)));
    let out = again(&p, &folder, NO_LIMIT).unwrap();
    assert_eq!(missing_urls(&out), [server.url(&seg)]);
    assert_eq!((out.replaced, out.unverified), (0, 0));
    assert_eq!(received(&folder), [segment(0, 0)]);
}

/// Relecture z1-I2 : une copie relancée se laisse annuler pendant qu'elle demande une taille.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn cancel_while_asking_a_size() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let old = CopyTarget::Existing(copy(&p, dest.path()).folder);
    server.fault("*", Fault::OnHead(Box::new(Fault::Stall)));
    let cancel = AtomicBool::new(false);
    std::thread::scope(|s| {
        let h = s.spawn(|| copy_with(&p, dest.path(), &old, 4, &NO_LIMIT, &cancel, &|_| {}));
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

/// Revue de sécurité : un sous-dossier d'une copie à compléter, ou la copie elle-même, est devenu un
/// lien vers un dossier extérieur qui porte des fichiers aux mêmes noms. Rien n'y est lu, écrit,
/// remplacé ni supprimé ; la copie échoue et nomme le lien.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn linked_folder_is_never_written_through() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let (dest, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = copy(&p, dest.path()).folder;
    for (inside, away) in [
        (folder.join("v1"), outside.path().join("v1")),
        (folder.clone(), outside.path().join("copie")),
    ] {
        std::fs::rename(&inside, &away).unwrap();
        let files = walk(&away);
        for f in files
            .iter()
            .filter(|f| !f.contains("v1/") || inside != folder)
        {
            if !away.join(f).is_symlink() {
                std::fs::write(away.join(f), b"temoin").unwrap();
            }
        }
        std::os::unix::fs::symlink(&away, &inside).unwrap();
        let e = again(&p, &folder, NO_LIMIT).unwrap_err();
        assert!(
            matches!(&e, CopyError::Link { path, outside: true } if *path == inside),
            "{e:?}"
        );
        assert_eq!(walk(&away), files);
        for f in files.iter().filter(|f| !away.join(f).is_symlink()) {
            assert_eq!(std::fs::read(away.join(f)).unwrap(), b"temoin", "{f}");
        }
    }
}

/// Un fichier que la table ne cite pas, là où une copie élargie voudrait écrire, peut être à
/// l'utilisateur : jamais remplacé ni supprimé, et la raison le nomme. Un dossier qui n'est pas une
/// copie de ce manifeste n'est pas complété.
#[ma_trace::covers("NET.DL.02")]
#[ma_trace::covers("COPY.SAFE.01")]
#[test]
fn unlisted_files_are_never_replaced() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_path_buf());
    let first = CopyChoice {
        variants: Some(vec![0]),
        ..CopyChoice::default()
    };
    let one = plan(&server, fx.master(), &first);
    let all = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let folder = copy(&one, dest.path()).folder;
    let mine = folder.join(segment(1, 0));
    std::fs::create_dir(folder.join("v2")).unwrap();
    std::fs::write(&mine, b"temoin").unwrap();
    // Une reprise, puis une autre, puis une interrompue : le fichier n'est jamais pris pour celui de
    // la copie.
    for cancelled in [false, false, true, false] {
        let old = CopyTarget::Existing(folder.clone());
        let stop = AtomicBool::new(false);
        let r = copy_with(&all, dest.path(), &old, 1, &NO_LIMIT, &stop, &|_| {
            stop.store(cancelled, Ordering::SeqCst);
        });
        assert_eq!(std::fs::read(&mine).unwrap(), b"temoin");
        assert_eq!(r.is_err(), cancelled, "{r:?}");
        let Ok(out) = r else {
            assert!(!table(&folder).head.done);
            continue;
        };
        assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
        let taken = MissingReason::Occupied { path: mine.clone() };
        assert_eq!(reason(&out, &server.url(&fx.segment(1, 0))), taken);
    }

    // Manifeste : la copie échoue, le fichier reste.
    let folder = copy(&one, dest.path()).folder;
    let mine = folder.join("v2/index.m3u8");
    std::fs::create_dir(folder.join("v2")).unwrap();
    std::fs::write(&mine, b"temoin").unwrap();
    for _ in 0..2 {
        let e = again(&all, &folder, NO_LIMIT).unwrap_err();
        assert!(
            matches!(&e, CopyError::Occupied { path, folder: false } if *path == mine),
            "{e:?}"
        );
        assert_eq!(std::fs::read(&mine).unwrap(), b"temoin");
        assert!(table(&folder).head.done, "la copie d'avant reste entière");
    }

    // Copie d'un autre manifeste, puis dossier ordinaire.
    let other = plan(&server, &fx.media(1), &CopyChoice::default());
    let foreign = tempfile::tempdir().unwrap();
    let plain = std::fs::canonicalize(foreign.path()).unwrap().join("films");
    std::fs::create_dir(&plain).unwrap();
    std::fs::write(plain.join("a.ts"), b"temoin").unwrap();
    for (p, folder) in [(&other, &folder), (&all, &plain)] {
        let e = again(p, folder, NO_LIMIT).unwrap_err();
        assert!(
            matches!(&e, CopyError::Occupied { path, folder: true } if path == folder),
            "{e:?}"
        );
    }
    assert_eq!(walk(&plain), ["a.ts"]);
}

/// Budget sans borne qui appelle `.1` à chaque fichier partiel créé, avant toute écriture, avec son rang
/// (à partir de 1) et le dossier de la copie.
struct OnPart<F>(AtomicUsize, F);

impl<F: Fn(usize, &Path) + Sync> OnPart<F> {
    fn new(f: F) -> OnPart<F> {
        OnPart(AtomicUsize::new(0), f)
    }
}

impl<F: Fn(usize, &Path) + Sync> CopyBudget for OnPart<F> {
    fn allow(&self, _: u64, _: u64) -> u64 {
        u64::MAX
    }

    fn ceiling(&self) -> u64 {
        u64::MAX
    }

    fn opened(&self, part: &Path, _: &std::fs::File) {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        (self.1)(n, part.parent().unwrap());
    }
}

/// Pose `name`, d'un autre programme, dans `folder` ; un fichier déjà là est remplacé, pas réécrit.
fn plant(folder: &Path, name: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let new = folder.join("neuf");
    std::fs::write(&new, b"temoin").unwrap();
    std::fs::rename(&new, &path).unwrap();
}

fn assert_occupied(r: &Result<CopyOutcome, CopyError>, at: &Path) {
    assert!(
        matches!(r, Err(CopyError::Occupied { path, folder: false }) if path == at),
        "{r:?}"
    );
}

/// Un autre programme pose un fichier dans le dossier neuf avant que la copie n'y mette le sien, ou
/// remplace le sien : la copie échoue avant sa table, retire ses fichiers et aucun autre.
#[ma_trace::covers("COPY.SAFE.01")]
#[test]
fn a_failed_new_copy_removes_only_its_own_files() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let first_table = p.pages.len() + 1;
    let (root, other) = ("origine/master.m3u8", "origine/v2-index.m3u8");
    // Fichiers posés à la création du énième partiel ; celui qui fait échouer la copie.
    for (nth, planted, blocking) in [
        (1, vec![root], root),
        (1, vec![other], other),
        (1, vec![TABLE], TABLE),
        (first_table, vec![TABLE], TABLE),
        (first_table, vec![root, TABLE], TABLE),
    ] {
        let dest = tempfile::tempdir().unwrap();
        let budget = OnPart::new(|n, folder: &Path| {
            if n == nth {
                for f in &planted {
                    plant(folder, f);
                }
            }
        });
        let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
        let r = copy_with(&p, dest.path(), &new, 1, &budget, &none, &|_| {});
        let folder = std::fs::canonicalize(only_folder(dest.path())).unwrap();
        assert_occupied(&r, &folder.join(blocking));
        let mut want = planted.clone();
        want.sort_unstable();
        assert_eq!(walk(&folder), want, "{nth}");
        for f in planted {
            assert_eq!(std::fs::read(folder.join(f)).unwrap(), b"temoin", "{f}");
        }
    }
}

/// Un fichier étranger posé pendant la copie à la place d'un segment, puis une annulation, que la copie
/// l'ait déjà rencontré ou non : aucune reprise ne le prend pour le sien.
#[ma_trace::covers("COPY.SAFE.01")]
#[test]
fn a_foreign_segment_seen_by_a_stopped_copy_stays_foreign() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    // Après les originaux et la table.
    let first_segment = p.pages.len() + 2;
    let seg = "v1/seg-00002.ts";
    for done in [1, 2] {
        let dest = tempfile::tempdir().unwrap();
        let budget = OnPart::new(|n, folder: &Path| {
            if n == first_segment {
                plant(folder, seg);
            }
        });
        let (new, stop) = (fresh(&p.origin), AtomicBool::new(false));
        let r = copy_with(&p, dest.path(), &new, 1, &budget, &stop, &|x| {
            stop.store(x.files_done >= done, Ordering::SeqCst);
        });
        assert!(matches!(r, Err(CopyError::Net(_))), "{r:?}");
        let folder = std::fs::canonicalize(only_folder(dest.path())).unwrap();
        let mine = folder.join(seg);
        assert!(!table(&folder).head.done);
        for _ in 0..2 {
            let out = again(&p, &folder, NO_LIMIT).expect("reprise");
            assert_eq!(std::fs::read(&mine).unwrap(), b"temoin", "{done}");
            let taken = MissingReason::Occupied { path: mine.clone() };
            assert_eq!(reason(&out, &server.url(&fx.segment(0, 1))), taken);
            assert_eq!(out.missing.len(), 1, "{:?}", out.missing);
        }
    }
}

/// Un fichier étranger posé pendant la copie à la place du manifeste à ouvrir : la copie échoue, ou est
/// annulée avant de l'atteindre, et chaque reprise le refuse ; retiré, la copie se finit.
#[ma_trace::covers("COPY.SAFE.01")]
#[test]
fn a_foreign_manifest_seen_by_a_stopped_copy_stays_foreign() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let first_segment = p.pages.len() + 2;
    for (name, cancelled) in [
        ("master.m3u8", false),
        ("master.m3u8", true),
        ("v2/index.m3u8", false),
    ] {
        let dest = tempfile::tempdir().unwrap();
        let budget = OnPart::new(|n, folder: &Path| {
            if n == first_segment {
                plant(folder, name);
            }
        });
        let (new, stop) = (fresh(&p.origin), AtomicBool::new(false));
        let r = copy_with(&p, dest.path(), &new, 1, &budget, &stop, &|x| {
            stop.store(cancelled && x.files_done >= 1, Ordering::SeqCst);
        });
        let folder = std::fs::canonicalize(only_folder(dest.path())).unwrap();
        let mine = folder.join(name);
        if cancelled {
            assert!(matches!(r, Err(CopyError::Net(_))), "{r:?}");
        } else {
            assert_occupied(&r, &mine);
        }
        // Ouvert, ce n'est pas la copie.
        assert!(matches!(find(&mine), Ok(Found::Ordinary)), "{name}");
        for _ in 0..2 {
            assert_occupied(&again(&p, &folder, NO_LIMIT), &mine);
            assert_eq!(std::fs::read(&mine).unwrap(), b"temoin", "{name}");
        }
        std::fs::remove_file(&mine).unwrap();
        let out = again(&p, &folder, NO_LIMIT).expect("place libre");
        assert!(out.missing.is_empty(), "{:?}", out.missing);
        assert!(table(&folder).head.done);
    }
}

/// Un fil qui panique n'a pas dit l'issue de sa ressource : la copie échoue, elle n'attribue pas à une
/// ressource l'issue d'une autre.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn a_panicking_worker_fails_the_copy() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 4));
    let server = TestServer::start(fx.dir().to_path_buf());
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let dest = tempfile::tempdir().unwrap();
    let (new, none) = (fresh(&p.origin), AtomicBool::new(false));
    let once = AtomicBool::new(true);
    let budget = OnPart::new(|n, _: &Path| {
        // Partiel du deuxième segment.
        assert!(
            n != 5 || !once.swap(false, Ordering::SeqCst),
            "panique voulue"
        );
    });
    let r = copy_with(&p, dest.path(), &new, 2, &budget, &none, &|_| {});
    // Ni « table irrecevable » : la cause est le fil.
    assert!(
        matches!(&r, Err(CopyError::Io(e)) if e.kind() == std::io::ErrorKind::Other),
        "{r:?}"
    );
    let folder = only_folder(dest.path());
    assert!(!table(&folder).head.done);
    let out = again(&p, &folder, NO_LIMIT).expect("reprise");
    assert!(out.missing.is_empty(), "{:?}", out.missing);
}

/// Playlist redirigée vers une adresse trop longue pour la table : le serveur l'a donnée, elle n'est pas
/// dite injoignable.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn a_final_address_too_long_is_refused_not_unreachable() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 1));
    let server = TestServer::start(fx.dir().to_path_buf());
    std::fs::copy(fx.dir().join(fx.media(1)), fx.dir().join("loin.m3u8")).unwrap();
    let far = server.url(&format!("loin.m3u8?j={}", "x".repeat(MAX_URI_BYTES)));
    let media = server.url(&fx.media(1));
    server.fault(media.path(), Fault::Redirect(far.to_string()));
    let p = plan(&server, fx.master(), &CopyChoice::default());
    let missing: Vec<_> = p.missing.iter().map(|m| (&m.url, &m.reason)).collect();
    assert_eq!(missing, [(&media, &MissingReason::Refused)]);
}
