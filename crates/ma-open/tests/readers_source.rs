//! Lecteurs TS et ES sur toute `ma_io::Source` (M8a, Tâche 3) : une ressource servie derrière
//! `Source::Http` s'ouvre et se lit comme le fichier ; l'état constaté de la source est partagé ;
//! l'attente de la 1re image est réveillée par la publication (pas de sondage) ; une annulation
//! donne `Abandoned` pour les deux lecteurs.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ma_core::{AuReadError, AuSource, Codec};
use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl};
use ma_open::{
    EsFile, ForcedFormat, FsResolver, Location, MediaFile, OpenError, Registry, Resolver,
};
use ma_store::{Store, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_ts::TsFile;

/// Délai de garde des attentes des tests.
const LIMIT: Duration = Duration::from_secs(60);

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn store(ws: &Arc<Workspace>) -> Arc<Store> {
    ws.create_store(StoreOptions::default()).unwrap()
}

/// Ressource « distante » de test, en mémoire : latence par lecture, contrôle qui peut rendre
/// `Modified`.
struct Remote {
    data: Vec<u8>,
    latency: Duration,
    modified: AtomicBool,
}

impl Remote {
    fn new(data: Vec<u8>, latency: Duration) -> Remote {
        Remote {
            data,
            latency,
            modified: AtomicBool::new(false),
        }
    }
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Remote").field(&self.data.len()).finish()
    }
}

impl ReadAt for Remote {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if !self.latency.is_zero() {
            std::thread::sleep(self.latency);
        }
        let Some(rest) = usize::try_from(offset)
            .ok()
            .and_then(|o| self.data.get(o..))
        else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

impl SourceImpl for Remote {
    fn check_unchanged(&self) -> Result<(), IoError> {
        if self.modified.load(Ordering::SeqCst) {
            Err(IoError::Modified)
        } else {
            Ok(())
        }
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }
}

fn http(data: Vec<u8>, latency: Duration) -> Source {
    Source::Http(Arc::new(Remote::new(data, latency)))
}

/// Résolveur qui sert le fichier désigné, lu en mémoire, derrière `Source::Http`, après avoir
/// ajouté `prefix` octets nuls en tête et `suffix` à la fin.
struct MemResolver {
    latency: Duration,
    prefix: usize,
    suffix: Vec<u8>,
    opened: AtomicU32,
}

impl MemResolver {
    fn plain() -> MemResolver {
        MemResolver {
            latency: Duration::ZERO,
            prefix: 0,
            suffix: Vec::new(),
            opened: AtomicU32::new(0),
        }
    }
}

impl Resolver for MemResolver {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        let Location::File(path) = loc else {
            unreachable!("emplacement de test");
        };
        self.opened.fetch_add(1, Ordering::SeqCst);
        let mut data = vec![0u8; self.prefix];
        data.extend(std::fs::read(path).map_err(IoError::Os)?);
        data.extend_from_slice(&self.suffix);
        Ok(http(data, self.latency))
    }
}

/// Attend la fin de l'indexation (bornée).
fn wait_end(f: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(r) = f.index_end() {
            return r;
        }
        assert!(t0.elapsed() < LIMIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Nombre d'images, PTS et octets de la 1re image de la vidéo montrée, index complet.
fn summary(f: &dyn MediaFile) -> (u32, i64, Vec<u8>) {
    let video = f.wait_first_frame().unwrap();
    wait_end(f).unwrap();
    assert!(f.progress().complete);
    let src = f.source(video).unwrap();
    let mut au = Vec::new();
    src.read_au(0, &mut au).unwrap();
    (src.len(), src.entry(0).unwrap().pts, au)
}

/// Même corpus ouvert par le fichier et par une `Source::Http` en mémoire : mêmes images.
fn same_as_file(name: &str) {
    let reg = Registry::mvp();
    let ws = workspace();
    let path = corpus_file(name);
    let open = |r: Arc<dyn Resolver>| {
        reg.open(
            Location::File(path.clone()),
            r,
            &ws,
            StoreOptions::default(),
        )
        .unwrap()
    };
    let file = open(Arc::new(FsResolver));
    let mem = Arc::new(MemResolver::plain());
    let remote = open(Arc::clone(&mem) as Arc<dyn Resolver>);
    assert_eq!(mem.opened.load(Ordering::SeqCst), 1);
    let (a, b) = (summary(file.as_ref()), summary(remote.as_ref()));
    assert!(a.0 > 0, "{name} : aucune image");
    assert_eq!(a, b, "{name}");
    file.close();
    remote.close();
}

#[test]
fn ts_reader_reads_dyn_source() {
    same_as_file("ts_ref");
}

#[test]
fn es_reader_reads_dyn_source() {
    same_as_file("es_h264");
}

/// Le contrôle de fin de l'indexation constate `Modified` : une source obtenue avant le voit à sa
/// 1re lecture, sans attendre son propre contrôle (état partagé).
#[test]
fn es_source_shares_health() {
    let ws = workspace();
    let remote = Arc::new(Remote::new(
        std::fs::read(corpus_file("es_h264")).unwrap(),
        Duration::ZERO,
    ));
    remote.modified.store(true, Ordering::SeqCst);
    let mut f = EsFile::start(
        Source::Http(Arc::clone(&remote) as Arc<dyn SourceImpl>),
        Codec::H264,
        store(&ws),
    );
    let src = f.source();
    let r = f.join();
    assert!(
        matches!(r, Err(ma_open::IndexError::Io(IoError::Modified))),
        "{r:?}"
    );
    assert!(src.len() > 0);
    let mut buf = Vec::new();
    assert_eq!(src.read_au(0, &mut buf), Err(AuReadError::Modified));
}

/// Comme une `TsAuSource`, une `EsAuSource` garde la base vivante : le fichier lâché, elle reste
/// lisible (détail validé compris) ; la dernière référence lâchée, la base est supprimée.
#[test]
fn es_source_keeps_the_base() {
    let ws = workspace();
    let s = store(&ws);
    let path = s.path().to_owned();
    let mut f = EsFile::start(
        http(
            std::fs::read(corpus_file("es_h264")).unwrap(),
            Duration::ZERO,
        ),
        Codec::H264,
        s,
    );
    f.join().unwrap();
    let src = f.source();
    drop(f);
    assert!(path.exists());
    assert!(src.au_info(0).unwrap().is_some());
    src.read_au(0, &mut Vec::new()).unwrap();
    drop(src);
    assert!(!path.exists(), "base gardée après la dernière source");
}

/// Instant où `published()` devient vrai, vu par un test qui tourne sans dormir.
fn published_at(published: impl Fn() -> bool) -> Instant {
    let t0 = Instant::now();
    while !published() {
        assert!(t0.elapsed() < LIMIT, "aucune image publiée");
        std::thread::yield_now();
    }
    Instant::now()
}

/// `wait_first_frame` est réveillée par la publication : rendue moins de 20 ms après la
/// publication de la 1re image (lectures lentes : l'attente commence bien avant).
#[test]
fn wait_first_frame_no_poll() {
    let ws = workspace();
    let latency = Duration::from_millis(150);
    // TS.
    let data = std::fs::read(corpus_file("ts_ref")).unwrap();
    let (src, format, start) = ma_ts::probe_source(http(data, latency)).unwrap();
    let ts = TsFile::start(src, format, start, store(&ws));
    let (got, returned, published) = std::thread::scope(|s| {
        let waiter = s.spawn(|| {
            let r = ts.wait_first_frame(Duration::from_secs(5));
            (r, Instant::now())
        });
        let index = ts.index();
        let at = published_at(|| {
            index
                .videos()
                .iter()
                .any(|&(pid, _)| index.with_video(pid, ma_ts::VideoIndex::published) > Some(0))
        });
        let (r, returned) = waiter.join().unwrap();
        (r, returned, at)
    });
    let pid = got.unwrap().expect("vidéo du TS");
    assert!(ts.source(u16::try_from(pid).unwrap()).is_some());
    let late = returned.saturating_duration_since(published);
    assert!(late < Duration::from_millis(20), "TS : {late:?}");
    // ES.
    let data = std::fs::read(corpus_file("es_h264")).unwrap();
    let es = EsFile::start(http(data, latency), Codec::H264, store(&ws));
    let (got, returned, published) = std::thread::scope(|s| {
        let waiter = s.spawn(|| {
            let r = es.wait_first_frame(Duration::from_secs(5));
            (r, Instant::now())
        });
        let at = published_at(|| es.index().published() > 0);
        let (r, returned) = waiter.join().unwrap();
        (r, returned, at)
    });
    assert_eq!(got.unwrap(), Some(ma_open::ES_TRACK));
    let late = returned.saturating_duration_since(published);
    assert!(late < Duration::from_millis(20), "ES : {late:?}");
    // Délai écoulé sans image : `None`, rendu à l'échéance.
    let data = std::fs::read(corpus_file("es_h264")).unwrap();
    let slow = EsFile::start(http(data, Duration::from_secs(2)), Codec::H264, store(&ws));
    let t0 = Instant::now();
    assert_eq!(
        slow.wait_first_frame(Duration::from_millis(50)).unwrap(),
        None
    );
    assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
    slow.cancel();
}

/// Annulation pendant l'indexation, avant toute image : `Abandoned` pour le TS comme pour l'ES,
/// à l'attente de la 1re image comme à la fin de l'indexation (une seule traduction).
#[test]
fn cancelled_is_abandoned_for_both() {
    let reg = Registry::mvp();
    let ws = workspace();
    // TS : passe retenue à son 1er point de contrôle (longueur propre au test), annulation
    // demandée pendant la retenue.
    let mut null = [0xFF_u8; 188];
    null[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
    let suffix: Vec<u8> = null.repeat(11);
    let len = std::fs::metadata(corpus_file("ts_ref")).unwrap().len() + suffix.len() as u64;
    let hold = ma_ts::test_hooks::hold(len, ma_ts::test_hooks::HoldPoint::FirstCheck);
    let resolver = MemResolver {
        suffix,
        ..MemResolver::plain()
    };
    let ts = reg
        .open(
            Location::File(corpus_file("ts_ref")),
            Arc::new(resolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    assert!(hold.wait_reached(LIMIT), "passe jamais retenue");
    ts.cancel_index();
    hold.release();
    check_abandoned(ts.as_ref(), "TS");
    // ES : 3 Mio de zéros en tête (aucune image dans les premiers blocs), lus lentement ;
    // l'annulation arrive pendant la lecture du 1er bloc.
    let resolver = MemResolver {
        latency: Duration::from_millis(200),
        prefix: 3 << 20,
        ..MemResolver::plain()
    };
    let (input, reader, kind) = reg
        .probe_as(
            Location::File(corpus_file("es_h264")),
            Arc::new(resolver),
            ForcedFormat::RawEs(Codec::H264),
        )
        .unwrap();
    let es = reg.open_probed(input, reader, kind, store(&ws)).unwrap();
    es.cancel_index();
    check_abandoned(es.as_ref(), "ES");
}

fn check_abandoned(f: &dyn MediaFile, what: &str) {
    let first = f.wait_first_frame();
    assert!(
        matches!(first, Err(OpenError::Abandoned)),
        "{what} : {first:?}"
    );
    let end = wait_end(f);
    assert!(matches!(end, Err(OpenError::Abandoned)), "{what} : {end:?}");
    assert!(!f.progress().complete, "{what}");
    f.close();
}

/// Garde-fou du résolveur de test : il lit bien le fichier désigné.
#[test]
fn mem_resolver_serves_the_file() {
    let r = MemResolver::plain();
    let path: &Path = &corpus_file("ts_ref");
    let src = r.open(&Location::File(path.to_owned())).unwrap();
    assert_eq!(src.len(), std::fs::metadata(path).unwrap().len());
    assert!(matches!(src, Source::Http(_)));
}

/// ES brut servi par une source dont une étendue, au milieu, ne se lit plus : l'indexation
/// s'arrête là, et toutes les images déjà indexées se lisent par le cache.
struct Broken {
    inner: Remote,
    lost: std::ops::Range<u64>,
}

impl std::fmt::Debug for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Broken").field(&self.lost).finish()
    }
}

impl ReadAt for Broken {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        if offset < self.lost.end && offset + buf.len() as u64 > self.lost.start {
            return Err(IoError::Net {
                kind: NetErrorKind::Status(404),
                url: "http://127.0.0.1/s1".into(),
            });
        }
        self.inner.read_at(offset, buf)
    }
}

impl SourceImpl for Broken {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }

    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        (offset < self.lost.end).then_some(self.lost.start)
    }
}

fn es_file(src: Source) -> EsFile {
    let mut f = EsFile::start(src, Codec::H264, store(&workspace()));
    let _ = f.join();
    f
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn raw_es_images_before_unreadable_bytes_are_read() {
    let data = std::fs::read(corpus_file("es_h264")).unwrap();
    // Assez long pour que l'étendue illisible vienne après une lecture entière de l'indexation.
    let data = data.repeat((3 << 20) / data.len() + 1);
    let whole = es_file(http(data.clone(), Duration::ZERO));
    let half = data.len() as u64 - 100_000;
    let broken = es_file(Source::Http(Arc::new(Broken {
        inner: Remote::new(data, Duration::ZERO),
        lost: half..half + 1_000,
    })));
    let (src, want) = (broken.source(), whole.source());
    assert!(src.len() > 0 && src.len() < want.len(), "{}", src.len());
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for i in 0..src.len() {
        src.read_au(i, &mut a)
            .unwrap_or_else(|e| panic!("image {i} : {e:?}"));
        want.read_au(i, &mut b).unwrap();
        assert!(a == b, "image {i}");
    }
}
