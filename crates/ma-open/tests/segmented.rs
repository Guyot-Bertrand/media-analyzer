//! Ressource segmentée (`ma_open::ott`) contre le serveur de test local
//! (`ma_testkit::http`) : aucune requête ne sort de la machine.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_io::{IoError, NetErrorKind, ReadAt, Source, SourceImpl};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{
    Identity, InitPlan, MAX_SEGMENTS, NetResolver, SegmentOrigin, SegmentPlan, SegmentState,
    SegmentTable, SegmentedSource, VariantRef,
};
use ma_open::{FsResolver, Location, Resolver};
use ma_store::Workspace;
use ma_testkit::http::{Fault, TestServer};
use url::Url;

/// Contenu reconnaissable du segment `seed`.
fn pattern(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 7 + i / 251 + usize::from(seed) * 31) % 256).unwrap())
        .collect()
}

const SIZES: [usize; 3] = [1000, 1500, 700];

struct Fixture {
    dir: tempfile::TempDir,
    server: TestServer,
    ws: Arc<Workspace>,
    cancel: Arc<AtomicBool>,
    resolver: Arc<dyn Resolver>,
    client: Arc<HttpClient>,
    /// Octets attendus de chaque segment.
    data: Vec<Vec<u8>>,
}

impl Fixture {
    /// Trois segments `/s0.ts`, `/s1.ts`, `/s2.ts` (tailles [`SIZES`]).
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let data: Vec<Vec<u8>> = SIZES
            .iter()
            .enumerate()
            .map(|(i, &n)| pattern(u8::try_from(i).unwrap(), n))
            .collect();
        for (i, d) in data.iter().enumerate() {
            std::fs::write(dir.path().join(format!("s{i}.ts")), d).unwrap();
        }
        let server = TestServer::start(dir.path().to_path_buf());
        let cancel = Arc::new(AtomicBool::new(false));
        let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
        let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::local(
            Arc::clone(&client),
            Arc::clone(&cancel),
            Arc::new(FsResolver),
        ));
        Fixture {
            dir,
            server,
            ws: Arc::new(Workspace::temporary().unwrap()),
            cancel,
            resolver,
            client,
            data,
        }
    }

    fn plan(&self) -> Vec<SegmentPlan> {
        (0..SIZES.len())
            .map(|i| plan_item(i, self.server.url(&format!("/s{i}.ts"))))
            .collect()
    }

    fn build(
        &self,
        plan: Vec<SegmentPlan>,
    ) -> Result<(SegmentedSource, Arc<SegmentTable>), IoError> {
        SegmentedSource::build(
            plan,
            Arc::clone(&self.resolver),
            self.ws.create_seg_cache().unwrap(),
            Arc::new(Identity),
            Arc::clone(&self.cancel),
        )
    }

    fn concat(&self) -> Vec<u8> {
        self.data.concat()
    }

    fn gets(&self, path: &str) -> usize {
        self.server
            .requests()
            .iter()
            .filter(|(m, p, _)| m == "GET" && p == path)
            .count()
    }
}

fn plan_item(i: usize, uri: Url) -> SegmentPlan {
    let i32 = u32::try_from(i).unwrap();
    SegmentPlan {
        seq: i as u64,
        uri,
        origin: SegmentOrigin::Listed { line: 3 + 2 * i32 },
        declared_start: Some(4.0 * f64::from(i32)),
        declared_duration: Some(4.0),
        byterange: None,
        discontinuity: false,
        gap: false,
        key: None,
        init: None,
        dash: None,
    }
}

fn read_all(src: &SegmentedSource) -> Vec<u8> {
    let mut out = vec![0u8; usize::try_from(src.len()).unwrap()];
    let mut done = 0;
    while done < out.len() {
        let n = src.read_at(done as u64, &mut out[done..]).unwrap();
        assert!(n > 0, "lecture courte à {done}");
        done += n;
    }
    out
}

/// Lève `flag` après `after`, depuis un autre fil ; rend l'instant de la levée.
fn raise_after(flag: Arc<AtomicBool>, after: Duration) -> std::thread::JoinHandle<Instant> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let at = Instant::now();
        flag.store(true, Ordering::SeqCst);
        at
    })
}

#[ma_trace::covers("SEG.TABLE.01")]
#[ma_trace::covers("SEG.TABLE.02")]
#[test]
fn concat_reads_across_boundary() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    assert_eq!(table.len(), 3);
    assert_eq!(src.len(), 3200);
    assert_eq!(table.total_len(), 3200);
    let rows = table.rows(0, 10);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].virt, 0..1000);
    assert_eq!(rows[1].virt, 1000..2500);
    assert_eq!(rows[2].virt, 2500..3200);
    assert_eq!(rows[1].source_range, Some(0..1500));
    assert_eq!(rows[1].uri, fx.server.url("/s1.ts").as_str());
    assert_eq!(rows[1].origin, SegmentOrigin::Listed { line: 5 });
    assert_eq!(rows[1].declared_start, Some(4.0));
    assert_eq!(rows[1].declared_duration, Some(4.0));
    assert!(rows.iter().all(|r| r.state == SegmentState::Unread));
    // À cheval entre les segments 0 et 1.
    let mut buf = vec![0u8; 200];
    assert_eq!(src.read_at(900, &mut buf).unwrap(), 200);
    assert_eq!(buf, fx.concat()[900..1100]);
    assert_eq!(read_all(&src), fx.concat());
    // Au-delà de la fin.
    assert_eq!(src.read_at(3200, &mut buf).unwrap(), 0);
    assert_eq!(src.read_at(3100, &mut buf).unwrap(), 100);
    let rows = table.rows(1, 1);
    assert_eq!(rows.len(), 1);
    assert!(matches!(
        rows[0].state,
        SegmentState::Read | SegmentState::Cached
    ));
    src.check_unchanged().unwrap();
    assert_eq!(table.rows(3, 5).len(), 0);
}

#[ma_trace::covers("SEG.TABLE.02")]
#[test]
fn byterange_segments_from_one_file() {
    let fx = Fixture::new();
    let all = pattern(9, 3000);
    std::fs::write(fx.dir.path().join("all.ts"), &all).unwrap();
    // Sans `HEAD` : une plage se lit par un seul `GET Range`, jamais le fichier entier.
    fx.server.fault("/all.ts", Fault::NoHead);
    let uri = fx.server.url("/all.ts");
    let mut a = plan_item(0, uri.clone());
    a.byterange = Some(ma_hls::ByteRange {
        len: 1000,
        offset: 0,
    });
    let mut b = plan_item(1, uri);
    b.byterange = Some(ma_hls::ByteRange {
        len: 1200,
        offset: 1000,
    });
    let (src, table) = fx.build(vec![a, b]).unwrap();
    assert_eq!(src.len(), 2200);
    assert_eq!(table.rows(1, 1)[0].source_range, Some(1000..2200));
    assert_eq!(read_all(&src), all[..2200]);
    let requests: Vec<(String, Option<String>)> = fx
        .server
        .requests()
        .into_iter()
        .filter(|(_, p, _)| p == "/all.ts")
        .map(|(m, _, r)| (m, r))
        .collect();
    assert_eq!(
        requests,
        vec![
            ("GET".into(), Some("bytes=0-999".into())),
            ("GET".into(), Some("bytes=1000-2199".into()))
        ]
    );
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn missing_segment_zero_bytes() {
    let fx = Fixture::new();
    fx.server.fault("/s1.ts", Fault::NotFound);
    let (src, table) = fx.build(fx.plan()).unwrap();
    let rows = table.rows(0, 3);
    assert_eq!(
        rows[1].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    assert!(rows[1].virt.is_empty());
    assert_eq!(rows[1].source_range, None);
    assert!(!rows[1].marks.after_missing);
    assert!(rows[2].marks.after_missing);
    assert!(!rows[0].marks.after_missing);
    assert_eq!(rows[2].virt, 1000..1700);
    assert_eq!(src.len(), 1700);
    assert!(table.discontinuities().contains(1000));
    assert_eq!(table.discontinuities().to_vec(), vec![1000]);
    let mut want = fx.data[0].clone();
    want.extend_from_slice(&fx.data[2]);
    assert_eq!(read_all(&src), want);
    assert_eq!(table.locate(999), Some(0));
    assert_eq!(table.locate(1000), Some(2));
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn cached_segment_not_refetched() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    let before = fx.gets("/s0.ts");
    let mut buf = [0u8; 50];
    for i in 0..10u64 {
        assert_eq!(src.read_at(i * 60, &mut buf).unwrap(), 50);
        let at = usize::try_from(i * 60).unwrap();
        assert_eq!(buf[..], fx.data[0][at..at + 50]);
    }
    assert_eq!(fx.gets("/s0.ts") - before, 1);
    assert_eq!(table.rows(0, 1)[0].state, SegmentState::Cached);
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn no_head_no_range_sizes_by_full_read() {
    let fx = Fixture::new();
    for i in 0..3 {
        let p = format!("/s{i}.ts");
        fx.server.fault(&p, Fault::NoHead);
        fx.server.fault(&p, Fault::NoRange);
    }
    let (src, table) = fx.build(fx.plan()).unwrap();
    assert_eq!(src.len(), 3200);
    assert_eq!(
        table
            .rows(0, 3)
            .iter()
            .map(|r| r.virt.clone())
            .collect::<Vec<_>>(),
        vec![0..1000, 1000..2500, 2500..3200]
    );
    for _ in 0..3 {
        assert_eq!(read_all(&src), fx.concat());
    }
    for i in 0..3 {
        assert_eq!(fx.gets(&format!("/s{i}.ts")), 1, "segment {i}");
    }
}

#[ma_trace::covers("SEG.TABLE.01")]
#[test]
fn discontinuity_marked() {
    let fx = Fixture::new();
    let mut plan = fx.plan();
    plan[2].discontinuity = true;
    let (_src, table) = fx.build(plan).unwrap();
    let rows = table.rows(0, 3);
    assert!(rows[2].marks.discontinuity);
    assert!(!rows[1].marks.discontinuity);
    assert_eq!(table.discontinuities().to_vec(), vec![2500]);
}

#[ma_trace::covers("SEG.TABLE.01")]
#[test]
fn key_info_kept_per_row() {
    let fx = Fixture::new();
    let mut plan = fx.plan();
    plan[1].key = Some(Arc::new(ma_open::ott::KeyInfo {
        method: "AES-128".into(),
        uri: Some("k.bin".into()),
        iv: Some([7; 16]),
        keyformat: Some("identity".into()),
    }));
    let (_src, table) = fx.build(plan).unwrap();
    let rows = table.rows(0, 3);
    let k = rows[1].key.as_ref().unwrap();
    assert_eq!(k.method, "AES-128");
    assert_eq!(k.uri.as_deref(), Some("k.bin"));
    assert_eq!(k.iv, Some([7; 16]));
    assert_eq!(k.keyformat.as_deref(), Some("identity"));
    assert!(rows[0].key.is_none());
}

#[ma_trace::covers("SEG.TABLE.02")]
#[test]
fn locate_matches_virt() {
    let fx = Fixture::new();
    fx.server.fault("/s1.ts", Fault::NotFound);
    // 3 segments servis, un absent au milieu, encore les 3 : 6 lignes.
    let mut plan = fx.plan();
    plan.extend((0..3).map(|i| plan_item(3 + i, fx.server.url(&format!("/s{i}.ts")))));
    let (src, table) = fx.build(plan).unwrap();
    let rows = table.rows(0, u32::MAX);
    assert_eq!(rows.len(), 6);
    // Plages contiguës, sans trou ni recouvrement.
    let mut end = 0;
    for r in &rows {
        assert_eq!(r.virt.start, end);
        end = r.virt.end;
    }
    assert_eq!(end, table.total_len());
    let all = read_all(&src);
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    for _ in 0..200 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let off = x % table.total_len();
        let k = table.locate(off).unwrap();
        let r = &rows[usize::try_from(k).unwrap()];
        assert!(r.virt.contains(&off), "{off} hors de {:?}", r.virt);
        let mut b = [0u8; 1];
        assert_eq!(src.read_at(off, &mut b).unwrap(), 1);
        assert_eq!(b[0], all[usize::try_from(off).unwrap()]);
    }
    assert_eq!(table.locate(table.total_len()), None);
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn cancel_during_sizing() {
    let fx = Fixture::new();
    for i in 0..3 {
        fx.server.fault(&format!("/s{i}.ts"), Fault::Stall);
    }
    let trigger = raise_after(Arc::clone(&fx.cancel), Duration::from_millis(100));
    let err = fx.build(fx.plan()).err().unwrap();
    let back = Instant::now();
    let raised = trigger.join().unwrap();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(
        back.duration_since(raised) < Duration::from_millis(500),
        "{:?}",
        back.duration_since(raised)
    );
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn cancel_token_stops_deferred_read() {
    let fx = Fixture::new();
    let (src, _table) = fx.build(fx.plan()).unwrap();
    fx.server.fault("/s2.ts", Fault::Stall);
    let trigger = raise_after(Arc::clone(&fx.cancel), Duration::from_millis(100));
    let mut buf = [0u8; 10];
    let err = src.read_at(2600, &mut buf).unwrap_err();
    let back = Instant::now();
    let raised = trigger.join().unwrap();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(
        back.duration_since(raised) < Duration::from_millis(500),
        "{:?}",
        back.duration_since(raised)
    );
    // Une lecture annulée ne perd pas le segment.
    assert_eq!(src.resume_after(2600), None);
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn read_failure_resumes_after() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    assert!(
        fx.server
            .requests()
            .iter()
            .any(|(m, p, _)| m == "HEAD" && p == "/s1.ts")
    );
    fx.server.fault("/s1.ts", Fault::NotFound);
    let mut buf = [0u8; 10];
    let err = src.read_at(1200, &mut buf).unwrap_err();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::Status(404),
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(src.resume_after(1200), Some(2500));
    let rows = table.rows(0, 3);
    assert_eq!(
        rows[1].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    // Les octets virtuels restent stables.
    assert_eq!(rows[1].virt, 1000..2500);
    assert_eq!(src.len(), 3200);
    assert!(rows[2].marks.after_missing);
    assert!(table.discontinuities().contains(2500));
    // La suite reste lisible ; le dernier segment ne reprend nulle part.
    let mut tail = [0u8; 700];
    assert_eq!(src.read_at(2500, &mut tail).unwrap(), 700);
    assert_eq!(tail[..], fx.data[2][..]);
    // Aucun échec retenu pour le segment 2 : pas de reprise.
    assert_eq!(src.resume_after(2600), None);
}

#[ma_trace::covers("NET.HTTP.07")]
#[test]
fn file_url_and_path_resolve() {
    let fx = Fixture::new();
    let path = fx.dir.path().join("s0.ts");
    let read = |s: Source| {
        let mut b = vec![0u8; 1000];
        assert_eq!(s.read_at(0, &mut b).unwrap(), 1000);
        b
    };
    let by_url = fx
        .resolver
        .open(&Location::Url(Url::from_file_path(&path).unwrap()))
        .unwrap();
    assert!(matches!(by_url, Source::File(_)));
    assert_eq!(read(by_url), fx.data[0]);
    let by_path = fx.resolver.open(&Location::File(path.clone())).unwrap();
    assert_eq!(read(by_path), fx.data[0]);
    let by_http = fx
        .resolver
        .open(&Location::Url(fx.server.url("/s0.ts")))
        .unwrap();
    assert!(matches!(by_http, Source::Http(_)));
    assert_eq!(read(by_http), fx.data[0]);
    let variant = Location::Variant {
        manifest: Box::new(Location::File(path.clone())),
        variant: VariantRef::Variant(0),
    };
    assert!(matches!(
        fx.resolver.open(&variant),
        Err(IoError::InvalidData(_))
    ));
    // Le résolveur de fichiers lit aussi file://, refuse HTTP et une variante.
    let fs = FsResolver;
    assert!(
        fs.open(&Location::Url(Url::from_file_path(&path).unwrap()))
            .is_ok()
    );
    assert!(matches!(
        fs.open(&Location::Url(fx.server.url("/s0.ts"))),
        Err(IoError::InvalidData(_))
    ));
    assert!(matches!(fs.open(&variant), Err(IoError::InvalidData(_))));
    // Segments en file:// dans une ressource segmentée (sources mixtes).
    let mut plan = fx.plan();
    plan[1].uri = Url::from_file_path(fx.dir.path().join("s1.ts")).unwrap();
    let (src, _) = fx.build(plan).unwrap();
    assert_eq!(read_all(&src), fx.concat());
    assert_eq!(fx.gets("/s1.ts"), 0);
    assert!(Path::new(&path).exists());
}

#[test]
fn too_many_segments_refused() {
    let fx = Fixture::new();
    let uri = fx.server.url("/s0.ts");
    let plan: Vec<SegmentPlan> = (0..=MAX_SEGMENTS as usize)
        .map(|i| plan_item(i, uri.clone()))
        .collect();
    let err = fx.build(plan).err().unwrap();
    assert!(
        matches!(err, IoError::InvalidData(id) if id == ma_open::ott::OTT_TOO_MANY_SEGMENTS.id),
        "{err:?}"
    );
    assert_eq!(fx.server.requests().len(), 0);
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn cache_refusal_reported_once() {
    let fx = Fixture::new();
    // Borne plus petite qu'un segment : rien n'est gardé, tout reste lisible.
    fx.ws.set_max_bytes(Some(100));
    let (src, table) = fx.build(fx.plan()).unwrap();
    assert_eq!(read_all(&src), fx.concat());
    assert_eq!(read_all(&src), fx.concat());
    let msgs = table.take_messages();
    assert_eq!(msgs.len(), 1, "{msgs:?}");
    assert_eq!(msgs[0].id, ma_store::CACHE_FULL.id);
    assert_eq!(table.take_messages().len(), 0);
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn sequential_reads_prefetch_next_segment() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    let mut buf = [0u8; 100];
    // Fin du segment 0 puis début du segment 1 : deux lectures sur des segments qui se suivent.
    src.read_at(900, &mut buf).unwrap();
    src.read_at(1000, &mut buf).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while table.rows(2, 1)[0].state != SegmentState::Cached {
        assert!(Instant::now() < deadline, "segment 2 pas anticipé");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fx.gets("/s2.ts"), 1);
    // Lu depuis le cache : aucune nouvelle requête.
    let mut tail = [0u8; 700];
    assert_eq!(src.read_at(2500, &mut tail).unwrap(), 700);
    assert_eq!(tail[..], fx.data[2][..]);
    assert_eq!(fx.gets("/s2.ts"), 1);
}

/// Requêtes reçues pour `path` : (méthode, `Range`).
fn requests_for(fx: &Fixture, path: &str) -> Vec<(String, Option<String>)> {
    fx.server
        .requests()
        .into_iter()
        .filter(|(_, p, _)| p == path)
        .map(|(m, _, r)| (m, r))
        .collect()
}

#[ma_trace::covers("SEG.TABLE.04")]
#[test]
fn deferred_read_is_one_get_without_head() {
    let fx = Fixture::new();
    let (src, _table) = fx.build(fx.plan()).unwrap();
    // Dimensionnement : un `HEAD` par segment, aucun `GET`.
    for i in 0..3 {
        assert_eq!(
            requests_for(&fx, &format!("/s{i}.ts")),
            vec![("HEAD".to_string(), None)]
        );
    }
    let mut buf = [0u8; 10];
    src.read_at(1200, &mut buf).unwrap();
    // Lecture : un seul `GET` simple, sans nouveau `HEAD`.
    assert_eq!(
        requests_for(&fx, "/s1.ts"),
        vec![("HEAD".to_string(), None), ("GET".to_string(), None)]
    );
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn failure_in_later_segment_of_a_read_resumes() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    fx.server.fault("/s1.ts", Fault::NotFound);
    // Lecture qui commence dans le segment 0 (lu sans faute) et échoue dans le segment 1.
    let mut buf = [0u8; 200];
    let err = src.read_at(900, &mut buf).unwrap_err();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::Status(404),
                ..
            }
        ),
        "{err:?}"
    );
    // Les octets sains de la lecture (fin du segment 0) se relisent avant la reprise (Tâche 8).
    assert_eq!(src.failed_segment_start(900), Some(1000));
    assert_eq!(src.failed_segment_start(2500), None);
    let mut head = [0u8; 100];
    assert_eq!(src.read_at(900, &mut head).unwrap(), 100);
    assert_eq!(head[..], fx.data[0][900..1000]);
    assert_eq!(src.resume_after(900), Some(2500));
    // Segment absent : toujours repéré, rien de plus n'est marqué.
    assert_eq!(src.failed_segment_start(900), Some(1000));
    assert_eq!(src.failed_segment_start(1200), Some(1000));
    assert_eq!(
        table.rows(1, 1)[0].state,
        SegmentState::Missing {
            kind: NetErrorKind::Status(404)
        }
    );
    assert!(table.rows(2, 1)[0].marks.after_missing);
    assert_eq!(table.discontinuities().to_vec(), vec![2500]);
    // Un second lecteur qui atteint le segment déjà absent reprend aussi, sans requête.
    let gets = fx.gets("/s1.ts");
    let err = src.read_at(1200, &mut buf).unwrap_err();
    assert!(matches!(err, IoError::Net { .. }), "{err:?}");
    assert_eq!(src.resume_after(1200), Some(2500));
    assert_eq!(src.resume_after(900), Some(2500));
    assert_eq!(fx.gets("/s1.ts"), gets);
    assert_eq!(table.discontinuities().to_vec(), vec![2500]);
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn oversized_byterange_is_missing_without_request() {
    let fx = Fixture::new();
    let uri = fx.server.url("/s0.ts");
    let mut big = plan_item(0, uri.clone());
    big.byterange = Some(ma_hls::ByteRange {
        len: ma_open::ott::MAX_SEGMENT_BYTES + 1,
        offset: 0,
    });
    let (src, table) = fx.build(vec![big, plan_item(1, uri)]).unwrap();
    let rows = table.rows(0, 2);
    assert_eq!(
        rows[0].state,
        SegmentState::Missing {
            kind: NetErrorKind::TooLarge
        }
    );
    assert!(rows[0].virt.is_empty());
    assert!(rows[1].marks.after_missing);
    assert_eq!(src.len(), 1000);
    assert!(fx.server.requests().iter().all(|(m, _, _)| m == "HEAD"));
}

#[test]
fn byterange_overflow_refused() {
    let fx = Fixture::new();
    let mut p = plan_item(0, fx.server.url("/s0.ts"));
    p.byterange = Some(ma_hls::ByteRange {
        len: 100,
        offset: u64::MAX - 10,
    });
    let err = fx.build(vec![p]).err().unwrap();
    assert!(
        matches!(err, IoError::InvalidData(id) if id == ma_open::ott::OTT_PLAN_OVERFLOW.id),
        "{err:?}"
    );
    assert_eq!(fx.server.requests().len(), 0);
}

/// Résolveur de fichiers qui compte ses ouvertures.
struct CountingFiles(std::sync::atomic::AtomicUsize);

impl Resolver for CountingFiles {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        FsResolver.open(loc)
    }
}

#[ma_trace::covers("NET.HTTP.07")]
#[test]
fn remote_manifest_refuses_file_uris() {
    let fx = Fixture::new();
    let files = Arc::new(CountingFiles(std::sync::atomic::AtomicUsize::new(0)));
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::clone(&fx.client),
        Arc::clone(&fx.cancel),
        Arc::clone(&files) as Arc<dyn Resolver>,
    ));
    let path = fx.dir.path().join("s1.ts");
    let mut plan = fx.plan();
    plan[1].uri = Url::from_file_path(&path).unwrap();
    let (src, table) = SegmentedSource::build(
        plan,
        Arc::clone(&resolver),
        fx.ws.create_seg_cache().unwrap(),
        Arc::new(Identity),
        Arc::clone(&fx.cancel),
    )
    .unwrap();
    assert_eq!(
        table.rows(1, 1)[0].state,
        SegmentState::Missing {
            kind: NetErrorKind::Refused
        }
    );
    assert_eq!(src.len(), 1700);
    for loc in [
        Location::File(path.clone()),
        Location::Url(Url::from_file_path(&path).unwrap()),
    ] {
        assert!(matches!(
            resolver.open(&loc),
            Err(IoError::Net {
                kind: NetErrorKind::Refused,
                ..
            })
        ));
    }
    assert_eq!(files.0.load(Ordering::SeqCst), 0);
}

#[ma_trace::covers("NET.HTTP.07")]
#[test]
fn remote_manifest_locality_without_probing_files() {
    let fx = Fixture::new();
    let files = Arc::new(CountingFiles(std::sync::atomic::AtomicUsize::new(0)));
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        Arc::clone(&fx.client),
        Arc::clone(&fx.cancel),
        Arc::clone(&files) as Arc<dyn Resolver>,
    ));
    // Uniquement des fichiers, sous un manifeste distant : tous refusés, ressource distante.
    let plan: Vec<SegmentPlan> = (0..2)
        .map(|i| {
            plan_item(
                i,
                Url::from_file_path(fx.dir.path().join(format!("s{i}.ts"))).unwrap(),
            )
        })
        .collect();
    let (src, table) = SegmentedSource::build(
        plan,
        resolver,
        fx.ws.create_seg_cache().unwrap(),
        Arc::new(Identity),
        Arc::clone(&fx.cancel),
    )
    .unwrap();
    assert_eq!(src.locality(), ma_io::Locality::Remote);
    assert_eq!(src.len(), 0);
    assert_eq!(table.rows(0, 2).len(), 2);
    assert_eq!(files.0.load(Ordering::SeqCst), 0);
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn byterange_on_server_without_range_is_one_get_per_read() {
    let fx = Fixture::new();
    let all = pattern(9, 3000);
    std::fs::write(fx.dir.path().join("all.ts"), &all).unwrap();
    fx.server.fault("/all.ts", Fault::NoHead);
    fx.server.fault("/all.ts", Fault::NoRange);
    let uri = fx.server.url("/all.ts");
    let mut a = plan_item(0, uri.clone());
    a.byterange = Some(ma_hls::ByteRange {
        len: 1000,
        offset: 0,
    });
    let mut b = plan_item(1, uri);
    b.byterange = Some(ma_hls::ByteRange {
        len: 1200,
        offset: 1000,
    });
    let (src, _table) = fx.build(vec![a, b]).unwrap();
    assert_eq!(read_all(&src), all[..2200]);
    // Une requête par segment : la réponse `200` entière sert la plage, sans second essai.
    assert_eq!(fx.gets("/all.ts"), 2);
}

#[ma_trace::covers("SEG.MISSING.01")]
#[test]
fn stale_failure_cleared_when_segment_served() {
    let fx = Fixture::new();
    let (src, table) = fx.build(fx.plan()).unwrap();
    fx.server.fault("/s1.ts", Fault::NotFound);
    let mut buf = [0u8; 10];
    assert!(src.read_at(1200, &mut buf).is_err());
    // Le serveur répond de nouveau ; la lecture suivante réussit.
    fx.server.clear_faults("/s1.ts");
    assert_eq!(src.read_at(1200, &mut buf).unwrap(), 10);
    assert_eq!(buf[..], fx.data[1][200..210]);
    // L'échec ancien ne fait plus marquer le segment absent.
    assert_eq!(src.resume_after(1200), None);
    assert!(!matches!(
        table.rows(1, 1)[0].state,
        SegmentState::Missing { .. }
    ));
    assert_eq!(table.discontinuities().len(), 0);
}

/// Lecture arrêtable de 10 octets du segment 1, sur un fil ; rend l'arrêt et le résultat à venir.
fn stoppable_read(
    src: &Arc<SegmentedSource>,
) -> (
    Arc<AtomicBool>,
    std::thread::JoinHandle<Result<Vec<u8>, IoError>>,
) {
    let stop = Arc::new(AtomicBool::new(false));
    let (src, s) = (Arc::clone(src), Arc::clone(&stop));
    let read = std::thread::spawn(move || {
        let mut buf = vec![0u8; 10];
        src.read_until(1200, &mut buf, &s).map(|_| buf)
    });
    (stop, read)
}

fn wait_gets(fx: &Fixture, path: &str, n: usize) {
    let t0 = Instant::now();
    while fx.gets(path) < n {
        assert!(t0.elapsed() < Duration::from_secs(30), "requête attendue");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_cancelled(r: &Result<Vec<u8>, IoError>) {
    let kind = NetErrorKind::Cancelled;
    assert!(
        matches!(r, Err(IoError::Net { kind: k, .. }) if *k == kind),
        "{r:?}"
    );
}

/// Un segment que plus personne n'attend n'est plus téléchargé : la lecture suivante le redemande.
/// Rien n'est retenu contre lui.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn a_stopped_read_abandons_its_segment() {
    let fx = Fixture::new();
    let (src, _table) = fx.build(fx.plan()).unwrap();
    let src = Arc::new(src);
    fx.server.fault("/s1.ts", Fault::Hold);
    let (stop, read) = stoppable_read(&src);
    wait_gets(&fx, "/s1.ts", 1);
    let t0 = Instant::now();
    stop.store(true, Ordering::SeqCst);
    assert_cancelled(&read.join().unwrap());
    assert!(t0.elapsed() < Duration::from_millis(500));
    assert_eq!(src.failed_segment_start(1200), None);
    std::thread::sleep(Duration::from_millis(200));
    let (_stop, read) = stoppable_read(&src);
    wait_gets(&fx, "/s1.ts", 2);
    fx.server.clear_faults("/s1.ts");
    assert_eq!(read.join().unwrap().unwrap(), fx.data[1][200..210]);
}

/// La navigation attend le même segment : l'arrêt de la passe ne l'en prive pas.
#[ma_trace::covers("VCONF.RUN.02")]
#[test]
fn a_stopped_read_leaves_the_others_theirs() {
    let fx = Fixture::new();
    let (src, _table) = fx.build(fx.plan()).unwrap();
    let src = Arc::new(src);
    fx.server.fault("/s1.ts", Fault::Hold);
    let (stop, read) = stoppable_read(&src);
    wait_gets(&fx, "/s1.ts", 1);
    let nav = {
        let src = Arc::clone(&src);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 10];
            src.read_at(1300, &mut buf).map(|_| buf)
        })
    };
    std::thread::sleep(Duration::from_millis(200));
    stop.store(true, Ordering::SeqCst);
    assert_cancelled(&read.join().unwrap());
    std::thread::sleep(Duration::from_millis(200));
    fx.server.clear_faults("/s1.ts");
    assert_eq!(nav.join().unwrap().unwrap(), fx.data[1][300..310]);
    assert_eq!(fx.gets("/s1.ts"), 1);
}

// ------------------------------------------------------------------ sections d'initialisation

/// Inits `/i0.mp4` (300 o) et `/i1.mp4` (200 o) : segments 0 et 1 sous l'init 0, 2 sous l'init 1.
fn with_inits(fx: &Fixture) -> (Vec<SegmentPlan>, Vec<InitPlan>, Vec<Vec<u8>>) {
    let inits: Vec<Vec<u8>> = [300usize, 200]
        .iter()
        .enumerate()
        .map(|(k, &n)| pattern(100 + u8::try_from(k).unwrap(), n))
        .collect();
    for (k, d) in inits.iter().enumerate() {
        std::fs::write(fx.dir.path().join(format!("i{k}.mp4")), d).unwrap();
    }
    let mut plan = fx.plan();
    for (p, k) in plan.iter_mut().zip([0, 0, 1]) {
        p.init = Some(k);
    }
    let plans = (0..2)
        .map(|k| InitPlan {
            uri: fx.server.url(&format!("/i{k}.mp4")),
            byterange: None,
        })
        .collect();
    (plan, plans, inits)
}

fn build_inits(
    fx: &Fixture,
    plan: Vec<SegmentPlan>,
    inits: Vec<InitPlan>,
) -> Result<(SegmentedSource, Arc<SegmentTable>), IoError> {
    SegmentedSource::build_with_inits(
        plan,
        inits,
        Arc::clone(&fx.resolver),
        fx.ws.create_seg_cache().unwrap(),
        Arc::new(Identity),
        Arc::clone(&fx.cancel),
    )
}

/// Ressource virtuelle fMP4 : chaque init devant le 1er segment qui le prend (init 0 en tête,
/// init 1 entre les segments 1 et 2), discontinuité au début de l'init qui change, rien ailleurs.
#[ma_trace::covers("MP4.HLS.01")]
#[test]
fn inits_precede_their_first_segment() {
    let fx = Fixture::new();
    let (plan, plans, inits) = with_inits(&fx);
    let (src, table) = build_inits(&fx, plan, plans).unwrap();
    let want = [
        inits[0].clone(),
        fx.data[0].clone(),
        fx.data[1].clone(),
        inits[1].clone(),
        fx.data[2].clone(),
    ]
    .concat();
    assert_eq!(read_all(&src), want);
    let i = table.inits();
    assert_eq!((i[0].virt.clone(), i[1].virt.clone()), (0..300, 2800..3000));
    assert!(i[0].uri.ends_with("/i0.mp4") && i[1].uri.ends_with("/i1.mp4"));
    let rows = table.rows(0, 3);
    assert_eq!(
        rows.iter().map(|r| r.init).collect::<Vec<_>>(),
        [Some(0), Some(0), Some(1)]
    );
    assert_eq!(
        rows.iter().map(|r| r.marks.init_change).collect::<Vec<_>>(),
        [false, false, true]
    );
    let disc = table.discontinuities();
    assert!(disc.contains(2800) && !disc.contains(0) && !disc.contains(300));
    // Un octet d'init se situe dans le segment qui le suit.
    assert_eq!(table.locate(2900), Some(2));
}

/// Init injoignable : ses segments sont perdus (vides, `ott-segment-lost`), les autres restent.
#[test]
fn missing_init_loses_its_segments() {
    let fx = Fixture::new();
    let (plan, plans, inits) = with_inits(&fx);
    fx.server.fault("/i1.mp4", Fault::NotFound);
    let (src, table) = build_inits(&fx, plan, plans).unwrap();
    let rows = table.rows(0, 3);
    assert!(matches!(rows[2].state, SegmentState::Missing { .. }));
    assert!(rows[2].virt.is_empty());
    assert_eq!(
        read_all(&src),
        [inits[0].clone(), fx.data[0].clone(), fx.data[1].clone()].concat()
    );
}

/// Échec de l'init en cours de lecture : l'init et ses segments sont perdus ; rien après.
#[test]
fn init_failure_during_read_marks_its_segments() {
    let fx = Fixture::new();
    let (plan, plans, _) = with_inits(&fx);
    let (src, table) = build_inits(&fx, plan, plans).unwrap();
    fx.server.fault("/i1.mp4", Fault::NotFound);
    let mut buf = [0u8; 10];
    assert!(src.read_at(2850, &mut buf).is_err());
    assert_eq!(src.resume_after(2850), None);
    let rows = table.rows(0, 3);
    assert!(matches!(rows[2].state, SegmentState::Missing { .. }));
    // Le segment 1 reste lisible, sa reprise mène au-delà de l'init perdu (aucune).
    let mut tail = [0u8; 1500];
    assert_eq!(src.read_at(1300, &mut tail).unwrap(), 1500);
    assert_eq!(tail[..], fx.data[1][..]);
}
