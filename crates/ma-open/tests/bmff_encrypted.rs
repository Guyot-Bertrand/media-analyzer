//! Chiffrement MP4 signalé, jamais déchiffré (M8b, Tâche 14, MP4.ENC.01) : un avertissement
//! `mp4-encrypted` par piste chiffrée (schéma, KID par défaut, systèmes `pssh` reconnus) ; une
//! piste vidéo chiffrée n'a ni source d'AU ni accès à la syntaxe, ses images viennent des tables
//! seules (point d'accès d'après `stss` ou les drapeaux des fragments), sans lecture d'un octet
//! de ses échantillons ; structure, pistes et fragments restent lisibles.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ma_core::{Codec, Family, Param, PictureType, RapKind};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{
    BmffReader, FormatReader, FsResolver, Input, Launch, Location, MediaFile, OpenError,
    OpenOptions, Registry,
};
use ma_store::{MessageFilter, PageFrom, Store, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, PsshSpec, SampleEntrySpec, SampleSpec, TrackSpec, build,
    es_samples,
};
use ma_testkit::{corpus_file, manifest};
use ma_trace::covers;

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);

const WIDEVINE: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn store() -> Arc<Store> {
    workspace().create_store(StoreOptions::default()).unwrap()
}

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &workspace(),
        StoreOptions::default(),
    )
    .unwrap()
}

fn open_bytes(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    m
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

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

fn with_id<'a>(msgs: &'a [StoredMessage], id: &str) -> Vec<&'a StoredMessage> {
    msgs.iter().filter(|m| m.id == id).collect()
}

fn param(m: &StoredMessage, k: &str) -> Option<Param> {
    m.params
        .iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.clone())
}

#[allow(clippy::unnecessary_wraps)] // Comparé à `param(…)`, qui rend une `Option`.
fn text(s: &str) -> Option<Param> {
    Some(Param::Text(s.to_owned()))
}

/// Message `mp4-encrypted` de la piste `track` (exactement un).
fn encrypted_of(msgs: &[StoredMessage], track: u32) -> StoredMessage {
    let found: Vec<&StoredMessage> = with_id(msgs, "mp4-encrypted")
        .into_iter()
        .filter(|m| param(m, "track") == Some(Param::UInt(u64::from(track))))
        .collect();
    assert_eq!(found.len(), 1, "piste {track} : {found:#?}");
    assert_eq!(param(found[0], "part"), text("all"));
    found[0].clone()
}

// ------------------------------------------------------------------ source comptée

/// Fichier en mémoire, local, qui garde ses lectures.
#[derive(Debug)]
struct Counted {
    data: Vec<u8>,
    reads: Mutex<Vec<(u64, usize)>>,
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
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

/// Ouverture directe par le lecteur BMFF, tête de 64 Kio (lectures suivantes comptées).
fn open_counted(src: &Arc<Counted>) -> Box<dyn MediaFile> {
    let reader = BmffReader::default();
    let input = Input {
        location: Location::File("counted.mp4".into()),
        source: Source::Http(Arc::clone(src) as Arc<dyn SourceImpl>),
        head: src.data[..src.data.len().min(64 << 10)].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let kind = reader.detect(&input.head).unwrap();
    reader.open(input, kind, store()).unwrap()
}

/// Plages `(offset, taille)` des échantillons de la piste `track` (tables du `moov`).
#[allow(clippy::ptr_arg)] // `ByteSource` est pour `Vec<u8>`.
fn sample_ranges(data: &Vec<u8>, track: u32) -> Vec<(u64, u32)> {
    let never = AtomicBool::new(false);
    let limits = ma_bmff::Limits::default();
    let tree = ma_bmff::read_tree(data, 0..data.len() as u64, &limits, &never).unwrap();
    let movie = ma_bmff::parse_movie(data, &tree, &limits, &never).unwrap();
    let mut budget = ma_bmff::SampleBudget::new(&limits);
    let t = movie.tracks.iter().find(|t| t.track_id == track).unwrap();
    let list = ma_bmff::samples(data, &tree, t, &limits, &mut budget, &never).unwrap();
    list.samples.iter().map(|s| (s.offset, s.size)).collect()
}

// ------------------------------------------------------------------ fichiers construits

fn avc_entry(config: Vec<u8>) -> SampleEntrySpec {
    SampleEntrySpec::Avc {
        config,
        width: 1280,
        height: 720,
    }
}

fn encrypted(inner: SampleEntrySpec, kid: [u8; 16]) -> SampleEntrySpec {
    SampleEntrySpec::Encrypted {
        inner: Box::new(inner),
        scheme: *b"cenc",
        kid,
    }
}

fn video_track(id: u32, entry: SampleEntrySpec, samples: Vec<SampleSpec>) -> TrackSpec {
    TrackSpec {
        track_id: id,
        handler: *b"vide",
        timescale: 90_000,
        language: *b"und",
        entries: vec![entry],
        samples,
        edits: Vec::new(),
        length_size: 4,
    }
}

fn spec(tracks: Vec<TrackSpec>, layout: Layout, pssh: Vec<PsshSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks,
        layout,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh,
    }
}

// ------------------------------------------------------------------ tests

#[test]
#[covers("MP4.ENC.01")]
fn cenc_warning_cites_scheme_kid_systems() {
    let m = open_file(&corpus_file("mp4_cenc"));
    wait_end(&*m).unwrap();
    let msgs = messages(&*m);
    let cenc = manifest("mp4_cenc").cenc().unwrap().clone();
    // Un seul avertissement par piste chiffrée (vidéo `encv`, audio `enca`), aucun autre
    // message de chiffrement.
    assert_eq!(with_id(&msgs, "mp4-encrypted").len(), 2);
    assert!(with_id(&msgs, "mp4-track-encrypted").is_empty());
    for track in [1, 2] {
        let w = encrypted_of(&msgs, track);
        assert_eq!(w.severity, ma_core::Severity::Warning);
        assert_eq!(w.family, Family::Mp4);
        assert_eq!(w.sub_family, "Structure");
        assert_eq!(param(&w, "scheme"), text(&cenc.scheme));
        assert_eq!(param(&w, "kid"), text(&cenc.kid));
        assert_eq!(param(&w, "systems"), text("Widevine, PlayReady, FairPlay"));
        assert_eq!(param(&w, "unknown_systems"), Some(Param::UInt(0)));
        assert_eq!(param(&w, "kid_known"), Some(Param::UInt(1)));
        assert_eq!(param(&w, "known_systems"), Some(Param::UInt(3)));
    }
}

#[test]
#[covers("MP4.ENC.01")]
fn encrypted_track_never_decoded() {
    let data = std::fs::read(corpus_file("mp4_cenc")).unwrap();
    let video_samples = sample_ranges(&data, 1);
    let src = Arc::new(Counted {
        data,
        reads: Mutex::new(Vec::new()),
    });
    let m = open_counted(&src);
    wait_end(&*m).unwrap();
    let v = m.videos().first().expect("une vidéo").id;
    assert!(m.source(v).is_none());
    assert!(m.syntax(v).is_none());
    assert!(m.syntax_background(v).is_none());
    let msgs = messages(&*m);
    let decoded: Vec<_> = msgs
        .iter()
        .filter(|x| matches!(x.family, Family::Syntax | Family::Decode))
        .collect();
    assert!(decoded.is_empty(), "{decoded:#?}");
    // Aucune lecture dans les plages des échantillons vidéo.
    let reads = src.reads.lock().unwrap().clone();
    for (at, len) in &reads {
        let end = at + *len as u64;
        let hit = video_samples
            .iter()
            .find(|(o, s)| *at < o + u64::from(*s) && *o < end);
        assert!(
            hit.is_none(),
            "lecture {at}+{len} dans l'échantillon {hit:?}"
        );
    }
}

#[test]
fn encrypted_structure_still_readable() {
    let m = open_file(&corpus_file("mp4_cenc"));
    wait_end(&*m).unwrap();
    // Piste audio chiffrée listée (les vidéos lues sont les pistes vidéo du fichier).
    let rows = m.store().tracks().unwrap();
    assert!(rows.iter().any(|r| r.pid == 2));
    let v = m.videos().first().expect("une vidéo").id;
    assert_eq!(v, 1);
    // Index des tables seules : toutes les images, points d'accès d'après `stss` (GOP de 25).
    let idx = m.index_source(v).unwrap();
    assert_eq!(idx.len(), 250);
    let mut au = Vec::new();
    assert!(idx.read_au(0, &mut au).is_err());
    for d in 0..idx.len() {
        let e = idx.entry(d).unwrap();
        let sync = d % 25 == 0;
        // GOP non lu : jamais dit fermé (Ruling 30).
        let rap = if sync {
            RapKind::Intra { closed_gop: false }
        } else {
            RapKind::None
        };
        assert_eq!(e.rap, rap, "image {d}");
        let want = if sync { PictureType::I } else { PictureType::P };
        assert_eq!(e.picture, want, "image {d}");
    }
    // Unités de la piste audio chiffrée listées (tables seules).
    assert!(!m.store().units(2, 0..10).unwrap().is_empty());
}

/// fMP4 chiffré : images des drapeaux des fragments, ni source ni syntaxe ; un avertissement.
#[test]
#[covers("MP4.ENC.01")]
fn encrypted_fragmented_from_flags_only() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let n = samples.len();
    let syncs: Vec<bool> = samples.iter().map(|s| s.sync).collect();
    let bytes = build(&spec(
        vec![video_track(
            1,
            encrypted(avc_entry(config), [5; 16]),
            samples,
        )],
        Layout::Fragmented {
            samples_per_fragment: 10,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        vec![PsshSpec {
            system: WIDEVINE,
            kids: vec![[5; 16]],
        }],
    ));
    let m = open_bytes(&bytes, dir.path(), "enc.mp4");
    assert!(m.source(1).is_none() && m.syntax(1).is_none());
    let idx = m.index_source(1).unwrap();
    assert_eq!(idx.len() as usize, n);
    for (d, sync) in syncs.iter().enumerate() {
        let e = idx.entry(d as u32).unwrap();
        assert_eq!(e.rap != RapKind::None, *sync, "image {d}");
    }
    let msgs = messages(&*m);
    let w = encrypted_of(&msgs, 1);
    assert_eq!(param(&w, "kid"), text("05050505050505050505050505050505"));
    assert_eq!(param(&w, "systems"), text("Widevine"));
    assert!(
        msgs.iter()
            .all(|x| !matches!(x.family, Family::Syntax | Family::Decode))
    );
}

/// Fichier hostile : un millier de `pssh` (même système reconnu, systèmes inconnus répétés, longues
/// listes de KID) : un seul avertissement par piste, systèmes reconnus nommés une fois, inconnus
/// comptés une fois chacun ; texte borné.
#[test]
fn many_pssh_stay_one_bounded_warning() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let mut pssh = Vec::new();
    for k in 0..1000u32 {
        let system = match k % 4 {
            0 | 1 => WIDEVINE,
            2 => [7; 16],
            _ => [8; 16],
        };
        let kids = (0..64u8).map(|i| [i; 16]).collect();
        pssh.push(PsshSpec { system, kids });
    }
    let bytes = build(&spec(
        vec![video_track(
            1,
            encrypted(avc_entry(config), [9; 16]),
            samples,
        )],
        Layout::MoovFirst,
        pssh,
    ));
    let m = open_bytes(&bytes, dir.path(), "pssh.mp4");
    let msgs = messages(&*m);
    assert_eq!(with_id(&msgs, "mp4-encrypted").len(), 1);
    let w = encrypted_of(&msgs, 1);
    assert_eq!(param(&w, "systems"), text("Widevine"));
    assert_eq!(param(&w, "unknown_systems"), Some(Param::UInt(2)));
}

/// Carry de la Tâche 10 : seize vidéos chiffrées devant une vidéo en clair ; la vidéo en clair
/// garde ses images (les chiffrées cèdent la place au plafond), chaque piste chiffrée a son
/// avertissement, même celle écartée par le plafond.
#[test]
fn clear_video_kept_behind_encrypted_ones() {
    let dir = tempfile::tempdir().unwrap();
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let samples: Vec<SampleSpec> = samples.into_iter().take(10).collect();
    let mut tracks: Vec<TrackSpec> = (1..=16)
        .map(|id| {
            video_track(
                id,
                encrypted(avc_entry(config.clone()), [id as u8; 16]),
                samples.clone(),
            )
        })
        .collect();
    tracks.push(video_track(17, avc_entry(config), samples.clone()));
    let bytes = build(&spec(tracks, Layout::MoovFirst, Vec::new()));
    let m = open_bytes(&bytes, dir.path(), "seventeen.mp4");
    let ids: Vec<u32> = m.videos().iter().map(|v| v.id).collect();
    assert_eq!(ids.len(), 16);
    assert!(ids.contains(&17), "{ids:?}");
    assert_eq!(m.source(17).unwrap().len(), 10);
    let msgs = messages(&*m);
    assert_eq!(with_id(&msgs, "mp4-encrypted").len(), 16);
    for id in 1..=16 {
        let w = encrypted_of(&msgs, id);
        assert_eq!(param(&w, "systems"), text(""));
        assert_eq!(param(&w, "known_systems"), Some(Param::UInt(0)));
        assert_eq!(param(&w, "unknown_systems"), Some(Param::UInt(0)));
    }
    assert_eq!(with_id(&msgs, "mp4-video-tracks-limit").len(), 1);
}

/// Fichier en mémoire dont chaque lecture prend `delay` (source lente ou distante).
#[derive(Debug)]
struct Slow {
    data: Vec<u8>,
    delay: Duration,
}

impl ReadAt for Slow {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        std::thread::sleep(self.delay);
        let from = (offset as usize).min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Slow {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Local
    }
}

/// Rulings 30 et 31 : vidéo par défaut = la 1re vidéo en clair, choisie après la lecture du
/// `moov`, même placée après une vidéo chiffrée et même si la chiffrée (indexée sans lecture)
/// publie ses images bien avant : source lente, chaque lecture plus longue qu'une tranche
/// d'attente de `first_frame`.
#[test]
fn default_video_is_the_clear_one() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let tracks = vec![
        video_track(
            1,
            encrypted(avc_entry(config.clone()), [1; 16]),
            samples.clone(),
        ),
        video_track(2, avc_entry(config), samples),
    ];
    let data = build(&spec(tracks, Layout::MoovFirst, Vec::new()));
    let reader = BmffReader::default();
    let src = Arc::new(Slow {
        data: data.clone(),
        delay: Duration::from_millis(150),
    });
    let input = Input {
        location: Location::File("slow.mp4".into()),
        source: Source::Http(Arc::clone(&src) as Arc<dyn SourceImpl>),
        // Tête : `ftyp` et début du `moov` seulement, le reste lu par la source lente.
        head: data[..512].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let kind = reader.detect(&input.head).unwrap();
    let m = reader.open(input, kind, store()).unwrap();
    assert_eq!(m.wait_first_frame().unwrap(), 2);
    // La chiffrée était bien publiée la première (sinon le test ne prouve rien).
    let idx = m.index_source(1).unwrap();
    assert!(!idx.is_empty());
    m.cancel_index();
    // Sans vidéo en clair : la chiffrée.
    let m = open_file(&corpus_file("mp4_cenc"));
    assert_eq!(m.wait_first_frame().unwrap(), 1);
}
