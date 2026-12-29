//! Images et navigation : fenêtre d'images des vignettes, cibles des six boutons (NAV.BTN.01),
//! modes toutes / RAP / I (NAV.MODE.01), « aller à l'image N », progression par piste.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    FAKE_TRACK, FakeIndexing, TestEngine, WAIT, engine_with_fake, engine_with_ffmpeg, fake_file,
    fake_file_with, wait_index, wait_state,
};
use ma_core::{AuSource, Codec, FrameEntry, Leading, PictureType, RapKind};
use ma_decode::fake::FakeSource;
use ma_decode::start_for;
use ma_engine::api::{
    Answer, ApiError, Event, FrameItem, FramesWindow, GotoFrame, JobResult, LeadingName, NavMode,
    NavTarget, NavTargets, NotReadyReason, PictureKind, RapName, Reply, RequestField, SessionId,
    SessionState, VideoFrames,
};
use ma_engine::{MAX_NAV_SCAN, MAX_WINDOW, last_nav_scan};
use ma_open::MediaFile;
use ma_testkit::corpus_file;

/// Ouvre `path`, attend `Ready` puis la fin de l'indexation ; rend la session et la piste montrée.
fn open_indexed(t: &TestEngine, path: &Path) -> (SessionId, u32) {
    let s = t.open(path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    let video = t
        .session()
        .file
        .and_then(|f| f.video)
        .expect("piste montrée");
    (s, video)
}

fn media(t: &TestEngine, s: SessionId) -> Arc<dyn MediaFile> {
    t.test_media(s).expect("média de la session")
}

fn source(t: &TestEngine, s: SessionId, video: u32) -> Arc<dyn AuSource> {
    media(t, s).source(video).expect("source de la piste")
}

/// Fenêtre d'images, en prenant le résultat d'une réponse différée.
fn window(
    t: &TestEngine,
    s: SessionId,
    video: u32,
    mode: NavMode,
    from: u32,
    count: u32,
) -> FramesWindow {
    match t
        .frames_window(s, video, mode, from, count)
        .expect("fenêtre")
    {
        Reply::Ready { session, value } => {
            assert_eq!(session, s);
            value
        }
        Reply::Deferred { session, job } => {
            assert_eq!(session, s);
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(s, job) {
                    Err(ApiError::NotReady {
                        reason: NotReadyReason::JobRunning,
                    }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(a) => match a.value {
                        JobResult::FramesWindow { value } => return value,
                        other => panic!("résultat d'une autre requête : {other:?}"),
                    },
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

fn targets(t: &TestEngine, s: SessionId, video: u32, mode: NavMode, from: u32) -> NavTargets {
    let a = t.nav_targets(s, video, mode, from).expect("cibles");
    assert_eq!(a.session, s);
    assert_eq!(
        (a.value.video, a.value.pres_idx, a.value.mode),
        (video, from, mode)
    );
    a.value
}

fn frame(pres_idx: u32) -> NavTarget {
    NavTarget::Frame { pres_idx }
}

/// Entrée de l'image `pres_idx` (ordre de présentation).
fn entry_at(src: &dyn AuSource, pres_idx: u32) -> FrameEntry {
    src.decode_idx_of(pres_idx)
        .and_then(|d| src.entry(d))
        .unwrap_or_else(|| panic!("image {pres_idx} absente"))
}

/// Parcours naïf : images I précédente et suivante de `from`, en ordre de présentation.
fn naive_intra(src: &dyn AuSource, from: u32) -> (Option<u32>, Option<u32>) {
    let is_i = |p: u32| entry_at(src, p).picture == PictureType::I;
    let prev = (0..from).rev().find(|&p| is_i(p));
    let next = (from + 1..src.len()).find(|&p| is_i(p));
    (prev, next)
}

/// Images `P` au milieu d'un GOP : la 1re P à au moins 5 images de l'I qui la précède.
fn p_mid_gop(src: &dyn AuSource) -> u32 {
    let mut last_i = None;
    for p in 0..src.len() {
        let e = entry_at(src, p);
        if e.picture == PictureType::I {
            last_i = Some(p);
        } else if e.picture == PictureType::P && last_i.is_some_and(|i| p >= i + 5 && i > 0) {
            return p;
        }
    }
    panic!("aucune image P au milieu d'un GOP");
}

#[ma_trace::covers("NAV.BTN.01")]
#[test]
fn intra_buttons_follow_presentation_order() {
    // Source factice : 600 GOP fermés de 25 images, 2 B par ancre (15 000 images).
    let src = FakeSource::closed_gops(600, 25, 2);
    let t = engine_with_fake(&src, false);
    let path = fake_file(t.files.path(), &src);
    let (s, video) = open_indexed(&t, &path);
    assert_eq!(video, FAKE_TRACK);
    let n = targets(&t, s, video, NavMode::All, 12_452);
    assert_eq!(n.pres_idx, 12_452);
    assert_eq!(n.next_intra, frame(12_475));
    assert_eq!(n.prev_intra, frame(12_450));
    let p = p_mid_gop(&src);
    let (prev, next) = naive_intra(&src, p);
    let n = targets(&t, s, video, NavMode::All, p);
    assert_eq!(n.prev_intra, frame(prev.unwrap()));
    assert_eq!(n.next_intra, frame(next.unwrap()));
    assert_eq!((n.prev, n.next), (frame(p - 1), frame(p + 1)));

    // Fichier réel : GOP fermés de 25 images avec B.
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("h264_720p_closed"));
    let src = source(&t, s, video);
    let p = p_mid_gop(src.as_ref());
    assert_eq!(entry_at(src.as_ref(), p).picture, PictureType::P);
    let (prev, next) = naive_intra(src.as_ref(), p);
    let n = targets(&t, s, video, NavMode::All, p);
    assert_eq!(n.prev_intra, frame(prev.expect("I précédente")));
    assert_eq!(n.next_intra, frame(next.expect("I suivante")));
}

#[ma_trace::covers("NAV.BTN.01")]
#[test]
fn first_and_last_are_decodable_ends() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("hevc_720p_open_gop_from_cra"));
    let src = source(&t, s, video);
    let decodable = |p: u32| {
        src.decode_idx_of(p)
            .is_some_and(|d| start_for(src.as_ref(), d).is_ok())
    };
    let first = (0..src.len())
        .find(|&p| decodable(p))
        .expect("image décodable");
    let last = (0..src.len()).rev().find(|&p| decodable(p)).unwrap();
    // Le fichier commence sur un CRA dont les RASL précèdent en présentation : sautées.
    assert!(first > 0, "images de tête sautables attendues");
    assert_eq!(entry_at(src.as_ref(), 0).leading, Leading::Skippable);
    assert_ne!(entry_at(src.as_ref(), first).leading, Leading::Skippable);
    for mode in [NavMode::All, NavMode::Rap, NavMode::Intra] {
        let n = targets(&t, s, video, mode, first + 10);
        assert_eq!((n.first, n.last), (frame(first), frame(last)), "{mode:?}");
    }
    // Une RASL publiée est une cible d'« aller à », même non décodable.
    assert_eq!(
        t.goto_frame(s, video, 0).unwrap().value,
        GotoFrame {
            video,
            pres_idx: 0,
            target: frame(0)
        }
    );
    // La fenêtre dit la même chose que `start_for`, image par image.
    let w = window(&t, s, video, NavMode::All, 0, MAX_WINDOW);
    assert_eq!(w.items.len(), src.len() as usize);
    for item in &w.items {
        assert_eq!(item.decodable, decodable(item.pres_idx), "{item:?}");
    }
    assert!(!w.items[0].decodable);
}

#[ma_trace::covers("NAV.BTN.01")]
#[test]
fn impossible_actions_are_none() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("h264_720p_closed"));
    let ends = targets(&t, s, video, NavMode::All, 100);
    let (NavTarget::Frame { pres_idx: first }, NavTarget::Frame { pres_idx: last }) =
        (ends.first, ends.last)
    else {
        panic!("début et fin attendus : {ends:?}");
    };
    let n = targets(&t, s, video, NavMode::All, first);
    assert_eq!((n.prev, n.prev_intra), (NavTarget::None, NavTarget::None));
    assert_eq!(n.next, frame(first + 1));
    let n = targets(&t, s, video, NavMode::All, last);
    assert_eq!((n.next, n.next_intra), (NavTarget::None, NavTarget::None));
    assert_eq!(n.prev, frame(last - 1));
    for mode in [NavMode::Rap, NavMode::Intra] {
        let n = targets(&t, s, video, mode, first);
        assert_eq!((n.prev, n.prev_intra), (NavTarget::None, NavTarget::None));
        let n = targets(&t, s, video, mode, last);
        assert_eq!((n.next, n.next_intra), (NavTarget::None, NavTarget::None));
    }
}

/// Pas en avant et en arrière entre les images consécutives de `items` dans `mode`.
fn steps_between(t: &TestEngine, s: SessionId, video: u32, mode: NavMode, items: &[FrameItem]) {
    for w in items.windows(2) {
        let n = targets(t, s, video, mode, w[0].pres_idx);
        assert_eq!(
            n.next,
            frame(w[1].pres_idx),
            "{mode:?} depuis {}",
            w[0].pres_idx
        );
        let n = targets(t, s, video, mode, w[1].pres_idx);
        assert_eq!(
            n.prev,
            frame(w[0].pres_idx),
            "{mode:?} depuis {}",
            w[1].pres_idx
        );
    }
}

#[ma_trace::covers("NAV.MODE.01")]
#[test]
fn rap_mode_lists_only_raps_and_steps_between_them() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("hevc_720p_open_gop"));
    let w = window(&t, s, video, NavMode::Rap, 0, MAX_WINDOW);
    assert_eq!(w.mode, NavMode::Rap);
    let src = source(&t, s, video);
    let raps: Vec<u32> = (0..src.len())
        .filter(|&p| entry_at(src.as_ref(), p).rap != RapKind::None)
        .collect();
    assert!(raps.len() >= 2, "{raps:?}");
    assert!(
        w.items.iter().all(|i| i.rap != RapName::None),
        "{:?}",
        w.items
    );
    let listed: Vec<u32> = w.items.iter().map(|i| i.pres_idx).collect();
    assert_eq!(listed, raps);
    steps_between(&t, s, video, NavMode::Rap, &w.items);

    // MPEG-2 : toute image I est un RAP (ce fichier n'a que des GOP fermés).
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("mpeg2_576i_closed"));
    let w = window(&t, s, video, NavMode::Rap, 0, MAX_WINDOW);
    assert_ne!(w.items, []);
    for i in &w.items {
        assert_eq!(i.rap, RapName::Intra { closed_gop: true }, "{i:?}");
        assert_eq!(i.picture, PictureKind::I);
    }
}

#[ma_trace::covers("NAV.MODE.01")]
#[test]
fn intra_mode_lists_only_i_pictures() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("h264_720p_closed"));
    let w = window(&t, s, video, NavMode::Intra, 0, MAX_WINDOW);
    assert_eq!(w.mode, NavMode::Intra);
    let src = source(&t, s, video);
    let intra = (0..src.len())
        .filter(|&p| entry_at(src.as_ref(), p).picture == PictureType::I)
        .count();
    assert!(intra >= 2);
    assert_eq!(w.items.len(), intra);
    assert!(
        w.items.iter().all(|i| i.picture == PictureKind::I),
        "{:?}",
        w.items
    );
    steps_between(&t, s, video, NavMode::Intra, &w.items);
}

#[test]
fn window_is_bounded_and_ordered() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("ts_ref"));
    assert_eq!(
        t.frames_window(s, video, NavMode::All, 0, 100_000),
        Err(ApiError::InvalidRequest {
            field: RequestField::Count
        })
    );
    let frames = source(&t, s, video).len();
    let w = window(&t, s, video, NavMode::All, 0, MAX_WINDOW);
    assert_eq!((w.video, w.published), (video, frames));
    assert_eq!(w.items.len(), frames as usize);
    assert!(w.items.windows(2).all(|p| p[0].pres_idx < p[1].pres_idx));
    let w = window(&t, s, video, NavMode::All, 10, 5);
    let listed: Vec<u32> = w.items.iter().map(|i| i.pres_idx).collect();
    assert_eq!(listed, [10, 11, 12, 13, 14]);
    assert!(w.items.iter().all(|i| i.decodable));
    assert_eq!(window(&t, s, video, NavMode::All, frames, 5).items, []);
}

#[test]
fn window_item_carries_stream_pts_packet_and_offset() {
    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("ts_ref"));
    let item = window(&t, s, video, NavMode::All, 0, 1).items.remove(0);
    let info = media(&t, s)
        .frame_info(video, item.decode_idx)
        .unwrap()
        .unwrap();
    assert_eq!(item.pres_idx, 0);
    assert_eq!(item.decode_idx, info.entry.decode_idx);
    assert_eq!(
        (item.offset, item.packet, item.pts, item.dts),
        (info.offset, info.packet, info.pts, info.dts)
    );
    assert!(item.pts.is_some() && item.packet.is_some());
    assert_eq!((item.size, item.fields), (info.size, info.fields));
    assert_eq!(item.picture, PictureKind::I);
    assert_eq!(item.rap, RapName::Idr);
    assert_eq!(item.leading, LeadingName::None);
    assert!(item.decodable && !item.damaged);
    assert!(!item.param_sets.is_empty(), "{item:?}");

    let t = engine_with_ffmpeg();
    let (s, video) = open_indexed(&t, &corpus_file("es_h264"));
    let item = window(&t, s, video, NavMode::All, 0, 1).items.remove(0);
    assert_eq!((item.pts, item.packet), (None, None));
}

#[test]
fn goto_frame_distinguishes_beyond_end_from_not_yet_indexed() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let t = engine_with_fake(&src, false);
    let (s, video) = open_indexed(&t, &fake_file(t.files.path(), &src));
    let goto = |p| t.goto_frame(s, video, p).expect("aller à").value.target;
    assert_eq!(goto(50), frame(50));
    assert_eq!(goto(99), frame(99));
    assert_eq!(goto(100), NavTarget::None);
    assert_eq!(goto(u32::MAX), NavTarget::None);

    // Indexation en cours : 10 images publiées, la suite dans une minute.
    let path = fake_file_with(
        t.files.path(),
        "slow.bin",
        &src,
        FakeIndexing {
            step_frames: 10,
            step_ms: 60_000,
            fail_at: None,
            hold_at: None,
            panic_at: None,
            slow_progress_ms: None,
        },
    );
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    let goto = |p| t.goto_frame(s, video, p).expect("aller à").value.target;
    assert_eq!(goto(5), frame(5));
    assert_eq!(goto(99), NavTarget::Unknown);
    assert_eq!(goto(100), NavTarget::Unknown);
    // Sans I publiée après l'image 0, la suite n'est pas encore connue.
    assert_eq!(
        targets(&t, s, video, NavMode::All, 0).next_intra,
        NavTarget::Unknown
    );
}

/// Source factice de `frames` images P, en ordre de décodage, dont la première est une IDR si
/// `idr_first`.
fn p_only(frames: u32, idr_first: bool) -> FakeSource {
    let entries = (0..frames)
        .map(|i| {
            let idr = idr_first && i == 0;
            FrameEntry {
                decode_idx: i,
                pres_idx: i,
                pts: i64::from(i) * 3600,
                picture: if idr { PictureType::I } else { PictureType::P },
                rap: if idr { RapKind::Idr } else { RapKind::None },
                leading: Leading::None,
                start_lost: false,
            }
        })
        .collect();
    FakeSource::from_entries(Codec::H264, entries)
}

/// Ouvre `src` sur un moteur factice ; la source du test est lâchée (le moteur garde la sienne).
fn open_fake(src: FakeSource) -> (TestEngine, SessionId, u32) {
    let t = engine_with_fake(&src, false);
    let path = fake_file(t.files.path(), &src);
    drop(src);
    let (s, video) = open_indexed(&t, &path);
    (t, s, video)
}

/// Garde à la compilation du plafond de parcours, source `docs/11-mesures-m5.md` §9 : le pire cas
/// d'un `nav_targets` fait quatre recherches au plafond, mesurées à 36 ns par entrée lue (table de
/// 62 000 entrées tenue en cache : borne peut-être optimiste au-delà). 4 × 2^20 lectures prenaient
/// 151 ms, au-delà des 50 ms visés ; 4 × 2^18 en prennent environ 38. Relever `MAX_NAV_SCAN` sans
/// nouvelle mesure ne compile plus. Le temps réel du pire cas est mesuré par `session_bench
/// --nav-worst`, pas par un test.
#[allow(clippy::cast_lossless)]
const _: () = {
    const NS_PER_READ: u64 = 36;
    assert!(
        4 * (MAX_NAV_SCAN as u64) * NS_PER_READ / 1_000_000 < 50,
        "MAX_NAV_SCAN : pire cas de nav_targets estimé au-delà de 50 ms"
    );
};

#[test]
fn scan_is_bounded() {
    // 3 000 000 images, une seule I (la première) : la marche de `last` vers son RAP et la
    // recherche d'une I s'arrêtent à `MAX_NAV_SCAN` entrées.
    const FRAMES: u32 = 3_000_000;
    let (t, s, video) = open_fake(p_only(FRAMES, true));
    let n = targets(&t, s, video, NavMode::All, 10);
    assert_eq!((n.first, n.last), (frame(0), NavTarget::Unknown));
    assert_eq!(n.next_intra, NavTarget::Unknown);
    assert_eq!(n.prev_intra, frame(0));
    assert_eq!((n.prev, n.next), (frame(9), frame(11)));
    assert_eq!(last_nav_scan(), MAX_NAV_SCAN);
    // Bouts gardés dans la session : la marche n'est pas refaite.
    let n = targets(&t, s, video, NavMode::All, 2_500_000);
    assert_eq!(n.last, NavTarget::Unknown);
    assert_eq!(n.prev_intra, NavTarget::Unknown);
    assert_eq!((n.prev, n.next), (frame(2_499_999), frame(2_500_001)));
    assert_eq!(last_nav_scan(), MAX_NAV_SCAN);
    // Mode I : en arrière, plus de `MAX_NAV_SCAN` images sans I ; en avant, les 99 999
    // dernières images d'un index fini (moins de `MAX_NAV_SCAN`), sans I.
    let n = targets(&t, s, video, NavMode::Intra, 2_900_000);
    assert_eq!((n.prev, n.next), (NavTarget::Unknown, NavTarget::None));
    assert_eq!(last_nav_scan(), MAX_NAV_SCAN);
    drop(t);

    // Aucun RAP dans les `MAX_NAV_SCAN` premières entrées : la marche vers le premier RAP
    // abandonne, toutes les cibles sont inconnues.
    let (t, s, video) = open_fake(p_only(MAX_NAV_SCAN + 1000, false));
    let n = targets(&t, s, video, NavMode::All, 5);
    for target in [n.first, n.prev_intra, n.prev, n.next, n.next_intra, n.last] {
        assert_eq!(target, NavTarget::Unknown);
    }
    assert_eq!(last_nav_scan(), MAX_NAV_SCAN);
}

#[test]
fn nav_answers_name_their_session() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("ts_ref");
    let (s, video) = open_indexed(&t, &path);
    assert_eq!(t.nav_targets(s, video, NavMode::All, 3).unwrap().session, s);
    assert_eq!(t.goto_frame(s, video, 3).unwrap().session, s);
    match t.frames_window(s, video, NavMode::All, 0, 8).unwrap() {
        Reply::Ready { session, .. } | Reply::Deferred { session, .. } => assert_eq!(session, s),
    }
    let u = t.open(&path, None);
    let closed = ApiError::SessionClosed { session: s };
    assert_eq!(
        t.nav_targets(s, video, NavMode::All, 3),
        Err(closed.clone())
    );
    assert_eq!(t.goto_frame(s, video, 3), Err(closed.clone()));
    assert_eq!(
        t.frames_window(s, video, NavMode::All, 0, 8),
        Err(closed.clone())
    );
    assert_eq!(t.select_video(s, video), Err(closed));
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(u));
}

#[test]
fn unknown_video_is_typed() {
    let t = engine_with_ffmpeg();
    let (s, _) = open_indexed(&t, &corpus_file("mpts_3prog"));
    let unknown = ApiError::UnknownVideo { video: 9999 };
    assert_eq!(
        t.frames_window(s, 9999, NavMode::All, 0, 8),
        Err(unknown.clone())
    );
    assert_eq!(
        t.nav_targets(s, 9999, NavMode::All, 0),
        Err(unknown.clone())
    );
    assert_eq!(t.goto_frame(s, 9999, 0), Err(unknown.clone()));
    assert_eq!(t.select_video(s, 9999), Err(unknown));
    // Une autre piste du fichier devient la piste montrée.
    let file = t.session().file.unwrap();
    let other = file
        .videos
        .iter()
        .map(|v| v.video)
        .find(|&v| Some(v) != file.video)
        .expect("autre piste vidéo");
    assert_eq!(
        t.select_video(s, other),
        Ok(Answer {
            session: s,
            value: ()
        })
    );
    assert_eq!(t.session().file.unwrap().video, Some(other));
    assert_ne!(window(&t, s, other, NavMode::All, 0, 4).items, []);
}

#[test]
fn index_progress_counts_published_frames_per_video() {
    let src = FakeSource::closed_gops(4, 25, 2);
    let t = engine_with_fake(&src, false);
    let path = fake_file_with(
        t.files.path(),
        "steps.bin",
        &src,
        FakeIndexing {
            step_frames: 25,
            step_ms: 20,
            fail_at: None,
            hold_at: None,
            panic_at: None,
            slow_progress_ms: None,
        },
    );
    let s = t.open(&path, None);
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match t.rx.recv_timeout(left) {
            Some(Event::IndexProgress {
                session,
                index,
                frames,
            }) if session == s => {
                seen.push(frames);
                if index.complete {
                    break;
                }
            }
            Some(_) => {}
            None => panic!("indexation non finie en {WAIT:?}"),
        }
    }
    assert_eq!(
        seen.last().unwrap(),
        &vec![VideoFrames {
            video: FAKE_TRACK,
            published: 100
        }]
    );
    let counts: Vec<u32> = seen
        .iter()
        .filter_map(|f| f.first().map(|v| v.published))
        .collect();
    assert!(counts.windows(2).all(|w| w[0] <= w[1]), "{counts:?}");
    assert!(counts.iter().any(|&c| 0 < c && c < 100), "{counts:?}");
}
