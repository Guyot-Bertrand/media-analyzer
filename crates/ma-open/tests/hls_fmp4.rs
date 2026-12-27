//! Variantes HLS en fMP4/CMAF (`EXT-X-MAP`, Tâche 15 de M8b) contre le serveur de test local
//! (`ma_testkit::http`) : la variante 0 de `hls_cmaf` du corpus, et des fixtures
//! `ma_testkit::hls` en fMP4 (changement d'init, segment absent, `tfdt` décalé, `emsg`). Aucune
//! requête ne sort de la machine.

// Rangs et tailles de tests bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_bmff::{CodecConfig, Limits, parse_movie, read_tree};
use ma_core::{AudioCodec, Codec, Param, Severity, TrackKind, Unit};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    AlignmentTable, ControlEvent, ControlOptions, Discovery, ManifestControl, NeedMore,
    NetResolver, OttManifest, Reconstructed, SegmentOrigin, SegmentPlan, SegmentRow, SegmentState,
    VariantRef, init_info, open_manifest, probe_head_fmp4,
};
use ma_open::{
    BmffKind, BmffReader, EMSG_TRACK, FormatKind, FsResolver, Location, MediaFile, OpenError,
    Registry, Resolver, VariantInput,
};
use ma_store::{
    EventRow, EventSource, MessageFilter, PageFrom, ReadLane, StoreOptions, StoredMessage,
    Workspace,
};
use ma_testkit::bmff::EmsgSpec;
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply, encrypt_entry};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};
use ma_testkit::{corpus_dir, corpus_file};

/// Images de `hls_cmaf` (manifeste du corpus) : 5 segments de 50 images.
const HLS_CMAF_FRAMES: u32 = 250;
const PER_SEGMENT: u32 = 50;

struct Env {
    // Ordre de `Drop` : le serveur s'arrête avant que le dossier servi disparaisse.
    server: TestServer,
    fx: Option<HlsFixture>,
    /// Dossier servi d'une variante écrite par le test.
    tmp: Option<tempfile::TempDir>,
    master: String,
    ws: Arc<Workspace>,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    registry: Registry,
}

fn env_at(dir: PathBuf, master: &str, fx: Option<HlsFixture>) -> Env {
    let server = TestServer::start(dir);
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
        tmp: None,
        master: master.to_owned(),
        ws: Arc::new(Workspace::temporary().unwrap()),
        cancel,
        resolver,
        registry: Registry::mvp(),
    }
}

/// Fixture de `spec` servie en HTTP.
fn env(spec: &HlsSpec) -> Env {
    let fx = HlsFixture::build(spec);
    let (dir, master) = (fx.dir().to_path_buf(), fx.master().to_owned());
    env_at(dir, &master, Some(fx))
}

/// `hls_cmaf` du corpus, servie telle quelle.
fn env_corpus() -> Env {
    let master = corpus_file("hls_cmaf");
    let dir = master.parent().unwrap().to_path_buf();
    env_at(dir, "master.m3u8", None)
}

impl Env {
    fn manifest(&self) -> Arc<OttManifest> {
        open_manifest(
            &Location::Url(self.server.url(&self.master)),
            &self.resolver,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    fn input(&self) -> VariantInput {
        VariantInput {
            resolver: Arc::clone(&self.resolver),
            cache: self.ws.create_seg_cache().unwrap(),
            cancel: Arc::clone(&self.cancel),
            workspace: Arc::clone(&self.ws),
            reconstructed: None,
            dash_indexes: None,
        }
    }

    fn variant(&self, n: u32) -> Box<dyn MediaFile> {
        let m = self.manifest();
        let store = self.ws.create_store(StoreOptions::default()).unwrap();
        self.registry
            .open_variant(&m, VariantRef::Variant(n), self.input(), store)
            .unwrap()
    }

    /// Variante `n` indexée jusqu'au bout.
    fn indexed(&self, n: u32) -> Box<dyn MediaFile> {
        let m = self.variant(n);
        wait_end(&*m).unwrap();
        m
    }
}

/// Fin de l'indexation (au plus 60 s).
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
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

fn frames(m: &dyn MediaFile) -> u32 {
    m.source(video(m)).map_or(0, |s| s.len())
}

/// Offsets (ressource virtuelle) du début de chaque image, par rang de décodage.
fn frame_offsets(m: &dyn MediaFile) -> Vec<u64> {
    let v = video(m);
    (0..frames(m))
        .map(|i| m.frame_info(v, i).unwrap().unwrap().offset)
        .collect()
}

fn rows(m: &dyn MediaFile) -> Vec<SegmentRow> {
    let table = m.ott().unwrap().table.as_ref().unwrap();
    table.rows(0, table.len())
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn ids(msgs: &[StoredMessage]) -> Vec<&str> {
    msgs.iter().map(|m| m.id.as_str()).collect()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> Option<&'a Param> {
    m.params.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// Images par segment de la table.
fn per_segment(m: &dyn MediaFile) -> Vec<usize> {
    let offsets = frame_offsets(m);
    rows(m)
        .iter()
        .map(|r| offsets.iter().filter(|o| r.virt.contains(o)).count())
        .collect()
}

/// SPS (1er jeu de l'`avcC`) de l'init `bytes`.
fn init_sps(bytes: &[u8]) -> Vec<u8> {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let src: &[u8] = bytes;
    let tree = read_tree(&src, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&src, &tree, &limits, &cancel).unwrap();
    match &movie.tracks[0].entries[0].config {
        CodecConfig::Avc(a) => a.sps[0].clone(),
        other => panic!("avcC attendu : {other:?}"),
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// ------------------------------------------------------------------ variante CMAF

#[ma_trace::covers("MP4.HLS.01", "MP4.OPEN.01")]
#[test]
fn cmaf_variant_frames_equal_source() {
    let env = env_corpus();
    let m = env.indexed(0);
    assert!(
        matches!(m.format(), FormatKind::Bmff(BmffKind::Fragmented)),
        "{:?}",
        m.format()
    );
    assert_eq!(frames(&*m), HLS_CMAF_FRAMES);
    let rows = rows(&*m);
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .all(|r| r.init == Some(0) && !r.marks.init_change)
    );
    let inits = m.ott().unwrap().table.as_ref().unwrap().inits();
    assert_eq!(inits.len(), 1);
    assert_eq!(inits[0].virt.start, 0);
    assert_eq!(inits[0].virt.end, rows[0].virt.start);
    assert!(inits[0].uri.ends_with("v0/init_0.mp4"), "{}", inits[0].uri);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT as usize; 5]);
    let msgs = messages(&*m);
    let continuity = [
        "mp4-tfdt-gap",
        "mp4-mfhd-not-increasing",
        "mp4-cmaf-segment-not-sap",
        "ott-segment-lost",
    ];
    assert!(
        msgs.iter().all(|x| !continuity.contains(&x.id.as_str())),
        "{:?}",
        ids(&msgs)
    );
    assert!(
        msgs.iter().all(|x| x.severity != Severity::Error),
        "{:?}",
        ids(&msgs)
    );
    m.close();
}

#[ma_trace::covers("MP4.HLS.01")]
#[test]
fn map_change_opens_discontinuity_and_applies_new_init() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    let env = env(&spec);
    let m = env.indexed(0);
    let rows = rows(&*m);
    let table = Arc::clone(m.ott().unwrap().table.as_ref().unwrap());
    let inits = table.inits();
    assert_eq!(inits.len(), 2);
    assert_eq!(
        rows.iter().map(|r| r.init).collect::<Vec<_>>(),
        [Some(0), Some(0), Some(0), Some(1), Some(1)]
    );
    assert_eq!(
        rows.iter().map(|r| r.marks.init_change).collect::<Vec<_>>(),
        [false, false, false, true, false]
    );
    // L'init 1 est placé juste avant le segment 3, qui ouvre une discontinuité déclarée.
    assert_eq!(inits[1].virt.end, rows[3].virt.start);
    assert_eq!(inits[1].virt.start, rows[2].virt.end);
    assert!(table.discontinuities().contains(inits[1].virt.start));
    assert_eq!(frames(&*m), HLS_CMAF_FRAMES);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT as usize; 5]);
    // Une période de plus : l'image du segment 3 est dans la période 1, celle du segment 0 dans
    // la période 0.
    let v = video(&*m);
    let src = m.source(v).unwrap();
    let first_of = |k: usize| {
        (0..frames(&*m))
            .find(|&d| {
                rows[k]
                    .virt
                    .contains(&m.frame_info(v, d).unwrap().unwrap().offset)
            })
            .unwrap()
    };
    let (a, b) = (first_of(0), first_of(3));
    let pts = |d: u32| src.entry(d).unwrap().pts;
    // `frame_at_time` rend le rang de décodage.
    assert_eq!(m.frame_at_time(v, 0, pts(a)).unwrap(), Some(a));
    assert_eq!(m.frame_at_time(v, 1, pts(b)).unwrap(), Some(b));
    assert_eq!(m.frame_at_time(v, 0, pts(b)).unwrap(), None);
    // `read_au` : jeux de l'init en vigueur, de part et d'autre du changement.
    let dir = env.fx.as_ref().unwrap().dir().to_path_buf();
    let sps0 = init_sps(&std::fs::read(dir.join("v0/init0.mp4")).unwrap());
    let sps1 = init_sps(&std::fs::read(dir.join("v0/init1.mp4")).unwrap());
    assert_ne!(sps0, sps1);
    let mut au = Vec::new();
    src.read_au(a, &mut au).unwrap();
    assert!(contains(&au, &sps0) && !contains(&au, &sps1));
    src.read_au(b, &mut au).unwrap();
    assert!(contains(&au, &sps1) && !contains(&au, &sps0));
    // Une image suivante (non RAP) du segment 3 se lit aussi.
    src.read_au(b + 1, &mut au).unwrap();
    assert_ne!(au.len(), 0);
    let msgs = messages(&*m);
    assert!(
        msgs.iter().all(|x| x.severity != Severity::Error),
        "{:?}",
        ids(&msgs)
    );
    m.close();
}

// ------------------------------------------------------------------ segments absents

#[ma_trace::covers("MP4.HLS.01", "SEG.MISSING.01")]
#[test]
fn missing_fmp4_segment_does_not_fail() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 4);
    spec.removed.push((0, 2));
    let env = env(&spec);
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert!(matches!(rows[2].state, SegmentState::Missing { .. }));
    assert!(rows[3].marks.after_missing);
    assert_eq!(
        per_segment(&*m),
        vec![
            PER_SEGMENT as usize,
            PER_SEGMENT as usize,
            0,
            PER_SEGMENT as usize
        ]
    );
    let msgs = messages(&*m);
    let lost: Vec<_> = msgs.iter().filter(|x| x.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(2)));
    m.close();
}

/// Segment dimensionné par `HEAD`, puis 404 à la lecture : sauté pendant l'indexation, la suite
/// est lue.
#[ma_trace::covers("MP4.HLS.01", "SEG.MISSING.01")]
#[test]
fn fmp4_segment_lost_during_index_continues() {
    let spec = HlsSpec::fmp4("hls_cmaf", 1, 4);
    let env = env(&spec);
    env.server
        .fault("/v0/seg2.m4s", Fault::OnGet(Box::new(Fault::NotFound)));
    let m = env.indexed(0);
    let rows = rows(&*m);
    assert!(!rows[2].virt.is_empty(), "segment 2 dimensionné");
    assert!(matches!(rows[2].state, SegmentState::Missing { .. }));
    assert!(rows[3].marks.after_missing);
    let counts = per_segment(&*m);
    assert_eq!(counts[2], 0);
    assert_eq!(counts[3], PER_SEGMENT as usize, "{counts:?}");
    assert!(counts[0] > 0, "{counts:?}");
    let msgs = messages(&*m);
    let lost: Vec<_> = msgs.iter().filter(|x| x.id == "ott-segment-lost").collect();
    assert_eq!(lost.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(lost[0], "segment"), Some(&Param::UInt(2)));
    // Les images des autres segments se lisent, voisins compris.
    let src = m.source(video(&*m)).unwrap();
    let mut buf = Vec::new();
    for i in 0..src.len() {
        src.read_au(i, &mut buf)
            .unwrap_or_else(|e| panic!("image {i} : {e:?}"));
        assert!(!buf.is_empty(), "image {i}");
    }
    m.close();
}

// ------------------------------------------------------------------ continuité aux limites

/// Écart de `tfdt` (12 800 ticks = 1 s) au segment 4.
fn shifted_at_4(discontinuity: bool) -> HlsSpec {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.tfdt_shift.push(((0, 4), 12_800));
    if discontinuity {
        spec.discontinuities.push(4);
    }
    spec
}

#[ma_trace::covers("MP4.CHECK.05")]
#[test]
fn tfdt_gap_at_boundary_without_discontinuity_cites_segment() {
    let env = env(&shifted_at_4(false));
    let m = env.indexed(0);
    let rows = rows(&*m);
    let msgs = messages(&*m);
    let gaps: Vec<_> = msgs.iter().filter(|x| x.id == "mp4-tfdt-gap").collect();
    assert_eq!(gaps.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(param(gaps[0], "segment"), Some(&Param::UInt(4)));
    let at = gaps[0].offset.unwrap();
    assert!(
        rows[4].virt.contains(&at),
        "{at} hors de {:?}",
        rows[4].virt
    );
    m.close();
}

#[ma_trace::covers("MP4.CHECK.05")]
#[test]
fn tfdt_gap_with_discontinuity_tag_is_fine() {
    let env = env(&shifted_at_4(true));
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert!(
        msgs.iter().all(|x| x.id != "mp4-tfdt-gap"),
        "{:?}",
        ids(&msgs)
    );
    assert_eq!(frames(&*m), HLS_CMAF_FRAMES);
    m.close();
}

/// `mfhd` qui repart à 1 au segment 3 : faute sans discontinuité (la suite croît sur toute la
/// présentation d'une piste), admis après `EXT-X-DISCONTINUITY` (ou un nouvel init).
#[ma_trace::covers("MP4.CHECK.05")]
#[test]
fn mfhd_restart_needs_a_discontinuity() {
    for discontinuity in [false, true] {
        let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
        if discontinuity {
            spec.discontinuities.push(3);
        }
        let fx = HlsFixture::build(&spec);
        let path = fx.dir().join(fx.segment(0, 3));
        let mut seg = std::fs::read(&path).unwrap();
        let (mfhd, _) = ma_testkit::bmff::find_boxes(&seg, &[*b"moof", *b"mfhd"])[0];
        ma_testkit::bmff::patch_u32(&mut seg, mfhd + 12, 1);
        std::fs::write(&path, seg).unwrap();
        let (dir, master) = (fx.dir().to_path_buf(), fx.master().to_owned());
        let env = env_at(dir, &master, Some(fx));
        let m = env.indexed(0);
        let msgs = messages(&*m);
        let found: Vec<_> = msgs
            .iter()
            .filter(|x| x.id == "mp4-mfhd-not-increasing")
            .collect();
        if discontinuity {
            assert!(found.is_empty(), "{:?}", ids(&msgs));
        } else {
            assert_eq!(found.len(), 1, "{:?}", ids(&msgs));
            assert_eq!(param(found[0], "segment"), Some(&Param::UInt(3)));
        }
        m.close();
    }
}

// ------------------------------------------------------------------ alignement entre variantes

#[ma_trace::covers("MP4.HLS.02")]
#[test]
fn fmp4_variants_misaligned_200ms() {
    let src = corpus_file("hls_cmaf");
    let init1 = std::fs::read(src.parent().unwrap().join("v1/init_1.mp4")).unwrap();
    let info = init_info(&init1).expect("init lisible");
    // F24 : 0,2 s en ticks du timescale de la piste vidéo, lu dans l'init.
    let shift = i64::from(info.timescale) / 5;
    let mut spec = HlsSpec::fmp4("hls_cmaf", 2, 5);
    spec.tfdt_shift.push(((1, 3), shift));
    let env = env(&spec);
    let m = env.manifest();
    let mut table = AlignmentTable::from_manifest(&m).unwrap();
    ManifestControl::run(
        &m,
        &ControlOptions {
            reconstruct_live: false,
            only: None,
            first: None,
            align_tolerance_ms: 0.0,
        },
        &env.resolver,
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
    let rows = table.rows(0, table.len(), 20.0);
    assert_eq!(rows.len(), 5);
    for r in &rows {
        let want = if r.seq == 3 { 200.0 } else { 0.0 };
        let got = r.offsets_ms[1].expect("écart mesuré");
        assert!((got - want).abs() < 0.5, "séquence {} : {got} ms", r.seq);
        assert_eq!(r.out_of_tolerance[1], r.seq == 3);
    }
}

#[ma_trace::covers("MP4.HLS.02")]
#[test]
fn probe_head_fmp4_reads_tfdt() {
    let dir = corpus_dir().join("hls_cmaf").join("v0");
    let init = std::fs::read(dir.join("init_0.mp4")).unwrap();
    let info = init_info(&init).unwrap();
    assert_eq!(info.video_track, 1);
    let seg0 = std::fs::read(dir.join("seg0.m4s")).unwrap();
    let h = probe_head_fmp4(&seg0, &info).unwrap();
    assert_eq!(h.first_pts, Some(0));
    assert_eq!(h.first_is_rap, Some(true));
    // Segment 3 : `tfdt` à 6 s.
    let seg3 = std::fs::read(dir.join("seg3.m4s")).unwrap();
    let h3 = probe_head_fmp4(&seg3, &info).unwrap();
    assert_eq!(h3.first_pts, Some(6 * 90_000));
    assert_eq!(probe_head_fmp4(&seg0[..200], &info), Err(NeedMore));
    // Entrées hostiles : jamais de panique.
    assert!(init_info(&seg0).is_none());
    assert!(init_info(&[]).is_none());
    for n in [0, 8, 77, 300, 579] {
        let _ = probe_head_fmp4(&seg0[..n], &info);
    }
}

// ------------------------------------------------------------------ événements et périodes

fn emsg_at_1s(id: u32) -> EmsgSpec {
    EmsgSpec {
        version: 1,
        scheme: "urn:test:period".into(),
        value: String::new(),
        timescale: 1000,
        time: 1000,
        duration: 0,
        id,
        data: vec![u8::try_from(id).unwrap()],
        before_fragment: 0,
    }
}

/// Événements de l'image `pres_idx` (unités de son alignement).
fn frame_events(m: &dyn MediaFile, pres_idx: u32) -> Vec<EventRow> {
    let a = m.alignment(video(m), pres_idx).unwrap();
    let units: Vec<Unit> = a.tracks.iter().flat_map(|t| t.units.clone()).collect();
    let seqs: Vec<u64> = units
        .iter()
        .filter(|u| u.pid == EMSG_TRACK)
        .map(|u| u.seq)
        .collect();
    m.store()
        .events_of_units(ReadLane::Query, &seqs, 100)
        .unwrap()
}

#[ma_trace::covers("MP4.EVENT.01")]
#[test]
fn events_never_cross_period_end_to_end() {
    // Discontinuité au segment 3, horloge remise à 0 : les périodes 0 et 1 ont chacune une image
    // à 1 s ; un `emsg` à 1 s (instant brut) dans les segments 2 et 3.
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.discontinuities.push(3);
    for k in [3, 4] {
        spec.tfdt_shift.push(((0, k), -6 * 12_800));
    }
    spec.emsg.push(((0, 2), emsg_at_1s(0)));
    spec.emsg.push(((0, 3), emsg_at_1s(1)));
    let env = env(&spec);
    let m = env.indexed(0);
    // Le segment 3 de la source porte aussi ses propres `emsg` (ID3, SCTE-35) : seuls ceux du
    // test comptent.
    let ours = |e: &EventRow| e.scheme.as_deref() == Some("urn:test:period");
    let all: Vec<EventRow> = m
        .store()
        .events(ReadLane::Query, 1, 100, None)
        .unwrap()
        .into_iter()
        .filter(|e| ours(e))
        .collect();
    assert_eq!(all.len(), 2, "{all:?}");
    assert!(all.iter().all(|e| e.placed), "{all:?}");
    let v = video(&*m);
    let src = m.source(v).unwrap();
    let mut seen = Vec::new();
    for e in &all {
        let EventSource::Bytes { seg, .. } = e.source else {
            panic!("événement d'octets attendu");
        };
        let d = m
            .frame_at_time(v, seg, e.pts.unwrap())
            .unwrap()
            .unwrap_or_else(|| panic!("{e:?}"));
        let frame = m.frame_info(v, d).unwrap().unwrap().entry.pres_idx;
        let ev: Vec<EventRow> = frame_events(&*m, frame)
            .into_iter()
            .filter(|e| ours(e))
            .collect();
        assert_eq!(ev.len(), 1, "période {seg} : {ev:?}");
        assert_eq!(ev[0].id, e.id);
        assert_eq!(e.id.as_deref(), Some(seg.to_string().as_str()));
        seen.push((seg, frame));
    }
    seen.sort_unstable();
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [0, 1]);
    assert_ne!(seen[0].1, seen[1].1);
    assert_eq!(src.len(), HLS_CMAF_FRAMES);
    m.close();
}

// ------------------------------------------------------------------ tour de correction 1

/// Messages `id` de paramètre `reason` = `reason`.
fn init_changes<'a>(msgs: &'a [StoredMessage], reason: &str) -> Vec<&'a StoredMessage> {
    msgs.iter()
        .filter(|m| {
            m.id == "mp4-init-change-track"
                && param(m, "reason") == Some(&Param::Text(reason.into()))
        })
        .collect()
}

/// Borne de l'espace de travail atteinte : l'indexation d'une variante fMP4 s'arrête avec
/// `store-workspace-full` et la fin `WorkspaceFull`, comme celle d'une variante TS.
#[ma_trace::covers("WORK.MAX.01")]
#[test]
fn workspace_full_stops_fmp4_index() {
    let env = env(&HlsSpec::fmp4("hls_cmaf", 1, 5));
    let m = env.manifest();
    let store = env.ws.create_store(StoreOptions::default()).unwrap();
    env.ws.set_max_bytes(Some(1));
    let media = env
        .registry
        .open_variant(&m, VariantRef::Variant(0), env.input(), store)
        .unwrap();
    let end = wait_end(&*media);
    assert!(matches!(end, Err(OpenError::WorkspaceFull)), "{end:?}");
    let n = frames(&*media);
    assert!(n > 0 && n < HLS_CMAF_FRAMES, "{n}");
    let msgs = messages(&*media);
    assert!(
        ids(&msgs).contains(&"store-workspace-full"),
        "{:?}",
        ids(&msgs)
    );
    media.close();
}

/// Trou de `tfdt` à la limite segment reconstitué → 1er listé : avertissement marqué
/// `reconstructed` ; entre deux segments listés : erreur sans marque (parité avec le TS).
#[ma_trace::covers("HLS.RECON.06")]
#[test]
fn reconstructed_boundary_tfdt_gap_is_soft() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.window = Some((2, 4));
    // Un trou au début du segment 2 (1er listé), un autre au début du segment 4.
    spec.tfdt_shift = vec![((0, 2), 12_800), ((0, 3), 12_800), ((0, 4), 25_600)];
    let env = env(&spec);
    let fx = env.fx.as_ref().unwrap();
    let before: Vec<SegmentPlan> = (0..2)
        .map(|k| SegmentPlan {
            seq: k as u64,
            uri: env.server.url(&format!("/{}", fx.segment(0, k))),
            origin: SegmentOrigin::Reconstructed,
            declared_start: None,
            declared_duration: None,
            byterange: None,
            discontinuity: false,
            gap: false,
            key: None,
            init: None,
            dash: None,
        })
        .collect();
    let r = Arc::new(Reconstructed {
        before,
        after: Vec::new(),
        via: Discovery::Probe,
    });
    let m = env.manifest();
    let input = VariantInput {
        reconstructed: Some(r),
        ..env.input()
    };
    let store = env.ws.create_store(StoreOptions::default()).unwrap();
    let media = env
        .registry
        .open_variant(&m, VariantRef::Variant(0), input, store)
        .unwrap();
    wait_end(&*media).unwrap();
    assert_eq!(frames(&*media), HLS_CMAF_FRAMES);
    let msgs = messages(&*media);
    let gap_at = |seg: u64| -> Vec<&StoredMessage> {
        msgs.iter()
            .filter(|m| m.id == "mp4-tfdt-gap" && param(m, "segment") == Some(&Param::UInt(seg)))
            .collect()
    };
    let marked = |m: &StoredMessage| param(m, "reconstructed") == Some(&Param::Text("true".into()));
    let soft = gap_at(2);
    assert_eq!(soft.len(), 1, "{msgs:?}");
    assert_eq!(soft[0].severity, Severity::Warning);
    assert!(marked(soft[0]), "{:?}", soft[0]);
    let hard = gap_at(4);
    assert_eq!(hard.len(), 1, "{msgs:?}");
    assert_eq!(hard[0].severity, Severity::Error);
    assert!(!marked(hard[0]));
    media.close();
}

/// `fmp4_ref` (H.264 piste 1, AAC piste 2, un fragment par seconde) découpé en variante HLS : un
/// segment par fragment, `init0.mp4` (`ftyp` + `moov`), puis à partir du segment `change`
/// `init1.mp4` = `patch(init0)`.
fn ref_variant(change: usize, patch: impl Fn(&mut Vec<u8>)) -> Env {
    let bytes = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let mut init = Vec::new();
    let mut segs: Vec<Vec<u8>> = Vec::new();
    for (o, kind, size) in ma_testkit::bmff::top_level(&bytes) {
        let b = &bytes[o..o + size];
        match &kind {
            b"ftyp" | b"moov" => init.extend_from_slice(b),
            b"moof" => segs.push(b.to_vec()),
            b"mdat" => segs.last_mut().unwrap().extend_from_slice(b),
            _ => {}
        }
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut init1 = init.clone();
    patch(&mut init1);
    std::fs::write(tmp.path().join("init0.mp4"), &init).unwrap();
    std::fs::write(tmp.path().join("init1.mp4"), &init1).unwrap();
    let mut pl = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n\
         #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MAP:URI=\"init0.mp4\"\n",
    );
    for (k, seg) in segs.iter().enumerate() {
        std::fs::write(tmp.path().join(format!("seg{k}.m4s")), seg).unwrap();
        if k == change {
            pl.push_str("#EXT-X-MAP:URI=\"init1.mp4\"\n");
        }
        pl.push_str("#EXTINF:1.0,\nseg");
        pl.push_str(&k.to_string());
        pl.push_str(".m4s\n");
    }
    pl.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(tmp.path().join("v.m3u8"), pl).unwrap();
    std::fs::write(
        tmp.path().join("master.m3u8"),
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nv.m3u8\n",
    )
    .unwrap();
    let mut env = env_at(tmp.path().to_path_buf(), "master.m3u8", None);
    env.tmp = Some(tmp);
    env
}

/// Octets virtuels où commence l'init 1.
fn init1_start(m: &dyn MediaFile) -> u64 {
    let table = m.ott().unwrap().table.as_ref().unwrap();
    table.inits()[1].virt.start
}

/// Le nouvel init change le codec de l'audio (entrée `mp4a` devenue `ac-3`) : constat, nature
/// de la piste réécrite, ses unités continuent.
#[test]
fn new_init_audio_codec_change_applied_and_reported() {
    let env = ref_variant(5, |b| {
        let at = b.windows(4).position(|w| w == b"mp4a").unwrap();
        b[at..at + 4].copy_from_slice(b"ac-3");
    });
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let config = init_changes(&msgs, "config");
    assert_eq!(config.len(), 1, "{msgs:?}");
    assert_eq!(param(config[0], "track"), Some(&Param::UInt(2)));
    assert_eq!(param(config[0], "segment"), Some(&Param::UInt(5)));
    assert_eq!(config[0].severity, Severity::Warning);
    let tracks = m.store().tracks().unwrap();
    let audio = tracks.iter().find(|t| t.pid == 2).unwrap();
    assert_eq!(
        audio.kind,
        TrackKind::Audio(Some(AudioCodec::Ac3)),
        "{tracks:?}"
    );
    let start = init1_start(&*m);
    let units = m.store().units(2, 0..u64::MAX).unwrap();
    assert!(units.iter().any(|u| u.offset >= start), "{units:?}");
    m.close();
}

/// Le nouvel init renumérote l'audio (2 → 3), ses `traf` aussi : seule piste audio de chaque init,
/// c'est la même ; ses unités continuent sous l'identifiant 2, sans message. Des `traf` restés
/// à l'ancien identifiant ne sont plus pris.
#[test]
fn new_init_audio_renumbered_follows() {
    for renumbered in [true, false] {
        let env = ref_variant(5, |b| {
            assert!(ma_testkit::bmff::set_track_id(b, 2, 3) > 0);
        });
        if renumbered {
            patch_segments(&env, 5, |b| {
                assert!(ma_testkit::bmff::set_track_id(b, 2, 3) > 0);
            });
        }
        let m = env.indexed(0);
        let msgs = messages(&*m);
        assert!(
            !ids(&msgs).contains(&"mp4-init-change-track"),
            "{:?}",
            ids(&msgs)
        );
        let start = init1_start(&*m);
        let units = m.store().units(2, 0..u64::MAX).unwrap();
        assert_ne!(units.len(), 0);
        assert_eq!(units.iter().any(|u| u.offset >= start), renumbered);
        assert!(frame_offsets(&*m).iter().any(|&o| o > start));
        assert_eq!(m.store().units(3, 0..u64::MAX).unwrap(), vec![]);
        m.close();
    }
}

/// Segments `from` et suivants d'une variante de [`ref_variant`] réécrits par `patch`.
fn patch_segments(env: &Env, from: usize, patch: impl Fn(&mut Vec<u8>)) {
    let dir = env.tmp.as_ref().unwrap().path();
    for k in from.. {
        let file = dir.join(format!("seg{k}.m4s"));
        let Ok(mut b) = std::fs::read(&file) else {
            break;
        };
        patch(&mut b);
        std::fs::write(file, b).unwrap();
    }
}

/// Échange les `track_ID` 1 et 2.
fn swap_ids(b: &mut [u8]) {
    for (from, to) in [(1, 9), (2, 1), (9, 2)] {
        assert!(ma_testkit::bmff::set_track_id(b, from, to) > 0);
    }
}

/// Le nouvel init échange les `track_ID` de la vidéo et de l'audio : chaque piste garde ses
/// images et ses unités, sous son identifiant d'origine.
#[ma_trace::covers("MP4.HLS.01")]
#[test]
fn reused_track_id_of_audio_gets_no_video() {
    let plain = ref_variant(5, |_| {});
    let reference = plain.indexed(0);
    let env = ref_variant(5, |b| swap_ids(b));
    patch_segments(&env, 5, |b| swap_ids(b));
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert!(
        !ids(&msgs).contains(&"mp4-init-change-track"),
        "{:?}",
        ids(&msgs)
    );
    assert_eq!(video(&*m), 1);
    assert_eq!(frame_offsets(&*m), frame_offsets(&*reference));
    let units = |m: &dyn MediaFile| m.store().units(2, 0..u64::MAX).unwrap();
    assert_eq!(units(&*m), units(&*reference));
    // Fragments : la piste de référence reste la vidéo.
    let first = |m: &dyn MediaFile| -> Vec<Option<u32>> {
        let list = m.bmff().unwrap().fragments();
        list.rows(0, list.len())
            .iter()
            .map(|r| r.first_frame)
            .collect()
    };
    assert_eq!(first(&*m), first(&*reference));
    m.close();
    reference.close();

    // Nouvel init sans vidéo, l'audio au `track_ID` de la vidéo : la vidéo est absente, aucune
    // trame audio ne devient une image.
    let env = ref_variant(5, |b| {
        let sel = |s: &str| BoxSel::parse(s).unwrap();
        *b = apply(
            b,
            &[
                BoxEdit::Remove {
                    at: sel("moov/trak[0]"),
                },
                BoxEdit::Remove {
                    at: sel("moov/mvex/trex[0]"),
                },
            ],
        )
        .unwrap();
        assert!(ma_testkit::bmff::set_track_id(b, 2, 1) > 0);
    });
    patch_segments(&env, 5, |b| swap_ids(b));
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let absent = init_changes(&msgs, "absent");
    assert_eq!(absent.len(), 1, "{msgs:?}");
    assert_eq!(param(absent[0], "track"), Some(&Param::UInt(1)));
    let start = init1_start(&*m);
    assert!(frame_offsets(&*m).iter().all(|&o| o < start));
    assert!(units(&*m).iter().any(|u| u.offset >= start));
    m.close();
}

/// Variante de trois parties de deux segments de `dash_multiperiod` (`EXT-X-MAP` à chacune) :
/// Period 0 (H.264), Period 1 (HEVC, init retouché par `patch`), suite de la Period 0.
fn three_parts(patch: impl Fn(&mut Vec<u8>)) -> Env {
    use std::fmt::Write as _;
    let src = corpus_file("dash_multiperiod");
    let src = src.parent().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut pl = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n\
         #EXT-X-PLAYLIST-TYPE:VOD\n",
    );
    for (part, dir, segs) in [(0, "", [1, 2]), (1, "p1/", [1, 2]), (2, "", [3, 4])] {
        let init = format!("{dir}init-0.m4s");
        let mut bytes = std::fs::read(src.join(init)).unwrap();
        if part == 1 {
            patch(&mut bytes);
        }
        std::fs::write(tmp.path().join(format!("i{part}.mp4")), bytes).unwrap();
        writeln!(pl, "#EXT-X-MAP:URI=\"i{part}.mp4\"").unwrap();
        for k in segs {
            let name = format!("s{part}-{k}.m4s");
            std::fs::copy(
                src.join(format!("{dir}seg-0-{k}.m4s")),
                tmp.path().join(&name),
            )
            .unwrap();
            writeln!(pl, "#EXTINF:2.0,\n{name}").unwrap();
        }
    }
    pl.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(tmp.path().join("v.m3u8"), pl).unwrap();
    std::fs::write(
        tmp.path().join("master.m3u8"),
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nv.m3u8\n",
    )
    .unwrap();
    let mut env = env_at(tmp.path().to_path_buf(), "master.m3u8", None);
    env.tmp = Some(tmp);
    env
}

/// Variante H.264, puis HEVC, puis de nouveau H.264 (`EXT-X-MAP` à chaque changement) : les trois
/// parties sont indexées, un message par changement, chaque image dans son codec.
#[ma_trace::covers("MP4.HLS.01", "DASH.PERIOD.01")]
#[test]
fn new_init_codec_change_indexes_all_parts() {
    let env = three_parts(|_| {});
    let m = env.indexed(0);
    let msgs = messages(&*m);
    assert_eq!(per_segment(&*m), vec![PER_SEGMENT as usize; 6]);
    let changes = init_changes(&msgs, "codec");
    let at: Vec<_> = changes.iter().map(|c| param(c, "segment")).collect();
    assert_eq!(at, [Some(&Param::UInt(2)), Some(&Param::UInt(4))]);
    assert!(changes.iter().all(|c| c.severity == Severity::Info));
    let v = video(&*m);
    let au = m.source(v).unwrap();
    let syn = m.syntax(v).unwrap();
    for d in 0..au.len() {
        let (first, codec) = match d {
            0..100 => (0, Codec::H264),
            100..200 => (100, Codec::Hevc),
            _ => (200, Codec::H264),
        };
        assert_eq!(au.codec_at(d), codec, "image {d}");
        let e = au.entry(d).unwrap();
        assert!((first..first + 100).contains(&e.pres_idx), "image {d}");
        if d % 25 == 0 {
            let f = syn.frame(d, &|| false).unwrap();
            assert!(f.syntax.interpretable, "image {d}");
            assert!(f.syntax.active.iter().all(|a| a.decode_idx >= first));
            assert!(syn.data(d, &|| false).unwrap().poc.is_some());
        }
    }
    // Un changement de codec ouvre une séquence, même au retour du même SPS.
    let seqs = syn.sequences(&|| false).unwrap();
    let ranges: Vec<_> = seqs.list.iter().map(|s| (s.first, s.last)).collect();
    assert_eq!(ranges, [(0, 99), (100, 199), (200, 299)]);
    for (i, codec) in [(0, Codec::H264), (1, Codec::Hevc), (2, Codec::H264)] {
        let f = syn.facts(i, &|| false).unwrap().expect("faits");
        assert_eq!(f.codec(), codec, "séquence {i}");
    }
    m.close();
}

/// H.264 en clair, HEVC chiffré, H.264 en clair : les deux parties en clair sont indexées et
/// lisibles, l'une à la suite de l'autre ; rien de la partie chiffrée n'est lu ni rendu.
#[ma_trace::covers("MP4.HLS.01", "MP4.ENC.01")]
#[test]
fn clear_parts_around_an_encrypted_one_are_readable() {
    let env = three_parts(|b| {
        let sel = BoxSel::parse("moov/trak/mdia/minf/stbl/stsd/hvc1").unwrap();
        *b = encrypt_entry(b, &sel, [7; 16]).unwrap();
    });
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let full = PER_SEGMENT as usize;
    assert_eq!(per_segment(&*m), [full, full, 0, 0, full, full]);
    assert_eq!(init_changes(&msgs, "encrypted").len(), 1, "{msgs:?}");
    assert_eq!(init_changes(&msgs, "codec").len(), 0);
    let v = video(&*m);
    let (src, syn) = (m.source(v).unwrap(), m.syntax(v).unwrap());
    assert_eq!(src.len(), 200);
    let mut au = Vec::new();
    for d in 0..200 {
        assert_eq!(src.codec_at(d), Codec::H264);
        src.read_au(d, &mut au).unwrap();
    }
    for d in [99, 100, 199] {
        let f = syn.frame(d, &|| false).unwrap();
        assert!(f.syntax.interpretable, "image {d}");
    }
    m.close();
}

/// Le nouvel init échange les `track_ID` de la vidéo et de l'audio, puis un trou de `tfdt` dans la
/// vidéo seule : le constat dit la vidéo (piste 1), pas l'audio qui portait cet identifiant.
#[ma_trace::covers("MP4.HLS.01", "MP4.CHECK.05")]
#[test]
fn tfdt_gap_after_swapped_track_ids_cites_the_video() {
    let env = ref_variant(5, |b| swap_ids(b));
    patch_segments(&env, 5, |b| swap_ids(b));
    let path = env.tmp.as_ref().unwrap().path().join("seg7.m4s");
    let mut seg = std::fs::read(&path).unwrap();
    // Vidéo : 1er `traf` du fragment.
    let (at, _) = ma_testkit::bmff::find_boxes(&seg, &[*b"moof", *b"traf", *b"tfdt"])[0];
    assert_eq!(seg[at + 8], 1, "tfdt version 1");
    let v = u64::from_be_bytes(seg[at + 12..at + 20].try_into().unwrap());
    seg[at + 12..at + 20].copy_from_slice(&(v + 1000).to_be_bytes());
    std::fs::write(&path, seg).unwrap();
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let gaps: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-tfdt-gap")
        .map(|x| param(x, "track"))
        .collect();
    assert_ne!(gaps.len(), 0);
    assert!(gaps.iter().all(|t| *t == Some(&Param::UInt(1))), "{gaps:?}");
    m.close();
}

/// `(instant, type, taille)` des images du segment `k` et rang de sa 1re image.
fn segment_frames(m: &dyn MediaFile, k: usize) -> Vec<(i64, ma_core::PictureType, u32)> {
    let (v, range) = (video(m), rows(m)[k].virt.clone());
    (0..frames(m))
        .map(|i| m.frame_info(v, i).unwrap().unwrap())
        .filter(|i| range.contains(&i.offset))
        .map(|i| (i.entry.pts, i.entry.picture, i.size))
        .collect()
}

/// Segment du milieu coupé dans son `mdat` (fichier court à l'origine) : ses échantillons
/// absents sont écartés, jamais lus dans le segment suivant ; un constat par piste sur ce
/// segment, sa boîte coupée ; les autres segments sont intacts.
#[ma_trace::covers("MP4.HLS.01", "MP4.CHECK.02", "MP4.PARSE.01")]
#[test]
fn segment_cut_in_its_mdat_does_not_borrow_from_the_next() {
    let whole = ref_variant(usize::MAX, |_| {});
    let whole = whole.indexed(0);
    let env = ref_variant(usize::MAX, |_| {});
    let path = env.tmp.as_ref().unwrap().path().join("seg3.m4s");
    let mut seg = std::fs::read(&path).unwrap();
    let top = ma_testkit::bmff::top_level(&seg);
    let mdat = top.iter().find(|b| &b.1 == b"mdat").unwrap();
    let mdat_at = mdat.0;
    seg.truncate(mdat.0 + mdat.2 / 2);
    std::fs::write(&path, seg).unwrap();
    let m = env.indexed(0);
    let rows = rows(&*m);
    // Aucun échantillon à cheval sur deux segments.
    let v = video(&*m);
    for i in 0..frames(&*m) {
        let f = m.frame_info(v, i).unwrap().unwrap();
        let r = rows.iter().find(|r| r.virt.contains(&f.offset)).unwrap();
        assert!(f.offset + u64::from(f.size) <= r.virt.end, "image {i}");
    }
    for k in 0..rows.len() {
        let (cut, all) = (segment_frames(&*m, k), segment_frames(&*whole, k));
        if k == 3 {
            assert!(!cut.is_empty() && cut.len() < all.len(), "{}", cut.len());
            assert_eq!(cut[..], all[..cut.len()]);
        } else {
            assert_eq!(cut, all, "segment {k}");
        }
    }
    let msgs = messages(&*m);
    let of = |id: &str| -> Vec<&StoredMessage> { msgs.iter().filter(|x| x.id == id).collect() };
    let boxes = of("mp4-box-truncated");
    assert_eq!(boxes.len(), 1, "{:?}", ids(&msgs));
    assert_eq!(boxes[0].offset, Some(rows[3].virt.start + mdat_at as u64));
    assert_eq!(param(boxes[0], "segment"), Some(&Param::UInt(3)));
    let lost = of("mp4-samples-beyond-segment");
    let tracks: Vec<_> = lost.iter().map(|x| param(x, "track")).collect();
    assert_eq!(
        tracks,
        [Some(&Param::UInt(1)), Some(&Param::UInt(2))],
        "{:?}",
        ids(&msgs)
    );
    assert!(
        lost.iter()
            .all(|x| param(x, "segment") == Some(&Param::UInt(3)))
    );
    let missing = segment_frames(&*whole, 3).len() - segment_frames(&*m, 3).len();
    assert_eq!(param(lost[0], "count"), Some(&Param::UInt(missing as u64)));
    assert_eq!(of("mp4-samples-beyond-file").len(), 0);
    assert_eq!(of("mp4-decl-sync-not-rap").len(), 0);
    m.close();
    whole.close();
}

/// Playlist I-frame (RFC 8216 §3.3 : la fin du `mdat`, après l'I-frame, peut manquer) : une image
/// par segment, sans message ; la même sans `EXT-X-I-FRAMES-ONLY` est coupée, et le dit.
#[ma_trace::covers("MP4.HLS.01")]
#[test]
fn iframes_only_segments_may_omit_the_end_of_their_mdat() {
    for iframes_only in [true, false] {
        let whole = ref_variant(usize::MAX, |_| {});
        let first: Vec<(u64, u32)> = {
            let m = whole.indexed(0);
            let v = video(&*m);
            let all: Vec<_> = (0..frames(&*m))
                .map(|i| m.frame_info(v, i).unwrap().unwrap())
                .collect();
            rows(&*m)
                .iter()
                .map(|r| {
                    let f = all.iter().find(|f| r.virt.contains(&f.offset)).unwrap();
                    (f.offset - r.virt.start, f.size)
                })
                .collect()
        };
        let dir = whole.tmp.as_ref().unwrap().path();
        for (k, (at, size)) in first.iter().enumerate() {
            let path = dir.join(format!("seg{k}.m4s"));
            let mut seg = std::fs::read(&path).unwrap();
            seg.truncate(usize::try_from(at + u64::from(*size)).unwrap());
            std::fs::write(&path, seg).unwrap();
        }
        if iframes_only {
            let path = dir.join("v.m3u8");
            let text = std::fs::read_to_string(&path).unwrap();
            let text = text.replacen("#EXT-X-MAP", "#EXT-X-I-FRAMES-ONLY\n#EXT-X-MAP", 1);
            std::fs::write(&path, text).unwrap();
        }
        let m = whole.indexed(0);
        let n = rows(&*m).len();
        assert_eq!(per_segment(&*m), vec![1; n]);
        let msgs = messages(&*m);
        let count = |id: &str| msgs.iter().filter(|x| x.id == id).count();
        if iframes_only {
            assert_eq!(count("mp4-box-truncated"), 0, "{:?}", ids(&msgs));
            assert_eq!(count("mp4-samples-beyond-segment"), 0, "{:?}", ids(&msgs));
        } else {
            assert_eq!(count("mp4-box-truncated"), n);
            assert_eq!(count("mp4-samples-beyond-segment"), 2 * n);
        }
        m.close();
    }
}

/// Init dont une grosse boîte précède le `moov` : l'init entier dépasse la limite de lecture,
/// il n'est pas chargé (`mp4-box-read-limit`, segment de l'init), la lecture continue.
#[test]
fn init_with_big_box_before_moov_not_loaded() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    let mut env = env(&spec);
    let path = env.fx.as_ref().unwrap().dir().join("v0/init1.mp4");
    let init = std::fs::read(&path).unwrap();
    let top = ma_testkit::bmff::top_level(&init);
    let moov = top.iter().find(|t| t.1 == *b"moov").unwrap().0;
    let mut big = init[..moov].to_vec();
    let free_len = 200 << 10;
    big.extend_from_slice(&u32::try_from(free_len).unwrap().to_be_bytes());
    big.extend_from_slice(b"free");
    big.resize(big.len() + free_len - 8, 0);
    big.extend_from_slice(&init[moov..]);
    std::fs::write(&path, big).unwrap();
    let limit = 64 << 10;
    env.registry = Registry::mvp().with_bmff(BmffReader {
        limits: Limits {
            max_box_bytes: limit,
            ..Limits::default()
        },
        ..BmffReader::default()
    });
    let m = env.indexed(0);
    let msgs = messages(&*m);
    let cut: Vec<&StoredMessage> = msgs
        .iter()
        .filter(|x| x.id == "mp4-box-read-limit")
        .collect();
    assert_eq!(cut.len(), 1, "{msgs:?}");
    assert_eq!(param(cut[0], "segment"), Some(&Param::UInt(3)));
    assert_eq!(param(cut[0], "limit"), Some(&Param::UInt(limit)));
    // Boîtes lues ensemble et leur taille totale (pas celle du seul `moov`).
    assert_eq!(
        param(cut[0], "box"),
        Some(&Param::Text("ftyp+free+moov".into()))
    );
    let total = std::fs::metadata(&path).unwrap().len();
    assert_eq!(param(cut[0], "size"), Some(&Param::UInt(total)));
    assert_eq!(frames(&*m), HLS_CMAF_FRAMES);
    m.close();
}
