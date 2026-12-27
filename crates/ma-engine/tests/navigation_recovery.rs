//! Rafraîchissement progressif de bout en bout (M8-0, Tâche 3) : `h264_360p_intra_refresh` (une
//! seule IDR en 0, points de reprise SEI sur des P en 25, 50 et 75, `recovery_frame_cnt` 24) est
//! navigable en mode RAP, avec le vrai décodeur ; en HEVC (`hevc_recovery`, M8e), les points de
//! reprise approchés sont listés, jamais pris comme départ.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{WAIT, engine_with_ffmpeg, wait_index, wait_state};
use ma_core::{AuSource, RapKind};
use ma_decode::{ModePref, NavConfig, Navigator, NotDecodable, Rect, Size, Viewport, start_for};
use ma_engine::MAX_WINDOW;
use ma_engine::api::{
    ApiError, FramesWindow, JobResult, NavMode, NotReadyReason, RapName, Reply, SessionState,
};
use ma_ffmpeg::FfmpegFactory;
use ma_io::FileSource;
use ma_open::EsFile;
use ma_store::{StoreOptions, Workspace};
use ma_testkit::{corpus_file, manifest, read_frame_code};
use ma_ts::TsAuSource;

const NAME: &str = "h264_360p_intra_refresh";

fn store() -> Arc<ma_store::Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

fn ts_source() -> Arc<TsAuSource> {
    source_of(NAME)
}

fn source_of(name: &str) -> Arc<TsAuSource> {
    Arc::new(TsAuSource::open_in(&corpus_file(name), store()).unwrap())
}

fn navigator(src: Arc<dyn AuSource>) -> Navigator {
    Navigator::new(
        src,
        Arc::new(FfmpegFactory { render_node: None }),
        ModePref::SoftwareOnly,
        NavConfig::default(),
    )
    .unwrap()
}

fn whole(full: Size) -> Viewport {
    Viewport::region_1to1(
        full,
        Rect {
            x: 0,
            y: 0,
            w: full.w,
            h: full.h,
        },
    )
}

fn never() -> bool {
    false
}

#[ma_trace::covers("NAV.MODE.01")]
#[test]
fn intra_refresh_rap_mode_lists_four_frames() {
    let t = engine_with_ffmpeg();
    let s = t.open(&corpus_file(NAME), None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let video = t.session().file.and_then(|f| f.video).expect("piste");
    let w: FramesWindow = match t
        .frames_window(s, video, NavMode::Rap, 0, MAX_WINDOW)
        .expect("fenêtre")
    {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { job, .. } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(a) => match a.value {
                        JobResult::FramesWindow { value } => break value,
                        other => panic!("résultat d'une autre requête : {other:?}"),
                    },
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    };
    let shown: Vec<u32> = w.items.iter().map(|i| i.pres_idx).collect();
    assert_eq!(shown, [0, 25, 50, 75]);
    assert!(
        w.items
            .iter()
            .all(|i| i.rap != RapName::None && i.decodable)
    );
    assert_eq!(w.items[0].rap, RapName::Idr);
    for i in &w.items[1..] {
        assert_eq!(i.rap, RapName::Recovery, "image {}", i.pres_idx);
    }
}

#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn intra_refresh_seek_starts_at_recovery() {
    let src = ts_source();
    assert_eq!(start_for(&*src, 60), Ok(25));
    assert_eq!(start_for(&*src, 30), Ok(0));
    // Un point de reprise n'est pas correct avant la fin de sa fenêtre (24 images, la sienne
    // comprise) : 49 est la première image propre de 25 ; le point 50 repart de 25 jusqu'en 73.
    assert_eq!(start_for(&*src, 49), Ok(25));
    assert_eq!(start_for(&*src, 50), Ok(25));
    assert_eq!(start_for(&*src, 73), Ok(25));
    assert_eq!(start_for(&*src, 74), Ok(50));
}

#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn intra_refresh_seek_matches_full_decode() {
    let src = ts_source();
    let vp = whole(manifest(NAME).dims());
    // Décodage continu depuis 0 : la session de l'image 0 se poursuit jusqu'à 60.
    let mut full = navigator(src.clone());
    for p in 0..=60 {
        full.frame(p, vp, None, &never).unwrap();
    }
    let reference = full.frame(60, vp, None, &never).unwrap();
    // « Aller à » 60 sur un navigateur neuf : départ au point de reprise 25.
    let mut jump = navigator(src);
    let got = jump.frame(60, vp, None, &never).unwrap();
    assert_eq!(got.image, reference.image);
    assert_eq!(read_frame_code(&got.image, vp.region, got.full), Some(60));
}

#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn capture_without_i_is_decodable_after_first_recovery() {
    let ts = ts_source();
    // Capture coupée au paquet de l'image 25 : l'ES des AU 25.. (aucune IDR dans le fichier).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.h264");
    let mut es = Vec::new();
    let mut buf = Vec::new();
    for d in 25..ts.len() {
        ts.read_au(d, &mut buf).unwrap();
        es.extend_from_slice(&buf);
    }
    std::fs::write(&path, &es).unwrap();
    let mut f = EsFile::start(
        ma_io::Source::File(FileSource::open(&path).unwrap()),
        ma_core::Codec::H264,
        store(),
    );
    f.join().unwrap();
    let src = f.source();
    assert_eq!(src.len(), 75);
    // Le premier point d'accès est la reprise, fenêtre de 24 images comprise.
    assert_eq!(
        src.entry(0).unwrap().rap,
        RapKind::Recovery {
            pres_span: 24,
            broken_link: false,
            exact: true
        }
    );
    for d in 0..24 {
        assert_eq!(
            start_for(&src, d),
            Err(NotDecodable::LeadingOfFirstRap),
            "AU {d}"
        );
    }
    // L'image 49 d'origine (24e de la capture) se décode, avec son numéro.
    assert_eq!(start_for(&src, 24), Ok(0));
    let vp = whole(manifest(NAME).dims());
    let mut nav = navigator(Arc::new(src));
    let frame = nav.frame(24, vp, None, &never).unwrap();
    assert_eq!(
        read_frame_code(&frame.image, vp.region, frame.full),
        Some(49)
    );
}

/// Capture TS coupée au paquet du PES de l'image 25 (aucune I dans le fichier), PAT et PMT du
/// fichier d'origine remis en tête : le chemin TS (`TsAuSource`) reprend à la reprise.
#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn ts_capture_without_i_is_decodable_after_first_recovery() {
    const PKT: usize = 188;
    let original = std::fs::read(corpus_file(NAME)).unwrap();
    let ts = ts_source();
    let at = usize::try_from(ts.au_info(25).unwrap().unwrap().pes_packet).unwrap();
    assert_eq!(at % PKT, 0);
    let pid = |p: &[u8]| (usize::from(p[1] & 0x1f) << 8) | usize::from(p[2]);
    // PAT (PID 0) puis PMT, relevé dans la PAT : les paquets de tête du fichier d'origine.
    let pat = original[..at]
        .chunks(PKT)
        .find(|p| pid(p) == 0)
        .expect("PAT");
    let pmt_pid = (usize::from(pat[4 + 1 + 10] & 0x1f) << 8) | usize::from(pat[4 + 1 + 11]);
    let mut cut: Vec<u8> = original[..at]
        .chunks(PKT)
        .filter(|p| pid(p) == 0 || pid(p) == pmt_pid)
        .take(2)
        .flatten()
        .copied()
        .collect();
    assert_eq!(cut.len(), 2 * PKT);
    cut.extend_from_slice(&original[at..]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut.ts");
    std::fs::write(&path, &cut).unwrap();
    let src = Arc::new(TsAuSource::open_in(&path, store()).unwrap());
    assert_eq!(src.len(), 75);
    assert_eq!(
        src.entry(0).unwrap().rap,
        RapKind::Recovery {
            pres_span: 24,
            broken_link: false,
            exact: true
        }
    );
    for d in 0..24 {
        assert_eq!(
            start_for(&*src, d),
            Err(NotDecodable::LeadingOfFirstRap),
            "AU {d}"
        );
    }
    assert_eq!(start_for(&*src, 24), Ok(0));
    let vp = whole(manifest(NAME).dims());
    let mut nav = navigator(src);
    let frame = nav.frame(24, vp, None, &never).unwrap();
    assert_eq!(
        read_frame_code(&frame.image, vp.region, frame.full),
        Some(49)
    );
}

/// HEVC à points de reprise approchés (`exact_match_flag` = 0) : partir de l'un d'eux donnerait des
/// images fausses (jusqu'à 133 niveaux d'écart mesurés) ; « aller à » part de l'IDR et rend
/// l'image du décodage continu. Déclarés exacts, ils servent de départ.
#[ma_trace::covers("NAV.ORACLE.03", "SYN.HEVC.RECOVERY.01")]
#[test]
fn hevc_approximate_recovery_is_never_a_start() {
    let name = "hevc_recovery";
    let src = source_of(name);
    for d in [25, 49, 60, 99] {
        assert_eq!(start_for(&*src, d), Ok(0), "AU {d}");
    }
    let vp = whole(manifest(name).dims());
    let mut full = navigator(src.clone());
    for p in 0..=60 {
        full.frame(p, vp, None, &never).unwrap();
    }
    let reference = full.frame(60, vp, None, &never).unwrap();
    let mut jump = navigator(src.clone());
    let got = jump.frame(60, vp, None, &never).unwrap();
    assert_eq!(got.image, reference.image);
    assert_eq!(read_frame_code(&got.image, vp.region, got.full), Some(60));

    // Mêmes octets, `exact_match_flag` à 1 : SEI 6, `recovery_poc_cnt` = 24 (se(v) : 11 bits),
    // puis le drapeau, bit 4 du 2e octet de la charge.
    let mut es = Vec::new();
    let mut buf = Vec::new();
    for d in 0..src.len() {
        src.read_au(d, &mut buf).unwrap();
        es.extend_from_slice(&buf);
    }
    let sei = [39 << 1, 1, 6, 2];
    let at: Vec<usize> = (0..es.len() - 6)
        .filter(|&i| es[i..].starts_with(&sei) && es[i + 4] == 0x06)
        .collect();
    assert_eq!(at.len(), 3);
    for i in at {
        es[i + 5] |= 0x10;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exact.hevc");
    std::fs::write(&path, &es).unwrap();
    let mut f = EsFile::start(
        ma_io::Source::File(FileSource::open(&path).unwrap()),
        ma_core::Codec::Hevc,
        store(),
    );
    f.join().unwrap();
    let exact = f.source();
    for (d, start) in [(30, 0), (48, 0), (49, 25), (73, 25), (74, 50), (99, 75)] {
        assert_eq!(start_for(&exact, d), Ok(start), "AU {d}");
    }
}
