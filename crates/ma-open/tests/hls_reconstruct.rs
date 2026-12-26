//! Reconstitution des segments non listés (`ma_open::ott::reconstruct`, décision 12) contre le
//! serveur de test local (`ma_testkit::http`) et des fixtures `ma_testkit::hls` dont la playlist
//! ne liste qu'une fenêtre (`HlsSpec::window`) : motif de nommage, listage (dossier local, page
//! d'index), sondage, arrêt, absences isolées, clé, et rétrogradation des défauts aux limites
//! reconstituées. Aucune requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::case_sensitive_file_extension_comparisons,
    clippy::format_push_string
)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{Message, Param, Severity};
use ma_hls::Playlist;
use ma_io::NetErrorKind;
use ma_net::{HttpClient, HttpConfig, MAX_TEXT_BYTES};
use ma_open::ott::{
    Discovery, HLS_RECONSTRUCT_BYTERANGE, HLS_RECONSTRUCT_KEY_UNKNOWN, HLS_RECONSTRUCT_NO_PATTERN,
    HLS_RECONSTRUCTED, MAX_MANIFEST_SEGMENTS, NetResolver, OttManifest, Reconstructed,
    SegmentOrigin, SegmentPlan, SegmentState, UriPattern, VariantRef, infer_pattern, open_manifest,
    reconstruct_variant,
};
use ma_open::{
    FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry, Resolver,
    VariantInput,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_tr101290::AnalysisOptions;
use url::Url;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: HlsFixture,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
}

/// `segments` segments de `ts_ref` servis en HTTP, la playlist média ne listant que `window`.
fn env(segments: usize, window: (usize, usize)) -> Env {
    let mut spec = HlsSpec::new("ts_ref", 1, segments);
    spec.window = Some(window);
    spec.live = true;
    env_spec(&spec)
}

fn env_spec(spec: &HlsSpec) -> Env {
    let fx = HlsFixture::build(spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    Env {
        server,
        fx,
        cancel,
        resolver,
    }
}

impl Env {
    /// Playlist `path` (relative au dossier servi) ouverte comme manifeste.
    fn manifest_at(&self, path: &str) -> Arc<OttManifest> {
        open_manifest(
            &Location::Url(self.server.url(path)),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn manifest(&self) -> Arc<OttManifest> {
        self.manifest_at(&self.fx.media(0))
    }

    fn reconstruct(&self, m: &OttManifest) -> (Option<Arc<Reconstructed>>, Vec<Message>) {
        reconstruct_variant(
            m,
            VariantRef::Variant(0),
            &self.resolver,
            &AtomicBool::new(false),
            0,
        )
        .unwrap()
    }

    fn write(&self, path: &str, body: &[u8]) {
        std::fs::write(self.fx.dir().join(path), body).unwrap();
    }

    /// Sondages de segments (`HEAD` d'un `.ts`) ; l'ouverture du manifeste n'en fait aucun.
    fn heads(&self) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|(m, p, _)| m == "HEAD" && p.ends_with(".ts"))
            .count()
    }
}

fn seqs(plans: &[SegmentPlan]) -> Vec<u64> {
    plans.iter().map(|p| p.seq).collect()
}

fn has(msgs: &[Message], id: &str) -> bool {
    msgs.iter().any(|m| m.id == id)
}

fn media_segments(text: &str) -> Vec<ma_hls::MediaSegment> {
    let base = Url::parse("http://127.0.0.1/live/index.m3u8").unwrap();
    let (Playlist::Media(m), _) = ma_hls::parse(text, &base).unwrap() else {
        panic!("playlist média attendue");
    };
    m.segments
}

/// Playlist média en direct de `names`, à partir de la séquence `first`.
fn playlist(first: u64, names: &[&str]) -> String {
    let mut s = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:{first}\n"
    );
    for n in names {
        s.push_str(&format!("#EXTINF:2.000,\n{n}\n"));
    }
    s
}

// ------------------------------------------------------------------ motif

#[ma_trace::covers("HLS.RECON.01")]
#[test]
fn pattern_zero_padded() {
    let segs = media_segments(&playlist(
        412,
        &["seg_0412.ts", "seg_0413.ts", "seg_0414.ts"],
    ));
    assert_eq!(
        infer_pattern(&segs),
        Some(UriPattern {
            prefix: "seg_".into(),
            width: 4,
            suffix: ".ts".into(),
            offset: 0,
            step: 1,
        })
    );
    // Les numéros de 41 à 46 aussi (acceptation de l'exigence).
    let names: Vec<String> = (41..=46).map(|n| format!("seg_{n:04}.ts")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let p = infer_pattern(&media_segments(&playlist(41, &names))).unwrap();
    assert_eq!((p.width, p.name(40).as_str()), (4, "seg_0040.ts"));
}

#[ma_trace::covers("HLS.RECON.01")]
#[test]
fn pattern_offset_and_query() {
    let segs = media_segments(&playlist(2, &["chunk-12.ts?x=1", "chunk-13.ts?x=1"]));
    let p = infer_pattern(&segs).unwrap();
    assert_eq!(
        p,
        UriPattern {
            prefix: "chunk-".into(),
            width: 0,
            suffix: ".ts?x=1".into(),
            offset: 10,
            step: 1,
        }
    );
    assert_eq!(p.number(0), Some(10));
    assert_eq!(p.name(9), "chunk-9.ts?x=1");
}

#[ma_trace::covers("HLS.RECON.01")]
#[test]
fn pattern_absent_for_hashed_names() {
    for names in [
        // Empreintes.
        &["a3f9e1.ts", "b71c02.ts", "c0ffee9.ts"][..],
        // Horodatés (le numéro ne suit pas la séquence).
        &["seg_20261219T120000.ts", "seg_20261219T120006.ts"][..],
        // Décalage non constant.
        &["s1.ts", "s2.ts", "s4.ts"][..],
    ] {
        assert_eq!(
            infer_pattern(&media_segments(&playlist(1, names))),
            None,
            "{names:?}"
        );
    }
    // Message d'information, pas de reconstitution.
    let e = env(3, (0, 2));
    e.write(
        "v0/hashed.m3u8",
        playlist(1, &["a3f9e1.ts", "b71c02.ts", "c0ffee9.ts"]).as_bytes(),
    );
    let m = e.manifest_at("v0/hashed.m3u8");
    let (r, msgs) = e.reconstruct(&m);
    assert!(r.is_none());
    assert!(has(&msgs, HLS_RECONSTRUCT_NO_PATTERN.id), "{msgs:?}");
    let msg = msgs
        .iter()
        .find(|x| x.id == HLS_RECONSTRUCT_NO_PATTERN.id)
        .unwrap();
    assert_eq!(msg.severity, Severity::Info);
    assert_eq!(e.heads(), 0, "aucun sondage sans motif");
}

// ------------------------------------------------------------------ sondage

#[ma_trace::covers("HLS.RECON.03", "HLS.RECON.05")]
#[test]
fn probe_finds_older_and_newer() {
    let e = env(10, (4, 6));
    let m = e.manifest();
    assert_eq!((m.variants[0].listed, m.variants[0].segments), (3, 3));
    let (r, msgs) = e.reconstruct(&m);
    let r = r.unwrap();
    assert_eq!(r.via, Discovery::Probe);
    assert_eq!(seqs(&r.before), [0, 1, 2, 3]);
    assert_eq!(seqs(&r.after), [7, 8, 9]);
    for p in r.before.iter().chain(&r.after) {
        assert_eq!(p.origin, SegmentOrigin::Reconstructed);
        // Ni durée déclarée, ni discontinuité, ni plage, ni clé (variante en clair).
        assert_eq!((p.declared_start, p.declared_duration), (None, None));
        assert!(!p.discontinuity && p.byterange.is_none() && p.key.is_none());
    }
    assert!(r.before[0].uri.as_str().ends_with("/v0/seg0.ts"));
    let msg = msgs.iter().find(|x| x.id == HLS_RECONSTRUCTED.id).unwrap();
    assert_eq!(msg.severity, Severity::Info);
    let param = |k: &str| {
        msg.params
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(param("before"), Some(Param::UInt(4)));
    assert_eq!(param("after"), Some(Param::UInt(3)));
    assert_eq!(param("mode"), Some(Param::Text("probe".into())));
    assert_eq!(param("variant"), Some(Param::UInt(0)));
    assert!(!has(&msgs, HLS_RECONSTRUCT_KEY_UNKNOWN.id));
}

#[ma_trace::covers("HLS.RECON.03")]
#[test]
fn stops_after_three_absences() {
    let mut spec = HlsSpec::new("ts_ref", 1, 10);
    spec.window = Some((6, 8));
    spec.live = true;
    spec.removed = vec![(0, 2), (0, 3), (0, 4)];
    let e = env_spec(&spec);
    let (r, _) = e.reconstruct(&e.manifest());
    let r = r.unwrap();
    // 5 présent, 4 à 2 absents : le sondage s'arrête, 1 et 0 ne sont pas vus.
    assert_eq!(seqs(&r.before), [5]);
    assert_eq!(seqs(&r.after), [9]);
    let probed = |k: usize| {
        e.server
            .requests()
            .iter()
            .any(|(_, p, _)| p == &format!("/v0/seg{k}.ts"))
    };
    assert!(probed(2));
    assert!(!probed(0), "{:?}", e.server.requests());
}

#[ma_trace::covers("HLS.RECON.03")]
#[test]
fn isolated_gap_is_missing_row() {
    let mut spec = HlsSpec::new("ts_ref", 1, 10);
    spec.window = Some((4, 6));
    spec.live = true;
    spec.removed = vec![(0, 3), (0, 8)];
    let e = env_spec(&spec);
    let m = e.manifest();
    let (r, _) = e.reconstruct(&m);
    let r = r.unwrap();
    assert_eq!(seqs(&r.before), [0, 1, 2, 3]);
    assert_eq!(seqs(&r.after), [7, 8, 9]);
    // La variante ouverte avec ses segments reconstitués : 3 et 8 sont des lignes absentes,
    // reconstituées.
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp()
        .open_variant(
            &m,
            VariantRef::Variant(0),
            VariantInput {
                resolver: Arc::clone(&e.resolver),
                cache: ws.create_seg_cache().unwrap(),
                cancel: Arc::clone(&e.cancel),
                workspace: Arc::clone(&ws),
                reconstructed: Some(r),
                dash_indexes: None,
            },
            ws.create_store(StoreOptions::default()).unwrap(),
        )
        .unwrap();
    let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
    let rows = table.rows(0, table.len());
    assert_eq!(rows.len(), 10);
    assert_eq!(
        rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
        (0..10).collect::<Vec<_>>()
    );
    for row in &rows {
        let listed = (4..=6).contains(&row.seq);
        assert_eq!(
            matches!(row.origin, SegmentOrigin::Listed { .. }),
            listed,
            "{row:?}"
        );
        let missing = matches!(row.state, SegmentState::Missing { .. });
        assert_eq!(missing, row.seq == 3 || row.seq == 8, "{row:?}");
    }
    assert_eq!(
        rows[3].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    media.close();
}

#[ma_trace::covers("HLS.RECON.03", "NET.CANCEL.01")]
#[test]
fn cancel_during_probe_under_500ms() {
    let e = env(10, (4, 6));
    for k in 0..4 {
        e.server.fault(
            &format!("/v0/seg{k}.ts"),
            Fault::Latency(Duration::from_secs(20)),
        );
    }
    let m = e.manifest();
    let cancel = Arc::clone(&e.cancel);
    let raiser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        cancel.store(true, Ordering::SeqCst);
        Instant::now()
    });
    let r = reconstruct_variant(&m, VariantRef::Variant(0), &e.resolver, &e.cancel, 0);
    let done = Instant::now();
    let cancelled_at = raiser.join().unwrap();
    assert!(
        matches!(
            r,
            Err(ma_io::IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            })
        ),
        "{r:?}"
    );
    let late = done.saturating_duration_since(cancelled_at);
    assert!(late < Duration::from_millis(500), "{late:?}");
}

// ------------------------------------------------------------------ listage

/// Page d'index du dossier `v0` : `seg0` à `seg9`, et des liens hostiles ou hors motif qui
/// désigneraient 10 et 11.
fn index_html() -> String {
    let mut s = String::from("<html><body><a href=\"?C=N;O=D\">Name</a>\n");
    for k in 0..10 {
        s.push_str(&format!("<a href=\"seg{k}.ts\">seg{k}.ts</a>\n"));
    }
    for hostile in [
        "../v0/seg10.ts",
        "http://evil.example/v0/seg11.ts",
        "sub/seg10.ts",
        "/v1/seg11.ts",
        "seg10.txt",
        "seg_11.ts",
        "seg011.ts",
        "index.m3u8",
    ] {
        s.push_str(&format!("<a href='{hostile}'>x</a>\n"));
    }
    s.push_str("</body></html>\n");
    s
}

#[ma_trace::covers("HLS.RECON.02")]
#[test]
fn listing_used_when_index_html() {
    let e = env(10, (4, 6));
    e.write("v0/index.html", index_html().as_bytes());
    let (r, msgs) = e.reconstruct(&e.manifest());
    let r = r.unwrap();
    assert_eq!(r.via, Discovery::Listing);
    assert_eq!(seqs(&r.before), [0, 1, 2, 3]);
    assert_eq!(seqs(&r.after), [7, 8, 9]);
    assert_eq!(e.heads(), 0, "{:?}", e.server.requests());
    let msg = msgs.iter().find(|x| x.id == HLS_RECONSTRUCTED.id).unwrap();
    assert!(
        msg.params
            .contains(&("mode", Param::Text("listing".into())))
    );
}

#[ma_trace::covers("HLS.RECON.02")]
#[test]
fn listing_over_cap_falls_back_to_probe() {
    let e = env(10, (4, 6));
    let mut page = index_html().into_bytes();
    page.resize(usize::try_from(MAX_TEXT_BYTES).unwrap() + 1, b' ');
    e.write("v0/index.html", &page);
    let (r, _) = e.reconstruct(&e.manifest());
    let r = r.unwrap();
    assert_eq!(r.via, Discovery::Probe);
    assert_eq!(seqs(&r.before), [0, 1, 2, 3]);
    assert_eq!(seqs(&r.after), [7, 8, 9]);
}

#[ma_trace::covers("HLS.RECON.02")]
#[test]
fn listing_without_listed_segments_falls_back_to_probe() {
    let e = env(10, (4, 6));
    // Page sans rapport avec les segments (page d'accueil d'un serveur).
    e.write(
        "v0/index.html",
        b"<html><a href=\"about.html\">x</a></html>",
    );
    let (r, _) = e.reconstruct(&e.manifest());
    assert_eq!(r.unwrap().via, Discovery::Probe);
}

#[ma_trace::covers("HLS.RECON.02")]
#[test]
fn local_directory_listing() {
    let mut spec = HlsSpec::new("ts_ref", 1, 10);
    spec.window = Some((3, 7));
    spec.live = true;
    let fx = HlsFixture::build(&spec);
    for junk in ["seg10.ts.bak", "seg_11.ts", "seg011.ts", "x12.ts"] {
        std::fs::write(fx.dir().join("v0").join(junk), b"x").unwrap();
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::local(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let m = open_manifest(
        &Location::File(fx.dir().join(fx.media(0))),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let (r, _) = reconstruct_variant(
        &m,
        VariantRef::Variant(0),
        &resolver,
        &AtomicBool::new(false),
        0,
    )
    .unwrap();
    let r = r.unwrap();
    assert_eq!(r.via, Discovery::Listing);
    assert_eq!(seqs(&r.before), [0, 1, 2]);
    assert_eq!(seqs(&r.after), [8, 9]);
    assert_eq!(r.before[0].uri.scheme(), "file");
}

// ------------------------------------------------------------------ déclenchement, clé, budget

#[ma_trace::covers("HLS.RECON.04")]
#[test]
fn byterange_variant_not_reconstructed() {
    let e = env(3, (0, 2));
    e.write(
        "v0/br.m3u8",
        b"#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n\
          #EXTINF:2.000,\n#EXT-X-BYTERANGE:1000@0\nall.ts\n\
          #EXTINF:2.000,\n#EXT-X-BYTERANGE:1000\nall.ts\n",
    );
    let m = e.manifest_at("v0/br.m3u8");
    let (r, msgs) = e.reconstruct(&m);
    assert!(r.is_none());
    let msg = msgs
        .iter()
        .find(|x| x.id == HLS_RECONSTRUCT_BYTERANGE.id)
        .unwrap();
    assert_eq!(msg.severity, Severity::Info);
    assert_eq!(e.heads(), 0);
}

#[ma_trace::covers("HLS.RECON.05")]
#[test]
fn uniform_key_is_reused() {
    let mut spec = HlsSpec::new("ts_ref", 1, 6);
    spec.window = Some((3, 4));
    spec.live = true;
    spec.variants[0].key = Some(HlsKeySpec {
        method: "AES-128".into(),
        keyformat: None,
    });
    let e = env_spec(&spec);
    let (r, msgs) = e.reconstruct(&e.manifest());
    let r = r.unwrap();
    assert_eq!(seqs(&r.before), [0, 1, 2]);
    let key = r.before[0].key.as_ref().expect("clé reprise");
    assert_eq!(key.method, "AES-128");
    // Une seule allocation partagée par tous les segments reconstitués.
    assert!(
        r.before
            .iter()
            .chain(&r.after)
            .all(|p| p.key.as_ref().is_some_and(|k| Arc::ptr_eq(k, key)))
    );
    assert!(!has(&msgs, HLS_RECONSTRUCT_KEY_UNKNOWN.id));
}

#[ma_trace::covers("HLS.RECON.05")]
#[test]
fn mixed_keys_give_unknown_key() {
    let e = env(8, (0, 7));
    e.write(
        "v0/keys.m3u8",
        b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:4\n\
          #EXT-X-KEY:METHOD=AES-128,URI=\"k1.bin\"\n#EXTINF:2.000,\nseg4.ts\n\
          #EXT-X-KEY:METHOD=AES-128,URI=\"k2.bin\"\n#EXTINF:2.000,\nseg5.ts\n",
    );
    let (r, msgs) = e.reconstruct(&e.manifest_at("v0/keys.m3u8"));
    let r = r.unwrap();
    assert_eq!(seqs(&r.before), [0, 1, 2, 3]);
    assert!(r.before.iter().chain(&r.after).all(|p| p.key.is_none()));
    let msg = msgs
        .iter()
        .find(|x| x.id == HLS_RECONSTRUCT_KEY_UNKNOWN.id)
        .unwrap();
    assert_eq!(msg.severity, Severity::Warning);
}

#[test]
fn manifest_budget_bounds_reconstruction() {
    let e = env(10, (4, 6));
    let m = e.manifest();
    let (r, _) = reconstruct_variant(
        &m,
        VariantRef::Variant(0),
        &e.resolver,
        &AtomicBool::new(false),
        MAX_MANIFEST_SEGMENTS - 3 - 2,
    )
    .unwrap();
    let r = r.unwrap();
    assert_eq!(r.before.len() + r.after.len(), 2, "{r:?}");
}

// ------------------------------------------------------------------ rétrogradation

/// PID du 1er paquet d'un segment.
fn first_pid(path: &Path) -> u16 {
    let d = std::fs::read(path).unwrap();
    (u16::from(d[1] & 0x1F) << 8) | u16::from(d[2])
}

/// Avance de `by` le compteur de continuité de chaque paquet de `pid` du segment `path`.
fn shift_cc(path: &Path, pid: u16, by: u8) {
    let mut d = std::fs::read(path).unwrap();
    for p in d.chunks_mut(188) {
        if (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]) == pid {
            p[3] = (p[3] & 0xF0) | (((p[3] & 0x0F) + by) & 0x0F);
        }
    }
    std::fs::write(path, d).unwrap();
}

fn all_messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn marked(m: &StoredMessage) -> bool {
    m.params
        .iter()
        .any(|(k, v)| k == "reconstructed" && *v == Param::Text("true".into()))
}

#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn boundary_defect_downgraded() {
    let e = env(8, (4, 6));
    // Saut de CC au début de 4 (limite reconstitué 3 → listé 4) et de 5 (listé → listé).
    let seg = |k: usize| e.fx.dir().join(e.fx.segment(0, k));
    let pid = first_pid(&seg(4));
    for k in 4..8 {
        shift_cc(&seg(k), pid, if k == 4 { 5 } else { 8 });
    }
    let m = e.manifest();
    let (r, _) = e.reconstruct(&m);
    let r = r.unwrap();
    assert_eq!(
        (seqs(&r.before), seqs(&r.after)),
        (vec![0, 1, 2, 3], vec![7])
    );
    let ws = Arc::new(Workspace::temporary().unwrap());
    let registry = Registry::mvp_opts(OpenOptions {
        analysis: AnalysisOptions {
            tr: Launch::WithIndex,
            ..AnalysisOptions::default()
        },
        ..OpenOptions::default()
    });
    let media = registry
        .open_variant(
            &m,
            VariantRef::Variant(0),
            VariantInput {
                resolver: Arc::clone(&e.resolver),
                cache: ws.create_seg_cache().unwrap(),
                cancel: Arc::clone(&e.cancel),
                workspace: Arc::clone(&ws),
                reconstructed: Some(r),
                dash_indexes: None,
            },
            ws.create_store(StoreOptions::default()).unwrap(),
        )
        .unwrap();
    wait_end(&*media).unwrap();
    let table = Arc::clone(media.ott().unwrap().table.as_ref().unwrap());
    let rows = table.rows(0, table.len());
    let start = |seq: u64| rows.iter().find(|r| r.seq == seq).unwrap().virt.start;
    let msgs = all_messages(&*media);
    let cc_at = |offset: u64| -> Vec<&StoredMessage> {
        msgs.iter()
            .filter(|m| m.id == "tr-cc-error" && m.offset == Some(offset))
            .collect()
    };
    let soft = cc_at(start(4));
    assert_eq!(soft.len(), 1, "{msgs:?}");
    assert_eq!(soft[0].severity, Severity::Warning, "{:?}", soft[0]);
    assert!(marked(soft[0]), "{:?}", soft[0]);
    // Entre deux segments listés : erreur (décision 8), sans marque.
    let hard = cc_at(start(5));
    assert_eq!(hard.len(), 1, "{msgs:?}");
    assert_eq!(hard[0].severity, Severity::Error, "{:?}", hard[0]);
    assert!(!marked(hard[0]));
    // Le trou de compteur vu par l'index à la même limite porte aussi la marque.
    assert!(
        msgs.iter()
            .filter(
                |m| m.id == "ts-cc-gap" && m.offset.is_some_and(|o| o >= start(4) && o < start(5))
            )
            .all(marked),
        "{msgs:?}"
    );
    media.close();
}

/// Page d'index figée : le jeton passé à la reconstitution (distinct de celui du résolveur)
/// l'arrête en moins de 500 ms.
#[ma_trace::covers("HLS.RECON.02", "NET.CANCEL.01")]
#[test]
fn cancel_during_listing_under_500ms() {
    let e = env(10, (4, 6));
    e.write("v0/index.html", index_html().as_bytes());
    e.server.fault("/v0/", Fault::Stall);
    let m = e.manifest();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let raiser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::SeqCst);
        Instant::now()
    });
    let r = reconstruct_variant(&m, VariantRef::Variant(0), &e.resolver, &cancel, 0);
    let done = Instant::now();
    let cancelled_at = raiser.join().unwrap();
    assert!(
        matches!(
            r,
            Err(ma_io::IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            })
        ),
        "{r:?}"
    );
    let late = done.saturating_duration_since(cancelled_at);
    assert!(late < Duration::from_millis(500), "{late:?}");
    // Le résolveur (jeton de session) arrête la requête figée avant l'arrêt du serveur.
    e.cancel.store(true, Ordering::SeqCst);
}
