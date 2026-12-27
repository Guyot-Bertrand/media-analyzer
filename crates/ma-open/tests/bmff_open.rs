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

/// Le format d'une entrée Dolby Vision ne change rien à la lecture : mêmes images, mêmes unités,
/// mêmes messages.
#[ma_trace::covers("SYN.DOVI.01")]
#[test]
fn dolby_vision_formats_are_indexed() {
    let dir = tempfile::tempdir().unwrap();
    for (name, from, formats) in [
        ("mp4_hevc", b"hvc1", [b"dvh1", b"dvhe"]),
        ("mp4_h264_aac", b"avc1", [b"dva1", b"dvav"]),
    ] {
        let mut data = std::fs::read(corpus_file(name)).unwrap();
        let find = |from: usize, kind: &[u8; 4]| {
            from + data[from..].windows(4).position(|w| w == kind).unwrap()
        };
        let mut at = find(0, b"stsd");
        at = find(at, from);
        let plain = open_file(&corpus_file(name));
        wait_end(&*plain).unwrap();
        for format in formats {
            data[at..at + 4].copy_from_slice(format);
            let path = dir.path().join("dovi.mp4");
            std::fs::write(&path, &data).unwrap();
            let m = open_file(&path);
            wait_end(&*m).unwrap();
            let (got, want) = (source(&*m), source(&*plain));
            assert_eq!(got.codec(), want.codec());
            assert_eq!(got.len(), want.len());
            let (mut a, mut b) = (Vec::new(), Vec::new());
            for d in 0..got.len() {
                assert_eq!(got.entry(d), want.entry(d), "{name}, image {d}");
                got.read_au(d, &mut a).unwrap();
                want.read_au(d, &mut b).unwrap();
                assert_eq!(a, b, "{name}, image {d}");
            }
            assert_eq!(messages(&*m).len(), messages(&*plain).len(), "{name}");
        }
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
    open_counted_with(src, head, &BmffReader::default())
}

/// [`open_counted`] par le lecteur `reader` (bornes de lecture choisies).
fn open_counted_with(src: &Arc<Counted>, head: usize, reader: &BmffReader) -> Box<dyn MediaFile> {
    let input = Input {
        location: Location::File("counted.mp4".into()),
        source: Source::Http(Arc::clone(src) as Arc<dyn SourceImpl>),
        head: src.data[..head.min(src.data.len())].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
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

// ------------------------------------------------------------------ tour de correction 1

/// Messages d'identifiant `id`.
fn with_id<'a>(msgs: &'a [StoredMessage], id: &str) -> Vec<&'a StoredMessage> {
    msgs.iter().filter(|m| m.id == id).collect()
}

/// MP4 de `es_h264`, `moov` en tête.
fn h264_faststart() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    video_mp4(vec![avc(config)], samples, 4)
}

/// I1 : un MP4 coupé (moov en tête, `mdat` coupé ; ou fin du `moov` coupée) s'ouvre : images
/// lisibles indexées et publiées, constat de troncature : l'échantillon hors du fichier (erreur,
/// famille MP4, `check_movie` ; le lecteur ne le redit pas).
#[ma_trace::covers("MP4.OPEN.01")]
#[test]
fn truncated_mp4_opens_with_readable_frames() {
    let dir = tempfile::tempdir().unwrap();
    let full = h264_faststart();
    let cut = &full[..full.len() * 6 / 10];
    let m = open_built_unchecked(cut, dir.path(), "cut.mp4");
    m.wait_first_frame().unwrap();
    wait_end(&*m).unwrap();
    let n = source(&*m).len();
    assert!((100..250).contains(&n), "{n} images");
    let msgs = messages(&*m);
    assert_eq!(with_id(&msgs, "mp4-samples-beyond-file").len(), 0);
    let cut_msgs = with_id(&msgs, "mp4-sample-out-of-file");
    assert_eq!(
        cut_msgs.len(),
        1,
        "{:?}",
        msgs.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
    assert_eq!(cut_msgs[0].severity, ma_core::Severity::Error);
    assert_eq!(cut_msgs[0].family, ma_core::Family::Mp4);
    // Les images publiées se lisent.
    let mut au = Vec::new();
    source(&*m).read_au(n - 1, &mut au).unwrap();
    // `moov` en fin, coupé de ses derniers octets : la vidéo reste lisible.
    let data = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    let m = open_built_unchecked(&data[..data.len() - 40], dir.path(), "tail.mp4");
    m.wait_first_frame().unwrap();
    let _ = wait_end(&*m);
    assert!(!source(&*m).is_empty());
}

/// [`open_built`] sans attendre une indexation sans erreur.
fn open_built_unchecked(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    open_file(&path)
}

/// I2 (Ruling 18) : MP4 distant à gros échantillons (128 Kio) : l'indexation lit les têtes, pas
/// les échantillons (au plus 25 % du `mdat`, tête de sonde comprise).
#[ma_trace::covers("PERF.MP4.OPEN.01")]
#[test]
fn remote_big_samples_read_heads_only() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    samples.truncate(100);
    // Données de bourrage (NAL 12) jusqu'à 128 Kio par échantillon.
    for s in &mut samples {
        let pad = (128usize << 10).saturating_sub(s.data.len() + 4).max(16);
        s.data
            .extend_from_slice(&u32::try_from(pad).unwrap().to_be_bytes());
        s.data.push(0x0C);
        s.data.resize(s.data.len() + pad - 1, 0xFF);
    }
    let data = video_mp4(vec![avc(config)], samples, 4);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("big.mp4"), &data).unwrap();
    let mdat = ma_testkit::bmff::top_level(&data)
        .into_iter()
        .find(|t| &t.1 == b"mdat")
        .unwrap()
        .2 as u64;
    let server = TestServer::start(dir.path().to_path_buf());
    let m = remote_open(&server, "big.mp4");
    wait_end(&*m).unwrap();
    assert_eq!(source(&*m).len(), 100);
    let asked = ranges(&server, "big.mp4");
    let total: u64 = asked.iter().map(|(a, b)| b - a).sum();
    assert!(
        total * 4 <= mdat,
        "{total} octets demandés pour un mdat de {mdat} : {asked:?}"
    );
}

/// Annex B de toutes les AU d'une piste vidéo d'un TS du corpus.
fn es_of_ts(name: &str) -> Vec<u8> {
    let src = ma_ts::TsAuSource::open(&corpus_file(name)).unwrap();
    let mut es = Vec::new();
    let mut au = Vec::new();
    for d in 0..src.len() {
        src.read_au(d, &mut au).unwrap();
        es.extend_from_slice(&au);
    }
    es
}

/// MP4 HEVC à GOP ouverts (CRA hors de `stss`, qui ne liste que l'IDR initiale).
fn hevc_open_gop_mp4() -> Vec<u8> {
    let (config, samples) = es_samples(&es_of_ts("hevc_720p_open_gop"), Codec::Hevc, 4, 3600);
    assert_eq!(samples.iter().filter(|s| s.sync).count(), 1);
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"hvc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Hvc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// I3 : jeux de l'entrée devant tout point d'accès de l'index, CRA hors de `stss` compris.
#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn stream_rap_outside_stss_gets_param_sets() {
    let dir = tempfile::tempdir().unwrap();
    let m = open_built(&hevc_open_gop_mp4(), dir.path(), "cra.mp4");
    let src = source(&*m);
    let mut au = Vec::new();
    let mut cra = 0;
    for d in 0..src.len() {
        let e = src.entry(d).unwrap();
        src.read_au(d, &mut au).unwrap();
        let types: Vec<u8> = units(&au).iter().map(|u| (u[0] >> 1) & 0x3F).collect();
        let sets = [32u8, 33, 34].iter().all(|t| types.contains(t));
        assert_eq!(sets, e.rap != RapKind::None, "AU {d} : {types:?}");
        cra += usize::from(e.rap != RapKind::None && d > 0);
        let info = m.frame_info(video(&*m), d).unwrap().unwrap();
        assert_eq!(info.params.contains(ma_es::ParamSet::SPS), sets, "AU {d}");
    }
    assert!(cra > 0, "aucun CRA");
}

/// I4 : coupes par limite transmises au flux de messages (avertissements).
#[test]
fn limit_findings_reach_messages() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    // Échantillon 5 : 70 SEI vides devant sa tranche (coupe à 64 unités en tête).
    let mut many = Vec::new();
    for _ in 0..70 {
        many.extend_from_slice(&[0, 0, 0, 2, 0x06, 0x80]);
    }
    many.extend_from_slice(&samples[5].data);
    samples[5].data = many;
    let data = video_mp4(vec![avc(config)], samples, 4);
    let reader = BmffReader {
        limits: ma_bmff::Limits {
            max_samples: 100,
            ..ma_bmff::Limits::default()
        },
        ..BmffReader::default()
    };
    let m = open_counted_with(&Counted::new(data.clone()), 64 << 10, &reader);
    wait_end(&*m).unwrap();
    assert_eq!(source(&*m).len(), 100);
    let msgs = messages(&*m);
    let ids: Vec<&str> = msgs.iter().map(|m| m.id.as_str()).collect();
    for id in ["mp4-sample-limit", "mp4-head-units-limit"] {
        let found = with_id(&msgs, id);
        assert_eq!(found.len(), 1, "{id} : {ids:?}");
        assert_eq!(found[0].severity, ma_core::Severity::Warning, "{id}");
    }
    // `moov` plus grand que la borne de lecture d'une boîte.
    let reader = BmffReader {
        limits: ma_bmff::Limits {
            max_box_bytes: 1024,
            ..ma_bmff::Limits::default()
        },
        ..BmffReader::default()
    };
    let m = open_counted_with(&Counted::new(data), 64 << 10, &reader);
    let _ = wait_end(&*m);
    let msgs = messages(&*m);
    assert!(
        !with_id(&msgs, "mp4-box-read-limit").is_empty(),
        "{:?}",
        msgs.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
}

/// Piste chiffrée indexée d'après ses tables, ni décodée ni lue en syntaxe ; constat
/// (`mp4-encrypted`, une fois par piste chiffrée : vidéo et audio ; Tâche 14).
#[test]
fn encrypted_track_is_refused_explicitly() {
    let m = open_file(&corpus_file("mp4_cenc"));
    let _ = wait_end(&*m);
    let v = video(&*m);
    assert!(m.source(v).is_none());
    assert!(m.syntax(v).is_none());
    let idx = m.index_source(v).unwrap();
    assert!(!idx.is_empty());
    let mut au = Vec::new();
    assert!(idx.read_au(0, &mut au).is_err());
    let msgs = messages(&*m);
    assert_eq!(with_id(&msgs, "mp4-encrypted").len(), 2);
}

/// Index d'entrée d'échantillon hors des entrées : constat, AU refusée (jamais passée brute au
/// décodeur).
#[test]
fn bad_sample_entry_index_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    // Morceaux 2 et suivants (échantillons 8 et plus) : entrée 3, absente.
    for s in &mut samples[8..] {
        s.entry = 3;
    }
    let m = open_built(
        &video_mp4(vec![avc(config)], samples, 4),
        dir.path(),
        "e.mp4",
    );
    let src = source(&*m);
    let mut au = Vec::new();
    src.read_au(0, &mut au).unwrap();
    assert!(src.read_au(8, &mut au).is_err());
    let msgs = messages(&*m);
    assert_eq!(with_id(&msgs, "mp4-sample-entry-invalid").len(), 1);
}

/// PTS de l'index (liste d'édition comprise) contre `ffprobe` (`best_effort_timestamp`).
#[ma_trace::covers("MP4.PARSE.04")]
#[test]
fn pts_match_ffprobe() {
    for name in ["mp4_h264_aac", "mov_h264"] {
        let m = open_file(&corpus_file(name));
        wait_end(&*m).unwrap();
        let src = source(&*m);
        // Timescale de la piste vidéo (ffprobe rend ses PTS dans cette base).
        let data = std::fs::read(corpus_file(name)).unwrap();
        let never = AtomicBool::new(false);
        let limits = ma_bmff::Limits::default();
        let tree = ma_bmff::read_tree(&data, 0..data.len() as u64, &limits, &never).unwrap();
        let movie = ma_bmff::parse_movie(&data, &tree, &limits, &never).unwrap();
        let ts = movie
            .tracks
            .iter()
            .find(|t| &t.handler == b"vide")
            .unwrap()
            .timescale;
        let mut want: Vec<i64> = ma_testkit::ffprobe_frames(&corpus_file(name))
            .iter()
            .map(|f| ma_bmff::to_90k(i128::from(f.pts), u64::from(ts)))
            .collect();
        want.sort_unstable();
        assert_eq!(want.len(), src.len() as usize, "{name}");
        for (p, w) in (0..src.len()).zip(&want) {
            let got = src.entry(src.decode_idx_of(p).unwrap()).unwrap().pts;
            assert!(
                (got - w).abs() <= 1,
                "{name} : image {p} : {got} contre ffprobe {w}"
            );
        }
    }
}

/// S4 : une longue suite d'échantillons à entrée inutilisable ne s'accumule pas en attente
/// d'AU (assertion de borne de la passe, active en debug) ; tout est indexé.
#[test]
fn many_bad_entries_stay_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    samples.truncate(8);
    let filler = SampleSpec {
        data: vec![0, 0, 0, 2, 0x01, 0x22],
        duration: 3600,
        cts: 0,
        sync: false,
        entry: 3,
    };
    samples.extend(std::iter::repeat_n(filler, 10_000));
    let m = open_built(
        &video_mp4(vec![avc(config)], samples, 4),
        dir.path(),
        "bad.mp4",
    );
    assert_eq!(source(&*m).len(), 10_008);
    assert_eq!(with_id(&messages(&*m), "mp4-sample-entry-invalid").len(), 1);
}

/// S5 : deux pistes vidéo de même `track_ID` : la 2e est écartée, constat.
#[test]
fn duplicate_track_id_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let track = |samples: Vec<SampleSpec>| TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![avc(config.clone())],
        samples,
        edits: Vec::new(),
        length_size: 4,
    };
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![track(samples.clone()), track(samples[..10].to_vec())],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let m = open_built(&bytes, dir.path(), "dup.mp4");
    assert_eq!(m.videos().len(), 1);
    assert_eq!(source(&*m).len(), samples.len() as u32);
    assert_eq!(with_id(&messages(&*m), "mp4-track-id-duplicate").len(), 1);
}

/// S5, défense en profondeur : la source d'AU elle-même refuse un échantillon chiffré.
#[test]
fn encrypted_samples_refused_by_the_au_source() {
    let path = corpus_file("mp4_cenc");
    let reader = BmffReader::default();
    let data = std::fs::read(&path).unwrap();
    let input = Input {
        location: Location::File(path.clone()),
        source: Source::File(FileSource::open(&path).unwrap()),
        head: data[..data.len().min(64 << 10)].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let media = reader.open_media(input, store()).unwrap();
    let t = media.wait_first_frame().unwrap();
    let src = media.bmff_source(t).unwrap();
    let mut au = Vec::new();
    assert!(src.read_au(0, &mut au).is_err());
    let s = src.sample(0).unwrap().unwrap();
    assert!(s.encrypted());
    assert!(src.read_sample_at(&s, &mut au).is_err());
    assert_eq!(au, Vec::<u8>::new());
}
