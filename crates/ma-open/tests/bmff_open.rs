//! Fichiers MP4/MOV (M8b, Tâche 8) : ouverture par le registre, index tiré des tables, lectures
//! bornées à l'indexation, AU rendues en Annex B (jeux de l'entrée insérés devant les points
//! d'accès), syntaxe identique à celle de l'ES brut.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_core::{AuSource, Codec, RapKind};
use ma_io::{FileSource, IoError, Locality, ReadAt, Source, SourceImpl};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::NetResolver;
use ma_open::{
    BmffKind, BmffReader, EsFile, FormatKind, FormatReader, FsResolver, Input, Launch, Location,
    MediaFile, OpenError, OpenOptions, Registry, Resolver,
};
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
};
use ma_testkit::http::TestServer;
use ma_testkit::{annexb_units, corpus_file, manifest};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);

/// Fichiers BMFF du corpus et leur forme.
const CORPUS: [(&str, BmffKind); 4] = [
    ("mp4_h264_aac", BmffKind::Mp4),
    ("mp4_hevc", BmffKind::Mp4),
    ("mov_h264", BmffKind::Mov),
    ("mov_noftyp", BmffKind::Mov),
];

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn store() -> Arc<Store> {
    workspace().create_store(StoreOptions::default()).unwrap()
}

/// Registre du MVP, syntaxe analysée avec l'index (fautes rendues).
fn registry() -> Registry {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
}

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    registry()
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &workspace(),
            StoreOptions::default(),
        )
        .unwrap()
}

/// Fin de l'indexation (au plus `WAIT`).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

fn source(m: &dyn MediaFile) -> Arc<dyn AuSource> {
    m.source(video(m)).unwrap()
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

/// Unités d'une AU Annex B (sans zéros de fin).
fn units(au: &[u8]) -> Vec<Vec<u8>> {
    annexb_units(au, true)
        .into_iter()
        .map(|(_, u)| u.to_vec())
        .collect()
}

fn h264_types(au: &[u8]) -> Vec<u8> {
    units(au).iter().map(|u| u[0] & 0x1F).collect()
}

/// MP4 d'une piste vidéo `entries`/`samples`, `moov` en tête.
fn video_mp4(entries: Vec<SampleEntrySpec>, samples: Vec<SampleSpec>, length_size: u8) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries,
            samples,
            edits: Vec::new(),
            length_size,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

fn avc(config: Vec<u8>) -> SampleEntrySpec {
    SampleEntrySpec::Avc {
        config,
        width: 1280,
        height: 720,
    }
}

/// `es_h264` aux unités coupées à 200 octets (longueur sur 1 octet ; le découpeur ne lit que les
/// en-têtes).
fn short_h264() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    short
}

/// ES brut `es` indexé en entier.
fn es_index(es: &[u8], codec: Codec, dir: &Path) -> EsFile {
    let path = dir.join("es.bin");
    std::fs::write(&path, es).unwrap();
    let mut f = EsFile::start_with_syntax(
        Source::File(FileSource::open(&path).unwrap()),
        codec,
        store(),
        ma_es::SyntaxLevel::Full,
    );
    f.join().unwrap();
    f
}

/// MP4 `bytes` écrit dans `dir` et ouvert par le registre, indexé en entier.
fn open_built(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    m
}

#[ma_trace::covers("MP4.OPEN.01")]
#[ma_trace::covers("MP4.PARSE.04")]
#[test]
fn mp4_mov_open_with_frame_counts() {
    for (name, kind) in CORPUS {
        let m = open_file(&corpus_file(name));
        assert_eq!(m.format(), FormatKind::Bmff(kind), "{name}");
        m.wait_first_frame().unwrap();
        wait_end(&*m).unwrap();
        let src = source(&*m);
        assert_eq!(src.len(), manifest(name).frames, "{name}");
        // Présentation : PTS croissants, 1re image point d'accès, aucune entrée sans instant.
        let mut last = i64::MIN;
        for p in 0..src.len() {
            let e = src.entry(src.decode_idx_of(p).unwrap()).unwrap();
            assert_eq!(e.pres_idx, p, "{name}");
            assert!(e.pts > last, "{name} : image {p}");
            last = e.pts;
        }
        let first = src.entry(src.decode_idx_of(0).unwrap()).unwrap();
        assert_ne!(first.rap, RapKind::None, "{name}");
        assert!(m.progress().complete, "{name}");
    }
}

#[ma_trace::covers("MP4.OPEN.01")]
#[test]
fn mp4_opens_by_url_same_frames() {
    let dir = corpus_file("mp4_h264_aac").parent().unwrap().to_path_buf();
    let server = TestServer::start(dir);
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> =
        Arc::new(NetResolver::remote(client, cancel, Arc::new(FsResolver)));
    let remote = registry()
        .open(
            Location::Url(server.url("mp4_h264_aac.mp4")),
            resolver,
            &workspace(),
            StoreOptions::default(),
        )
        .unwrap();
    assert_eq!(remote.format(), FormatKind::Bmff(BmffKind::Mp4));
    wait_end(&*remote).unwrap();
    let local = open_file(&corpus_file("mp4_h264_aac"));
    wait_end(&*local).unwrap();
    let (r, l) = (source(&*remote), source(&*local));
    assert_eq!(r.len(), l.len());
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for d in 0..r.len() {
        assert_eq!(r.entry(d), l.entry(d), "image {d}");
        if d % 25 == 0 {
            r.read_au(d, &mut a).unwrap();
            l.read_au(d, &mut b).unwrap();
            assert_eq!(a, b, "image {d}");
        }
    }
}

// ------------------------------------------------------------------ source comptée

/// Fichier en mémoire, local, qui compte ses lectures ; les lectures à partir de `gate`
/// attendent que la barrière soit levée.
#[derive(Debug)]
struct Counted {
    data: Vec<u8>,
    reads: Mutex<Vec<(u64, usize)>>,
    gate: AtomicU64,
}

impl Counted {
    fn new(data: Vec<u8>) -> Arc<Counted> {
        Arc::new(Counted {
            data,
            reads: Mutex::new(Vec::new()),
            gate: AtomicU64::new(u64::MAX),
        })
    }

    fn reads(&self) -> Vec<(u64, usize)> {
        self.reads.lock().unwrap().clone()
    }
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let t0 = Instant::now();
        while offset + buf.len() as u64 > self.gate.load(Ordering::SeqCst) {
            assert!(t0.elapsed() < WAIT, "barrière jamais levée");
            std::thread::sleep(Duration::from_millis(2));
        }
        self.reads.lock().unwrap().push((offset, buf.len()));
        let from = (offset as usize).min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Counted {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Local
    }
}

/// Ouverture directe par le lecteur BMFF, tête de `head` octets.
fn open_counted(src: &Arc<Counted>, head: usize) -> Box<dyn MediaFile> {
    let input = Input {
        location: Location::File("counted.mp4".into()),
        source: Source::Http(Arc::clone(src) as Arc<dyn SourceImpl>),
        head: src.data[..head.min(src.data.len())].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let reader = BmffReader::default();
    let kind = reader.detect(&input.head).unwrap();
    reader.open(input, kind, store()).unwrap()
}

/// Échantillon d'une piste : `(handler, offset, taille)`.
type SampleRange = ([u8; 4], u64, u32);

/// Offset et taille du `moov`, échantillons de toutes les pistes.
#[allow(clippy::ptr_arg)] // `ByteSource` est pour `Vec<u8>` et `[u8]`, pas `&[u8]`.
fn sample_ranges(data: &Vec<u8>) -> (u64, u64, Vec<SampleRange>) {
    let never = AtomicBool::new(false);
    let limits = ma_bmff::Limits::default();
    let len = data.len() as u64;
    let tree = ma_bmff::read_tree(data, 0..len, &limits, &never).unwrap();
    let movie = ma_bmff::parse_movie(data, &tree, &limits, &never).unwrap();
    let mut budget = ma_bmff::SampleBudget::new(&limits);
    let mut out = Vec::new();
    for t in &movie.tracks {
        let list = ma_bmff::samples(data, &tree, t, &limits, &mut budget, &never).unwrap();
        out.extend(list.samples.iter().map(|s| (t.handler, s.offset, s.size)));
    }
    let moov = ma_testkit::bmff::top_level(data)
        .into_iter()
        .find(|(_, k, _)| k == b"moov")
        .unwrap();
    (moov.0 as u64, moov.2 as u64, out)
}

#[ma_trace::covers("PERF.MP4.OPEN.01")]
#[test]
fn index_reads_bounded_bytes() {
    const HEAD: usize = 64 << 10;
    let data = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    let (moov_at, moov_size, samples) = sample_ranges(&data);
    let src = Counted::new(data);
    let m = open_counted(&src, HEAD);
    wait_end(&*m).unwrap();
    assert_eq!(source(&*m).len(), 250);
    let reads = src.reads();
    let total: u64 = reads.iter().map(|r| r.1 as u64).sum();
    // Jeux en tête d'échantillon et 1re tranche au-delà de la fenêtre : 1 Kio de plus.
    let bound: u64 = moov_size
        + 64
        + samples
            .iter()
            .filter(|s| &s.0 == b"vide")
            .map(|s| u64::from(s.2).min(4096 + 1024))
            .sum::<u64>();
    assert!(total <= bound, "{total} octets lus, borne {bound}");
    // Hors du `moov` : aucune lecture dans un échantillon audio, et dans un échantillon vidéo
    // seulement sa tête (4 Kio, plus une fin de 1re tranche).
    for (offset, len) in &reads {
        let end = offset + *len as u64;
        let in_moov = *offset >= moov_at && end <= moov_at + moov_size;
        if in_moov {
            continue;
        }
        for (handler, at, size) in &samples {
            let s_end = at + u64::from(*size);
            if end <= *at || *offset >= s_end {
                continue;
            }
            assert!(
                handler == b"vide",
                "lecture [{offset}, {end}) dans l'échantillon audio [{at}, {s_end})"
            );
            assert!(
                end.min(s_end) <= at + 4096 + 1024,
                "lecture [{offset}, {end}) au-delà de la tête de l'échantillon [{at}, {s_end})"
            );
        }
    }
}

#[test]
fn first_frame_before_index_end() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let data = video_mp4(vec![avc(config)], samples, 4);
    let (_, _, ranges) = sample_ranges(&data);
    let src = Counted::new(data);
    // Échantillons à partir du 150e retenus.
    src.gate.store(ranges[150].1, Ordering::SeqCst);
    let m = open_counted(&src, 64 << 10);
    m.wait_first_frame().unwrap();
    // 1er lot : 64 images résolues, publiées jusqu'au dernier préfixe fermé en présentation
    // (images B : une ou deux de moins).
    let published = source(&*m).len();
    assert!(
        (62..150).contains(&published),
        "{published} images publiées"
    );
    assert!(!m.progress().complete);
    assert!(m.index_end().is_none());
    src.gate.store(u64::MAX, Ordering::SeqCst);
    wait_end(&*m).unwrap();
    assert_eq!(source(&*m).len(), 250);
}

// ------------------------------------------------------------------ AU en Annex B

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn length_size_1_2_4() {
    let dir = tempfile::tempdir().unwrap();
    let full = std::fs::read(corpus_file("es_h264")).unwrap();
    let short = short_h264();
    for (es, ls) in [(&full, 4u8), (&full, 2), (&short, 1)] {
        let (config, samples) = es_samples(es, Codec::H264, ls, 3600);
        assert_eq!(config[4] & 3, ls - 1);
        let m = open_built(
            &video_mp4(vec![avc(config)], samples, ls),
            dir.path(),
            "ls.mp4",
        );
        let reference = es_index(es, Codec::H264, dir.path());
        let (mp4, raw) = (source(&*m), reference.source());
        assert_eq!(mp4.len(), raw.len(), "longueur sur {ls}");
        let (mut got, mut want) = (Vec::new(), Vec::new());
        for d in 0..mp4.len() {
            mp4.read_au(d, &mut got).unwrap();
            raw.read_au(d, &mut want).unwrap();
            assert_eq!(units(&got), units(&want), "longueur sur {ls}, AU {d}");
            let (entry, reference) = (mp4.entry(d).unwrap(), raw.entry(d).unwrap());
            assert_eq!(
                (entry.picture, entry.rap),
                (reference.picture, reference.rap),
                "longueur sur {ls}, AU {d}"
            );
        }
    }
}

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn params_inserted_before_rap_only() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let sync: Vec<bool> = samples.iter().map(|s| s.sync).collect();
    assert_eq!(sync.iter().filter(|&&s| s).count(), 10);
    let m = open_built(
        &video_mp4(vec![avc(config)], samples, 4),
        dir.path(),
        "p.mp4",
    );
    let src = source(&*m);
    let mut au = Vec::new();
    for d in 0..src.len() {
        src.read_au(d, &mut au).unwrap();
        let types = h264_types(&au);
        let has_sets = types.contains(&7) && types.contains(&8);
        assert_eq!(has_sets, sync[d as usize], "AU {d} : {types:?}");
        if sync[d as usize] {
            // Après l'AUD de tête : AUD, SPS, PPS, puis le reste.
            assert_eq!(types[..3], [9, 7, 8], "AU {d}");
        }
        let info = m.frame_info(video(&*m), d).unwrap().unwrap();
        assert_eq!(
            info.params.contains(ma_es::ParamSet::SPS),
            sync[d as usize],
            "AU {d}"
        );
        assert_eq!(info.entry.rap != RapKind::None, sync[d as usize], "AU {d}");
    }
}

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn syntax_reads_like_es() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let m = open_built(
        &video_mp4(vec![avc(config)], samples, 4),
        dir.path(),
        "s.mp4",
    );
    let reference = es_index(&es, Codec::H264, dir.path());
    let mp4 = m.syntax(video(&*m)).unwrap();
    let raw = reference.syntax();
    let never = || false;
    for d in [0u32, 10] {
        let a = mp4.frame(d, &never).unwrap();
        let b = raw.frame(d, &never).unwrap();
        let trees = |f: &ma_open::FrameSyntax| {
            (
                f.syntax
                    .active
                    .iter()
                    .map(|p| (p.kind, p.id, p.trees.clone()))
                    .collect::<Vec<_>>(),
                f.syntax
                    .units
                    .iter()
                    .map(|u| (u.unit_type, u.tree.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(trees(&a), trees(&b), "image {d}");
        assert!(a.syntax.interpretable, "image {d}");
        // Jeux insérés : devant l'IDR seulement, situés à la boîte `avcC`.
        assert_eq!(a.inserted.is_some(), d == 0, "image {d}");
        assert!(b.inserted.is_none());
        for p in &a.syntax.active {
            assert!(mp4.is_inserted_set(p.offset), "image {d} : {:?}", p.kind);
        }
    }
}

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn mpeg2_in_mp4_passthrough() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_mpeg2")).unwrap();
    let (_, samples) = es_samples(&es, Codec::Mpeg2, 4, 3600);
    let data = samples.iter().map(|s| s.data.clone()).collect::<Vec<_>>();
    let m = open_built(
        &video_mp4(
            vec![SampleEntrySpec::Mpeg2 {
                width: 720,
                height: 576,
            }],
            samples,
            4,
        ),
        dir.path(),
        "m2.mp4",
    );
    let src = source(&*m);
    assert_eq!(src.codec(), Codec::Mpeg2);
    assert_eq!(src.len() as usize, data.len());
    let mut au = Vec::new();
    for (d, expected) in (0u32..).zip(&data) {
        src.read_au(d, &mut au).unwrap();
        assert_eq!(&au, expected, "AU {d}");
    }
}

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn two_sample_entries_switch_param_sets() {
    // Bascule au début d'un morceau (8 échantillons par morceau).
    const SWITCH: usize = 128;
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    // 2e entrée : même SPS au `level_idc` près (octet 3 du SPS, qui commence à l'octet 8).
    let mut second = config.clone();
    second[11] = second[11].wrapping_add(1);
    let sps1 = config[8..8 + usize::from(u16::from_be_bytes([config[6], config[7]]))].to_vec();
    let sps2 = second[8..8 + sps1.len()].to_vec();
    for s in &mut samples[SWITCH..] {
        s.entry = 2;
    }
    let sync: Vec<bool> = samples.iter().map(|s| s.sync).collect();
    let m = open_built(
        &video_mp4(vec![avc(config), avc(second)], samples, 4),
        dir.path(),
        "two.mp4",
    );
    let src = source(&*m);
    let mut au = Vec::new();
    let mut seen = [0, 0];
    for d in 0..src.len() {
        if !sync[d as usize] {
            continue;
        }
        src.read_au(d, &mut au).unwrap();
        let sps: Vec<Vec<u8>> = units(&au)
            .into_iter()
            .filter(|u| u[0] & 0x1F == 7)
            .collect();
        let expected = if (d as usize) < SWITCH { &sps1 } else { &sps2 };
        assert_eq!(sps, std::slice::from_ref(expected), "AU {d}");
        seen[usize::from((d as usize) >= SWITCH)] += 1;
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
    let msgs = messages(&*m);
    assert!(
        !msgs.iter().any(|m| m.id.contains("redefined")),
        "{:?}",
        msgs.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
}

// ------------------------------------------------------------------ ressource distante

/// Plage `bytes=a-b` d'une requête.
fn range(r: &str) -> (u64, u64) {
    let (a, b) = r.trim_start_matches("bytes=").split_once('-').unwrap();
    (a.parse().unwrap(), b.parse::<u64>().unwrap() + 1)
}

fn remote_open(server: &TestServer, path: &str) -> Box<dyn MediaFile> {
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> =
        Arc::new(NetResolver::remote(client, cancel, Arc::new(FsResolver)));
    registry()
        .open(
            Location::Url(server.url(path)),
            resolver,
            &workspace(),
            StoreOptions::default(),
        )
        .unwrap()
}

/// Plages demandées pour `path`.
fn ranges(server: &TestServer, path: &str) -> Vec<(u64, u64)> {
    server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p.ends_with(path))
        .filter_map(|(_, _, r)| r.as_deref().map(range))
        .collect()
}

#[test]
fn remote_moov_at_end_reads_tail_only() {
    let path = corpus_file("mp4_h264_aac");
    let data = std::fs::read(&path).unwrap();
    let top = ma_testkit::bmff::top_level(&data);
    let (mdat_at, _, mdat_size) = *top.iter().find(|t| &t.1 == b"mdat").unwrap();
    let (moov_at, _, moov_size) = *top.iter().find(|t| &t.1 == b"moov").unwrap();
    assert!(moov_at > mdat_at, "moov en fin attendu");
    let server = TestServer::start(path.parent().unwrap().to_path_buf());
    let m = remote_open(&server, "mp4_h264_aac.mp4");
    m.wait_first_frame().unwrap();
    let asked = ranges(&server, "mp4_h264_aac.mp4");
    let (mdat_at, mdat_end) = (mdat_at as u64, (mdat_at + mdat_size) as u64);
    assert!(
        asked
            .iter()
            .any(|&(a, b)| a <= moov_at as u64 && b >= (moov_at + moov_size) as u64),
        "moov jamais demandé : {asked:?}"
    );
    for &(a, b) in &asked {
        assert!(
            !(a <= mdat_at && b >= mdat_end),
            "mdat entier demandé : {asked:?}"
        );
    }
    let total: u64 = asked.iter().map(|(a, b)| b - a).sum();
    assert!(
        total < data.len() as u64,
        "{total} octets demandés : {asked:?}"
    );
    wait_end(&*m).unwrap();
}

#[test]
fn remote_index_reads_by_chunk() {
    let path = corpus_file("mp4_h264_aac");
    let data = std::fs::read(&path).unwrap();
    let never = AtomicBool::new(false);
    let limits = ma_bmff::Limits::default();
    let tree = ma_bmff::read_tree(&data, 0..data.len() as u64, &limits, &never).unwrap();
    let movie = ma_bmff::parse_movie(&data, &tree, &limits, &never).unwrap();
    let mut budget = ma_bmff::SampleBudget::new(&limits);
    let video = movie.tracks.iter().find(|t| &t.handler == b"vide").unwrap();
    let list = ma_bmff::samples(&data, &tree, video, &limits, &mut budget, &never).unwrap();
    let mut chunks: Vec<u32> = list.samples.iter().map(|s| s.chunk).collect();
    chunks.dedup();
    let server = TestServer::start(path.parent().unwrap().to_path_buf());
    let m = remote_open(&server, "mp4_h264_aac.mp4");
    wait_end(&*m).unwrap();
    let asked = ranges(&server, "mp4_h264_aac.mp4");
    assert!(
        asked.len() <= chunks.len() + 3,
        "{} requêtes pour {} morceaux vidéo : {asked:?}",
        asked.len(),
        chunks.len()
    );
}
