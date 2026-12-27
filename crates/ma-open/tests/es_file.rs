//! Flux élémentaires bruts sur le corpus : index d'ES comparé à `ffprobe`, ordre de décodage,
//! cycle de vie de la base de travail.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{AuReadError, AuSource, Codec, Param, PtsOrder, RapKind};
use ma_io::{FileSource, IoError, ReadAt};
use ma_open::{ES_PTS_STEP, ES_TRACK, EsFile, IndexError};
use ma_store::{MessageFilter, PageFrom, Store, StoreError, StoreOptions, Workspace};
use ma_testkit::{corpus_file, ffprobe_packets};

/// Délai de garde des attentes de la 1re image.
const WAIT: Duration = Duration::from_secs(60);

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

/// Indexation en `SyntaxLevel::Full` (analyse `Syntax` ouverte, fautes rendues).
fn start(path: &Path, codec: Codec, store: Arc<Store>) -> EsFile {
    EsFile::start_with_syntax(
        ma_io::Source::File(FileSource::open(path).unwrap()),
        codec,
        store,
        ma_es::SyntaxLevel::Full,
    )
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
    assert_eq!(f.wait_first_frame(WAIT).unwrap(), Some(ES_TRACK));
    assert!(f.source().len() > 0);
    f.join().unwrap();
    assert!(f.is_finished());
    assert!(f.progress().complete);
    assert_eq!(f.wait_first_frame(WAIT).unwrap(), Some(ES_TRACK));
    // `join` répété : même issue.
    f.join().unwrap();
}

#[test]
fn es_file_store_is_kept_on_drop_and_deleted_on_abandon() {
    // `Drop` : jamais bloquant, la base (fournie par l'appelant) reste à lui, lisible.
    let s = store();
    let f = start(&corpus_file("es_h264"), Codec::H264, Arc::clone(&s));
    f.wait_first_frame(WAIT).unwrap().unwrap();
    let t = Instant::now();
    drop(f);
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert!(!s.is_discarded());
    assert!(s.path().exists());
    s.discard();

    // `abandon` : base supprimée tout de suite, même si une source vit encore (la source garde
    // la base contre la fin du fichier, pas contre l'abandon explicite).
    let s = store();
    let mut f = start(&corpus_file("es_h264"), Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    let src = f.source();
    f.abandon();
    assert!(s.is_discarded());
    assert!(!s.path().exists());
    assert!(matches!(src.au_info(0), Err(StoreError::Discarded)));
    assert_eq!(src.read_au(0, &mut Vec::new()), Err(AuReadError::Discarded));
    // La table compacte reste en mémoire : la navigation ne la perd pas, la lecture échoue.
    assert!(src.entry(0).is_some());
}

#[test]
fn discarded_store_fails_indexing() {
    let s = store();
    s.discard();
    let mut f = start(&corpus_file("es_h264"), Codec::H264, s);
    assert!(matches!(
        f.wait_first_frame(WAIT),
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
    let file = ma_io::Source::File(FileSource::open(&path).unwrap());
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
    assert!(f.wait_first_frame(WAIT).is_err());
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
    let file = ma_io::Source::File(FileSource::open(&path).unwrap());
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

/// M5 (report M2b) : base supprimée ⇒ `Discarded`, typé.
#[test]
fn read_after_discard_is_typed() {
    let s = store();
    let mut f = start(&corpus_file("es_h264"), Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    let src = f.source();
    let mut buf = Vec::new();
    src.read_au(0, &mut buf).unwrap();
    s.discard();
    assert_eq!(src.read_au(1, &mut buf), Err(AuReadError::Discarded));
}

/// M5 (report M2b) : fichier raccourci après l'ouverture ⇒ `Truncated` ; remplacé ⇒ `Modified`.
#[test]
fn read_of_a_truncated_file_is_typed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let src = f.source();
    let len = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(len / 2)
        .unwrap();
    assert_eq!(
        src.read_au(src.len() - 1, &mut Vec::new()),
        Err(AuReadError::Truncated {
            expected_len: len,
            actual_len: len / 2
        })
    );

    let path = dir.path().join("r.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let src = f.source();
    let other = dir.path().join("other.h264");
    std::fs::copy(corpus_file("es_hevc"), &other).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let mut buf = Vec::new();
    let err = (0..=ma_ts::REVALIDATE_EVERY)
        .find_map(|_| src.read_au(1, &mut buf).err())
        .expect("remplacement non détecté");
    assert_eq!(err, AuReadError::Modified);
}

/// L'état constaté du fichier (modifié, tronqué) est partagé par les sources du même fichier,
/// comme en TS : une source neuve (accès de fond) refuse ce qu'une autre a vu, sans lecture.
#[test]
fn file_state_is_shared_by_the_sources_of_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let (nav, background) = (f.source(), f.source());
    let au = background.au_info(0).unwrap().unwrap();
    assert!(background.check_au(&au).is_ok());
    // Date changée, contenu gardé : seul le `stat` le voit.
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
        .unwrap();
    assert!(background.check_au(&au).is_ok(), "rien constaté encore");
    assert!(matches!(nav.check_file(), Err(IoError::Modified)));
    assert!(matches!(background.check_au(&au), Err(IoError::Modified)));
    assert!(matches!(f.source().check_au(&au), Err(IoError::Modified)));
    // Troncature constatée par l'une : bornée pour toutes.
    let path = dir.path().join("t.h264");
    std::fs::copy(corpus_file("es_h264"), &path).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let (nav, background) = (f.source(), f.source());
    let last = background.au_info(background.len() - 1).unwrap().unwrap();
    let len = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(len / 2)
        .unwrap();
    assert!(nav.check_file().is_ok());
    let truncated = background.check_au(&last);
    assert!(
        matches!(truncated, Err(IoError::Truncated { expected_len, actual_len })
            if expected_len == len && actual_len == len / 2),
        "{truncated:?}"
    );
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
            assert_eq!(f.wait_first_frame(WAIT).unwrap(), None);
        }
    }
    // Fichier vide.
    let path = dir.path().join("empty");
    std::fs::write(&path, b"").unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    assert_eq!(f.source().len(), 0);
    assert_eq!(f.wait_first_frame(WAIT).unwrap(), None);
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
    assert!(
        matches!(&err, AuReadError::Other { kind, .. } if *kind == std::io::ErrorKind::InvalidData),
        "{err}"
    );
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
    let RapKind::Recovery { pres_span, .. } = src.entry(0).unwrap().rap else {
        panic!("{:?}", src.entry(0));
    };
    // Fenêtre non résolue (plafond de l'attente) : jamais un départ suffisant.
    assert_eq!(pres_span, u32::MAX);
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
        vec![("frames".to_owned(), Param::UInt(4096))]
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

/// Rafraîchissement progressif en ES brut (M8-0, Tâche 3) : les points de reprise sont des P.
#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn intra_refresh_es_has_recovery_points_on_p_pictures() {
    let es = ma_testkit::ffmpeg_es(&corpus_file("h264_360p_intra_refresh"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("intra_refresh.h264");
    std::fs::write(&path, es).unwrap();
    let mut f = start(&path, Codec::H264, store());
    f.join().unwrap();
    let src = f.source();
    assert_eq!(src.len(), 100);
    assert_eq!(src.entry(0).unwrap().rap, RapKind::Idr);
    for d in [25, 50, 75] {
        assert_eq!(
            src.entry(d).unwrap().rap,
            RapKind::Recovery {
                pres_span: 24,
                broken_link: false,
                exact: true
            },
            "AU {d}"
        );
    }
    assert_eq!(
        (0..src.len())
            .filter(|&d| src.entry(d).unwrap().rap != RapKind::None)
            .count(),
        4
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

// ------------------------------------------------------------ syntaxe vidéo (M4)

/// H.264 conforme (Main, 80 × 45 macroblocs, POC de type 0, CAVLC).
mod avc {
    use ma_bits::{BitWriter, escape};

    fn nal(header: u8, w: BitWriter) -> Vec<u8> {
        let mut v = vec![header];
        v.extend(escape(&w.finish()));
        v
    }

    /// SPS 0 ; `reserved` : valeur de `reserved_zero_2bits` (octet 2 de l'unité).
    pub fn sps(reserved: u8) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(8, 77);
        w.u(8, 0);
        w.u(8, 40);
        w.ue(0);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(0); // pic_order_cnt_type
        w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
        w.ue(1);
        w.u(1, 0);
        w.ue(79);
        w.ue(44);
        w.u(1, 1);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        let mut v = nal(0x67, w);
        v[2] |= reserved & 3;
        v
    }

    pub fn pps() -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(2, 0);
        w.se(0);
        w.se(0);
        w.se(0);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x68, w)
    }

    /// PPS 0 de `pic_init_qp_minus26` = `qp` (deux contenus distincts du même jeu).
    pub fn pps_qp(qp: i32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(1, 0);
        w.ue(0);
        w.ue(0);
        w.ue(0);
        w.u(1, 0);
        w.u(2, 0);
        w.se(qp);
        w.se(0);
        w.se(0);
        w.u(1, 1);
        w.u(1, 0);
        w.u(1, 0);
        nal(0x68, w)
    }

    /// Tranche conforme : IDR de type I (`frame` 0), sinon P de référence.
    pub fn slice(idr: bool, frame: u64) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(if idr { 7 } else { 5 });
        w.ue(0);
        w.u(4, frame % 16);
        if idr {
            w.ue(0);
        }
        w.u(6, (2 * frame) % 64);
        if !idr {
            w.u(1, 0);
            w.u(1, 0);
        }
        w.u(1, 0);
        if idr {
            w.u(1, 0);
        }
        w.se(0);
        w.ue(1);
        w.u(16, 0xA5A5);
        nal(if idr { 0x65 } else { 0x41 }, w)
    }

    /// Unités précédées d'un code de début de 4 octets ; rend aussi l'offset de chaque unité
    /// (son en-tête, après le code de début).
    pub fn es(units: &[Vec<u8>]) -> (Vec<u8>, Vec<u64>) {
        let mut v = Vec::new();
        let mut at = Vec::new();
        for u in units {
            v.extend_from_slice(&[0, 0, 0, 1]);
            at.push(v.len() as u64);
            v.extend_from_slice(u);
        }
        (v, at)
    }

    /// IDR avec SPS (`reserved`) et PPS, puis `n` images P.
    pub fn stream(reserved: u8, n: u64) -> (Vec<u8>, Vec<u64>) {
        let mut units = vec![sps(reserved), pps(), slice(true, 0)];
        units.extend((1..=n).map(|i| slice(false, i)));
        es(&units)
    }
}

fn syntax_messages(store: &Store) -> Vec<ma_store::StoredMessage> {
    store
        .messages(&MessageFilter::default(), PageFrom::Start, 10_000)
        .unwrap()
        .into_iter()
        .filter(|m| m.family == ma_core::Family::Syntax)
        .collect()
}

fn write_temp(dir: &tempfile::TempDir, name: &str, data: &[u8]) -> std::path::PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, data).unwrap();
    path
}

#[test]
fn es_syntax_fault_is_positioned_at_the_exact_byte() {
    let (data, at) = avc::stream(3, 4);
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "sps.h264", &data);
    let s = store();
    let mut f = start(&path, Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    assert_eq!(f.source().len(), 5);
    let syn = syntax_messages(&s);
    assert_eq!(syn.len(), 1, "{syn:?}");
    let m = &syn[0];
    assert_eq!(m.id, "syn-h264-sps-reserved-zero");
    assert_eq!((m.sub_family.as_str(), m.offset), ("h264", Some(at[0] + 2)));
    assert_eq!(
        (m.decode_idx, m.packet, m.pid, m.cause),
        (Some(0), None, None, None)
    );
    assert!(m.params.contains(&("value".to_owned(), Param::Int(3))));
    // F8 : dans l'analyse `Syntax` ouverte au lancement, close à la fin.
    let run = s.current_run(ma_store::RunKind::Syntax).unwrap();
    assert_eq!(m.run, run);
    let info = s.run_info(ma_store::RunKind::Syntax).unwrap().unwrap();
    assert_eq!(
        (info.run, info.status),
        (run, ma_store::RunStatus::Complete)
    );
}

#[test]
fn es_param_sets_are_stored() {
    let (data, at) = avc::stream(0, 4);
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "clean.h264", &data);
    for level in [ma_es::SyntaxLevel::Full, ma_es::SyntaxLevel::IndexOnly] {
        let s = store();
        let file = ma_io::Source::File(FileSource::open(&path).unwrap());
        let mut f = EsFile::start_with_syntax(file, Codec::H264, Arc::clone(&s), level);
        f.join().unwrap();
        assert_eq!(syntax_messages(&s), []);
        let rows = s.param_sets_at(ES_TRACK, 4).unwrap();
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows, s.param_sets_at(ES_TRACK, 0).unwrap());
        let sets = [avc::sps(0), avc::pps()];
        for (i, r) in rows.iter().enumerate() {
            assert_eq!((r.track, r.decode_idx, r.offset), (ES_TRACK, 0, at[i]));
            assert_eq!(r.bytes, sets[i]);
        }
        assert_eq!(rows[1].dep, Some(rows[0].serial));
        let syntax_run = s.current_run(ma_store::RunKind::Syntax);
        assert_eq!(syntax_run.is_some(), level == ma_es::SyntaxLevel::Full);
    }
}

#[test]
fn es_parameter_set_after_the_last_image_takes_the_entry_count() {
    let (mut data, _) = avc::stream(0, 2);
    let (tail, _) = avc::es(&[avc::sps(0), avc::sps(3)]);
    data.extend(tail);
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "tail.h264", &data);
    let s = store();
    let mut f = start(&path, Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    assert_eq!(f.source().len(), 3);
    let rows = s.param_sets_at(ES_TRACK, 3).unwrap();
    let last = rows.iter().max_by_key(|r| r.serial).unwrap();
    assert_eq!((last.decode_idx, last.bytes.clone()), (3, avc::sps(3)));
    // Faute d'une unité qui suit la dernière image : sans image.
    let syn = syntax_messages(&s);
    assert_eq!(syn.len(), 1, "{syn:?}");
    assert_eq!(syn[0].decode_idx, None);
}

#[test]
fn clean_es_corpus_has_no_syntax_message() {
    for (name, codec) in ES {
        let f = indexed(name, codec);
        let syn = syntax_messages(f.store());
        assert!(syn.is_empty(), "{name} : {syn:?}");
        // Les jeux de la 1re image sont en base.
        let rows = f.store().param_sets_at(ES_TRACK, 0).unwrap();
        assert!(!rows.is_empty(), "{name}");
        assert!(rows.iter().all(|r| r.decode_idx == 0), "{name}");
    }
}

/// Plus de 4 096 jeux distincts avant la 1re tranche : la file du découpeur déborde. Pas de
/// panique ; un message `syn-events-lost` (analyse `Syntax`) porte le nombre d'événements perdus.
#[test]
fn es_lost_framer_events_are_reported() {
    let mut units = vec![avc::sps(0)];
    units.extend((0..5000).map(|i| avc::pps_qp(i % 2)));
    units.extend([avc::slice(true, 0), avc::slice(false, 1)]);
    let (data, _) = avc::es(&units);
    let dir = tempfile::tempdir().unwrap();
    let path = write_temp(&dir, "lost.h264", &data);
    let s = store();
    let mut f = start(&path, Codec::H264, Arc::clone(&s));
    f.join().unwrap();
    assert_eq!(f.source().len(), 2);
    let lost: Vec<_> = syntax_messages(&s)
        .into_iter()
        .filter(|m| m.id == "syn-events-lost")
        .collect();
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(
        lost[0].run,
        s.current_run(ma_store::RunKind::Syntax).unwrap()
    );
    let count = lost[0]
        .params
        .iter()
        .find_map(|(k, v)| match (k.as_str(), v) {
            ("count", Param::UInt(n)) => Some(*n),
            _ => None,
        });
    assert!(count.is_some_and(|n| n > 0), "{lost:?}");
}
