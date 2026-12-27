//! Contrôle des manifestes HLS (`ma_open::ott::ManifestControl`, spec M8 §3.3 et §3.3 bis) contre
//! le serveur de test local (`ma_testkit::http`) et des fixtures `ma_testkit::hls` : durées et
//! nombres de segments entre variantes, segments injoignables, alignement des segments, point
//! d'accès en tête, CODECS, RESOLUTION, débits, tâche de fond (annulation, progression, résultats
//! au fil de l'eau), reconstitution en 1re phase. Aucune requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::assert_is_empty,
    clippy::similar_names,
    clippy::cast_possible_wrap,
    clippy::format_push_string
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{Codec, Message, Param, Severity};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    AlignmentTable, ControlEvent, ControlOptions, HEAD_PROBE_BYTES, ManifestControl, NeedMore,
    NetResolver, OttManifest, open_manifest, probe_head,
};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec, segment_from_picture};
use ma_testkit::http::{Fault, TestServer};

/// `CODECS` exact de `ts_ref` (HEVC Main 10, niveau 4).
const TS_REF_CODECS: &str = "hvc1.2.4.L120.90";

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: HlsFixture,
    resolver: Arc<dyn Resolver>,
}

/// Fixture servie en HTTP, résolveur d'un manifeste distant.
fn env_spec(spec: &HlsSpec) -> Env {
    let fx = HlsFixture::build(spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    ));
    Env {
        server,
        fx,
        resolver,
    }
}

/// `variants` variantes de `ts_ref` en 3 segments, cohérentes : `CODECS` et `RESOLUTION`
/// exacts, `BANDWIDTH` au-dessus du débit crête.
fn clean_spec(variants: usize) -> HlsSpec {
    let mut spec = HlsSpec::new("ts_ref", variants, 3);
    for v in &mut spec.variants {
        v.codecs = Some(TS_REF_CODECS.into());
        v.bandwidth = 50_000_000;
    }
    spec
}

impl Env {
    fn manifest(&self) -> Arc<OttManifest> {
        open_manifest(
            &Location::Url(self.server.url(self.fx.master())),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn run(&self, opts: &ControlOptions) -> Vec<ControlEvent> {
        let m = self.manifest();
        let mut out = Vec::new();
        ManifestControl::run(
            &m,
            opts,
            &self.resolver,
            &AtomicBool::new(false),
            &mut |e| {
                out.push(e);
            },
        );
        out
    }

    /// Réécrit le fichier `path` de la fixture.
    fn rewrite(&self, path: &str, f: impl Fn(String) -> String) {
        let p = self.fx.dir().join(path);
        let text = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, f(text)).unwrap();
    }

    /// Remplace les octets du fichier `path` de la fixture.
    fn rewrite_bytes(&self, path: &str, bytes: &[u8]) {
        std::fs::write(self.fx.dir().join(path), bytes).unwrap();
    }

    /// `EXT-X-INDEPENDENT-SEGMENTS` dans la playlist maître.
    fn independent(&self) {
        self.rewrite(self.fx.master(), |t| {
            t.replacen("#EXTM3U\n", "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n", 1)
        });
    }
}

fn default_opts() -> ControlOptions {
    ControlOptions {
        reconstruct_live: true,
        only: None,
        first: None,
        align_tolerance_ms: 0.0,
    }
}

fn messages(events: &[ControlEvent]) -> Vec<Message> {
    events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn param<'m>(m: &'m Message, name: &str) -> Option<&'m Param> {
    m.params.iter().find(|(k, _)| *k == name).map(|(_, v)| v)
}

fn uint(m: &Message, name: &str) -> Option<u64> {
    match param(m, name) {
        Some(Param::UInt(n)) => Some(*n),
        _ => None,
    }
}

fn with_id<'m>(msgs: &'m [Message], id: &str) -> Vec<&'m Message> {
    msgs.iter().filter(|m| m.id == id).collect()
}

/// (variante, segment) de chaque message `id`.
fn places(msgs: &[Message], id: &str) -> Vec<(u64, u64)> {
    let mut v: Vec<(u64, u64)> = with_id(msgs, id)
        .iter()
        .map(|m| {
            (
                uint(m, "variant").unwrap_or(u64::MAX),
                uint(m, "segment").unwrap_or(u64::MAX),
            )
        })
        .collect();
    v.sort_unstable();
    v
}

fn ids(msgs: &[Message]) -> Vec<&'static str> {
    msgs.iter().map(|m| m.id).collect()
}

// ------------------------------------------------------------------ manifeste cohérent

#[ma_trace::covers(
    "HLS.CHECK.04",
    "HLS.CHECK.05",
    "HLS.CHECK.06",
    "HLS.CHECK.07",
    "HLS.CHECK.08",
    "HLS.CHECK.09",
    "HLS.CHECK.10",
    "HLS.CHECK.11"
)]
#[test]
fn clean_manifest_no_message() {
    let e = env_spec(&clean_spec(2));
    let events = e.run(&default_opts());
    let msgs = messages(&events);
    assert!(msgs.is_empty(), "{:?}", ids(&msgs));
    // Toutes les têtes vidéo lues : un alignement par segment et par variante.
    let aligned = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ControlEvent::Alignment {
                    first_pts: Some(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(aligned, 6);
}

// ------------------------------------------------------------------ durées, nombres

#[ma_trace::covers("HLS.CHECK.04")]
#[test]
fn duration_mismatch() {
    let e = env_spec(&clean_spec(2));
    // Variante 1 : 3 × 4 s (12 s) contre 3 × 2 s (6 s) ; écart 6 s > durée cible 4 s.
    e.rewrite(&e.fx.media(1), |t| {
        t.replace("#EXTINF:2.000,", "#EXTINF:4.000,")
            .replace("TARGETDURATION:2", "TARGETDURATION:4")
    });
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-duration-mismatch");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(found[0].severity, Severity::Warning);
    assert_eq!(uint(found[0], "variant"), Some(1));
    // Durées différentes : le nombre de segments n'est pas comparé.
    assert!(with_id(&msgs, "hls-segment-count-mismatch").is_empty());

    // Écart d'au plus une durée cible : rien.
    let e = env_spec(&clean_spec(2));
    e.rewrite(&e.fx.media(1), |t| {
        t.replace("#EXTINF:2.000,", "#EXTINF:2.500,")
            .replace("TARGETDURATION:2", "TARGETDURATION:3")
    });
    let msgs = messages(&e.run(&default_opts()));
    assert!(
        with_id(&msgs, "hls-duration-mismatch").is_empty(),
        "{:?}",
        ids(&msgs)
    );
}

#[ma_trace::covers("HLS.CHECK.05")]
#[test]
fn segment_count_mismatch() {
    let e = env_spec(&clean_spec(2));
    // Variante 1 : 4 segments de 1,5 s (6 s), comme les 3 de 2 s de la base.
    e.rewrite(&e.fx.media(1), |t| {
        t.replace("#EXTINF:2.000,", "#EXTINF:1.500,")
            .replace("seg2.ts\n", "seg2.ts\n#EXTINF:1.500,\nseg2.ts\n")
    });
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-segment-count-mismatch");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(found[0].severity, Severity::Warning);
    assert_eq!(uint(found[0], "variant"), Some(1));
    assert_eq!(uint(found[0], "count"), Some(4));
    assert!(with_id(&msgs, "hls-duration-mismatch").is_empty());
}

// ------------------------------------------------------------------ joignabilité

#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn segment_unreachable() {
    let mut spec = clean_spec(2);
    spec.removed.push((1, 1));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(
        places(&msgs, "hls-segment-unreachable"),
        vec![(1, 1)],
        "{:?}",
        ids(&msgs)
    );
    let m = with_id(&msgs, "hls-segment-unreachable")[0];
    assert_eq!(m.severity, Severity::Error);
    assert_eq!(param(m, "error"), Some(&Param::Text("status".into())));
    assert_eq!(uint(m, "status"), Some(404));
    match param(m, "uri") {
        Some(Param::Text(u)) => assert!(u.ends_with("/v1/seg1.ts"), "{u}"),
        other => panic!("{other:?}"),
    }
    // Pas de faux message d'alignement pour le segment absent.
    assert!(with_id(&msgs, "hls-segment-misaligned").is_empty());
}

#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn head_refused_falls_back_to_range_get() {
    let e = env_spec(&clean_spec(1));
    e.server.fault("/v0/seg1.ts", Fault::NoHead);
    let msgs = messages(&e.run(&default_opts()));
    assert!(msgs.is_empty(), "{:?}", ids(&msgs));
    let log = e.server.requests();
    assert!(
        log.iter().any(|(m, p, r)| m == "GET"
            && p == "/v0/seg1.ts"
            && r.as_deref().is_some_and(|r| r.starts_with("bytes=0-"))),
        "{log:?}"
    );
}

#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn concurrency_capped() {
    let mut spec = clean_spec(3);
    spec.segments = 6;
    let e = env_spec(&spec);
    for v in 0..3 {
        for k in 0..6 {
            e.server.fault(
                &format!("/{}", e.fx.segment(v, k)),
                Fault::Latency(Duration::from_millis(40)),
            );
        }
    }
    let _ = e.run(&default_opts());
    let max = e.server.max_in_flight();
    assert!(max <= ma_open::ott::NET_CONNECTIONS, "{max}");
    assert!(max > 1, "sondages en parallèle : {max}");
}

// ------------------------------------------------------------------ alignement

#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn segment_misaligned() {
    let mut spec = clean_spec(2);
    // 40 ms (3 600 ticks) sur le segment 1 de la variante 1.
    spec.pts_shift.push(((1, 1), 3600));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(
        places(&msgs, "hls-segment-misaligned"),
        vec![(1, 1)],
        "{:?}",
        ids(&msgs)
    );
    let m = with_id(&msgs, "hls-segment-misaligned")[0];
    assert_eq!(m.severity, Severity::Warning);
    assert_eq!(m.sub_family, "Manifest");
    // Tolérance d'office : demi-durée d'image mesurée (50 i/s : 10 ms).
    assert_eq!(param(m, "tolerance_ms"), Some(&Param::Text("10.0".into())));
    assert_eq!(param(m, "offset_ms"), Some(&Param::Text("40.0".into())));
    assert_eq!(uint(m, "base"), Some(0));

    // Tolérance réglée à 50 ms : rien.
    let opts = ControlOptions {
        align_tolerance_ms: 50.0,
        ..default_opts()
    };
    let msgs = messages(&e.run(&opts));
    assert!(with_id(&msgs, "hls-segment-misaligned").is_empty());

    // EXT-X-INDEPENDENT-SEGMENTS : erreur.
    e.independent();
    let msgs = messages(&e.run(&default_opts()));
    let m = with_id(&msgs, "hls-segment-misaligned");
    assert_eq!(m.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(m[0].severity, Severity::Error);
}

#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn misaligned_label_speaks_of_segment_alignment() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let line = |lang: &str| {
        std::fs::read_to_string(root.join(lang).join("engine.ftl"))
            .unwrap()
            .lines()
            .find(|l| l.starts_with("hls-segment-misaligned ="))
            .unwrap()
            .to_string()
    };
    assert!(
        line("fr").contains("alignement des segments"),
        "{}",
        line("fr")
    );
    assert!(
        line("en").to_lowercase().contains("segment alignment"),
        "{}",
        line("en")
    );
}

#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn alignment_table_rows() {
    let mut t = AlignmentTable::new(vec![0, 1], 0);
    for seq in 0..3u64 {
        let pts = 900_000 + seq as i64 * 180_000;
        t.record(seq, 0, Some(pts), Some(1800));
        let shift = if seq == 1 { 3600 } else { 0 };
        t.record(seq, 1, Some(pts + shift), Some(1800));
    }
    assert_eq!(t.len(), 3);
    let rows = t.rows(0, 10, 0.0);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].seq, 1);
    assert!(!rows[1].reconstructed);
    assert_eq!(rows[1].starts_s[0], Some(12.0));
    assert_eq!(rows[1].offsets_ms, vec![Some(0.0), Some(40.0)]);
    assert_eq!(rows[1].out_of_tolerance, vec![false, true]);
    assert_eq!(rows[0].out_of_tolerance, vec![false, false]);
    let rows = t.rows(1, 1, 50.0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].seq, 1);
    assert_eq!(rows[0].out_of_tolerance, vec![false, false]);
    // Inconnue : demi-durée d'image absente, 20 ms.
    let mut t = AlignmentTable::new(vec![0, 1], 0);
    t.record(5, 0, Some(0), None);
    t.record(5, 1, Some(2700), None);
    assert_eq!(t.rows(0, 1, 0.0)[0].out_of_tolerance, vec![false, true]);
    t.record(6, 1, Some(0), None);
    assert_eq!(t.rows(1, 1, 0.0)[0].offsets_ms, vec![None, None]);

    // Tenue depuis les événements du contrôle.
    let mut spec = clean_spec(2);
    spec.pts_shift.push(((1, 1), 3600));
    let e = env_spec(&spec);
    let m = e.manifest();
    let mut table = AlignmentTable::from_manifest(&m).unwrap();
    assert_eq!((table.variants.clone(), table.base), (vec![0, 1], 0));
    ManifestControl::run(
        &m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| {
            if let ControlEvent::Alignment {
                seq,
                variant,
                first_pts,
                frame_duration,
            } = ev
            {
                table.record(seq, variant, first_pts, frame_duration);
            }
        },
    );
    let rows = table.rows(0, 10, 0.0);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].offsets_ms[1], Some(40.0));
    assert_eq!(rows[1].out_of_tolerance, vec![false, true]);
}

// ------------------------------------------------------------------ point d'accès

#[ma_trace::covers("HLS.CHECK.08")]
#[test]
fn segment_not_rap() {
    let e = env_spec(&clean_spec(1));
    e.independent();
    let msgs = messages(&e.run(&default_opts()));
    // Le segment 1 de `ts_ref` commence au milieu d'un GOP ; 0 et 2 sur une image IRAP.
    assert_eq!(
        places(&msgs, "hls-segment-not-rap"),
        vec![(0, 1)],
        "{:?}",
        ids(&msgs)
    );
    assert_eq!(
        with_id(&msgs, "hls-segment-not-rap")[0].severity,
        Severity::Error
    );
}

/// Un point de reprise HEVC approché n'est pas un point d'accès : aucun décodage n'en part.
#[ma_trace::covers("HLS.CHECK.08")]
#[test]
fn segment_starting_at_an_approximate_recovery_point() {
    let e = env_spec(&clean_spec(1));
    e.independent();
    let approx = segment_from_picture("hevc_recovery", 25);
    e.rewrite_bytes(&e.fx.segment(0, 2), &approx);
    // Le segment 1 de `ts_ref` commence au milieu d'un GOP.
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(
        places(&msgs, "hls-segment-not-rap"),
        vec![(0, 1), (0, 2)],
        "{:?}",
        ids(&msgs)
    );
}

// ------------------------------------------------------------------ déclaré contre mesuré

#[ma_trace::covers("HLS.CHECK.09")]
#[test]
fn codecs_mismatch() {
    let mut spec = clean_spec(2);
    spec.variants[0].codecs = Some("avc1.64001f,mp4a.40.2".into());
    spec.variants[1].codecs = Some("hvc1.2.4.L93.90".into());
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-codecs-mismatch");
    assert_eq!(found.len(), 2, "{:?}", ids(&msgs));
    assert!(found.iter().all(|m| m.severity == Severity::Warning));
    let mut variants: Vec<u64> = found.iter().filter_map(|m| uint(m, "variant")).collect();
    variants.sort_unstable();
    assert_eq!(variants, vec![0, 1]);
    let v1 = found
        .iter()
        .find(|m| uint(m, "variant") == Some(1))
        .unwrap();
    assert_eq!(uint(v1, "level"), Some(120));
    assert_eq!(uint(v1, "profile"), Some(2));
    assert_eq!(param(v1, "codec"), Some(&Param::Text("hvc1".into())));
}

#[ma_trace::covers("HLS.CHECK.10")]
#[test]
fn resolution_mismatch() {
    let mut spec = clean_spec(2);
    spec.variants[1].resolution = Some((1920, 1080));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-resolution-mismatch");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(found[0], "variant"), Some(1));
    assert_eq!(
        param(found[0], "measured"),
        Some(&Param::Text("1280x720".into()))
    );
    assert_eq!(
        param(found[0], "declared"),
        Some(&Param::Text("1920x1080".into()))
    );
}

#[ma_trace::covers("HLS.CHECK.11")]
#[test]
fn bandwidth_checks() {
    let mut spec = clean_spec(2);
    spec.variants[0].bandwidth = 100_000;
    let e = env_spec(&spec);
    let sizes: Vec<u64> = e.fx.segment_sizes(1).to_vec();
    let avg = sizes.iter().sum::<u64>() * 8 / (2 * sizes.len() as u64);
    // AVERAGE-BANDWIDTH de la variante 1 : le double du débit moyen mesuré.
    e.rewrite(e.fx.master(), |t| {
        t.replace(
            "BANDWIDTH=50000000,RESOLUTION=1280x720,CODECS=\"hvc1.2.4.L120.90\"\nv1/",
            &format!(
                "BANDWIDTH=50000000,AVERAGE-BANDWIDTH={},RESOLUTION=1280x720,CODECS=\"hvc1.2.4.L120.90\"\nv1/",
                avg * 2
            ),
        )
    });
    let m = e.manifest();
    assert_eq!(m.variants[1].average_bandwidth, Some(avg * 2));
    let msgs = messages(&e.run(&default_opts()));
    let peak = with_id(&msgs, "hls-bandwidth-exceeded");
    assert_eq!(peak.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(peak[0], "variant"), Some(0));
    assert_eq!(uint(peak[0], "declared"), Some(100_000));
    let max = sizes.iter().max().unwrap() * 8 / 2;
    assert_eq!(uint(peak[0], "measured"), Some(max));
    let off = with_id(&msgs, "hls-average-bandwidth-off");
    assert_eq!(off.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(off[0], "variant"), Some(1));
    assert_eq!(uint(off[0], "measured"), Some(avg));
}

// ------------------------------------------------------------------ sonde de tête

#[ma_trace::covers("HLS.CHECK.07", "HLS.CHECK.08", "HLS.CHECK.09", "HLS.CHECK.10")]
#[test]
fn probe_head_reads_first_pts_and_rap() {
    let data = std::fs::read(ma_testkit::corpus_file("ts_ref")).unwrap();
    let head = &data[..HEAD_PROBE_BYTES as usize];
    let p = probe_head(head).unwrap();
    assert!(p.first_pts.is_some());
    assert_eq!(p.first_is_rap, Some(true));
    assert_eq!(p.codec, Some(Codec::Hevc));
    assert_eq!(p.profile_level, Some((2, 120)));
    assert_eq!(p.resolution, Some((1280, 720)));
    assert_eq!(p.frame_duration, Some(1800));
    assert_eq!(probe_head(&data[..1000]), Err(NeedMore));
    // Tête hostile : jamais de panique.
    let mut junk = data[..64 << 10].to_vec();
    for (i, b) in junk.iter_mut().enumerate().skip(400) {
        *b = b.wrapping_mul(31).wrapping_add(i as u8);
    }
    let _ = probe_head(&junk);
    let _ = probe_head(&[0x47; 188 * 8]);
}

// ------------------------------------------------------------------ tâche de fond

#[ma_trace::covers("HLS.CHECK.15", "NET.CANCEL.01")]
#[test]
fn control_cancel_under_500ms() {
    let e = env_spec(&clean_spec(2));
    for v in 0..2 {
        for k in 0..3 {
            e.server
                .fault(&format!("/{}", e.fx.segment(v, k)), Fault::Stall);
        }
    }
    let m = e.manifest();
    // Jeton propre au contrôle (celui du résolveur n'est pas levé).
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = Arc::clone(&cancel);
    let raiser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c2.store(true, Ordering::SeqCst);
        Instant::now()
    });
    let mut progress = Vec::new();
    ManifestControl::run(&m, &default_opts(), &e.resolver, &cancel, &mut |ev| {
        if let ControlEvent::Progress(p) = ev {
            progress.push(p);
        }
    });
    let done = Instant::now();
    let raised = raiser.join().unwrap();
    let late = done.saturating_duration_since(raised);
    assert!(late < Duration::from_millis(500), "{late:?}");
    assert!(progress.last().is_none_or(|&p| p < 1.0), "{progress:?}");
}

#[ma_trace::covers("HLS.CHECK.15")]
#[test]
fn control_reports_progress_monotonic() {
    let mut spec = clean_spec(2);
    spec.removed.push((0, 2));
    let e = env_spec(&spec);
    let events = e.run(&default_opts());
    let p: Vec<f32> = events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Progress(p) => Some(*p),
            _ => None,
        })
        .collect();
    assert!(p.len() >= 3, "{p:?}");
    assert_eq!(p.first(), Some(&0.0));
    assert_eq!(p.last(), Some(&1.0));
    assert!(p.windows(2).all(|w| w[0] <= w[1]), "{p:?}");
    assert!(p.iter().all(|x| (0.0..=1.0).contains(x)));
    // La fin de la progression suit le dernier message.
    let last_msg = events
        .iter()
        .rposition(|e| matches!(e, ControlEvent::Message(_)))
        .unwrap();
    let last_progress = events
        .iter()
        .rposition(|e| matches!(e, ControlEvent::Progress(_)))
        .unwrap();
    assert!(last_progress > last_msg);
}

#[ma_trace::covers("HLS.CHECK.15")]
#[test]
fn control_partial_results_streamed() {
    let mut spec = clean_spec(2);
    spec.removed.push((0, 1));
    let e = env_spec(&spec);
    for k in 0..3 {
        e.server.fault(
            &format!("/{}", e.fx.segment(1, k)),
            Fault::Latency(Duration::from_millis(200)),
        );
    }
    let m = e.manifest();
    let mut first_msg: Option<(Instant, Message)> = None;
    ManifestControl::run(
        &m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| {
            if let ControlEvent::Message(msg) = ev
                && first_msg.is_none()
            {
                first_msg = Some((Instant::now(), msg));
            }
        },
    );
    let end = Instant::now();
    let (at, msg) = first_msg.unwrap();
    assert_eq!(msg.id, "hls-segment-unreachable");
    assert_eq!(uint(&msg, "variant"), Some(0));
    assert!(
        end.duration_since(at) >= Duration::from_millis(200),
        "{:?}",
        end.duration_since(at)
    );
}

// ------------------------------------------------------------------ reconstitution

#[ma_trace::covers("HLS.RECON.04", "HLS.RECON.07", "HLS.CHECK.15")]
#[test]
fn live_reconstruction_first() {
    let mut spec = clean_spec(1);
    spec.segments = 10;
    spec.window = Some((4, 6));
    spec.live = true;
    // Absence isolée dans les segments reconstitués : ligne absente, injoignable au sondage.
    spec.removed.push((0, 8));
    let e = env_spec(&spec);
    let events = e.run(&default_opts());
    let first = events
        .iter()
        .find(|e| !matches!(e, ControlEvent::Progress(_)))
        .unwrap();
    let ControlEvent::Reconstructed { variant, result } = first else {
        panic!("{first:?}");
    };
    assert_eq!(*variant, 0);
    assert_eq!((result.before.len(), result.after.len()), (4, 3));
    let msgs = messages(&events);
    let lost = with_id(&msgs, "hls-segment-unreachable");
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    // Plan : 4 reconstitués, 3 listés, 3 reconstitués ; seg8 au rang 8.
    assert_eq!(uint(lost[0], "segment"), Some(8));
    // Hors de la playlist : pas un défaut du manifeste (T-m2).
    assert_eq!(lost[0].severity, Severity::Info);
    assert_eq!(
        param(lost[0], "reconstructed"),
        Some(&Param::Text("true".into()))
    );
    // Les reconstitués sont sondés : tête de seg0 lue.
    let aligned: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Alignment {
                seq,
                first_pts: Some(_),
                ..
            } => Some(*seq),
            _ => None,
        })
        .collect();
    assert!(aligned.contains(&0) && aligned.contains(&9), "{aligned:?}");

    // Réglage désactivé : pas de reconstitution, seuls les listés sont sondés.
    let opts = ControlOptions {
        reconstruct_live: false,
        ..default_opts()
    };
    let events = e.run(&opts);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ControlEvent::Reconstructed { .. }))
    );
    assert!(
        messages(&events).is_empty(),
        "{:?}",
        ids(&messages(&events))
    );

    // VOD à la demande (`only`).
    let e = env_spec(&{
        let mut s = clean_spec(1);
        s.segments = 6;
        s.window = Some((2, 3));
        s
    });
    let opts = ControlOptions {
        only: Some(0),
        ..default_opts()
    };
    let events = e.run(&opts);
    assert!(events.iter().any(|e| matches!(
        e,
        ControlEvent::Reconstructed { variant: 0, result } if result.len() == 4
    )));
}

// ------------------------------------------------------------------ plages, rendus, fichiers

#[ma_trace::covers("HLS.CHECK.06", "HLS.CHECK.07")]
#[test]
fn byterange_segments_probed_by_range() {
    let e = env_spec(&clean_spec(1));
    let mut all = Vec::new();
    let mut lines = String::from(
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n#EXT-X-PLAYLIST-TYPE:VOD\n",
    );
    for k in 0..3 {
        let seg = std::fs::read(e.fx.dir().join(e.fx.segment(0, k))).unwrap();
        lines.push_str(&format!(
            "#EXTINF:2.000,\n#EXT-X-BYTERANGE:{}@{}\nall.ts\n",
            seg.len(),
            all.len()
        ));
        all.extend_from_slice(&seg);
    }
    // Plage au-delà de la fin du fichier : injoignable.
    lines.push_str("#EXTINF:2.000,\n#EXT-X-BYTERANGE:1000@99999999\nall.ts\n#EXT-X-ENDLIST\n");
    std::fs::write(e.fx.dir().join("all.ts"), &all).unwrap();
    std::fs::write(e.fx.dir().join("br.m3u8"), lines).unwrap();
    let m = open_manifest(
        &Location::Url(e.server.url("br.m3u8")),
        &e.resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut events = Vec::new();
    ManifestControl::run(
        &m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| events.push(ev),
    );
    let msgs = messages(&events);
    assert_eq!(
        places(&msgs, "hls-segment-unreachable"),
        vec![(0, 3)],
        "{:?}",
        ids(&msgs)
    );
    let aligned = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ControlEvent::Alignment {
                    first_pts: Some(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(aligned, 3);
    // Aucun `HEAD` : la plage donne la taille.
    assert!(
        !e.server
            .requests()
            .iter()
            .any(|(m, p, _)| m == "HEAD" && p == "/all.ts")
    );
}

#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn rendition_segments_probed() {
    let mut spec = clean_spec(1);
    spec.audio_rendition = Some("fr".into());
    spec.removed.push((0, 1));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    let lost = with_id(&msgs, "hls-segment-unreachable");
    assert_eq!(lost.len(), 2, "{:?}", ids(&msgs));
    assert!(lost.iter().any(|m| uint(m, "variant") == Some(0)));
    assert!(lost.iter().any(|m| {
        uint(m, "variant").is_none()
            && param(m, "playlist") == Some(&Param::Text("rendition:0".into()))
    }));
    // `only` : ni rendu ni contrôle entre variantes.
    let opts = ControlOptions {
        only: Some(0),
        ..default_opts()
    };
    let msgs = messages(&e.run(&opts));
    assert_eq!(with_id(&msgs, "hls-segment-unreachable").len(), 1);
}

#[ma_trace::covers("HLS.CHECK.06", "HLS.CHECK.07")]
#[test]
fn local_manifest_probed_through_files() {
    let mut spec = clean_spec(2);
    spec.removed.push((1, 2));
    let fx = HlsFixture::build(&spec);
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_manifest(
        &Location::File(fx.dir().join(fx.master())),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut events = Vec::new();
    ManifestControl::run(
        &m,
        &default_opts(),
        &resolver,
        &AtomicBool::new(false),
        &mut |ev| events.push(ev),
    );
    let msgs = messages(&events);
    assert_eq!(
        places(&msgs, "hls-segment-unreachable"),
        vec![(1, 2)],
        "{:?}",
        ids(&msgs)
    );
    let aligned = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                ControlEvent::Alignment {
                    first_pts: Some(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(aligned, 5);
}

#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn remote_manifest_never_probes_files() {
    let e = env_spec(&clean_spec(1));
    // Segment désigné par un fichier dans un manifeste distant : refusé sans être ouvert.
    let local = e.fx.dir().join(e.fx.segment(0, 0));
    e.rewrite(&e.fx.media(0), |t| {
        t.replacen("seg0.ts", &format!("file://{}", local.display()), 1)
    });
    let msgs = messages(&e.run(&default_opts()));
    let lost = with_id(&msgs, "hls-segment-unreachable");
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(
        param(lost[0], "error"),
        Some(&Param::Text("refused".into()))
    );
}

/// Serveur qui ignore `Range`, segment `BYTERANGE` à la fin d'une ressource de 100 Mo : la tête
/// lue par `read_head` reste sous [`ma_net::MAX_UNRANGED_BYTES`] (refus `TooLarge`, tête
/// inconnue), au lieu d'accepter le corps entier jusqu'à `range.end`.
#[test]
fn read_head_whole_body_capped_far_byterange() {
    let fx = HlsFixture::build(&clean_spec(1));
    let big = fx.dir().join("big.ts");
    let len: u64 = 100 << 20;
    // Fichier creux : aucun bloc écrit sur le disque.
    std::fs::File::create(&big).unwrap().set_len(len).unwrap();
    let server = TestServer::start(fx.dir().to_path_buf());
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver = NetResolver::remote(
        client,
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    );
    let loc = Location::Url(server.url("big.ts"));
    for no_length in [false, true] {
        server.clear_faults("big.ts");
        server.fault("big.ts", Fault::NoRange);
        if no_length {
            server.fault("big.ts", Fault::NoLength);
        }
        let t0 = Instant::now();
        let err = resolver
            .read_head(&loc, len - HEAD_PROBE_BYTES..len)
            .map(|v| v.len())
            .expect_err("corps entier de 100 Mo accepté");
        assert!(
            format!("{err:?}").contains("TooLarge"),
            "no_length={no_length} : {err:?}"
        );
        assert!(t0.elapsed() < Duration::from_secs(10));
        // Une sonde de présence (1 octet) loin dans la ressource : même plafond.
        assert!(resolver.read_head(&loc, len - 1..len).is_err());
    }
}

/// Segments `BYTERANGE` à la fin d'une ressource de 100 Mo, serveur qui ignore `Range` : aucun
/// corps entier accepté au-delà du plafond, les segments restent présents (pas de faux
/// « injoignable ») et leur tête inconnue.
#[test]
fn far_byterange_without_range_support_head_unknown() {
    let e = env_spec(&clean_spec(1));
    let mut all = Vec::new();
    for k in 0..3 {
        all.extend_from_slice(&std::fs::read(e.fx.dir().join(e.fx.segment(0, k))).unwrap());
    }
    let pad: u64 = (100 << 20) - all.len() as u64;
    let mut lines = String::from(
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n#EXT-X-PLAYLIST-TYPE:VOD\n",
    );
    let mut at = pad;
    for k in 0..3 {
        let n = std::fs::metadata(e.fx.dir().join(e.fx.segment(0, k)))
            .unwrap()
            .len();
        lines.push_str(&format!(
            "#EXTINF:2.000,\n#EXT-X-BYTERANGE:{n}@{at}\nfar.ts\n"
        ));
        at += n;
    }
    lines.push_str("#EXT-X-ENDLIST\n");
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(e.fx.dir().join("far.ts")).unwrap();
        f.seek(SeekFrom::Start(pad)).unwrap();
        f.write_all(&all).unwrap();
    }
    std::fs::write(e.fx.dir().join("far.m3u8"), lines).unwrap();
    e.server.fault("far.ts", Fault::NoRange);
    let m = open_manifest(
        &Location::Url(e.server.url("far.m3u8")),
        &e.resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut events = Vec::new();
    ManifestControl::run(
        &m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| events.push(ev),
    );
    let msgs = messages(&events);
    assert!(
        with_id(&msgs, "hls-segment-unreachable").is_empty(),
        "{:?}",
        ids(&msgs)
    );
    assert!(!events.iter().any(|e| matches!(
        e,
        ControlEvent::Alignment {
            first_pts: Some(_),
            ..
        }
    )));
}

/// Maître d'une variante vidéo (3 segments de 100 000 octets, 2 s : 400 kb/s) et de son rendu
/// audio séparé (3 segments de 32 000 octets : 128 kb/s), `AVERAGE-BANDWIDTH` = `average`.
fn split_audio_env(average: u64, audio_reachable: bool) -> (Env, Arc<OttManifest>) {
    let e = env_spec(&clean_spec(1));
    let dir = e.fx.dir();
    let media = |name: &str, size: usize| {
        let mut s = String::from(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-PLAYLIST-TYPE:VOD\n",
        );
        for k in 0..3 {
            std::fs::write(dir.join(format!("{name}{k}.bin")), vec![0u8; size]).unwrap();
            s.push_str(&format!("#EXTINF:2.000,\n{name}{k}.bin\n"));
        }
        s.push_str("#EXT-X-ENDLIST\n");
        std::fs::write(dir.join(format!("{name}.m3u8")), s).unwrap();
    };
    media("vid", 100_000);
    media("aud", 32_000);
    let master = format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",URI=\"other.m3u8\"\n\
         #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"fr\",DEFAULT=YES,URI=\"aud.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=600000,AVERAGE-BANDWIDTH={average},AUDIO=\"a\"\nvid.m3u8\n"
    );
    std::fs::write(dir.join("split.m3u8"), master).unwrap();
    if !audio_reachable {
        for k in 0..3 {
            e.server.fault(&format!("aud{k}.bin"), Fault::NotFound);
        }
    }
    let m = open_manifest(
        &Location::Url(e.server.url("split.m3u8")),
        &e.resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    (e, m)
}

fn run_manifest(e: &Env, m: &Arc<OttManifest>) -> Vec<ControlEvent> {
    let mut events = Vec::new();
    ManifestControl::run(
        m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| events.push(ev),
    );
    events
}

/// `AVERAGE-BANDWIDTH` couvre le flux de variante entier (RFC 8216 §4.3.4.2) : le débit du
/// rendu audio `DEFAULT=YES` du groupe `AUDIO` s'ajoute à celui de la vidéo.
#[ma_trace::covers("HLS.CHECK.11")]
#[test]
fn average_bandwidth_counts_audio_rendition() {
    let (e, m) = split_audio_env(528_000, true);
    let msgs = messages(&run_manifest(&e, &m));
    assert!(
        with_id(&msgs, "hls-average-bandwidth-off").is_empty(),
        "{:?}",
        ids(&msgs)
    );
    assert!(with_id(&msgs, "hls-bandwidth-exceeded").is_empty());
    let (e, m) = split_audio_env(900_000, true);
    let msgs = messages(&run_manifest(&e, &m));
    let off = with_id(&msgs, "hls-average-bandwidth-off");
    assert_eq!(off.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(off[0], "measured"), Some(528_000));
}

/// Débit du rendu audio inconnu (segments injoignables) : `AVERAGE-BANDWIDTH` n'est pas
/// contrôlé (pas de faux avertissement), un message d'information le dit.
#[test]
fn average_bandwidth_skipped_when_audio_rate_unknown() {
    let (e, m) = split_audio_env(528_000, false);
    let msgs = messages(&run_manifest(&e, &m));
    assert!(
        with_id(&msgs, "hls-average-bandwidth-off").is_empty(),
        "{:?}",
        ids(&msgs)
    );
    let skipped = with_id(&msgs, "hls-average-bandwidth-unchecked");
    assert_eq!(skipped.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(skipped[0].severity, Severity::Info);
    assert_eq!(uint(skipped[0], "variant"), Some(0));
    assert_eq!(uint(skipped[0], "rendition"), Some(1));
}

/// Deux variantes sur la même playlist média (même vidéo sous deux groupes `AUDIO`) : sondée
/// une fois, contrôles propres à chaque variante, toutes deux dans la table d'alignement.
#[ma_trace::covers("HLS.CHECK.09", "HLS.CHECK.10", "HLS.CHECK.11")]
#[test]
fn variants_sharing_a_playlist_each_checked() {
    let e = env_spec(&clean_spec(1));
    e.rewrite(e.fx.master(), |t| {
        t + "#EXT-X-STREAM-INF:BANDWIDTH=1000,CODECS=\"avc1.640028\",RESOLUTION=320x240\nv0/index.m3u8\n"
    });
    let m = e.manifest();
    let events = run_manifest(&e, &m);
    let msgs = messages(&events);
    for id in [
        "hls-codecs-mismatch",
        "hls-resolution-mismatch",
        "hls-bandwidth-exceeded",
    ] {
        let found = with_id(&msgs, id);
        assert_eq!(found.len(), 1, "{id} : {:?}", ids(&msgs));
        assert_eq!(uint(found[0], "variant"), Some(1), "{id}");
    }
    // Un alignement par segment de la playlist, sous sa 1re variante.
    let aligned: Vec<u32> = events
        .iter()
        .filter_map(|e| match e {
            ControlEvent::Alignment { variant, .. } => Some(*variant),
            _ => None,
        })
        .collect();
    assert_eq!(aligned, vec![0, 0, 0]);
    // Une colonne par playlist distincte, la variante 1 la partage.
    let table = AlignmentTable::from_manifest(&m).unwrap();
    assert_eq!(table.variants, vec![0]);
    assert_eq!(table.shared, vec![vec![1]]);
    assert_eq!(table.column(1), Some(0));
    assert_eq!(table.column(2), None);
    // Sondée une fois.
    let heads = e
        .server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "HEAD" && p == "/v0/seg0.ts")
        .count();
    assert_eq!(heads, 1);
}

/// Maître hostile : 10 001 variantes sur une même playlist média, chacune dans son groupe
/// `AUDIO` dont le rendu partage une même playlist audio. Le lecteur garde 10 000 variantes
/// (`hls-too-many-entries`) ; le contrôle reste linéaire : un alignement par segment (pas par
/// variante), un contrôle déclaratif par variante, temps borné.
#[test]
fn many_variants_sharing_playlists_stay_linear() {
    const N: usize = 10_001;
    let mut spec = clean_spec(1);
    spec.audio_rendition = Some("fr".into());
    let e = env_spec(&spec);
    let mut master = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    for k in 0..N {
        master.push_str(&format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"g{k}\",NAME=\"a{k}\",DEFAULT=YES,URI=\"a/index.m3u8\"\n"
        ));
    }
    for k in 0..N {
        master.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH=50000000,CODECS=\"{TS_REF_CODECS}\",AUDIO=\"g{k}\"\nv0/index.m3u8\n"
        ));
    }
    std::fs::write(e.fx.dir().join(e.fx.master()), master).unwrap();
    let m = e.manifest();
    assert_eq!(m.variants.len(), ma_hls::MAX_VARIANTS_PER_PLAYLIST);
    assert!(
        m.finding_messages()
            .iter()
            .any(|f| f.id == "hls-too-many-entries")
    );
    let t0 = Instant::now();
    let events = run_manifest(&e, &m);
    let elapsed = t0.elapsed();
    let aligned = events
        .iter()
        .filter(|e| matches!(e, ControlEvent::Alignment { .. }))
        .count();
    assert_eq!(aligned, 3);
    assert!(events.len() < 1_000, "{} événements", events.len());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ControlEvent::Progress(p) if *p >= 1.0))
    );
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    let table = AlignmentTable::from_manifest(&m).unwrap();
    assert_eq!(table.variants.len(), 1);
    assert_eq!(table.column(9_999), Some(0));

    // Annulé en cours : rend la main en moins de 500 ms.
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let flag = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        stop.store(true, Ordering::SeqCst);
        Instant::now()
    });
    ManifestControl::run(&m, &default_opts(), &e.resolver, &cancel, &mut |_| {});
    let returned = Instant::now();
    let raised = flag.join().unwrap();
    assert!(
        returned.saturating_duration_since(raised) < Duration::from_millis(500),
        "{:?}",
        returned.saturating_duration_since(raised)
    );
}

// ------------------------------------------------------------------ relecture globale de M8 (zone 2)

/// `variants` variantes de `ts_ref`, toutes avec une clé de méthode `method`.
fn keyed_spec(variants: usize, method: &str) -> HlsSpec {
    let mut spec = clean_spec(variants);
    for v in &mut spec.variants {
        v.key = Some(HlsKeySpec {
            method: method.into(),
            keyformat: None,
        });
    }
    spec
}

/// Contenu tout en AES-128 : aucune tête lisible, mais durées et nombres de segments ne viennent
/// que des playlists (z2-I1).
#[ma_trace::covers("HLS.CHECK.04", "HLS.CHECK.05", "HLS.ENC.01")]
#[test]
fn encrypted_variants_keep_the_playlist_checks() {
    let e = env_spec(&keyed_spec(2, "AES-128"));
    e.rewrite(&e.fx.media(1), |t| {
        t.replace("#EXTINF:2.000,", "#EXTINF:4.000,")
            .replace("TARGETDURATION:2", "TARGETDURATION:4")
    });
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-duration-mismatch");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(found[0], "variant"), Some(1));

    // Base chiffrée, variantes 1 et 2 en clair : la 1re lisible sert de base aux têtes.
    let mut spec = clean_spec(3);
    spec.variants[0].key = keyed_spec(1, "AES-128").variants[0].key.clone();
    spec.pts_shift.push(((2, 1), 3600));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(places(&msgs, "hls-segment-misaligned"), vec![(2, 1)]);
    let m = with_id(&msgs, "hls-segment-misaligned")[0];
    assert_eq!(uint(m, "base"), Some(1));
}

/// `SAMPLE-AES-CTR` : conteneur en clair, comme à l'ouverture de la variante (z2-I1).
#[ma_trace::covers("HLS.CHECK.07", "HLS.ENC.01")]
#[test]
fn sample_aes_ctr_heads_are_read() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 2, 5);
    for v in &mut spec.variants {
        v.key = keyed_spec(1, "SAMPLE-AES-CTR").variants[0].key.clone();
    }
    // Bien plus qu'une demi-image, quel que soit le timescale.
    spec.tfdt_shift.push(((1, 3), 100_000));
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(
        places(&msgs, "hls-segment-misaligned"),
        vec![(1, 3)],
        "{:?}",
        ids(&msgs)
    );
}

/// Aucune tête de la base n'est lisible : la suivante la remplace, dans le contrôle et dans la
/// table d'alignement (z2-M5).
#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn unreadable_base_is_replaced_by_the_next_variant() {
    let mut spec = clean_spec(3);
    spec.removed = vec![(0, 0), (0, 1), (0, 2)];
    spec.pts_shift.push(((2, 1), 3600));
    let e = env_spec(&spec);
    let m = e.manifest();
    let mut table = AlignmentTable::from_manifest(&m).unwrap();
    let mut msgs = Vec::new();
    ManifestControl::run(
        &m,
        &default_opts(),
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| match ev {
            ControlEvent::Message(m) => msgs.push(m),
            ev => table.apply(ev),
        },
    );
    assert_eq!(
        places(&msgs, "hls-segment-misaligned"),
        vec![(2, 1)],
        "{:?}",
        ids(&msgs)
    );
    let found = with_id(&msgs, "hls-segment-misaligned")[0];
    assert_eq!(uint(found, "base"), Some(1));
    assert_eq!(table.base, 1);
    let rows = table.rows(0, 10, 0.0);
    assert_eq!(rows[1].offsets_ms, vec![None, Some(0.0), Some(40.0)]);
}

/// Init en 404, segments joignables : la variante ne se lit pas, le contrôle le dit une fois ;
/// de même pour une variante dont les têtes ne sont pas lues (z2-I3).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn init_unreachable() {
    for key in [None, Some("AES-128")] {
        let mut spec = HlsSpec::fmp4("hls_cmaf", 2, 5);
        for v in &mut spec.variants {
            v.key = key.and_then(|k| keyed_spec(1, k).variants[0].key.clone());
        }
        let e = env_spec(&spec);
        e.server.fault(&e.fx.init(1, 0), Fault::NotFound);
        let msgs = messages(&e.run(&default_opts()));
        let found = with_id(&msgs, "hls-init-unreachable");
        assert_eq!(found.len(), 1, "{key:?} : {:?}", ids(&msgs));
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(uint(found[0], "variant"), Some(1));
        assert_eq!(uint(found[0], "status"), Some(404));
        match param(found[0], "uri") {
            Some(Param::Text(u)) => assert!(u.ends_with("/v1/init0.mp4"), "{u}"),
            other => panic!("{other:?}"),
        }
        assert!(with_id(&msgs, "hls-segment-unreachable").is_empty());
    }
}

/// Init joignable qui n'est pas un MP4 (page HTML en 200) : dit, avec sa raison (T-m3).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn init_that_is_not_mp4() {
    let e = env_spec(&HlsSpec::fmp4("hls_cmaf", 2, 5));
    e.rewrite_bytes(&e.fx.init(1, 0), b"<html><body>Connexion</body></html>");
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-init-unreadable");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(found[0].severity, Severity::Error);
    assert_eq!(uint(found[0], "variant"), Some(1));
    assert!(with_id(&msgs, "hls-init-unreachable").is_empty());
}

/// Segment servi sans aucun octet (z2-M8).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn empty_segment() {
    let e = env_spec(&clean_spec(2));
    e.rewrite_bytes(&e.fx.segment(1, 1), b"");
    let msgs = messages(&e.run(&default_opts()));
    assert_eq!(
        places(&msgs, "hls-segment-empty"),
        vec![(1, 1)],
        "{:?}",
        ids(&msgs)
    );
    assert_eq!(
        with_id(&msgs, "hls-segment-empty")[0].severity,
        Severity::Error
    );
}

/// Variantes fMP4 aux `CODECS` et `RESOLUTION` de `hls_cmaf`.
fn cmaf_spec() -> HlsSpec {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 2, 5);
    let real = [("avc1.64001e", (640, 360)), ("avc1.64000c", (320, 180))];
    for (v, (codecs, size)) in spec.variants.iter_mut().zip(real) {
        v.codecs = Some(codecs.into());
        v.resolution = Some(size);
        v.bandwidth = 50_000_000;
    }
    spec
}

/// fMP4 : profil et niveau lus dans l'init (z2-I4).
#[ma_trace::covers("HLS.CHECK.09")]
#[test]
fn fmp4_codecs_mismatch() {
    let e = env_spec(&cmaf_spec());
    let msgs = messages(&e.run(&default_opts()));
    assert!(msgs.is_empty(), "{:?}", ids(&msgs));

    let mut spec = cmaf_spec();
    spec.variants[0].codecs = Some("avc1.42c01e".into());
    spec.variants[1].codecs = Some("hvc1.2.4.L120.90".into());
    let e = env_spec(&spec);
    let msgs = messages(&e.run(&default_opts()));
    let mut found = with_id(&msgs, "hls-codecs-mismatch");
    found.sort_by_key(|m| uint(m, "variant"));
    assert_eq!(found.len(), 2, "{:?}", ids(&msgs));
    assert_eq!(uint(found[0], "profile"), Some(0x64));
    assert_eq!(uint(found[0], "level"), Some(0x1e));
    assert_eq!(uint(found[1], "profile"), Some(0x64));
    assert_eq!(uint(found[1], "level"), Some(0x0c));
}

/// Playlist média de `n` segments `<name><k>.ts` absents du serveur.
fn missing_media(n: usize, name: &str) -> String {
    let mut t = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:2\n");
    for k in 0..n {
        t.push_str(&format!("#EXTINF:2,\n{name}{k}.ts\n"));
    }
    t + "#EXT-X-ENDLIST\n"
}

/// Serveur qui refuse tous les segments : messages bornés par variante, chaque variante garde
/// ses erreurs, et le reste est compté avec la gravité des messages écartés (T-I1).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn control_messages_are_bounded_per_variant() {
    const N: usize = 1_020;
    let e = env_spec(&clean_spec(1));
    let dir = e.fx.dir();
    let mut master = String::from("#EXTM3U\n");
    for v in 0..2 {
        std::fs::write(
            dir.join(format!("m{v}.m3u8")),
            missing_media(N, &format!("x{v}_")),
        )
        .unwrap();
        master.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH=1\nm{v}.m3u8\n"));
    }
    std::fs::write(dir.join(e.fx.master()), master).unwrap();
    let msgs = messages(&e.run(&default_opts()));
    for v in 0..2u64 {
        let lost = places(&msgs, "hls-segment-unreachable");
        let own = lost.iter().filter(|p| p.0 == v).count();
        assert_eq!(own, ma_hls::MAX_FINDINGS_PER_MESSAGE, "variante {v}");
        let over: Vec<_> = with_id(&msgs, "hls-findings-capped")
            .into_iter()
            .filter(|m| uint(m, "variant") == Some(v))
            .collect();
        assert_eq!(over.len(), 1, "variante {v}");
        assert_eq!(over[0].severity, Severity::Error);
        assert_eq!(uint(over[0], "omitted"), Some(20));
    }
}

/// Playlist média de texte `t`, au premier numéro de séquence `first`.
fn with_media_sequence(t: &str, first: u64) -> String {
    let mut out = String::new();
    for l in t
        .lines()
        .filter(|l| !l.starts_with("#EXT-X-MEDIA-SEQUENCE"))
    {
        out.push_str(l);
        out.push('\n');
        if l == "#EXTM3U" {
            out.push_str(&format!("#EXT-X-MEDIA-SEQUENCE:{first}\n"));
        }
    }
    out
}

/// Contrôle de `e` sans reconstitution, et table d'alignement tenue par ses événements.
fn run_with_table(e: &Env) -> (Vec<Message>, AlignmentTable) {
    let m = e.manifest();
    let mut table = AlignmentTable::from_manifest(&m).unwrap();
    let mut msgs = Vec::new();
    ManifestControl::run(
        &m,
        &ControlOptions {
            reconstruct_live: false,
            ..default_opts()
        },
        &e.resolver,
        &AtomicBool::new(false),
        &mut |ev| match ev {
            ControlEvent::Message(m) => msgs.push(m),
            ev => table.apply(ev),
        },
    );
    (msgs, table)
}

/// Dernier segment très court : seul, il ne fait pas un débit crête (RFC 8216 §4.1, z2-I5).
#[ma_trace::covers("HLS.CHECK.11")]
#[test]
fn short_last_segment_is_not_a_peak() {
    let short_tail = |t: String| {
        let at = t.rfind("#EXTINF:2.000,").unwrap();
        format!("{}#EXTINF:0.040,{}", &t[..at], &t[at + 14..])
    };
    let e = env_spec(&clean_spec(1));
    e.rewrite(&e.fx.media(0), short_tail);
    let sizes = e.fx.segment_sizes(0).to_vec();
    assert!(sizes[2] * 8 * 25 > 55_000_000, "{sizes:?}");
    let msgs = messages(&e.run(&default_opts()));
    assert!(msgs.is_empty(), "{:?}", ids(&msgs));

    // Débit crête : le plus grand des groupes contigus de 1 à 3 s.
    let mut spec = clean_spec(1);
    spec.variants[0].bandwidth = 100_000;
    let e = env_spec(&spec);
    e.rewrite(&e.fx.media(0), short_tail);
    let msgs = messages(&e.run(&default_opts()));
    let found = with_id(&msgs, "hls-bandwidth-exceeded");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    let groups = [
        (0, sizes[0] as f64 * 8.0 / 2.0),
        (1, sizes[1] as f64 * 8.0 / 2.0),
        (1, (sizes[1] + sizes[2]) as f64 * 8.0 / 2.04),
    ];
    let (number, rate) = groups
        .into_iter()
        .reduce(|a, b| if b.1 > a.1 { b } else { a })
        .unwrap();
    assert_eq!(uint(found[0], "number"), Some(number));
    let measured = uint(found[0], "measured").unwrap() as f64;
    assert!((measured - rate).abs() <= 1.0, "{measured} contre {rate}");
}

/// Segment déclaré absent par `EXT-X-GAP` : ni demandé, ni en erreur (z2-I6).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn declared_gap_is_not_probed() {
    let mut spec = clean_spec(2);
    spec.removed = vec![(1, 1)];
    let e = env_spec(&spec);
    e.rewrite(&e.fx.media(1), |t| {
        t.replace(
            "#EXTINF:2.000,\nseg1.ts",
            "#EXT-X-GAP\n#EXTINF:2.000,\nseg1.ts",
        )
    });
    let events = e.run(&default_opts());
    let msgs = messages(&events);
    assert!(msgs.is_empty(), "{:?}", ids(&msgs));
    assert!(matches!(
        events.last(),
        Some(ControlEvent::Progress(p)) if *p >= 1.0
    ));
    let gap = format!("/{}", e.fx.segment(1, 1));
    assert!(e.server.requests().iter().all(|(_, p, _)| *p != gap));
}

/// Section d'initialisation employée seulement par des segments `EXT-X-GAP` : ni demandée ni en
/// erreur (relecture du lot 2, I2).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn init_of_declared_gaps_is_not_probed() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    spec.tags = vec![(3, "#EXT-X-GAP".into()), (4, "#EXT-X-GAP".into())];
    let e = env_spec(&spec);
    e.server.fault(&e.fx.init(0, 1), Fault::NotFound);
    let msgs = messages(&e.run(&default_opts()));
    assert!(
        !msgs.iter().any(|m| m.severity == Severity::Error),
        "{:?}",
        ids(&msgs)
    );
    let init = format!("/{}", e.fx.init(0, 1));
    assert!(e.server.requests().iter().all(|(_, p, _)| *p != init));
}

/// Init à `HEAD` de longueur 0 : jugé sur sa lecture, vide ou non (relecture du lot 2, m1).
#[ma_trace::covers("HLS.CHECK.06")]
#[test]
fn init_head_length_zero_is_checked_by_a_read() {
    let e = env_spec(&HlsSpec::fmp4("hls_cmaf", 2, 5));
    e.server.fault(
        &e.fx.init(1, 0),
        Fault::OnHead(Box::new(Fault::Status(200))),
    );
    let (msgs, table) = run_with_table(&e);
    assert!(
        !msgs.iter().any(|m| m.id.starts_with("hls-init-")),
        "{:?}",
        ids(&msgs)
    );
    assert!(table.rows(0, 1, 0.0)[0].starts_s[1].is_some());

    e.rewrite_bytes(&e.fx.init(1, 0), b"");
    let (msgs, _) = run_with_table(&e);
    assert_eq!(with_id(&msgs, "hls-init-unreadable").len(), 1);
    assert!(with_id(&msgs, "hls-init-unreachable").is_empty());
}

/// Numéros de séquence décalés d'une variante à l'autre pour les mêmes instants : permis
/// (RFC 8216 §6.3.2). VOD : appariés par rang, sans message ; direct : décalage trouvé par les
/// instants, une seule information (z2-I7).
#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn shifted_media_sequence_is_not_a_misalignment() {
    for live in [false, true] {
        let mut spec = clean_spec(2);
        spec.live = live;
        spec.segments = 5;
        let e = env_spec(&spec);
        e.rewrite(&e.fx.media(1), |t| with_media_sequence(&t, 1));
        e.independent();
        let (msgs, table) = run_with_table(&e);
        assert_eq!(
            places(&msgs, "hls-segment-misaligned"),
            vec![],
            "direct {live}"
        );
        let shifted = with_id(&msgs, "hls-media-sequence-shifted");
        assert_eq!(shifted.len(), usize::from(live), "{:?}", ids(&msgs));
        if let Some(m) = shifted.first() {
            assert_eq!(m.severity, Severity::Info);
            assert_eq!(uint(m, "variant"), Some(1));
            assert_eq!(uint(m, "base"), Some(0));
            assert_eq!(param(m, "shift"), Some(&Param::Text("+1".into())));
        }
        let rows = table.rows(0, 10, 0.0);
        assert_eq!(
            rows.iter().map(|r| r.seq).collect::<Vec<_>>(),
            [0, 1, 2, 3, 4]
        );
        for r in rows {
            assert_eq!(r.offsets_ms, vec![Some(0.0), Some(0.0)], "direct {live}");
            assert!(!r.reconstructed);
        }
    }
}

/// VOD de même `EXT-X-MEDIA-SEQUENCE`, un segment de plus en tête d'une variante, permis (RFC 8216
/// §6.2.4) : pas de désalignement, et la table n'a aucune ligne au numéro négatif (relecture du
/// lot 2, I1 et m2).
#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn extra_first_segment_is_not_a_misalignment() {
    for short in [0usize, 1] {
        let mut spec = clean_spec(2);
        spec.segments = 5;
        let e = env_spec(&spec);
        e.rewrite(&e.fx.media(short), |t| {
            let cut = t.replacen("#EXTINF:2.000,\nseg0.ts\n", "", 1);
            assert_ne!(cut, t);
            cut
        });
        e.independent();
        let (msgs, table) = run_with_table(&e);
        assert_eq!(
            places(&msgs, "hls-segment-misaligned"),
            vec![],
            "variante courte {short}"
        );
        assert_eq!(with_id(&msgs, "hls-segment-count-mismatch").len(), 1);
        let rows = table.rows(0, 10, 0.0);
        // Base courte : le segment en plus de l'autre précède son numéro 0, sans ligne.
        let seqs: Vec<u64> = (0..if short == 0 { 4 } else { 5 }).collect();
        assert_eq!(rows.iter().map(|r| r.seq).collect::<Vec<_>>(), seqs);
        assert_eq!(table.len() as usize, seqs.len());
        assert_eq!(rows.last().unwrap().offsets_ms, [Some(0.0), Some(0.0)]);
    }
}

/// Décalage de numéros et un vrai défaut : le défaut reste dit, au bon numéro (z2-I7).
#[ma_trace::covers("HLS.CHECK.07")]
#[test]
fn misalignment_is_still_found_behind_a_shift() {
    let mut spec = clean_spec(2);
    spec.live = true;
    spec.segments = 5;
    spec.pts_shift.push(((1, 2), 3600));
    let e = env_spec(&spec);
    e.rewrite(&e.fx.media(1), |t| with_media_sequence(&t, 7));
    let (msgs, _) = run_with_table(&e);
    let found = with_id(&msgs, "hls-segment-misaligned");
    assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(uint(found[0], "number"), Some(9));
    assert_eq!(uint(found[0], "segment"), Some(2));
    assert_eq!(
        param(found[0], "offset_ms"),
        Some(&Param::Text("40.0".into()))
    );
}

/// En direct, le maître et la playlist sont lus une seule fois : ni la reconstitution ni le contrôle
/// de fond ne les relisent (le direct complet relève de M14).
#[ma_trace::covers("HLS.LIVE.01")]
#[test]
fn a_live_playlist_is_never_read_again() {
    let mut spec = clean_spec(2);
    spec.segments = 10;
    spec.window = Some((4, 6));
    spec.live = true;
    let e = env_spec(&spec);
    let events = e.run(&default_opts());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ControlEvent::Reconstructed { .. })),
        "le contrôle a reconstitué"
    );
    let log = e.server.requests();
    let master = e.fx.master().to_owned();
    for file in [master, e.fx.media(0), e.fx.media(1)] {
        // L'ouverture : un `HEAD` (taille) puis le `GET` du texte, et rien d'autre.
        let reads = log
            .iter()
            .filter(|r| r.0 == "GET" && r.1.ends_with(&file))
            .count();
        assert_eq!(reads, 1, "{file} : {log:?}");
    }
}

/// En direct, une playlist lue un peu plus tard a un segment de plus (z2-M1).
#[ma_trace::covers("HLS.CHECK.05")]
#[test]
fn live_segment_counts_are_not_compared() {
    let mut spec = clean_spec(2);
    spec.live = true;
    let e = env_spec(&spec);
    e.rewrite(&e.fx.media(1), |t| {
        t.replace("#EXTINF:2.000,\nseg2.ts\n", "")
    });
    let (msgs, _) = run_with_table(&e);
    assert!(
        with_id(&msgs, "hls-segment-count-mismatch").is_empty(),
        "{:?}",
        ids(&msgs)
    );
}
