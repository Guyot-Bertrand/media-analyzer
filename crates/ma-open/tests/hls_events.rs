//! Événements d'une variante HLS (SEG.EVENT.02, SEG.EVENT.03) contre le serveur de test local :
//! balises d'événements de la playlist relevées à l'ouverture (source : ligne du manifeste,
//! segment, instant ou « non placé »), cohérence avec les sections SCTE-35 des segments à la fin
//! de l'indexation. Aucune requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::assert_is_empty
)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{Param, Severity};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, OttManifest, VariantRef, open_manifest};
use ma_open::{FsResolver, Location, MediaFile, OpenError, Registry, Resolver, VariantInput};
use ma_store::{
    EventKind, EventRow, EventSource, MessageFilter, PageFrom, ReadLane, StoreOptions,
    StoredMessage, Workspace,
};
use ma_testkit::corpus_file;
use ma_testkit::hls::{HlsFixture, HlsKeySpec, HlsSpec};
use ma_testkit::http::{Fault, TestServer};

/// PID SCTE-35 de `ts_tracks` (une section `splice_null` par seconde).
const SCTE: u16 = 0x1F4;
const CUE_WITHOUT: &str = "hls-cue-without-scte35";
const NOT_DECLARED: &str = "hls-scte35-not-declared";

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: HlsFixture,
    ws: Arc<Workspace>,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    registry: Registry,
}

fn env(spec: &HlsSpec) -> Env {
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
        ws: Arc::new(Workspace::temporary().unwrap()),
        cancel,
        resolver,
        registry: Registry::mvp(),
    }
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

    /// Variante 0 ouverte, indexation terminée.
    fn variant(&self) -> Box<dyn MediaFile> {
        let v = self.open();
        wait_end(v.as_ref()).unwrap();
        v
    }

    /// Variante 0 ouverte, indexation lancée.
    fn open(&self) -> Box<dyn MediaFile> {
        let m = self.manifest();
        let input = VariantInput {
            resolver: Arc::clone(&self.resolver),
            cache: self.ws.create_seg_cache().unwrap(),
            cancel: Arc::clone(&self.cancel),
            workspace: Arc::clone(&self.ws),
            reconstructed: None,
            dash_indexes: None,
        };
        let store = self.ws.create_store(StoreOptions::default()).unwrap();
        self.registry
            .open_variant(&m, VariantRef::Variant(0), input, store)
            .unwrap()
    }

    /// Ligne (à partir de 1) de la playlist média de la variante 0 qui commence par `prefix`.
    fn line_of(&self, prefix: &str) -> u32 {
        let text = std::fs::read_to_string(self.fx.dir().join(self.fx.media(0))).unwrap();
        text.lines().position(|l| l.starts_with(prefix)).unwrap() as u32 + 1
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// Fin de l'indexation (au plus 60 s) ; un média sans index rend aussitôt.
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    if m.ts_index().is_none() {
        return Ok(());
    }
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "indexation sans fin"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn events(m: &dyn MediaFile) -> Vec<EventRow> {
    m.store().flush().unwrap();
    m.store().events(ReadLane::Query, 0, 10_000, None).unwrap()
}

/// Événements de manifeste seuls (`ts_ref` porte aussi des sections SCTE-35).
fn manifest_events(m: &dyn MediaFile) -> Vec<EventRow> {
    events(m)
        .into_iter()
        .filter(|e| matches!(e.source, EventSource::ManifestLine { .. }))
        .collect()
}

fn messages(m: &dyn MediaFile, id: &str) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
        .into_iter()
        .filter(|s| s.id == id)
        .collect()
}

fn number(m: &StoredMessage) -> u64 {
    match m.params.iter().find(|(n, _)| n == "number").map(|(_, v)| v) {
        Some(Param::UInt(n)) => *n,
        other => panic!("{other:?}"),
    }
}

fn manifest_event(all: &[EventRow], line: u32) -> &EventRow {
    all.iter()
        .find(|e| e.source == EventSource::ManifestLine { line })
        .unwrap_or_else(|| panic!("ligne {line} : {all:?}"))
}

#[ma_trace::covers("SEG.EVENT.02")]
#[test]
fn manifest_events_placed() {
    // Avec `EXT-X-PROGRAM-DATE-TIME` sur le 1er segment (segments de 2 s).
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.tags = vec![
        (0, "#EXT-X-PROGRAM-DATE-TIME:2026-12-22T10:00:00.000Z".into()),
        (
            1,
            "#EXT-X-DATERANGE:ID=\"ad1\",CLASS=\"com.example.ad\",START-DATE=\"2026-12-22T10:00:03.500Z\",DURATION=10.0,SCTE35-OUT=0xFC301100"
                .into(),
        ),
        (2, "#EXT-X-CUE-OUT:DURATION=30".into()),
        // Après le dernier segment : gardé, non placé.
        (
            3,
            "#EXT-X-DATERANGE:ID=\"late\",START-DATE=\"2026-12-22T10:00:09.000Z\"".into(),
        ),
    ];
    let e = env(&spec);
    let v = e.variant();
    let all = manifest_events(v.as_ref());
    // Trois balises d'événements (la date n'en est pas une).
    assert_eq!(all.len(), 3, "{all:?}");
    let ad = manifest_event(&all, e.line_of("#EXT-X-DATERANGE:ID=\"ad1\""));
    assert_eq!(ad.kind, EventKind::HlsDateRange);
    assert_eq!(ad.segment, Some(1));
    // START-DATE − date du segment 1 (10:00:02) + début du segment 1 (2 s).
    assert_eq!(ad.time_s, Some(3.5));
    assert_eq!(ad.duration_s, Some(10.0));
    assert_eq!(ad.id.as_deref(), Some("ad1"));
    assert_eq!(ad.scheme.as_deref(), Some("com.example.ad"));
    assert_eq!(ad.value.as_deref(), Some("SCTE35-OUT"));
    assert_eq!(ad.payload, [0xFC, 0x30, 0x11, 0x00]);
    assert!(ad.placed);
    let cue = manifest_event(&all, e.line_of("#EXT-X-CUE-OUT"));
    assert_eq!(cue.kind, EventKind::HlsCue);
    assert_eq!(cue.segment, Some(2));
    assert_eq!(cue.time_s, Some(4.0));
    assert_eq!(cue.duration_s, Some(30.0));
    assert_eq!(cue.value.as_deref(), Some("CUE-OUT"));
    assert!(cue.placed);
    let late = manifest_event(&all, e.line_of("#EXT-X-DATERANGE:ID=\"late\""));
    // Après la fin de la playlist (6 s) : instant gardé, sans segment.
    assert_eq!(late.segment, None);
    assert_eq!(late.time_s, Some(9.0));
    assert!(!late.placed);
    // Sur la ligne du segment : filtre du segment 1 (plage d'octets vide : manifeste seul).
    let f = ma_store::EventFilter {
        segment: 1,
        bytes: 0..0,
    };
    let seg1 = v.store().events(ReadLane::Query, 0, 100, Some(f)).unwrap();
    assert_eq!(seg1, std::slice::from_ref(ad));

    // Sans `EXT-X-PROGRAM-DATE-TIME` : début déclaré de son segment.
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.tags = vec![(
        1,
        "#EXT-X-DATERANGE:ID=\"ad2\",START-DATE=\"2026-12-22T10:00:03.500Z\"".into(),
    )];
    let e = env(&spec);
    let v = e.variant();
    let all = manifest_events(v.as_ref());
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].segment, Some(1));
    assert_eq!(all[0].time_s, Some(2.0));
    assert!(all[0].placed);
}

/// Une `EXT-X-DATERANGE` va sur le segment où tombe son `START-DATE`, pas sur celui qui suit
/// sa balise : balises toutes en tête (VOD, insertion publicitaire), balise après le dernier
/// segment (date prolongée), et instant avant le début de la playlist.
#[ma_trace::covers("SEG.EVENT.02")]
#[test]
fn daterange_lands_on_the_segment_of_its_date() {
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.tags = vec![
        (
            0,
            "#EXT-X-PROGRAM-DATE-TIME:2026-12-22T10:00:00.000Z".into(),
        ),
        (
            0,
            "#EXT-X-DATERANGE:ID=\"top\",START-DATE=\"2026-12-22T10:00:05.000Z\"".into(),
        ),
        (
            0,
            "#EXT-X-DATERANGE:ID=\"before\",START-DATE=\"2026-12-22T09:59:00.000Z\"".into(),
        ),
        (
            3,
            "#EXT-X-DATERANGE:ID=\"tail\",START-DATE=\"2026-12-22T10:00:02.500Z\"".into(),
        ),
    ];
    let e = env(&spec);
    let v = e.variant();
    let all = manifest_events(v.as_ref());
    let top = manifest_event(&all, e.line_of("#EXT-X-DATERANGE:ID=\"top\""));
    assert_eq!(
        (top.segment, top.time_s, top.placed),
        (Some(2), Some(5.0), true)
    );
    let tail = manifest_event(&all, e.line_of("#EXT-X-DATERANGE:ID=\"tail\""));
    assert_eq!(
        (tail.segment, tail.time_s, tail.placed),
        (Some(1), Some(2.5), true)
    );
    let before = manifest_event(&all, e.line_of("#EXT-X-DATERANGE:ID=\"before\""));
    assert_eq!(
        (before.segment, before.time_s, before.placed),
        (None, Some(-60.0), false)
    );
    // Filtre du segment 2 : la balise de tête y figure.
    let f = ma_store::EventFilter {
        segment: 2,
        bytes: 0..0,
    };
    let seg2 = v.store().events(ReadLane::Query, 0, 100, Some(f)).unwrap();
    assert_eq!(seg2, std::slice::from_ref(top));
}

/// Sections SCTE-35 de `ts_tracks` : segment (rang) de chaque section quand le fichier est
/// découpé en `segments` segments, et la position de la 1re section de chacun.
fn sections_by_segment(segments: usize) -> Vec<(u32, u64)> {
    let fx = HlsFixture::build(&HlsSpec::new("ts_tracks", 1, segments));
    let ends: Vec<u64> = fx
        .segment_sizes(0)
        .iter()
        .scan(0, |acc, s| {
            *acc += s;
            Some(*acc)
        })
        .collect();
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let mut out: Vec<(u32, u64)> = Vec::new();
    for (i, p) in data.chunks(188).enumerate() {
        let pid = u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
        if pid != SCTE || p[1] & 0x40 == 0 {
            continue;
        }
        let at = i as u64 * 188;
        let k = ends.partition_point(|&e| e <= at) as u32;
        if out.last().is_none_or(|l| l.0 != k) {
            out.push((k, at));
        }
    }
    out
}

const SEGMENTS: usize = 8;

#[ma_trace::covers("SEG.EVENT.03")]
#[test]
fn scte35_not_declared_info() {
    let want = sections_by_segment(SEGMENTS);
    assert!(want.len() >= 3, "{want:?}");
    let e = env(&HlsSpec::new("ts_tracks", 1, SEGMENTS));
    let v = e.variant();
    // Sections relevées comme événements d'octets.
    let scte: Vec<_> = events(v.as_ref())
        .into_iter()
        .filter(|e| e.kind == EventKind::Scte35Section)
        .collect();
    assert!(scte.len() >= want.len(), "{scte:?}");
    let got = messages(v.as_ref(), NOT_DECLARED);
    assert_eq!(
        got.iter()
            .map(|m| (number(m) as u32, m.offset.unwrap()))
            .collect::<Vec<_>>(),
        want
    );
    assert!(
        got.iter()
            .all(|m| m.severity == Severity::Info && m.pid == Some(SCTE))
    );
    assert!(messages(v.as_ref(), CUE_WITHOUT).is_empty());
}

#[ma_trace::covers("SEG.EVENT.03")]
#[test]
fn cue_without_scte35_warns() {
    let with: BTreeSet<u32> = sections_by_segment(SEGMENTS).iter().map(|s| s.0).collect();
    // Segment sans section ni dans le précédent, et segment qui en a une.
    let empty = (1..SEGMENTS as u32)
        .find(|k| !with.contains(k) && !with.contains(&(k - 1)))
        .expect("un segment sans section ni avant lui");
    let signalled = *with.iter().next().unwrap();
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.tags = vec![
        (empty as usize, "#EXT-X-CUE-OUT:DURATION=30".into()),
        (signalled as usize, "#EXT-X-CUE-OUT:DURATION=30".into()),
    ];
    let e = env(&spec);
    let v = e.variant();
    let got = messages(v.as_ref(), CUE_WITHOUT);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(number(&got[0]), u64::from(empty));
    assert_eq!(got[0].severity, Severity::Warning);
    // Renvoi vers la ligne du manifeste.
    let line = got[0]
        .params
        .iter()
        .find(|(n, _)| n == "line")
        .map(|(_, v)| v.clone());
    assert!(matches!(line, Some(Param::UInt(_))), "{got:?}");
    // La section du segment signalé, et celle du suivant, sont déclarées.
    let undeclared: BTreeSet<u64> = messages(v.as_ref(), NOT_DECLARED)
        .iter()
        .map(number)
        .collect();
    assert!(!undeclared.contains(&u64::from(signalled)));
    assert!(!undeclared.contains(&(u64::from(signalled) + 1)));

    // Variante sans PID SCTE-35 : aucune coupure n'est signalée.
    let mut spec = HlsSpec::new("h264_720p_closed", 1, 3);
    spec.tags = vec![(1, "#EXT-X-CUE-OUT:DURATION=30".into())];
    let e = env(&spec);
    let v = e.variant();
    assert!(
        v.store()
            .tracks()
            .unwrap()
            .iter()
            .all(|t| t.kind != ma_core::TrackKind::Scte35)
    );
    assert_eq!(manifest_events(v.as_ref()).len(), 1);
    assert!(messages(v.as_ref(), CUE_WITHOUT).is_empty());

    // Variante non analysée (AES-128 : table seule) : contrôle non exécuté, sans erreur.
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.variants[0].key = Some(HlsKeySpec {
        method: "AES-128".into(),
        keyformat: None,
    });
    spec.tags = vec![(empty as usize, "#EXT-X-CUE-OUT:DURATION=30".into())];
    let e = env(&spec);
    let v = e.variant();
    assert!(v.ts_index().is_none());
    assert!(messages(v.as_ref(), CUE_WITHOUT).is_empty());
    assert!(messages(v.as_ref(), NOT_DECLARED).is_empty());
    // Ses événements de manifeste sont relevés quand même.
    assert_eq!(events(v.as_ref()).len(), 1);
}

/// Playlist hostile : plus de balises d'événements que la borne, charge SCTE-35 plus longue que
/// `MAX_EVENT_PAYLOAD` : lignes bornées, un seul message de borne, taille d'origine gardée.
#[ma_trace::covers("SEG.EVENT.02")]
#[test]
fn manifest_events_are_bounded() {
    let max = ma_open::ott::MAX_MANIFEST_EVENTS;
    let long = ma_store::MAX_EVENT_PAYLOAD + 904;
    let mut spec = HlsSpec::new("h264_720p_closed", 1, 3);
    spec.tags = vec![(
        0,
        format!(
            "#EXT-X-DATERANGE:ID=\"big\",START-DATE=\"2026-12-22T10:00:00Z\",SCTE35-CMD=0x{}",
            "AB".repeat(long)
        ),
    )];
    spec.tags
        .extend((0..max + 5).map(|_| (1, "#EXT-X-CUE-OUT-CONT".to_string())));
    let e = env(&spec);
    let v = e.variant();
    let all = manifest_events(v.as_ref());
    assert_eq!(all.len(), max);
    let big = &all[0];
    assert_eq!(big.payload.len(), ma_store::MAX_EVENT_PAYLOAD);
    assert_eq!(big.payload_len as usize, long);
    let capped = messages(v.as_ref(), "hls-events-capped");
    assert_eq!(capped.len(), 1, "{capped:?}");
    // Ligne de la 1re balise écartée.
    let first = e.line_of("#EXT-X-DATERANGE:ID=\"big\"");
    let dropped = all
        .iter()
        .map(|r| match r.source {
            EventSource::ManifestLine { line } => line,
            EventSource::Bytes { .. } | EventSource::DashEvent { .. } => 0,
        })
        .max()
        .unwrap()
        + 1;
    assert!(dropped > first);
    assert_eq!(
        capped[0]
            .params
            .iter()
            .find(|(n, _)| n == "line")
            .map(|(_, v)| v.clone()),
        Some(Param::UInt(u64::from(dropped)))
    );
}

/// Coupures sur des segments jamais examinés : passe arrêtée au segment 3 (serveur figé), ou
/// segment absent. Aucun `hls-cue-without-scte35` : rien ne dit que la section manque.
#[ma_trace::covers("SEG.EVENT.03")]
#[test]
fn cue_on_unexamined_segment_is_silent() {
    let with: BTreeSet<u32> = sections_by_segment(SEGMENTS).iter().map(|s| s.0).collect();
    let empty = (1..SEGMENTS as u32)
        .find(|k| !with.contains(k) && !with.contains(&(k - 1)))
        .unwrap();
    // Passe arrêtée : segment 3 figé, coupures sur tous les suivants.
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.tags = (4..SEGMENTS)
        .map(|k| (k, "#EXT-X-CUE-OUT:DURATION=30".to_string()))
        .collect();
    let e = env(&spec);
    let seg3 = format!("/{}", e.fx.segment(0, 3));
    e.server.fault(&seg3, Fault::OnGet(Box::new(Fault::Stall)));
    let v = e.open();
    let t0 = Instant::now();
    while !e
        .server
        .requests()
        .iter()
        .any(|(meth, p, _)| meth == "GET" && *p == seg3)
    {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "segment 3 jamais lu"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    e.cancel.store(true, Ordering::SeqCst);
    assert!(wait_end(v.as_ref()).is_err());
    assert_eq!(messages(v.as_ref(), CUE_WITHOUT), []);

    // Segment absent (et le suivant, dont le précédent manque).
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.removed.push((0, empty as usize));
    spec.tags = vec![
        (empty as usize, "#EXT-X-CUE-OUT:DURATION=30".into()),
        (empty as usize + 1, "#EXT-X-CUE-OUT:DURATION=30".into()),
    ];
    let e = env(&spec);
    let v = e.variant();
    assert_eq!(messages(v.as_ref(), CUE_WITHOUT), []);
}

/// La cohérence place une `EXT-X-DATERANGE` datée sur le segment de son instant : une balise en
/// tête dont la date tombe dans un segment à section SCTE-35 déclare cette section.
#[ma_trace::covers("SEG.EVENT.03")]
#[test]
fn dated_tag_declares_the_section_of_its_segment() {
    let want = sections_by_segment(SEGMENTS);
    let &(s, _) = want
        .iter()
        .find(|w| w.0 >= 2)
        .expect("section au-delà du segment 1");
    // Début déclaré du segment `s` (fixture sans balise).
    let e = env(&HlsSpec::new("ts_tracks", 1, SEGMENTS));
    let v = e.variant();
    let start = v.ott().unwrap().table.as_ref().unwrap().rows(s, 1)[0]
        .declared_start
        .unwrap();
    assert!(
        messages(v.as_ref(), NOT_DECLARED)
            .iter()
            .any(|m| number(m) == u64::from(s))
    );
    let ms = (start * 1000.0).round() as u64 + 100;
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.tags = vec![
        (
            0,
            "#EXT-X-PROGRAM-DATE-TIME:2026-12-22T10:00:00.000Z".into(),
        ),
        (
            0,
            format!(
                "#EXT-X-DATERANGE:ID=\"x\",START-DATE=\"2026-12-22T10:{:02}:{:02}.{:03}Z\"",
                ms / 60_000,
                ms / 1000 % 60,
                ms % 1000
            ),
        ),
    ];
    let e = env(&spec);
    let v = e.variant();
    assert_eq!(manifest_events(v.as_ref())[0].segment, Some(s));
    assert!(
        !messages(v.as_ref(), NOT_DECLARED)
            .iter()
            .any(|m| number(m) == u64::from(s))
    );
}

/// Les messages de cohérence citent le numéro de séquence (celui de la table), et la ligne dans
/// `segment` (T-I3).
#[ma_trace::covers("SEG.EVENT.03")]
#[test]
fn coherence_messages_give_the_sequence_number() {
    let first = 2;
    let mut spec = HlsSpec::new("ts_tracks", 1, SEGMENTS);
    spec.window = Some((first, SEGMENTS - 1));
    let e = env(&spec);
    let v = e.variant();
    let got = messages(v.as_ref(), NOT_DECLARED);
    assert!(!got.is_empty());
    for m in &got {
        let row = m.params.iter().find(|(n, _)| n == "segment").unwrap();
        assert_eq!(row.1, Param::UInt(number(m) - first as u64), "{m:?}");
    }
}
