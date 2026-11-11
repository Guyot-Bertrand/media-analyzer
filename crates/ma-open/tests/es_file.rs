//! Flux élémentaires bruts sur le corpus : index d'ES comparé à `ffprobe`, ordre de décodage,
//! cycle de vie de la base de travail.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{AuSource, Codec, Param, PtsOrder, RapKind};
use ma_io::{FileSource, IoError, ReadAt};
use ma_open::{ES_PTS_STEP, ES_TRACK, EsFile, IndexError};
use ma_store::{MessageFilter, PageFrom, Store, StoreError, StoreOptions, Workspace};
use ma_testkit::{corpus_file, ffprobe_packets};

const ES: [(&str, Codec); 4] = [
    ("es_h264", Codec::H264),
    ("es_hevc", Codec::Hevc),
    ("es_mpeg2", Codec::Mpeg2),
    ("es_h264_bin", Codec::H264),
];

/// Base neuve dans un espace de travail temporaire (gardé vivant par la base).
fn store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

fn start(path: &Path, codec: Codec, store: Arc<Store>) -> EsFile {
    EsFile::start(FileSource::open(path).unwrap(), codec, store)
}

fn indexed(name: &str, codec: Codec) -> EsFile {
    let mut f = start(&corpus_file(name), codec, store());
    f.join().unwrap();
    f
}

/// Plage `[start, end)` privée de ses octets nuls de tête et de fin.
fn core(es: &[u8], start: u64, end: u64) -> (u64, u64) {
    let s = &es[start as usize..end as usize];
    let Some(last) = s.iter().rposition(|&b| b != 0) else {
        return (end, end);
    };
    let first = s.iter().position(|&b| b != 0).unwrap_or(0);
    (start + first as u64, start + last as u64 + 1)
}

#[test]
fn es_index_matches_ffprobe_packets() {
    for (name, codec) in &ES[..3] {
        let path = corpus_file(name);
        let es = std::fs::read(&path).unwrap();
        let packets = ffprobe_packets(&path);
        let f = indexed(name, *codec);
        let src = f.source();
        assert_eq!(src.codec(), *codec, "{name}");
        assert_eq!(src.len() as usize, packets.len(), "{name} : nombre d'AU");
        let mut buf = Vec::new();
        for (d, p) in (0u32..).zip(&packets) {
            let au = src.au_info(d).unwrap().unwrap();
            let pos = p.pos.unwrap();
            assert_eq!(
                core(&es, au.start, au.end),
                core(&es, pos, pos + u64::from(p.size)),
                "{name} AU {d} : [{}, {}) contre ffprobe ({pos}, {})",
                au.start,
                au.end,
                p.size
            );
            assert_eq!(u64::from(au.size), au.end - au.start, "{name} AU {d}");
            assert_eq!(au.fields, 1, "{name} AU {d}");
            let e = src.entry(d).unwrap();
            assert_eq!(e.rap != RapKind::None, p.key, "{name} AU {d} : {:?}", e.rap);
            src.read_au(d, &mut buf).unwrap();
            assert_eq!(buf, es[au.start as usize..au.end as usize], "{name} AU {d}");
        }
        assert_eq!(
            src.au_info(src.len()).unwrap(),
            None,
            "{name} : hors de l'index"
        );
        assert!(src.read_au(src.len(), &mut buf).is_err(), "{name}");
        let progress = f.progress();
        assert!(progress.complete, "{name}");
        assert_eq!(progress.bytes_done, es.len() as u64, "{name}");
        assert_eq!(f.store().committed_frames(ES_TRACK), src.len(), "{name}");
        assert_eq!(f.index().pending_bytes(), 0, "{name} : traîne libérée");
        assert!(f.index().heap_bytes() <= 16 * src.len() as usize + (64 << 10));
    }
}

#[test]
fn es_entries_are_in_decode_order() {
    let mut reference = None;
    for (name, codec) in ES {
        let f = indexed(name, codec);
        let src = f.source();
        assert_eq!(src.pts_order(), PtsOrder::Decode, "{name}");
        assert!(src.len() > 0, "{name}");
        let mut last = None;
        let mut entries = Vec::new();
        for d in 0..src.len() {
            let e = src.entry(d).unwrap();
            assert_eq!((e.decode_idx, e.pres_idx), (d, d), "{name}");
            assert_eq!(src.decode_idx_of(d), Some(d), "{name}");
            // Clé interne : jamais un horodatage, strictement croissante en ordre de décodage.
            assert_eq!(e.pts, i64::from(d) * ES_PTS_STEP, "{name}");
            assert!(last.is_none_or(|l| e.pts > l), "{name}");
            last = Some(e.pts);
            entries.push(e);
        }
        assert_eq!(src.entry(src.len()), None);
        assert_eq!(src.decode_idx_of(src.len()), None);
        // `.h264` et `.bin` : même flux, même index.
        if codec == Codec::H264 {
            match &reference {
                None => reference = Some(entries),
                Some(r) => assert_eq!(r, &entries, "{name}"),
            }
        }
    }
}

#[test]
fn first_frame_is_awaited_then_indexing_completes() {
    let mut f = start(&corpus_file("es_hevc"), Codec::Hevc, store());
    let n = f.wait_first_frame().unwrap();
    assert!(n > 0);
    assert!(f.source().len() >= n);
    f.join().unwrap();
    assert!(f.is_finished());
    assert!(f.progress().complete);
    assert_eq!(f.wait_first_frame().unwrap(), f.source().len());
    // `join` répété : même issue.
    f.join().unwrap();
}

#[test]
fn es_file_store_is_kept_on_drop_and_deleted_on_abandon() {
    // `Drop` : jamais bloquant, la base (fournie par l'appelant) reste à lui, lisible.
    let s = store();
    let f = start(&corpus_file("es_h264"), Codec::H264, Arc::clone(&s));
    f.wait_first_frame().unwrap();
    let t = Instant::now();
    drop(f);
    assert!(
        t.elapsed() < Duration::from_millis(100),
        "{:?}",
        t.elapsed()
    );
    assert!(!s.is_discarded());
    assert!(s.path().exists());
    s.discard();

    // `abandon` : base supprimée tout de suite, même si une source vit encore ; la source ne
    // garde pas la base (un `Arc` de l'index seul ne la garde pas).
    let s = store();
    let mut f = start(&corpus_file("es_h264"), Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    let src = f.source();
    let t = Instant::now();
    f.abandon();
    assert!(
        t.elapsed() < Duration::from_millis(100),
        "{:?}",
        t.elapsed()
    );
    assert!(s.is_discarded());
    assert!(!s.path().exists());
    assert!(matches!(src.au_info(0), Err(StoreError::Discarded)));
    assert!(src.read_au(0, &mut Vec::new()).is_err());
    // La table compacte reste en mémoire : la navigation ne la perd pas, la lecture échoue.
    assert!(src.entry(0).is_some());
}

#[test]
fn discarded_store_fails_indexing() {
    let s = store();
    s.discard();
    let mut f = start(&corpus_file("es_h264"), Codec::H264, s);
    assert!(matches!(
        f.wait_first_frame(),
        Err(IndexError::Store(StoreError::Discarded))
    ));
    assert!(matches!(
        f.join(),
        Err(IndexError::Store(StoreError::Discarded))
    ));
    assert!(!f.progress().complete);
}

#[test]
fn cancel_stops_indexing() {
    let mut f = start(&corpus_file("es_h264"), Codec::H264, store());
    f.cancel();
    match f.join() {
        Err(IndexError::Cancelled) => assert!(!f.progress().complete),
        // Fil déjà fini avant d'avoir vu l'annulation.
        Ok(()) => assert!(f.progress().complete),
        Err(e) => panic!("{e:?}"),
    }
}

#[test]
fn truncated_file_is_an_error_and_keeps_published_frames() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let file = FileSource::open(&path).unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(len / 2)
        .unwrap();
    let mut f = EsFile::start(file, Codec::H264, store());
    let err = f.join().unwrap_err();
    assert!(
        matches!(
            err,
            IndexError::Io(IoError::Truncated { .. } | IoError::Modified)
        ),
        "{err:?}"
    );
    assert!(!f.progress().complete);
    assert!(f.wait_first_frame().is_err());
    let src = f.source();
    assert!(src.len() > 0 && src.len() < 250, "{}", src.len());
    // Une image publiée reste lisible si ses octets sont avant la coupure.
    src.read_au(0, &mut Vec::new()).unwrap();
}

#[test]
fn modified_file_is_detected_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let file = FileSource::open(&path).unwrap();
    // Même taille, autre fichier (inode) : remplacé avant l'indexation.
    let other = dir.path().join("other.h264");
    std::fs::copy(&path, &other).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let mut f = EsFile::start(file, Codec::H264, store());
    assert!(matches!(f.join(), Err(IndexError::Io(IoError::Modified))));
    assert!(!f.progress().complete);
    // Toute lecture suivante échoue (contrôle de l'identité tous les 32 lectures au plus).
    let src = f.source();
    let mut buf = Vec::new();
    let failed = (0..64).any(|d| src.read_au(d % src.len(), &mut buf).is_err());
    assert!(failed);
}

#[test]
fn garbage_gives_an_empty_index_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    for (i, codec) in [Codec::H264, Codec::Hevc, Codec::Mpeg2]
        .into_iter()
        .enumerate()
    {
        let path = dir.path().join(format!("g{i}"));
        let mut s = 0x1234_5678_u64 + i as u64;
        let data: Vec<u8> = (0..300_000)
            .map(|_| {
                s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (s >> 56) as u8
            })
            .collect();
        std::fs::write(&path, &data).unwrap();
        let mut f = start(&path, codec, store());
        f.join().unwrap();
        assert!(f.progress().complete);
        let src = f.source();
        // Quelques « AU » sans tranche lisible : jamais de panique, rien d'inventé hors fichier.
        for d in 0..src.len() {
            let au = src.au_info(d).unwrap().unwrap();
            assert!(au.end <= data.len() as u64);
        }
        if src.len() == 0 {
            assert_eq!(f.wait_first_frame().unwrap(), 0);
        }
    }
    // Fichier vide.
    let path = dir.path().join("empty");
    std::fs::write(&path, b"").unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    assert_eq!(f.source().len(), 0);
    assert_eq!(f.wait_first_frame().unwrap(), 0);
}

#[test]
fn oversized_au_is_refused_without_reading() {
    // Une tranche H.264 de 33 Mio (au-delà de `MAX_AU_BYTES`) entre deux autres : indexée,
    // mais jamais lue en mémoire par `read_au`.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.h264");
    let slice = [0, 0, 0, 1, 0x65, 0x88, 0x84];
    let mut data = slice.to_vec();
    data.extend(std::iter::repeat_n(0xFF_u8, 33 << 20));
    data.extend(slice);
    data.extend(slice);
    std::fs::write(&path, &data).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let src = f.source();
    assert_eq!(src.len(), 3);
    let mut buf = Vec::new();
    let err = src.read_au(0, &mut buf).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData, "{err}");
    assert!(buf.capacity() < 1 << 20);
    src.read_au(1, &mut buf).unwrap();
    assert_eq!(buf, slice);
    assert_eq!(src.index().codec(), Codec::H264);
    assert_eq!(f.codec(), Codec::H264);
    assert_eq!(f.io().source().len(), data.len() as u64);
}

// ------------------------------------------------------------ flux H.264 synthétiques (m1, m8)

mod synth {
    use ma_bits::{BitWriter, escape};

    fn nal(header: u8, w: BitWriter) -> Vec<u8> {
        let mut v = vec![header];
        v.extend(escape(&w.finish()));
        v
    }

    /// SPS Main, `log2_max_frame_num` = 4, POC de type 2, images seules.
    pub fn sps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 77);
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(2); // pic_order_cnt_type
        w.ue(1); // max_num_ref_frames
        w.u(1, 0);
        w.ue(79);
        w.ue(44);
        w.u(1, 1); // frame_mbs_only_flag
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        w.u(1, 1);
        nal(0x67, w)
    }

    pub fn pps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.u(1, 1);
        nal(0x68, w)
    }

    /// SEI « recovery point » de `recovery_frame_cnt` = `cnt`.
    pub fn sei_recovery(cnt: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(cnt);
        w.u(1, 1);
        w.u(1, 0);
        w.u(2, 0);
        let payload = w.finish();
        let mut v = vec![0x06, 6, u8::try_from(payload.len()).unwrap()];
        v.extend(escape(&payload));
        v.push(0x80);
        v
    }

    /// 1re tranche d'une image (NAL 1) de type `kind` (2 : I, 1 : B, 0 : P).
    pub fn slice(ref_idc: u8, kind: u32, frame_num: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0); // first_mb_in_slice
        w.ue(kind);
        w.ue(0); // pic_parameter_set_id
        w.u(4, frame_num);
        w.ue(0);
        w.u(16, 0xA5A5);
        nal((ref_idc << 5) | 1, w)
    }

    pub fn stream(units: &[Vec<u8>]) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }
}

#[test]
fn pending_entries_stay_bounded_at_the_real_read_cadence() {
    // Point de reprise jamais résolu (aucune image de référence après lui), suivi de 300 000
    // petites AU (plus de 2 Mio, plusieurs blocs de lecture de 1 Mio) : l'attente reste sous son
    // plafond de 4 096 entrées, pas seulement à la fin de chaque bloc.
    let mut units = vec![
        synth::sps(),
        synth::pps(),
        synth::sei_recovery(200),
        synth::slice(3, 2, 0),
    ];
    units.extend(std::iter::repeat_n(synth::slice(0, 1, 1), 300_000));
    let data = synth::stream(&units);
    assert!(data.len() > 2 << 20, "{}", data.len());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recovery.h264");
    std::fs::write(&path, &data).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let src = f.source();
    assert_eq!(src.len(), 300_001);
    let RapKind::Recovery { pres_span } = src.entry(0).unwrap().rap else {
        panic!("{:?}", src.entry(0));
    };
    assert!(
        pres_span <= 4096,
        "pres_span {pres_span} : attente non bornée"
    );
    assert!(pres_span > 0);
    // Le plafond qui coupe le point de reprise non résolu est signalé (une fois, sur son image).
    let cut: Vec<_> = f
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100)
        .unwrap()
        .into_iter()
        .filter(|m| m.id == "es-recovery-unresolved")
        .collect();
    assert_eq!(cut.len(), 1, "{cut:?}");
    assert_eq!(cut[0].decode_idx, Some(0));
    assert_eq!(
        cut[0].params,
        vec![("frames".to_owned(), Param::UInt(u64::from(pres_span)))]
    );
}

#[test]
fn recovery_resolved_or_cut_by_the_end_is_not_reported() {
    // Point de reprise résolu (images de référence après lui), puis un autre que la fin du flux
    // coupe avant sa résolution : aucun message (seul le plafond de l'attente en produit un).
    let mut units = vec![
        synth::sps(),
        synth::pps(),
        synth::sei_recovery(1),
        synth::slice(3, 2, 0),
        synth::slice(3, 0, 1),
        synth::slice(3, 0, 2),
        synth::sei_recovery(200),
        synth::slice(3, 2, 3),
    ];
    units.extend(std::iter::repeat_n(synth::slice(0, 1, 4), 10));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recovery_ok.h264");
    std::fs::write(&path, synth::stream(&units)).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let all = f
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100)
        .unwrap();
    assert!(
        all.iter().all(|m| m.id != "es-recovery-unresolved"),
        "{all:?}"
    );
}

#[test]
fn stream_starting_mid_access_unit_is_indexed() {
    // ES coupé au milieu d'une AU : les octets de tête (sans code de début) ne forment pas
    // d'entrée, la suite est indexée comme le fichier entier, décalée.
    let full = std::fs::read(corpus_file("es_h264")).unwrap();
    let whole = indexed("es_h264", Codec::H264);
    let first = whole.source().au_info(1).unwrap().unwrap();
    let cut = first.start + 1000;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.h264");
    std::fs::write(&path, &full[cut as usize..]).unwrap();
    let mut cut_file = start(&path, Codec::H264, store());
    cut_file.join().unwrap();
    let (a, b) = (whole.source(), cut_file.source());
    assert_eq!(
        b.len(),
        a.len() - 2,
        "AU 0 et 1 perdues (coupure dans l'AU 1)"
    );
    for d in 0..b.len() {
        let (x, y) = (
            a.au_info(d + 2).unwrap().unwrap(),
            b.au_info(d).unwrap().unwrap(),
        );
        assert_eq!((y.start + cut, y.end + cut), (x.start, x.end), "AU {d}");
        assert_eq!(
            b.entry(d).unwrap().rap,
            a.entry(d + 2).unwrap().rap,
            "AU {d}"
        );
    }
    // Avant le 1er RAP : rien n'est un point d'accès.
    assert_eq!(b.entry(0).unwrap().rap, RapKind::None);
    let mut buf = Vec::new();
    b.read_au(0, &mut buf).unwrap();
    assert_eq!(
        buf,
        full[(cut + b.au_info(0).unwrap().unwrap().start) as usize..][..buf.len()]
    );
}
