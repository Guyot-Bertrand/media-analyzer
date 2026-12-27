//! Requêtes agrégées de l'onglet Boîtes (Tâche 17b de M8b) : carte des boîtes (`box_map`, G1),
//! entrelacement des pistes (`interleave`, G2), frise des fragments (`fragment_timeline`, G3),
//! groupes de l'arbre d'un fMP4 (`box_groups`, Q4 · B), « Aller à » (`box_goto`) et recherche
//! (`box_search`). Toutes bornées, jamais toutes les entrées d'une table en mémoire (UI.BOX.01).

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_custom, engine_with_ffmpeg, wait_index, wait_state};
use ma_core::Codec;
use ma_engine::TestHooks;
use ma_engine::api::{
    ApiError, BoxGroupKind, BoxPage, BoxScopeRef, BoxTarget, JobResult, JobState, MAX_SEARCH_HITS,
    MAX_TIMELINE_BLOCKS, Reply, SEARCH_PAGE, SessionId, SessionState,
};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples, find_boxes,
    shift_tfdt,
};
use ma_testkit::corpus_file;
use ma_testkit::hls::{HlsFixture, HlsSpec};

/// Valeur d'une réponse, attendue si elle est différée.
fn value<T>(
    t: &TestEngine,
    reply: Result<Reply<T>, ApiError>,
    into: fn(JobResult) -> Option<T>,
) -> T {
    match reply.expect("réponse") {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(session, job) {
                    Ok(a) => return into(a.value).expect("variante du résultat"),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

/// Issue d'une réponse (valeur ou erreur), attendue si elle est différée.
fn outcome<T>(t: &TestEngine, reply: Result<Reply<T>, ApiError>) -> Result<(), ApiError> {
    match reply? {
        Reply::Ready { .. } => Ok(()),
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(session, job) {
                    Ok(_) => return Ok(()),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
}

fn indexed_in(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

fn write(t: &TestEngine, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = t.files.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn boxes(t: &TestEngine, s: SessionId, scope: BoxScopeRef, path: &[u32]) -> BoxPage {
    value(
        t,
        t.boxes(s, scope, path.to_vec(), None),
        JobResult::into_boxes,
    )
}

fn rank(page: &BoxPage, kind: &str) -> u32 {
    u32::try_from(
        page.boxes
            .iter()
            .position(|b| b.kind == kind)
            .unwrap_or_else(|| panic!("{kind} absente")),
    )
    .unwrap()
}

/// Type et offset de la boîte au chemin `path` (par son détail).
fn kind_at(t: &TestEngine, s: SessionId, scope: BoxScopeRef, path: &[u32]) -> (String, u64) {
    let d = value(
        t,
        t.box_detail(s, scope, path.to_vec(), 0, 1),
        JobResult::into_box_detail,
    );
    (d.kind, d.offset)
}

/// `es_h264` aux unités coupées à 200 octets.
fn short_h264() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in ma_testkit::annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    short
}

/// Piste vidéo `track_id` de `frames` images de `duration` ticks à 90 kHz.
fn video_track(track_id: u32, frames: usize, duration: u32) -> TrackSpec {
    let (config, base) = es_samples(&short_h264(), Codec::H264, 4, duration);
    TrackSpec {
        track_id,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        }],
        samples: base.iter().cycle().take(frames).cloned().collect(),
        edits: Vec::new(),
        length_size: 4,
    }
}

/// fMP4 de `frames` images de `duration` ticks, `per_fragment` par fragment, `tfdt` ou non.
fn fmp4_with(frames: usize, per_fragment: u32, duration: u32, tfdt: bool) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6", *b"cmfc"])),
        movie_timescale: 1000,
        tracks: vec![video_track(1, frames, duration)],
        layout: Layout::Fragmented {
            samples_per_fragment: per_fragment,
            sidx: false,
            styp: Some(vec![*b"msdh", *b"msix"]),
            tfdt,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

fn fmp4(frames: usize, per_fragment: u32) -> Vec<u8> {
    fmp4_with(frames, per_fragment, 3600, true)
}

fn plain_mp4(tracks: Vec<TrackSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

// ------------------------------------------------------------------ source comptée

struct Counted {
    inner: ma_io::FileSource,
    reads: Arc<Mutex<Vec<(u64, usize)>>>,
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.inner.len()
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((offset, buf.len()));
        self.inner.read_at(offset, buf)
    }
}

impl std::fmt::Debug for Counted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Counted")
    }
}

impl SourceImpl for Counted {
    fn check_unchanged(&self) -> Result<(), IoError> {
        self.inner.check_unchanged()
    }
    fn locality(&self) -> Locality {
        Locality::Local
    }
}

struct Counting(Arc<Mutex<Vec<(u64, usize)>>>);

impl Resolver for Counting {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        match FsResolver.open(loc)? {
            Source::File(f) => Ok(Source::Http(Arc::new(Counted {
                inner: f,
                reads: Arc::clone(&self.0),
            }))),
            other => Ok(other),
        }
    }
}

/// Octets lus dans `range`.
fn read_inside(reads: &Mutex<Vec<(u64, usize)>>, range: &std::ops::Range<u64>) -> u64 {
    reads
        .lock()
        .unwrap()
        .iter()
        .map(|&(o, n)| {
            let end = o + n as u64;
            end.min(range.end).saturating_sub(o.max(range.start))
        })
        .sum()
}

// ------------------------------------------------------------------ G1 : carte

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn box_map_top_and_levels() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("mp4_h264_aac");
    let s = indexed_in(&t, &path);
    let file = BoxScopeRef::File;
    let top = boxes(&t, s, file, &[]);
    let moov = rank(&top, "moov");
    let moov_page = boxes(&t, s, file, &[moov]);
    let trak = rank(&moov_page, "trak");
    let trak_page = boxes(&t, s, file, &[moov, trak]);
    let mdia = rank(&trak_page, "mdia");
    let mdia_page = boxes(&t, s, file, &[moov, trak, mdia]);
    let map = value(
        &t,
        t.box_map(s, file, vec![moov, trak, mdia]),
        JobResult::into_box_map,
    );
    assert_eq!(map.total, std::fs::metadata(&path).unwrap().len());
    assert!(!map.truncated);
    let same = |blocks: &[ma_engine::api::BoxMapBlock], page: &BoxPage| {
        let got: Vec<(Vec<u32>, String, u64, u64)> = blocks
            .iter()
            .map(|b| (b.path.clone(), b.kind.clone(), b.offset, b.size))
            .collect();
        let want: Vec<(Vec<u32>, String, u64, u64)> = page
            .boxes
            .iter()
            .map(|b| (b.path.clone(), b.kind.clone(), b.offset, b.size))
            .collect();
        assert_eq!(got, want);
    };
    same(&map.top, &top);
    assert_eq!(map.levels.len(), 3, "un étage par boîte du chemin");
    same(&map.levels[0], &moov_page);
    same(&map.levels[1], &trak_page);
    same(&map.levels[2], &mdia_page);
    // Offsets et tailles du 1er niveau : ceux du fichier.
    let bytes = std::fs::read(&path).unwrap();
    let want: Vec<(u64, String, u64)> = ma_testkit::bmff::top_level(&bytes)
        .into_iter()
        .map(|(o, k, n)| (o as u64, String::from_utf8_lossy(&k).into_owned(), n as u64))
        .collect();
    let got: Vec<(u64, String, u64)> = map
        .top
        .iter()
        .map(|b| (b.offset, b.kind.clone(), b.size))
        .collect();
    assert_eq!(got, want);
    // Chemin vide : le 1er niveau seul ; chemin invalide : refusé.
    let flat = value(&t, t.box_map(s, file, Vec::new()), JobResult::into_box_map);
    assert!(flat.levels.is_empty(), "{:?}", flat.levels);
    assert!(matches!(
        outcome(&t, t.box_map(s, file, vec![9_999])),
        Err(ApiError::InvalidRequest { .. })
    ));
}

// ------------------------------------------------------------------ G2 : entrelacement

#[test]
fn interleave_by_30s_from_tables() {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let t = engine_custom(
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(Counting(Arc::clone(&reads))),
        TestHooks::default(),
    );
    common::analyses_on_demand(&t);
    // 95 s, deux pistes d'échantillons d'une demi-seconde (190 chacune) ; tailles différentes.
    let a = video_track(1, 190, 45_000);
    let mut b = video_track(2, 190, 45_000);
    for (i, x) in b.samples.iter_mut().enumerate() {
        x.data.extend(std::iter::repeat_n(0u8, i % 7));
    }
    let sums: Vec<u64> = [&a, &b]
        .iter()
        .map(|t| t.samples.iter().map(|x| x.data.len() as u64).sum())
        .collect();
    let bytes = plain_mp4(vec![a, b]);
    let path = write(&t, "two.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let (mdat_at, mdat_size) = find_boxes(&bytes, &[*b"mdat"])[0];
    std::thread::sleep(Duration::from_millis(200));
    reads.lock().unwrap().clear();
    let il = value(&t, t.interleave(s), JobResult::into_interleave);
    assert!((il.slice_s - 30.0).abs() < f64::EPSILON);
    assert!(!il.truncated);
    let starts: Vec<f64> = il.slices.iter().map(|x| x.start_s).collect();
    assert_eq!(starts, [0.0, 30.0, 60.0, 90.0]);
    for (k, track) in [1u32, 2].iter().enumerate() {
        let total: u64 = il
            .slices
            .iter()
            .flat_map(|x| &x.bytes)
            .filter(|(id, _)| id == track)
            .map(|(_, n)| n)
            .sum();
        assert_eq!(total, sums[k], "piste {track}");
    }
    for x in &il.slices {
        assert!(x.first_offset < x.end_offset, "{x:?}");
        assert!(
            x.first_offset >= mdat_at as u64 + 8 && x.end_offset <= (mdat_at + mdat_size) as u64
        );
    }
    let payload = (mdat_at as u64 + 8)..(mdat_at + mdat_size) as u64;
    assert_eq!(
        read_inside(&reads, &payload),
        0,
        "octets du mdat lus : {:?}",
        reads.lock().unwrap()
    );
    // fMP4 : vide.
    let path = write(&t, "frag.mp4", &fmp4(50, 10));
    let s = indexed_in(&t, &path);
    let il = value(&t, t.interleave(s), JobResult::into_interleave);
    assert!(il.slices.is_empty(), "{:?}", il.slices);
}

/// Tables hostiles : un `stco` qui annonce plus d'entrées que sa taille n'en contient, un
/// `stsc` à 4 milliards d'échantillons par morceau ; l'entrelacement s'arrête, dit la coupe et
/// rend vite.
#[test]
fn interleave_hostile_tables_are_cut() {
    let t = engine_with_ffmpeg();
    let mut bytes = plain_mp4(vec![
        video_track(1, 190, 45_000),
        video_track(2, 190, 45_000),
    ]);
    let stbl = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];
    let stco = find_boxes(&bytes, &[stbl.as_slice(), &[*b"stco"]].concat())[0].0;
    ma_testkit::bmff::patch_u32(&mut bytes, stco + 12, u32::MAX);
    let stsc = find_boxes(&bytes, &[stbl.as_slice(), &[*b"stsc"]].concat())[1].0;
    ma_testkit::bmff::patch_u32(&mut bytes, stsc + 20, u32::MAX);
    let path = write(&t, "hostile.mp4", &bytes);
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let t0 = Instant::now();
    let il = value(&t, t.interleave(s), JobResult::into_interleave);
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
    assert!(il.truncated);
    assert!(il.slices.len() <= 4, "{}", il.slices.len());
}

// ------------------------------------------------------------------ G3 : frise

/// Variante fMP4 (fixture locale) indexée.
fn variant(spec: &HlsSpec) -> (HlsFixture, TestEngine, SessionId) {
    let fx = HlsFixture::build(spec);
    let t = engine_with_ffmpeg();
    let id = t.open(&fx.dir().join(fx.master()), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(id));
    let next = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(next));
    wait_index(&t, &t.rx);
    (fx, t, next)
}

#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn fragment_timeline_gaps_and_overlaps() {
    // +40 ms au segment 4 (timescale 12 800).
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.tfdt_shift.push(((0, 4), 512));
    let (_fx, t, s) = variant(&spec);
    let tl = value(
        &t,
        t.fragment_timeline(s, None, None),
        JobResult::into_fragment_timeline,
    );
    assert!(tl.aggregates.is_empty(), "{:?}", tl.aggregates);
    let segs: Vec<Option<u32>> = tl.blocks.iter().map(|b| b.segment).collect();
    for k in 0..5 {
        assert!(segs.contains(&Some(k)), "segment {k} : {segs:?}");
    }
    let first_of = |k: u32| tl.blocks.iter().find(|b| b.segment == Some(k)).unwrap();
    let g = first_of(4).gap_s.expect("écart du segment 4");
    assert!((g - 0.04).abs() < 0.002, "écart {g}");
    assert_eq!(first_of(0).gap_s, None, "pas de précédent");
    for b in tl.blocks.iter().filter(|b| b.segment != Some(4)).skip(1) {
        let g = b.gap_s.expect("écart");
        assert!(g.abs() < 0.002, "{b:?}");
    }
    assert!(
        tl.blocks
            .iter()
            .all(|b| b.tfdt_s.is_some() && b.duration_s.is_some())
    );
    assert!(tl.blocks.iter().all(|b| b.track == 1 && !b.reconstructed));
    assert!(tl.blocks[0].rap);
    // Fenêtre : seulement les fragments qui la recoupent.
    let start = first_of(2).tfdt_s.unwrap();
    let w = value(
        &t,
        t.fragment_timeline(s, Some(start), Some(start + 0.01)),
        JobResult::into_fragment_timeline,
    );
    assert!(w.blocks.iter().all(|b| b.segment == Some(2)), "{w:?}");
    assert!(!w.blocks.is_empty(), "{:?}", w.blocks);
}

/// Segments reconstitués : marqués dans la frise.
#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn fragment_timeline_marks_reconstructed() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.window = Some((2, 4));
    let fx = HlsFixture::build(&spec);
    let server = ma_testkit::http::TestServer::start(fx.dir().to_owned());
    let t = engine_with_ffmpeg();
    let id = t
        .open_url(server.url(fx.master()).as_str())
        .expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(id));
    let id = t.reconstruct(id, 0).expect("reconstruct");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(id));
    wait_index(&t, &t.rx);
    let tl = value(
        &t,
        t.fragment_timeline(id, None, None),
        JobResult::into_fragment_timeline,
    );
    assert!(tl.blocks.iter().any(|b| b.reconstructed), "{tl:?}");
    assert!(tl.blocks.iter().any(|b| !b.reconstructed), "{tl:?}");
}

#[test]
fn fragment_timeline_aggregated_beyond_cap() {
    let t = engine_with_ffmpeg();
    let path = write(&t, "many.mp4", &fmp4(40_000, 1));
    let s = indexed_in(&t, &path);
    let tl = value(
        &t,
        t.fragment_timeline(s, None, None),
        JobResult::into_fragment_timeline,
    );
    assert_eq!(tl.blocks.len(), MAX_TIMELINE_BLOCKS as usize);
    assert!(!tl.aggregates.is_empty(), "{:?}", tl.aggregates);
    assert!(tl.aggregates.len() <= MAX_TIMELINE_BLOCKS as usize);
    let rest: u32 = tl.aggregates.iter().map(|a| a.fragments).sum();
    assert_eq!(u32::try_from(tl.blocks.len()).unwrap() + rest, 40_000);
    let last = tl.blocks.last().unwrap().tfdt_s.unwrap();
    let mut prev = last;
    for a in &tl.aggregates {
        assert!(a.from_s <= a.to_s && a.from_s >= prev - 1e-6, "{a:?}");
        assert_eq!((a.gaps, a.overlaps, a.emsg), (0, 0, 0));
        prev = a.to_s;
    }
    assert!(tl.blocks.iter().all(|b| b.segment.is_none()));
    assert!(tl.blocks[0].rap && !tl.blocks.iter().all(|b| b.rap));
    // Fenêtre étroite : des blocs seulement.
    let w = value(
        &t,
        t.fragment_timeline(s, Some(100.0), Some(101.0)),
        JobResult::into_fragment_timeline,
    );
    assert!(w.aggregates.is_empty(), "{:?}", w.aggregates);
    assert!((24..=27).contains(&w.blocks.len()), "{}", w.blocks.len());
}

// ------------------------------------------------------------------ Q4 · B : groupes

#[test]
fn box_groups_by_hour_then_10min() {
    let t = engine_with_ffmpeg();
    // 1 100 fragments d'une image de 4 s : 4 400 s.
    let path = write(&t, "long.mp4", &fmp4_with(1_100, 1, 360_000, true));
    let s = indexed_in(&t, &path);
    let file = BoxScopeRef::File;
    let g = value(&t, t.box_groups(s, file, None), JobResult::into_box_groups);
    let shape: Vec<(BoxGroupKind, u32, u32)> = g
        .groups
        .iter()
        .map(|x| (x.kind, x.first, x.count))
        .collect();
    assert_eq!(
        shape,
        [(BoxGroupKind::Hour, 0, 900), (BoxGroupKind::Hour, 900, 200)]
    );
    let d = g.groups[1].start_s.unwrap() - g.groups[0].start_s.unwrap();
    assert!((d - 3600.0).abs() < 1e-6, "{d}");
    let sub = value(
        &t,
        t.box_groups(s, file, Some(0)),
        JobResult::into_box_groups,
    );
    assert_eq!(sub.groups.len(), 6);
    assert!(
        sub.groups
            .iter()
            .all(|x| x.kind == BoxGroupKind::TenMinutes && x.count == 150)
    );
    assert_eq!(sub.groups[5].first, 750);
    let sub = value(
        &t,
        t.box_groups(s, file, Some(1)),
        JobResult::into_box_groups,
    );
    let shape: Vec<(u32, u32)> = sub.groups.iter().map(|x| (x.first, x.count)).collect();
    assert_eq!(shape, [(900, 150), (1_050, 50)]);
    // Un segment, un groupe inconnu n'ont pas de groupe.
    let none = value(
        &t,
        t.box_groups(s, file, Some(7)),
        JobResult::into_box_groups,
    );
    assert!(none.groups.is_empty(), "{:?}", none.groups);
    let seg = value(
        &t,
        t.box_groups(s, BoxScopeRef::Segment { index: 0 }, None),
        JobResult::into_box_groups,
    );
    assert!(seg.groups.is_empty(), "{:?}", seg.groups);
    // MP4 non fragmenté, fMP4 court : pas de groupe.
    let path = write(&t, "plain.mp4", &plain_mp4(vec![video_track(1, 50, 3600)]));
    let s = indexed_in(&t, &path);
    let g = value(&t, t.box_groups(s, file, None), JobResult::into_box_groups);
    assert!(g.groups.is_empty(), "{:?}", g.groups);
    let path = write(&t, "short.mp4", &fmp4(500, 1));
    let s = indexed_in(&t, &path);
    let g = value(&t, t.box_groups(s, file, None), JobResult::into_box_groups);
    assert!(g.groups.is_empty(), "{:?}", g.groups);
}

#[test]
fn box_groups_by_1000_without_tfdt() {
    let t = engine_with_ffmpeg();
    let path = write(&t, "notfdt.mp4", &fmp4_with(2_500, 1, 3600, false));
    let s = indexed_in(&t, &path);
    let g = value(
        &t,
        t.box_groups(s, BoxScopeRef::File, None),
        JobResult::into_box_groups,
    );
    let shape: Vec<(BoxGroupKind, u32, u32, Option<f64>)> = g
        .groups
        .iter()
        .map(|x| (x.kind, x.first, x.count, x.start_s))
        .collect();
    assert_eq!(
        shape,
        [
            (BoxGroupKind::Count, 0, 1_000, None),
            (BoxGroupKind::Count, 1_000, 1_000, None),
            (BoxGroupKind::Count, 2_000, 500, None),
        ]
    );
    // LED : pire gravité des messages placés dans les fragments du groupe (`tfdt` absent).
    assert_eq!(g.groups[0].led, Some(ma_engine::api::Severity::Error));
}

// ------------------------------------------------------------------ Aller à

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn box_goto_offset_and_time() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("mp4_h264_aac");
    let bytes = std::fs::read(&path).unwrap();
    let s = indexed_in(&t, &path);
    let file = BoxScopeRef::File;
    let goto = |s: SessionId, target: BoxTarget| {
        value(&t, t.box_goto(s, file, target), JobResult::into_box_goto).map(|l| l.path)
    };
    let (stsz_at, _) = find_boxes(
        &bytes,
        &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsz"],
    )[0];
    let p = goto(
        s,
        BoxTarget::Offset {
            offset: stsz_at as u64 + 10,
        },
    )
    .expect("chemin");
    assert_eq!(p.len(), 6, "{p:?}");
    assert_eq!(
        kind_at(&t, s, file, &p),
        ("stsz".to_owned(), stsz_at as u64)
    );
    let (mdat_at, _) = find_boxes(&bytes, &[*b"mdat"])[0];
    let p = goto(
        s,
        BoxTarget::Offset {
            offset: mdat_at as u64 + 100,
        },
    )
    .expect("chemin");
    assert_eq!(kind_at(&t, s, file, &p).0, "mdat");
    assert_eq!(
        goto(
            s,
            BoxTarget::Offset {
                offset: bytes.len() as u64
            }
        ),
        None
    );
    // Instant d'un MP4 non fragmenté : aucun fragment.
    assert_eq!(goto(s, BoxTarget::Time { time_s: 1.0 }), None);
    // fMP4 : le `moof` du fragment qui contient l'instant.
    let frag = fmp4(50, 10);
    let path = write(&t, "frag.mp4", &frag);
    let s = indexed_in(&t, &path);
    let moofs = find_boxes(&frag, &[*b"moof"]);
    let first = value(
        &t,
        t.fragment_timeline(s, None, None),
        JobResult::into_fragment_timeline,
    )
    .blocks[1]
        .tfdt_s
        .unwrap();
    let p = goto(
        s,
        BoxTarget::Time {
            time_s: first + 0.1,
        },
    )
    .expect("chemin");
    assert_eq!(p.len(), 1);
    assert_eq!(
        kind_at(&t, s, file, &p),
        ("moof".to_owned(), moofs[1].0 as u64)
    );
    assert_eq!(goto(s, BoxTarget::Time { time_s: 10_000.0 }), None);
}

// ------------------------------------------------------------------ recherche

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn box_search_type_and_with_message() {
    let t = engine_with_ffmpeg();
    let file = BoxScopeRef::File;
    let path = corpus_file("mp4_h264_aac");
    let s = indexed_in(&t, &path);
    let search = |s: SessionId, kind: Option<&str>, with_message: bool, from: u32| {
        value(
            &t,
            t.box_search(s, file, kind.map(str::to_owned), with_message, from),
            JobResult::into_box_search,
        )
    };
    let p = search(s, Some("stsz"), false, 0);
    assert_eq!((p.total, p.capped), (2, false));
    for h in &p.hits {
        assert_eq!(kind_at(&t, s, file, h).0, "stsz");
    }
    assert_eq!(search(s, Some("trak"), false, 0).total, 2);
    assert_eq!(search(s, Some("zzzz"), false, 0).total, 0);
    // Pages de `SEARCH_PAGE`.
    let path = write(&t, "many.mp4", &fmp4(450, 1));
    let s = indexed_in(&t, &path);
    let p = search(s, Some("moof"), false, 0);
    assert_eq!(p.total, 450);
    assert_eq!(p.hits.len(), SEARCH_PAGE as usize);
    let last = search(s, Some("moof"), false, 400);
    assert_eq!(last.hits.len(), 50);
    assert_eq!(kind_at(&t, s, file, &last.hits[0]).0, "moof");
    // `ftyp`, `moov`, puis `styp`, `moof`, `mdat` par fragment.
    assert_eq!(last.hits[0], vec![p.hits[0][0] + 400 * 3]);
    // Avec un message : `tfdt` décalé au fragment 3 (message au `moof`).
    let mut bytes = fmp4(50, 10);
    shift_tfdt(&mut bytes, 3, 9_000);
    let path = write(&t, "gap.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let all = search(s, None, true, 0);
    assert!(all.total >= 1, "{all:?}");
    for h in &all.hits {
        let d = value(
            &t,
            t.box_detail(s, file, h.clone(), 0, 1),
            JobResult::into_box_detail,
        );
        assert!(d.message.is_some(), "{h:?} : {d:?}");
    }
    let moof = search(s, Some("moof"), true, 0);
    assert!(moof.total >= 1 && moof.total <= all.total, "{moof:?}");
    let moofs = find_boxes(&bytes, &[*b"moof"]);
    let at: Vec<u64> = moof
        .hits
        .iter()
        .map(|h| kind_at(&t, s, file, h))
        .inspect(|(k, _)| assert_eq!(k, "moof"))
        .map(|(_, o)| o)
        .collect();
    assert!(at.contains(&(moofs[3].0 as u64)), "{at:?}");
    // Sans message, le 1er `moof` n'est pas rendu.
    assert!(!at.contains(&(moofs[0].0 as u64)), "{at:?}");
}

#[test]
fn box_search_cancellable() {
    let t = engine_with_ffmpeg();
    let mut bytes = plain_mp4(vec![video_track(1, 50, 3600)]);
    for _ in 0..100_000 {
        bytes.extend([0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    }
    let path = write(&t, "many_boxes.mp4", &bytes);
    let s = indexed_in(&t, &path);
    // Plafond des occurrences.
    let p = value(
        &t,
        t.box_search(s, BoxScopeRef::File, Some("free".to_owned()), false, 0),
        JobResult::into_box_search,
    );
    assert_eq!((p.total, p.capped), (MAX_SEARCH_HITS, true));
    // Différée et annulable en moins de 500 ms.
    match t
        .box_search(s, BoxScopeRef::File, Some("zzzz".to_owned()), false, 0)
        .expect("box_search")
    {
        Reply::Ready { .. } => {}
        Reply::Deferred { job, .. } => {
            let t0 = Instant::now();
            t.cancel_job(s, job).unwrap();
            loop {
                let jobs = t.jobs(s).unwrap().value;
                let done = jobs
                    .jobs
                    .iter()
                    .find(|j| j.job == job)
                    .is_none_or(|j| !matches!(j.state, JobState::Running | JobState::Pending));
                if done {
                    break;
                }
                assert!(t0.elapsed() < Duration::from_millis(500));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

// ------------------------------------------------------------------ arbre groupé (tour 1)

fn boxes_from(t: &TestEngine, s: SessionId, path: &[u32], from: u32) -> BoxPage {
    value(
        t,
        t.boxes(s, BoxScopeRef::File, path.to_vec(), Some(from)),
        JobResult::into_boxes,
    )
}

/// 1 100 fragments d'une image de 4 s (`styp`, `moof`, `mdat`) puis un `mfra` (son offset),
/// indexé.
fn long_with_mfra(t: &TestEngine) -> (Vec<u8>, u64, SessionId) {
    let mut bytes = fmp4_with(1_100, 1, 360_000, true);
    let mfra_at = bytes.len() as u64;
    bytes.extend([0, 0, 0, 24, b'm', b'f', b'r', b'a']);
    bytes.extend([0, 0, 0, 16, b'm', b'f', b'r', b'o', 0, 0, 0, 0, 0, 0, 0, 24]);
    let path = write(t, "long_mfra.mp4", &bytes);
    let s = indexed_in(t, &path);
    (bytes, mfra_at, s)
}

/// Arbre groupé constructible : plages de rangs des groupes, occurrences de la recherche
/// placées (offset, fragment), 1er niveau listé au-delà de `MAX_LIST` (`mfra` final).
#[ma_trace::covers("UI.BOX.01")]
#[test]
fn grouped_tree_places_hits_beyond_rank_2000() {
    let t = engine_with_ffmpeg();
    let (bytes, mfra_at, s) = long_with_mfra(&t);
    let file = BoxScopeRef::File;
    let top = boxes(&t, s, file, &[]);
    assert!(top.truncated, "plus de 2 000 boîtes de 1er niveau");
    // Groupes : rangs de 1er niveau `first_rank..end_rank` (`ftyp`, `moov`, puis 3 par fragment).
    let g = value(&t, t.box_groups(s, file, None), JobResult::into_box_groups);
    let ranks: Vec<(Option<u32>, Option<u32>)> = g
        .groups
        .iter()
        .map(|x| (x.first_rank, x.end_rank))
        .collect();
    assert_eq!(
        ranks,
        [
            (Some(2), Some(2 + 900 * 3)),
            (Some(2 + 900 * 3), Some(2 + 1_100 * 3))
        ]
    );
    // Sous-groupes : plages incluses.
    let sub = value(
        &t,
        t.box_groups(s, file, Some(1)),
        JobResult::into_box_groups,
    );
    assert_eq!(sub.groups[0].first_rank, Some(2 + 900 * 3));
    assert_eq!(sub.groups[1].end_rank, Some(2 + 1_100 * 3));
    // Après le dernier groupe : le `mfra`, listé à partir de son rang.
    let tail = boxes_from(&t, s, &[], 2 + 1_100 * 3);
    assert!(!tail.truncated);
    let kinds: Vec<(&str, &[u32], u64)> = tail
        .boxes
        .iter()
        .map(|b| (b.kind.as_str(), b.path.as_slice(), b.offset))
        .collect();
    assert_eq!(kinds, [("mfra", &[2 + 1_100 * 3][..], mfra_at)]);
    // Recherche `tfdt` : occurrence 1 000 (fragment 1 000, rang 3 003), placée.
    let page = value(
        &t,
        t.box_search(s, file, Some("tfdt".to_owned()), false, 1_000),
        JobResult::into_box_search,
    );
    assert_eq!(page.total, 1_100);
    assert_eq!(page.places.len(), page.hits.len());
    let hit = &page.hits[0];
    let place = page.places[0];
    assert_eq!(hit[0], 2 + 1_000 * 3 + 1, "{hit:?}");
    assert_eq!(place.fragment, Some(1_000));
    let tfdts = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfdt"]);
    assert_eq!(place.offset, tfdts[1_000].0 as u64);
    // Son groupe (par le fragment), puis l'arbre : page du groupe, puis le chemin.
    let group = g
        .groups
        .iter()
        .find(|x| (x.first..x.first + x.count).contains(&1_000))
        .unwrap();
    assert_eq!(group.index, 1);
    let (first_rank, end_rank) = (group.first_rank.unwrap(), group.end_rank.unwrap());
    assert!((first_rank..end_rank).contains(&hit[0]));
    let page_of_group = boxes_from(&t, s, &[], first_rank);
    assert_eq!(page_of_group.boxes[0].path, vec![first_rank]);
    let moof = page_of_group
        .boxes
        .iter()
        .find(|x| x.path == [hit[0]])
        .expect("moof de l'occurrence dans la page du groupe");
    assert_eq!(moof.kind, "moof");
    assert_eq!(kind_at(&t, s, file, hit), ("tfdt".to_owned(), place.offset));
    // Le `mfra` est aussi trouvé par la recherche, hors de tout fragment.
    let m = value(
        &t,
        t.box_search(s, file, Some("mfra".to_owned()), false, 0),
        JobResult::into_box_search,
    );
    assert_eq!(m.hits, [vec![2 + 1_100 * 3]]);
    assert_eq!(m.places[0].offset, mfra_at);
    assert_eq!(m.places[0].fragment, None);
}

/// « Aller à » placé : un instant du 2e groupe (rang retenu à l'indexation), un offset dans un
/// `mdat` au-delà du rang 2 000, dans le `mfra` final.
#[ma_trace::covers("UI.BOX.01")]
#[test]
fn grouped_tree_goto_places_target() {
    let t = engine_with_ffmpeg();
    let (bytes, mfra_at, s) = long_with_mfra(&t);
    let file = BoxScopeRef::File;
    let moofs = find_boxes(&bytes, &[*b"moof"]);
    let tl = value(
        &t,
        t.fragment_timeline(s, None, None),
        JobResult::into_fragment_timeline,
    );
    let time_s = tl.blocks[1_050].tfdt_s.unwrap() + 0.5;
    let at = value(
        &t,
        t.box_goto(s, file, BoxTarget::Time { time_s }),
        JobResult::into_box_goto,
    )
    .expect("cible");
    assert_eq!(at.fragment, Some(1_050));
    assert_eq!(at.path, vec![2 + 1_050 * 3 + 1]);
    assert_eq!(at.offset, moofs[1_050].0 as u64);
    let mdats = find_boxes(&bytes, &[*b"mdat"]);
    let at = value(
        &t,
        t.box_goto(
            s,
            file,
            BoxTarget::Offset {
                offset: mdats[1_099].0 as u64 + 9,
            },
        ),
        JobResult::into_box_goto,
    )
    .expect("cible");
    assert_eq!(at.path, vec![2 + 1_099 * 3 + 2]);
    assert_eq!(
        (at.offset, at.fragment),
        (mdats[1_099].0 as u64, Some(1_099))
    );
    let at = value(
        &t,
        t.box_goto(
            s,
            file,
            BoxTarget::Offset {
                offset: mfra_at + 10,
            },
        ),
        JobResult::into_box_goto,
    )
    .expect("cible");
    assert_eq!(at.path, vec![2 + 1_100 * 3, 0]);
    assert_eq!((at.offset, at.fragment), (mfra_at + 8, None));
}

/// Carte des boîtes d'un segment (pas le 1er) qui finit par une boîte de taille 64 bits
/// `u64::MAX` : plages bornées à la portée, sans débordement.
#[test]
fn box_map_huge_box_in_later_segment() {
    let fx = HlsFixture::build(&HlsSpec::fmp4("hls_cmaf", 1, 3));
    let seg = fx.dir().join(fx.segment(0, 2));
    let mut bytes = std::fs::read(&seg).unwrap();
    bytes.extend([0, 0, 0, 1, b'f', b'r', b'e', b'e']);
    bytes.extend(u64::MAX.to_be_bytes());
    bytes.extend([0u8; 32]);
    std::fs::write(&seg, &bytes).unwrap();
    let t = engine_with_ffmpeg();
    let id = t.open(&fx.dir().join(fx.master()), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(id));
    let s = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let scope = BoxScopeRef::Segment { index: 2 };
    let map = value(&t, t.box_map(s, scope, Vec::new()), JobResult::into_box_map);
    let free = map.top.last().expect("boîtes");
    assert_eq!(free.kind, "free");
    assert_eq!(free.offset, (bytes.len() - 48) as u64);
    assert_eq!(map.total, bytes.len() as u64);
}

/// `from` au niveau enfant : page à partir du rang, rang énorme ⇒ page vide (filles sautées
/// sans être gardées, `max_boxes` appliqué).
#[test]
fn boxes_from_child_level() {
    let t = engine_with_ffmpeg();
    let s = indexed_in(&t, &corpus_file("mp4_h264_aac"));
    let file = BoxScopeRef::File;
    let moov = rank(&boxes(&t, s, file, &[]), "moov");
    let all = boxes(&t, s, file, &[moov]);
    let page = boxes_from(&t, s, &[moov], 1);
    assert!(!page.truncated);
    let paths: Vec<Vec<u32>> = page.boxes.iter().map(|b| b.path.clone()).collect();
    let want: Vec<Vec<u32>> = all.boxes[1..].iter().map(|b| b.path.clone()).collect();
    assert_eq!(paths, want);
    for from in [u32::try_from(all.boxes.len()).unwrap(), u32::MAX] {
        let none = boxes_from(&t, s, &[moov], from);
        assert!(
            none.boxes.is_empty() && !none.truncated,
            "{from} : {none:?}"
        );
    }
}
