//! API MP4 du moteur (Tâche 17 de M8b) : arbre de structure MP4 (`bmff`, `moov`, `track:<id>`,
//! `init:<k>`), boîtes d'un niveau (`boxes`), détail d'une boîte par le registre (`box_detail`),
//! octets d'une boîte (`box_bytes`), résumé (`mp4_summary`), échantillon d'une image
//! (`FrameData::mp4`), désignation du segment d'initialisation d'un fragment seul
//! (`set_init_segment`), position d'un message dans l'arbre des boîtes (F25).

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_custom, engine_with_ffmpeg, wait_index, wait_state};
use ma_core::Codec;
use ma_engine::TestHooks;
use ma_engine::api::{
    ApiError, AudioCodecName, BmffKindName, BoxKnownName, BoxPage, BoxScopeRef, BoxStateName,
    BoxView, FamilyName, JobResult, JobState, MAX_BOX_ENTRIES, MAX_BOX_PAGE, NodeKind, ParamValue,
    Reply, ReportFilter, ReportFrom, RequestField, SegmentUnit, SegmentUnitKind, SessionId,
    SessionState, StreamKindName, StructureNode, UnsupportedReason,
};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{FsResolver, Location, Resolver};
use ma_store::MessageFilter;
use ma_testkit::bmff::{
    DefaultsIn, EditSpec, Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples,
    find_boxes, patch_u32, shift_tfdt, top_level,
};
use ma_testkit::{corpus_annex, corpus_dir, corpus_file};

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

/// Ouvre `path`, attend `Ready` et la fin de l'indexation.
fn indexed_in(t: &TestEngine, path: &Path) -> SessionId {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

fn indexed(path: &Path) -> (TestEngine, SessionId) {
    let t = engine_with_ffmpeg();
    let s = indexed_in(&t, path);
    (t, s)
}

fn find<'a>(n: &'a StructureNode, id: &str) -> Option<&'a StructureNode> {
    if n.id == id {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, id))
}

fn all_ids(n: &StructureNode, out: &mut Vec<String>) {
    out.push(n.id.clone());
    for c in &n.children {
        all_ids(c, out);
    }
}

fn boxes(t: &TestEngine, s: SessionId, scope: BoxScopeRef, path: &[u32]) -> BoxPage {
    value(
        t,
        t.boxes(s, scope, path.to_vec(), None),
        JobResult::into_boxes,
    )
}

/// Rang de la 1re boîte de type `kind` d'une page.
fn rank(page: &BoxPage, kind: &str) -> u32 {
    u32::try_from(
        page.boxes
            .iter()
            .position(|b| b.kind == kind)
            .unwrap_or_else(|| panic!("{kind} absente : {:?}", kinds(page))),
    )
    .unwrap()
}

fn kinds(page: &BoxPage) -> Vec<String> {
    page.boxes.iter().map(|b| b.kind.clone()).collect()
}

fn fourcc(k: [u8; 4]) -> String {
    String::from_utf8_lossy(&k).into_owned()
}

/// `es_h264` aux unités coupées à 200 octets (le découpeur ne lit que les en-têtes).
fn short_h264() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in ma_testkit::annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    short
}

fn video_track(frames: usize) -> TrackSpec {
    let (config, base) = es_samples(&short_h264(), Codec::H264, 4, 3600);
    TrackSpec {
        track_id: 1,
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

/// fMP4 : `frames` images de `short_h264` répété, `per_fragment` par fragment, `styp` devant
/// chaque fragment.
fn fmp4(frames: usize, per_fragment: u32) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6", *b"cmfc"])),
        movie_timescale: 1000,
        tracks: vec![video_track(frames)],
        layout: Layout::Fragmented {
            samples_per_fragment: per_fragment,
            sidx: false,
            styp: Some(vec![*b"msdh", *b"msix"]),
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// MP4 non fragmenté de `frames` images, `moov` en tête.
fn plain_mp4(frames: usize) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![video_track(frames)],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

fn write(t: &TestEngine, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = t.files.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[ma_trace::covers("UI.MP4.TREE.01")]
#[test]
fn structure_mp4_tracks() {
    let (t, s) = indexed(&corpus_file("mp4_h264_aac"));
    // Racine du fichier : la forme MP4 (format de la barre d'état).
    let root = t.session().file.expect("fichier").root;
    assert_eq!(
        root,
        ma_engine::api::RootInfo::Bmff {
            kind: BmffKindName::Mp4
        }
    );
    let st = value(&t, t.structure(s), JobResult::into_structure);
    assert_eq!(st.root.id, "bmff");
    match &st.root.kind {
        NodeKind::Bmff {
            kind,
            major_brand,
            fragments,
            init_missing,
            ..
        } => {
            assert_eq!(*kind, BmffKindName::Mp4);
            assert!(major_brand.is_some());
            assert_eq!(*fragments, None);
            assert!(!init_missing);
        }
        k => panic!("{k:?}"),
    }
    let moov = find(&st.root, "moov").expect("moov");
    match moov.kind {
        NodeKind::Movie {
            timescale,
            duration_s,
        } => {
            assert!(timescale > 0);
            let d = duration_s.expect("durée");
            assert!((9.0..11.0).contains(&d), "{d}");
        }
        ref k => panic!("{k:?}"),
    }
    let ids: Vec<&str> = moov.children.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["track:1", "track:2"]);
    match &moov.children[0].kind {
        NodeKind::Track {
            track_id,
            handler,
            codec,
            language,
            kind,
            video,
            encrypted,
            samples,
            ..
        } => {
            assert_eq!(*track_id, 1);
            assert_eq!(handler, "vide");
            assert_eq!(codec.as_deref(), Some("avc1"));
            assert_eq!(language.as_deref(), Some("und"));
            assert_eq!(*kind, StreamKindName::Video);
            assert_eq!(*video, Some(1));
            assert!(!encrypted);
            assert_eq!(*samples, 250);
        }
        k => panic!("{k:?}"),
    }
    match &moov.children[1].kind {
        NodeKind::Track {
            track_id,
            handler,
            codec,
            kind,
            video,
            samples,
            ..
        } => {
            assert_eq!(*track_id, 2);
            assert_eq!(handler, "soun");
            assert_eq!(codec.as_deref(), Some("mp4a"));
            assert_eq!(
                *kind,
                StreamKindName::Audio {
                    codec: Some(AudioCodecName::Aac)
                }
            );
            assert_eq!(*video, None);
            assert_eq!(*samples, 470);
        }
        k => panic!("{k:?}"),
    }
}

#[ma_trace::covers("UI.MP4.TREE.01")]
#[test]
fn fmp4_500_fragments_no_fragment_node() {
    let t = engine_with_ffmpeg();
    let path = write(&t, "many.mp4", &fmp4(500, 1));
    let s = indexed_in(&t, &path);
    let st = value(&t, t.structure(s), JobResult::into_structure);
    match &st.root.kind {
        NodeKind::Bmff {
            kind, fragments, ..
        } => {
            assert_eq!(*kind, BmffKindName::Fragmented);
            assert_eq!(*fragments, Some(500));
        }
        k => panic!("{k:?}"),
    }
    let mut ids = Vec::new();
    all_ids(&st.root, &mut ids);
    assert_eq!(ids, ["bmff", "moov", "track:1"]);
    match &find(&st.root, "track:1").unwrap().kind {
        NodeKind::Track { samples, .. } => assert_eq!(*samples, 500),
        k => panic!("{k:?}"),
    }
}

/// Variante 0 de `hls_cmaf` (manifeste local), indexée.
fn cmaf_variant() -> (TestEngine, SessionId) {
    cmaf_variant_in(engine_with_ffmpeg())
}

fn cmaf_variant_in(t: TestEngine) -> (TestEngine, SessionId) {
    let id = t.open(&corpus_file("hls_cmaf"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(id));
    let next = t.analyze_variant(id, Some(0)).expect("analyze_variant");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(next));
    wait_index(&t, &t.rx);
    (t, next)
}

#[ma_trace::covers("UI.MP4.TREE.01")]
#[test]
fn variant_root_is_init_segment() {
    let (t, s) = cmaf_variant();
    let st = value(&t, t.structure(s), JobResult::into_structure);
    assert_eq!(st.root.id, "manifest");
    let v = find(&st.root, "variant:0").expect("variant:0");
    let ids: Vec<&str> = v.children.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["init:0"], "{v:#?}");
    let init = &v.children[0];
    match &init.kind {
        NodeKind::InitSegment { index, uri } => {
            assert_eq!(*index, 0);
            assert!(uri.ends_with("init_0.mp4"), "{uri}");
        }
        k => panic!("{k:?}"),
    }
    let tracks: Vec<&str> = init.children.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(tracks, ["track:1"]);
    assert!(find(&st.root, "bmff").is_none());
}

/// En-têtes d'une page contre ceux du fichier : types, offsets et tailles.
fn same_boxes(page: &[BoxView], expected: &[(usize, [u8; 4], usize)]) {
    let got: Vec<(u64, String, u64)> = page
        .iter()
        .map(|b| (b.offset, b.kind.clone(), b.size))
        .collect();
    let want: Vec<(u64, String, u64)> = expected
        .iter()
        .map(|&(o, k, s)| (o as u64, fourcc(k), s as u64))
        .collect();
    assert_eq!(got, want);
}

/// Filles directes de la boîte `parent` (types de premier niveau du chemin) dans `bytes`.
fn children_of(bytes: &[u8], parent: &[[u8; 4]]) -> Vec<(usize, [u8; 4], usize)> {
    let (at, size) = find_boxes(bytes, parent)[0];
    let header = 8;
    let inner = &bytes[at + header..at + size];
    top_level(inner)
        .into_iter()
        .map(|(o, k, s)| (o + at + header, k, s))
        .collect()
}

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn segment3_boxes_cmaf() {
    let (t, s) = cmaf_variant();
    let file = std::fs::read(corpus_dir().join("hls_cmaf/v0/seg3.m4s")).unwrap();
    let detail = value(&t, t.segment_detail(s, 3), JobResult::into_segment_detail);
    let top = detail.boxes.expect("boîtes du segment");
    assert!(!top.truncated);
    same_boxes(&top.boxes, &top_level(&file));
    assert_eq!(
        kinds(&top)[..3],
        ["styp".to_owned(), "emsg".to_owned(), "emsg".to_owned()]
    );
    let seg = BoxScopeRef::Segment { index: 3 };
    // Même page par `boxes`.
    assert_eq!(boxes(&t, s, seg, &[]), top);
    let moof = rank(&top, "moof");
    let mdat = &top.boxes[rank(&top, "mdat") as usize];
    assert!(!mdat.has_children);
    let moof_page = boxes(&t, s, seg, &[moof]);
    same_boxes(&moof_page.boxes, &children_of(&file, &[*b"moof"]));
    assert_eq!(kinds(&moof_page), ["mfhd", "traf"]);
    let traf = rank(&moof_page, "traf");
    let traf_page = boxes(&t, s, seg, &[moof, traf]);
    same_boxes(&traf_page.boxes, &children_of(&file, &[*b"moof", *b"traf"]));
    assert_eq!(kinds(&traf_page), ["tfhd", "tfdt", "trun"]);
    assert_eq!(traf_page.boxes[2].path, vec![moof, traf, 2]);
    // Nom du registre, aucune faute.
    assert!(traf_page.boxes.iter().all(|b| b.name.is_some()
        && b.state == BoxStateName::Ok
        && b.known == BoxKnownName::Decoded));
}

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn trun_entries_paginated() {
    let (t, s) = cmaf_variant();
    let seg = BoxScopeRef::Segment { index: 3 };
    let top = boxes(&t, s, seg, &[]);
    let moof = rank(&top, "moof");
    let traf = rank(&boxes(&t, s, seg, &[moof]), "traf");
    let path = vec![moof, traf, 2];
    let d = value(
        &t,
        t.box_detail(s, seg, path.clone(), 0, 20),
        JobResult::into_box_detail,
    );
    assert_eq!(d.kind, "trun");
    assert_eq!(d.known, BoxKnownName::Decoded);
    assert!(d.spec.is_some() && d.name.is_some());
    let entries = d.entries.expect("entrées");
    assert_eq!(entries.rows.len(), 20);
    assert_eq!(entries.from, 0);
    // 50 images par segment (manifeste du corpus).
    assert_eq!(entries.total, 50);
    let last = value(
        &t,
        t.box_detail(s, seg, path.clone(), 40, 20),
        JobResult::into_box_detail,
    );
    assert_eq!(last.entries.unwrap().rows.len(), 10);
    assert_eq!(
        t.box_detail(s, seg, path, 0, MAX_BOX_ENTRIES + 1),
        Err(ApiError::InvalidRequest {
            field: RequestField::Count
        })
    );
}

/// Source d'un fichier qui note ses lectures `(offset, longueur)`.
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

/// Résolveur de fichiers dont les sources notent leurs lectures.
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

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn boxes_never_read_mdat() {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let t = engine_custom(
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(Counting(Arc::clone(&reads))),
        TestHooks::default(),
    );
    common::analyses_on_demand(&t);
    let path = corpus_file("mp4_h264_aac");
    let s = indexed_in(&t, &path);
    let file = std::fs::read(&path).unwrap();
    let (mdat_at, mdat_size) = find_boxes(&file, &[*b"mdat"])[0];
    std::thread::sleep(Duration::from_millis(200));
    reads.lock().unwrap().clear();
    let top = boxes(&t, s, BoxScopeRef::File, &[]);
    let mdat = rank(&top, "mdat");
    assert_eq!(top.boxes[mdat as usize].offset, mdat_at as u64);
    let inner = boxes(&t, s, BoxScopeRef::File, &[mdat]).boxes;
    assert!(inner.is_empty(), "{inner:?}");
    let d = value(
        &t,
        t.box_detail(s, BoxScopeRef::File, vec![mdat], 0, 10),
        JobResult::into_box_detail,
    );
    assert_eq!(d.kind, "mdat");
    assert_eq!(d.known, BoxKnownName::Recognized);
    assert!(d.fields.is_empty() && d.entries.is_none());
    let payload = (mdat_at as u64 + 16)..(mdat_at + mdat_size) as u64;
    let inside: u64 = reads
        .lock()
        .unwrap()
        .iter()
        .map(|&(o, n)| {
            let end = o + n as u64;
            end.min(payload.end).saturating_sub(o.max(payload.start))
        })
        .sum();
    assert_eq!(
        inside,
        0,
        "octets du mdat lus : {:?}",
        reads.lock().unwrap()
    );
}

/// Lecture groupée d'un niveau (source distante) : la charge d'une boîte parente de 1 Mio au
/// plus est lue d'une requête, qui sert le chemin, les en-têtes de ses filles et leurs notes ;
/// le premier niveau reste lu en-tête par en-tête (jamais la charge d'un `mdat`).
#[ma_trace::covers("UI.BOX.01")]
#[test]
fn boxes_reads_are_grouped() {
    let reads = Arc::new(Mutex::new(Vec::new()));
    let t = engine_custom(
        Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        Arc::new(Counting(Arc::clone(&reads))),
        TestHooks::default(),
    );
    common::analyses_on_demand(&t);
    let path = corpus_file("mp4_h264_aac");
    let s = indexed_in(&t, &path);
    std::thread::sleep(Duration::from_millis(200));
    reads.lock().unwrap().clear();
    let top = boxes(&t, s, BoxScopeRef::File, &[]);
    let top_reads = reads.lock().unwrap().len();
    let moov = rank(&top, "moov");
    let mut path = vec![moov];
    for kind in ["trak", "mdia", "minf", "stbl"] {
        let page = boxes(&t, s, BoxScopeRef::File, &path);
        path.push(rank(&page, kind));
    }
    reads.lock().unwrap().clear();
    let stbl = boxes(&t, s, BoxScopeRef::File, &path);
    assert!(stbl.boxes.len() >= 5, "{:?}", kinds(&stbl));
    let n = reads.lock().unwrap().len();
    // En-têtes du premier niveau jusqu'au `moov`, puis une lecture de sa charge.
    assert!(
        n <= moov as usize + 2,
        "{n} lectures (premier niveau : {top_reads}) : {:?}",
        reads.lock().unwrap()
    );
}

/// Même lecture groupée sur un serveur HTTP local : requêtes reçues pendant la liste des
/// filles d'un `stbl` (MP4 distant, `moov` en fin de fichier).
#[ma_trace::covers("UI.BOX.01")]
#[test]
fn remote_boxes_requests_are_grouped() {
    let path = corpus_file("mp4_h264_aac");
    let server = ma_testkit::http::TestServer::start(path.parent().unwrap().to_owned());
    let t = engine_with_ffmpeg();
    let name = path.file_name().unwrap().to_str().unwrap();
    let s = t
        .open_url(server.url(&format!("/{name}")).as_str())
        .expect("open_url");
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let top = boxes(&t, s, BoxScopeRef::File, &[]);
    let moov = rank(&top, "moov");
    let mut path = vec![moov];
    for kind in ["trak", "mdia", "minf", "stbl"] {
        let page = boxes(&t, s, BoxScopeRef::File, &path);
        path.push(rank(&page, kind));
    }
    std::thread::sleep(Duration::from_millis(200));
    let before = server.requests().len();
    let stbl = boxes(&t, s, BoxScopeRef::File, &path);
    assert!(stbl.boxes.len() >= 5, "{:?}", kinds(&stbl));
    let requests = server.requests();
    let n = requests.len() - before;
    assert!(
        n <= moov as usize + 2,
        "{n} requêtes : {:?}",
        &requests[before..]
    );
}

#[test]
fn boxes_bounded_and_cancellable() {
    let t = engine_with_ffmpeg();
    let mut bytes = plain_mp4(50);
    for _ in 0..100_000 {
        bytes.extend([0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    }
    let path = write(&t, "many_boxes.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let page = boxes(&t, s, BoxScopeRef::File, &[]);
    assert!(page.truncated);
    assert_eq!(page.boxes.len(), MAX_BOX_PAGE as usize);
    // Réponse tout de suite, ou différée et annulable en moins de 500 ms.
    match t
        .boxes(s, BoxScopeRef::File, Vec::new(), None)
        .expect("boxes")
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

#[ma_trace::covers("MP4.OPEN.01")]
#[test]
fn mp4_summary_and_frame_data() {
    let (t, s) = indexed(&corpus_file("mp4_h264_aac"));
    let sum = value(&t, t.mp4_summary(s), JobResult::into_mp4_summary);
    assert_eq!(sum.kind, BmffKindName::Mp4);
    assert_eq!(sum.fragments, None);
    assert_eq!(sum.untracked, None);
    let ids: Vec<u32> = sum.tracks.iter().map(|r| r.track_id).collect();
    assert_eq!(ids, [1, 2]);
    let v = &sum.tracks[0];
    assert_eq!(
        (v.kind, v.handler.as_str(), v.samples),
        (StreamKindName::Video, "vide", 250)
    );
    assert!(v.mean_bps.is_some_and(|b| b > 0));
    assert!(v.duration_s.is_some_and(|d| (9.0..11.0).contains(&d)));
    let data = value(&t, t.frame_data(s, 1, 0), JobResult::into_frame_data);
    let mp4 = data.mp4.expect("échantillon MP4");
    assert_eq!((mp4.track_id, mp4.sample), (1, 1));
    assert!(mp4.offset > 0 && mp4.size > 0 && mp4.timescale > 0);
    assert_eq!(mp4.chunk, Some(1));
    assert_eq!(mp4.fragment, None);
    // Pas d'analyse TR 101 290 pour un MP4.
    assert_eq!(
        t.tr_dashboard(s, Vec::new()),
        Err(ApiError::Unsupported {
            reason: UnsupportedReason::NoTransport
        })
    );
}

/// Résumé d'un MP4 : timescale et liste d'édition de chaque piste, disposition des boîtes de
/// premier niveau (`moov` après le `mdat` d'un fichier sans `+faststart`, point d'attention n° 1
/// du plan), lues avec le film, sans lecture du `mdat`.
#[test]
fn mp4_summary_layout_timescale_and_edits() {
    let t = engine_with_ffmpeg();
    for (layout, after) in [(Layout::MoovLast, true), (Layout::MoovFirst, false)] {
        let mut track = video_track(30);
        track.edits = vec![EditSpec {
            duration: 1_000,
            media_time: 0,
            rate: 0x1_0000,
        }];
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
            movie_timescale: 1000,
            tracks: vec![track],
            layout,
            co64: false,
            stz2: false,
            emsg: Vec::new(),
            pssh: Vec::new(),
        });
        let tops = top_level(&bytes);
        let moov = tops.iter().find(|b| b.1 == *b"moov").unwrap();
        let mdat = tops.iter().find(|b| b.1 == *b"mdat").unwrap();
        let path = write(&t, if after { "last.mp4" } else { "first.mp4" }, &bytes);
        let s = indexed_in(&t, &path);
        let sum = value(&t, t.mp4_summary(s), JobResult::into_mp4_summary);
        assert_eq!(sum.tracks[0].timescale, Some(90_000));
        assert_eq!(sum.tracks[0].edits, Some(1));
        let l = sum.layout.expect("disposition du fichier");
        assert_eq!(l.moov_after_mdat, after);
        assert_eq!(l.moov_offset, Some(moov.0 as u64));
        assert_eq!(l.moov_size, Some(moov.2 as u64));
        assert_eq!((l.mdat_count, l.mdat_bytes), (1, mdat.2 as u64));
        assert_eq!(sum.fragments.as_ref().and_then(|f| f.tfdt_gaps), None);
    }
}

/// Résumé d'un fMP4 : discontinuités de `tfdt` (messages du rapport) et événements relevés.
#[test]
fn mp4_summary_counts_tfdt_gaps_and_events() {
    let t = engine_with_ffmpeg();
    let mut bytes = fmp4(40, 4);
    shift_tfdt(&mut bytes, 5, 90_000);
    let path = write(&t, "gap.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let sum = value(&t, t.mp4_summary(s), JobResult::into_mp4_summary);
    let f = sum.fragments.expect("fragments");
    assert!(f.tfdt_gaps.is_some_and(|n| n >= 1), "{f:?}");
    assert_eq!(f.events, Some(0));
    assert_eq!(sum.tracks[0].edits, Some(0));
}

/// fMP4 hostile : chaque fragment impair cite un `track_ID` neuf, absent du film. L'arbre ne
/// garde que la piste du film ; les échantillons de ces `traf` sont comptés à part, visibles
/// dans le résumé.
#[ma_trace::covers("UI.MP4.TREE.01")]
#[test]
fn foreign_track_ids_are_counted_apart() {
    let t = engine_with_ffmpeg();
    let mut bytes = fmp4(2_000, 1);
    let tfhds = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfhd"]);
    assert_eq!(tfhds.len(), 2_000);
    for (i, (at, _)) in tfhds.into_iter().enumerate() {
        if i % 2 == 1 {
            let id = 1_000 + u32::try_from(i).unwrap();
            bytes[at + 12..at + 16].copy_from_slice(&id.to_be_bytes());
        }
    }
    let path = write(&t, "foreign.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let sum = value(&t, t.mp4_summary(s), JobResult::into_mp4_summary);
    let ids: Vec<u32> = sum.tracks.iter().map(|r| r.track_id).collect();
    assert_eq!(ids, [1]);
    assert_eq!(sum.tracks[0].samples, 1_000);
    let u = sum.untracked.expect("traf hors piste comptés");
    assert_eq!((u.trafs, u.samples), (1_000, 1_000));
    assert!(u.bytes > 0);
    let st = value(&t, t.structure(s), JobResult::into_structure);
    let mut all = Vec::new();
    all_ids(&st.root, &mut all);
    assert_eq!(all, ["bmff", "moov", "track:1"]);
}

/// Fragment seul ouvert, prêt (sans image).
fn lone() -> (TestEngine, SessionId) {
    let t = engine_with_ffmpeg();
    let s = t.open(&corpus_file("frag_lone"), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    (t, s)
}

#[ma_trace::covers("MP4.FRAG.01", "UI.MP4.FRAG.01")]
#[test]
fn set_init_segment_new_session() {
    let (t, s) = lone();
    let st = value(&t, t.structure(s), JobResult::into_structure);
    match &st.root.kind {
        NodeKind::Bmff {
            kind,
            init_missing,
            suggested_init,
            ..
        } => {
            assert_eq!(*kind, BmffKindName::Fragment);
            assert!(init_missing);
            assert!(
                suggested_init
                    .as_deref()
                    .is_some_and(|p| p.ends_with("frag_lone_init.mp4")),
                "{suggested_init:?}"
            );
        }
        k => panic!("{k:?}"),
    }
    assert!(find(&st.root, "track:1").is_some(), "{st:#?}");
    let init = corpus_annex("frag_lone", "frag_lone_init.mp4");
    let next = t
        .set_init_segment(s, init.to_str().unwrap())
        .expect("init accepté");
    assert_ne!(next, s);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(next));
    wait_index(&t, &t.rx);
    let file = t.session().file.expect("fichier");
    let video = file.video.expect("piste montrée");
    let frames = file
        .videos
        .iter()
        .find(|v| v.video == video)
        .map_or(0, |v| v.published);
    assert!(frames > 0, "{file:?}");
    assert_eq!(t.structure(s), Err(ApiError::SessionClosed { session: s }));
}

#[ma_trace::covers("MP4.FRAG.01", "UI.MP4.FRAG.01")]
#[test]
fn bad_init_refused_session_kept() {
    let (t, s) = lone();
    let bad = corpus_annex("frag_lone", "frag_lone_bad_init.mp4");
    let err = t
        .set_init_segment(s, bad.to_str().unwrap())
        .expect_err("init refusé");
    let msg = err.message();
    assert_eq!(msg.id, "mp4-init-incompatible", "{err:?}");
    assert!(
        msg.params
            .iter()
            .any(|(k, v)| k == "reason" && matches!(v, ParamValue::Text(text) if !text.is_empty())),
        "{msg:?}"
    );
    // La session du fragment reste ouverte et lisible.
    assert_eq!(t.session().session, Some(s));
    let st = value(&t, t.structure(s), JobResult::into_structure);
    assert!(matches!(
        st.root.kind,
        NodeKind::Bmff {
            init_missing: true,
            ..
        }
    ));
    value(
        &t,
        t.events(s, 1, 10, None, None, None),
        JobResult::into_events,
    );
}

/// Revue finale (engine I1) : un fragment local peut désigner un init servi en HTTP ; le
/// résolveur est choisi d'après le fragment seul.
#[ma_trace::covers("MP4.FRAG.01", "UI.MP4.FRAG.01")]
#[test]
fn local_fragment_with_remote_init() {
    let init = corpus_annex("frag_lone", "frag_lone_init.mp4");
    let server = ma_testkit::http::TestServer::start(init.parent().unwrap().to_owned());
    let (t, s) = lone();
    let url = server.url("/frag_lone_init.mp4");
    let next = t
        .set_init_segment(s, url.as_str())
        .expect("init distant accepté");
    assert_ne!(next, s);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(next));
    wait_index(&t, &t.rx);
    let file = t.session().file.expect("fichier");
    assert!(file.videos.iter().any(|v| v.published > 0), "{file:?}");
    assert!(
        server
            .requests()
            .iter()
            .any(|r| r.1.contains("frag_lone_init.mp4")),
        "init lu par HTTP"
    );
}

/// Revue finale (open I1) : un fragment seul au-delà de `MAX_SEGMENT_BYTES` ne peut être relu
/// avec son init ; refus typé (`fragment-too-large`, taille et limite), session gardée.
#[ma_trace::covers("MP4.FRAG.01", "UI.MP4.FRAG.01")]
#[test]
fn oversized_fragment_refused_session_kept() {
    let t = engine_with_ffmpeg();
    let limit = ma_open::ott::MAX_SEGMENT_BYTES;
    let mut bytes = std::fs::read(corpus_file("frag_lone")).unwrap();
    let total = limit + 4096;
    let free = total - bytes.len() as u64;
    bytes.extend(u32::try_from(free).unwrap().to_be_bytes());
    bytes.extend(b"free");
    let path = write(&t, "big.m4s", &bytes);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(total)
        .unwrap();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let init = corpus_annex("frag_lone", "frag_lone_init.mp4");
    let err = t
        .set_init_segment(s, init.to_str().unwrap())
        .expect_err("fragment trop grand");
    let msg = err.message();
    assert_eq!(msg.id, "mp4-init-incompatible", "{err:?}");
    let get = |name: &str| {
        msg.params
            .iter()
            .find(|(k, _)| k == name)
            .map(|p| p.1.clone())
    };
    assert_eq!(
        get("reason"),
        Some(ParamValue::Text("fragment-too-large".into()))
    );
    assert_eq!(get("size"), Some(ParamValue::UInt(total)));
    assert_eq!(get("limit"), Some(ParamValue::UInt(limit)));
    assert_eq!(t.session().session, Some(s));
    let st = value(&t, t.structure(s), JobResult::into_structure);
    assert!(matches!(
        st.root.kind,
        NodeKind::Bmff {
            init_missing: true,
            ..
        }
    ));
}

#[ma_trace::covers("MP4.CHECK.01")]
#[test]
fn report_box_pos_round_trip() {
    let t = engine_with_ffmpeg();
    let mut bytes = fmp4(60, 6);
    // `tfdt` du fragment 4 décalé : rupture de la suite des temps de décodage.
    shift_tfdt(&mut bytes, 4, 9000);
    let path = write(&t, "tfdt.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let filter = ReportFilter {
        families: vec![FamilyName::Mp4],
        ..ReportFilter::default()
    };
    let page = value(
        &t,
        t.report_page(s, filter, ReportFrom::Start, 100),
        JobResult::into_report_page,
    );
    let row = page
        .rows
        .iter()
        .find(|r| r.box_pos.is_some() && r.segment.is_some())
        .unwrap_or_else(|| panic!("message situé dans un fragment : {:#?}", page.rows));
    let segment = row.segment.unwrap();
    let pos = row.box_pos.clone().unwrap();
    let scope = BoxScopeRef::Segment { index: segment };
    let segs = value(&t, t.segments(s, segment, 1), JobResult::into_segments);
    let size = segs.rows[0].size.expect("taille du fragment");
    assert!(pos.offset < size, "offset relatif au fragment : {pos:?}");
    // Numéro montré (« fragment n ») : celui de la table des segments, pas le rang (Tâche 19).
    assert_eq!(
        pos.unit,
        Some(SegmentUnit {
            kind: SegmentUnitKind::Fragment,
            number: segs.rows[0].seq,
            period: None,
        }),
        "{pos:?}"
    );
    // Le chemin du message mène à sa boîte, niveau par niveau, dans le fragment : le 1er
    // niveau contient la position du message (son `moof`), les suivants sont pris par type et
    // rang (`traf[1]` : 2e `traf`).
    let steps: Vec<(String, usize)> = pos
        .path
        .split('/')
        .map(|c| match c.split_once('[') {
            Some((k, r)) => (k.to_owned(), r.trim_end_matches(']').parse().unwrap()),
            None => (c.to_owned(), 0),
        })
        .collect();
    let top = boxes(&t, s, scope, &[]);
    let first = top
        .boxes
        .iter()
        .find(|b| b.kind == steps[0].0 && b.offset <= pos.offset && pos.offset < b.offset + b.size)
        .unwrap_or_else(|| panic!("{pos:?} : {:?}", kinds_of(&top)));
    assert_eq!(
        first.offset, pos.offset,
        "position du message : sa boîte de tête"
    );
    assert!(first.led.is_some(), "LED de la boîte en faute : {first:?}");
    let mut path = first.path.clone();
    for (kind, rank) in &steps[1..] {
        let page = boxes(&t, s, scope, &path);
        let b = page
            .boxes
            .iter()
            .filter(|b| &b.kind == kind)
            .nth(*rank)
            .unwrap_or_else(|| panic!("{kind}[{rank}] sur {pos:?} : {:?}", kinds_of(&page)));
        path = b.path.clone();
    }
    let last = &steps.last().unwrap().0;
    let d = value(
        &t,
        t.box_detail(s, scope, path, 0, 10),
        JobResult::into_box_detail,
    );
    assert_eq!(&d.kind, last);
    let head = value(
        &t,
        t.box_detail(s, scope, first.path.clone(), 0, 10),
        JobResult::into_box_detail,
    );
    assert!(head.message.is_some(), "message de la boîte : {head:?}");
}

fn kinds_of(page: &BoxPage) -> Vec<(String, u64, u64)> {
    page.boxes
        .iter()
        .map(|b| (b.kind.clone(), b.offset, b.size))
        .collect()
}

/// Boîte de premier niveau `kind` de charge `payload`.
fn plain_box(kind: [u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut b = u32::try_from(payload.len() + 8)
        .unwrap()
        .to_be_bytes()
        .to_vec();
    b.extend(kind);
    b.extend(payload);
    b
}

#[ma_trace::covers("UI.BOX.01")]
#[test]
fn box_detail_by_registry() {
    let t = engine_with_ffmpeg();
    let mut bytes = plain_mp4(10);
    // `prft` v0 : version et drapeaux, reference_track_ID, ntp_timestamp, media_time.
    let mut prft = vec![0, 0, 0, 0];
    prft.extend(1u32.to_be_bytes());
    prft.extend(0xE000_0000_0000_0000u64.to_be_bytes());
    prft.extend(3600u32.to_be_bytes());
    bytes.extend(plain_box(*b"prft", &prft));
    bytes.extend(plain_box(*b"free", &[0; 16]));
    let unknown: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
    bytes.extend(plain_box(*b"zzzz", &unknown));
    let path = write(&t, "registry.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let top = boxes(&t, s, BoxScopeRef::File, &[]);
    let detail = |kind: &str| {
        value(
            &t,
            t.box_detail(s, BoxScopeRef::File, vec![rank(&top, kind)], 0, 10),
            JobResult::into_box_detail,
        )
    };
    let prft = detail("prft");
    assert_eq!(prft.known, BoxKnownName::Decoded);
    assert_eq!(prft.version, Some(0));
    assert!(prft.name.is_some() && prft.spec.is_some());
    assert!(
        prft.fields.iter().any(|f| f.name == "media_time"),
        "{prft:?}"
    );
    let free = detail("free");
    assert_eq!(free.known, BoxKnownName::Recognized);
    assert!(free.name.is_some() && free.spec.is_some());
    let zzzz = detail("zzzz");
    assert_eq!(zzzz.known, BoxKnownName::Unknown);
    assert_eq!((zzzz.name.as_deref(), zzzz.spec.as_deref()), (None, None));
    let at = rank(&top, "zzzz");
    assert_eq!(top.boxes[at as usize].known, BoxKnownName::Unknown);
    let page = |from: u64, len: u32| {
        value(
            &t,
            t.box_bytes(s, BoxScopeRef::File, vec![at], from, len),
            JobResult::into_box_bytes,
        )
    };
    let first = page(0, 4096);
    assert_eq!((first.from, first.total), (0, 10_008));
    assert_eq!(first.hex.len(), 8192);
    assert!(
        first.hex.starts_with("000027187a7a7a7a"),
        "{}",
        &first.hex[..16]
    );
    let last = page(8192, 4096);
    assert_eq!(last.hex.len(), 2 * (10_008 - 8192));
    assert_eq!(
        t.box_bytes(s, BoxScopeRef::File, vec![at], 0, 4097),
        Err(ApiError::InvalidRequest {
            field: RequestField::Len
        })
    );
}

#[test]
fn track_counts_and_no_track_zero() {
    let (t, s) = indexed(&corpus_file("fmp4_emsg"));
    let st = value(&t, t.structure(s), JobResult::into_structure);
    let track = find(&st.root, "track:1").expect("track:1");
    let media = t.test_media(s).expect("média");
    let counts = media
        .store()
        .message_counts_by_track(&MessageFilter::default())
        .unwrap();
    let (errors, warnings) = counts
        .iter()
        .find(|c| c.track == 1)
        .map_or((0, 0), |c| (c.errors, c.warnings));
    assert_eq!((track.errors, track.warnings), (errors, warnings));
    assert!(find(&st.root, "track:0").is_none());
    let sum = value(&t, t.mp4_summary(s), JobResult::into_mp4_summary);
    assert!(sum.tracks.iter().all(|r| r.track_id != 0));
    assert!(sum.fragments.is_some_and(|f| f.count > 0));
    let events = value(
        &t,
        t.events(s, 1, 10, None, None, None),
        JobResult::into_events,
    );
    assert_eq!(events.total, 3);
}

/// Reste illisible en boîtes (taille annoncée inférieure à l'en-tête) : état `invalid`, distinct
/// d'une boîte de type inconnu (`opaque`) ; l'interface les nomme autrement (Tâche 19).
#[ma_trace::covers("UI.BOX.01")]
#[test]
fn invalid_region_state_differs_from_unknown_type() {
    let t = engine_with_ffmpeg();
    let mut bytes = plain_mp4(10);
    bytes.extend(plain_box(*b"zzzz", &[1, 2, 3, 4]));
    // Taille annoncée 4 (< 8) : la suite du fichier ne se lit pas en boîtes.
    bytes.extend(4u32.to_be_bytes());
    bytes.extend(*b"bad!");
    bytes.extend([0u8; 24]);
    let path = write(&t, "invalid.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let top = boxes(&t, s, BoxScopeRef::File, &[]);
    let zzzz = &top.boxes[rank(&top, "zzzz") as usize];
    assert_eq!(zzzz.state, BoxStateName::Opaque, "{top:?}");
    let last = top.boxes.last().expect("reste");
    assert_eq!(last.state, BoxStateName::Invalid, "{top:?}");
}

/// Fragment ouvert seul (Tâche 19, MP4.CHECK.01) : pas d'onglet Segments, donc pas de segment au
/// message ; la position de sa boîte est absolue, dans la portée du fichier.
#[ma_trace::covers("MP4.CHECK.01")]
#[test]
fn lone_fragment_box_pos_is_absolute() {
    let t = engine_with_ffmpeg();
    let mut bytes = fmp4(60, 6);
    // `mfhd` du 5e fragment ramené à 1 : suite des numéros rompue (contrôle sans init).
    let (mfhd, _) = find_boxes(&bytes, &[*b"moof", *b"mfhd"])[4];
    patch_u32(&mut bytes, mfhd + 12, 1);
    // Sans `ftyp` ni `moov` : un fragment seul (plusieurs `moof`).
    let start = top_level(&bytes)
        .into_iter()
        .find(|(_, k, _)| k == b"styp" || k == b"moof")
        .map(|(o, _, _)| o)
        .unwrap();
    let path = write(&t, "lone.m4s", &bytes[start..]);
    let s = indexed_in(&t, &path);
    let filter = ReportFilter {
        families: vec![FamilyName::Mp4],
        ..ReportFilter::default()
    };
    let page = value(
        &t,
        t.report_page(s, filter, ReportFrom::Start, 100),
        JobResult::into_report_page,
    );
    let row = page
        .rows
        .iter()
        .find(|r| r.box_pos.is_some() && r.offset.is_some())
        .unwrap_or_else(|| panic!("message situé : {:#?}", page.rows));
    let pos = row.box_pos.clone().unwrap();
    assert_eq!(row.segment, None, "{row:#?}");
    assert_eq!(pos.unit, None, "{pos:?}");
    assert_eq!(Some(pos.offset), row.offset, "offset absolu : {pos:?}");
}

/// Chaque segment d'une variante fMP4 a sa 1re image, qui commence dans le segment ; celle d'avant
/// est dans le précédent (z5-I1).
#[ma_trace::covers("SEG.TABLE.01", "SEG.TABLE.03")]
#[test]
fn segments_first_frame_cmaf() {
    let (t, s) = cmaf_variant();
    let rows = value(&t, t.segments(s, 0, 100), JobResult::into_segments).rows;
    assert!(rows.len() > 2, "{rows:#?}");
    let video = t.session().file.and_then(|f| f.video).expect("vidéo");
    let segment = |f| {
        let data = value(&t, t.frame_data(s, video, f), JobResult::into_frame_data);
        data.segment.expect("segment de l'image").index
    };
    for r in &rows {
        let f = r
            .first_frame
            .unwrap_or_else(|| panic!("sans 1re image : {r:#?}"));
        assert_eq!(segment(f), r.index);
        match r.index {
            0 => assert_eq!(f, 0),
            k => assert_eq!(segment(f - 1), k - 1),
        }
    }
}

/// Liste des fragments arrêtée à sa borne : les 1res images viennent de la position des images, les
/// mêmes qu'avec la liste entière.
#[ma_trace::covers("SEG.TABLE.03")]
#[test]
fn segments_first_frame_beyond_the_fragment_list() {
    let first = |(t, s): (TestEngine, SessionId)| {
        let rows = value(&t, t.segments(s, 0, 100), JobResult::into_segments).rows;
        rows.iter().map(|r| r.first_frame).collect::<Vec<_>>()
    };
    let short = common::engine_with_hooks(TestHooks {
        registry: Some(Arc::new(|o: ma_open::OpenOptions| {
            ma_open::Registry::mvp_opts(o).with_bmff(ma_open::bmff::BmffReader {
                max_fragments: 1,
                ..ma_open::bmff::BmffReader::default()
            })
        })),
        ..TestHooks::default()
    });
    let whole = first(cmaf_variant());
    assert!(whole.len() > 2 && whole.iter().all(Option::is_some));
    assert_eq!(first(cmaf_variant_in(short)), whole);
}

/// Deux vidéos : un message du contrôle vidéo mène à l'image de sa piste, bien que son texte ne la
/// nomme pas.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn video_check_messages_lead_to_their_track() {
    let t = engine_with_ffmpeg();
    let tracks = [(1, 3), (17, 7)].map(|(id, bad)| {
        let mut track = TrackSpec {
            track_id: id,
            ..video_track(20)
        };
        // Longueur de la 1re unité hors de l'échantillon : image illisible.
        track.samples[bad].data[0] = 0x7F;
        track
    });
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: tracks.to_vec(),
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let path = write(&t, "two.mp4", &bytes);
    let s = indexed_in(&t, &path);
    let deadline = Instant::now() + WAIT;
    loop {
        let filter = ReportFilter {
            families: vec![FamilyName::Video],
            ..ReportFilter::default()
        };
        let page = value(
            &t,
            t.report_page(s, filter, ReportFrom::Start, 100),
            JobResult::into_report_page,
        );
        let skipped: Vec<_> = page
            .rows
            .iter()
            .filter(|r| r.description.id == "vid-pass-au-skipped")
            .map(|r| r.frame.map(|f| (f.video, f.decode_idx)))
            .collect();
        if skipped.len() == 2 {
            assert_eq!(skipped, [Some((1, 3)), Some((17, 7))]);
            return;
        }
        assert!(Instant::now() < deadline, "{:#?}", page.rows);
        std::thread::sleep(Duration::from_millis(20));
    }
}
