//! Fenêtres fines et points de reprise, un par seconde ici.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{AxisTime, Codec, StampFlags};
use ma_store::{CurveId, ReadLane, RunId, RunKind, RunStatus, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_testkit::tstd_mux::{PacketPlan, TestAu, TstdMux, VIDEO_PID, slot_tick};
use ma_timing::Families;
use ma_trace::covers;

use super::out::Window;
use super::{BuffersAnalysis, FineCurves, MAX_FINE, Removal};
use crate::{FsResolver, Location, MediaFile, OpenOptions, Registry};

fn open(path: &Path) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp_opts(OpenOptions::default())
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap();
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < Duration::from_secs(60), "indexation");
        std::thread::sleep(Duration::from_millis(2));
    }
    media
}

fn analysed(a: &BuffersAnalysis, media: &dyn MediaFile, video: u32) -> RunId {
    let run = a
        .run(video, Families::default(), &|| false, &|_| {})
        .unwrap();
    let info = media
        .store()
        .track_run_info_on(ReadLane::Query, RunKind::Buffers, video);
    assert_eq!(
        info.unwrap().unwrap().status,
        RunStatus::Complete,
        "{:?}",
        a.failure(video)
    );
    run
}

/// La même fenêtre, simulée depuis le début du fichier.
fn from_start(a: &BuffersAnalysis, video: u32, from: i64, to: i64) -> FineCurves {
    let stop = Arc::new(AtomicBool::new(false));
    let done = a.with_job(None, (video, Families::default()), &stop, &|_| {}, |job| {
        job.fine(Window::new(from, to), None)
    });
    let window = done.unwrap_or_else(|_| panic!("simulation"));
    FineCurves {
        curves: window.curves,
        pictures: window.pictures,
        unsure: window.unsure,
    }
}

/// Compare chaque fenêtre à une simulation complète ; rend ses images, et combien ont un point de reprise.
fn compare(name: &str, media: &dyn MediaFile, starts: impl Iterator<Item = i64>) -> (usize, usize) {
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media, video);
    let (mut seen, mut resumed) = (0, 0);
    for from in starts {
        let to = from + MAX_FINE;
        let (start, end) = (AxisTime(from), AxisTime(to));
        let got = a.fine(run, video, start, end, &|| false).unwrap();
        let point = media.store().curve_checkpoint(run, video, start).unwrap();
        resumed += usize::from(point.is_some());
        let want = from_start(&a, video, from, to);
        assert_eq!(got.pictures, want.pictures, "{name} {from}");
        for (g, w) in got.curves.iter().zip(&want.curves) {
            assert_eq!(g.0, w.0, "{name} {from}");
            let at = g.1.iter().zip(&w.1).position(|(a, b)| a != b);
            assert_eq!(
                (at, g.1.len()),
                (None, w.1.len()),
                "{name} {from} {:?}",
                g.0
            );
        }
        assert_eq!(got, want, "{name} {from}");
        assert!(got.pictures.iter().all(|p| (from..=to).contains(&p.t)));
        seen += got.pictures.len();
    }
    (seen, resumed)
}

/// Image I MPEG-2 et sa séquence, en moins d'un paquet.
fn intra() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_mpeg2")).unwrap();
    let slice = es.windows(4).position(|w| w == [0, 0, 1, 1]).unwrap();
    es[..slice + 24].to_vec()
}

fn mpeg2(aus: Vec<TestAu>, plan: Vec<PacketPlan>) -> (tempfile::TempDir, Box<dyn MediaFile>) {
    let made = TstdMux::constant(200_000).video(Codec::Mpeg2, aus);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.ts");
    std::fs::write(&path, made.place(plan).build().0).unwrap();
    let media = open(&path);
    (dir, media)
}

/// Images dont les octets de la suivante partagent un paquet, et dont chacune change les paramètres du modèle :
/// repris entre deux, il repart du même paquet.
#[test]
#[covers("BUF.CURVE.01")]
fn a_model_restarts_in_a_shared_packet_after_a_checkpoint() {
    const SHARED: usize = 10;
    let mut es = Vec::new();
    let unit = intra();
    let aus = (0..200_i64)
        .map(|i| {
            let mut unit = unit.clone();
            // Dernier bit de `vbv_buffer_size_value`.
            unit[11] = unit[11] & !8 | u8::try_from(i % 2).unwrap() << 3;
            es.extend(unit);
            let kept = if i == 199 { 0 } else { SHARED };
            let bytes = es.drain(..es.len() - kept).collect();
            TestAu {
                bytes,
                pts: 90_000 + i * 3_600,
                dts: None,
                stamps: StampFlags::PTS.with(StampFlags::OWN_PES),
            }
        })
        .collect();
    let (_dir, media) = mpeg2(aus, Vec::new());
    // Juste après chaque point de reprise : l'image suivante efface l'écart.
    let video = media.videos()[0].id;
    let run = analysed(&media.buffers_analysis().unwrap(), media.as_ref(), video);
    let point = |s: i64| {
        let of = AxisTime(s * MAX_FINE);
        media.store().curve_checkpoint(run, video, of).unwrap()
    };
    let starts: Vec<_> = (2..8).filter_map(point).map(|p| p.t.0).collect();
    let (_, resumed) = compare("partage", media.as_ref(), starts.iter().copied());
    assert_eq!((starts.len(), resumed), (6, 6));
}

/// Images fixes reçues 40 s avant leur décodage : la fenêtre a encore les octets de celles d'après.
#[test]
#[covers("BUF.CURVE.01")]
fn fine_waits_for_still_pictures() {
    const RATE: u64 = 200_000;
    let unit = intra();
    let at = |i: i64| 1 + 9 * i;
    let aus = (0..12)
        .map(|i| TestAu {
            bytes: unit.clone(),
            pts: 90_000 * (at(i) + 40),
            dts: None,
            stamps: StampFlags::PTS.with(StampFlags::OWN_PES),
        })
        .collect();
    let payload = 14 + unit.len();
    let plan = (0..12)
        .map(|i| {
            let n = u64::try_from(at(i)).unwrap() * RATE / (188 * 8);
            PacketPlan {
                at: slot_tick(RATE, n),
                pid: VIDEO_PID,
                adaptation: u8::try_from(184 - payload).unwrap(),
                payload,
                duplicate: false,
            }
        })
        .collect();
    let (_dir, media) = mpeg2(aus, plan);
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media.as_ref(), video);
    // Au retrait d'une image, les quatre suivantes sont déjà là.
    for k in 0..7 {
        let t = 9 * k * MAX_FINE;
        let (from, to) = (AxisTime(t), AxisTime(t + MAX_FINE));
        let fine = a.fine(run, video, from, to, &|| false).unwrap();
        let eb = fine.curves.iter().find(|c| c.0 == CurveId::Eb).unwrap();
        let size = unit.len() as u64;
        let held: Vec<_> = eb.1.iter().map(|p| p.1 / size).collect();
        assert_eq!(held, [5, 4], "{k} {:?}", eb.1);
    }
}

/// Une fenêtre au milieu du fichier, refaite depuis un point de reprise, est celle d'une simulation
/// complète, et ses images sont celles de l'axe.
#[test]
#[covers("BUF.CURVE.01")]
fn fine_equals_full_simulation() {
    let files = [
        "h264_hrd_cbr",
        "h264_hrd_vbr",
        "hevc_hrd_vbr",
        "mpeg2_vbv_cbr",
        "mpeg2_pulldown",
        // MB et EB pleins : des points de reprise bien plus gros.
        "mpeg2_576i_closed",
        "hevc_720p_open_gop",
        "h264_1080i_mbaff",
        "h264_720p_pes_grouped",
        // Horodatages en faute, pertes.
        "h264_pts_swapped",
        "hevc_720p_open_gop_from_cra",
        "h264_720p_pts_wrap",
        "tr_pcr",
        "tr_cc",
        "h264_hrd_cbr_mp4",
        "mp4_hevc",
        "es_h264",
        "es_mpeg2",
    ];
    for name in files {
        let media = open(&corpus_file(name));
        let starts = (0..12).map(|half| half * MAX_FINE / 2 + 1_234_567);
        let (seen, resumed) = compare(name, media.as_ref(), starts);
        assert!(seen > 0 && resumed > 0, "{name} : {seen} {resumed}");
        media.close();
    }
}

/// Débit au-delà de celui du niveau : MB grossit sans fin, et les points de reprise ne s'arrêtent pas.
#[test]
#[covers("BUF.CURVE.01")]
fn a_lasting_overflow_keeps_its_checkpoints() {
    let media = open(&corpus_file("ts_cbr25"));
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media.as_ref(), video);
    let segments = media.store().curve_segments(run, video).unwrap();
    let end = segments.last().unwrap().end.0;
    let mut most = 0;
    for s in 3..end / MAX_FINE {
        let at = AxisTime(s * MAX_FINE);
        let point = media.store().curve_checkpoint(run, video, at).unwrap();
        let point = point.unwrap();
        assert!(at.0 - point.t.0 < 3 * MAX_FINE, "{s} : {}", point.t.0);
        most = most.max(point.state.len());
    }
    assert!(end > 9 * MAX_FINE && most < 32 << 10, "{end} {most}");
}

/// Un retrait de la fenêtre fine est à l'instant de son image, et fait baisser EB ; plus d'une seconde est
/// coupée.
#[test]
#[covers("BUF.CURVE.01")]
fn fine_marks_pictures_at_their_removal() {
    let media = open(&corpus_file("h264_hrd_cbr"));
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media.as_ref(), video);
    let from = 2 * MAX_FINE;
    let fine = a
        .fine(run, video, AxisTime(from), AxisTime(10 * MAX_FINE), &|| {
            false
        })
        .unwrap();
    // 25 images par seconde, bornes comprises.
    assert!(
        (25..=26).contains(&fine.pictures.len()),
        "{:?}",
        fine.pictures
    );
    let eb = fine.curves.iter().find(|c| c.0 == CurveId::Eb).unwrap();
    let drops: Vec<_> =
        eb.1.windows(2)
            .filter(|w| w[0].0 == w[1].0 && w[1].1 < w[0].1)
            .map(|w| w[0].0)
            .collect();
    assert_eq!(drops.len(), fine.pictures.len());
    for (t, p) in drops.iter().zip(&fine.pictures) {
        assert!(t.abs_diff(p.t) <= 300, "{t} {p:?}");
    }
}

/// Retraits de toute la vidéo : ceux des fenêtres fines, sans une fenêtre après l'autre.
fn removed(
    a: &BuffersAnalysis,
    run: RunId,
    video: u32,
    curves: &[CurveId],
    (from, to): (i64, i64),
) -> Vec<Removal> {
    let (tx, rx) = std::sync::mpsc::sync_channel(4);
    std::thread::scope(|s| {
        let got = s.spawn(|| rx.into_iter().flatten().collect());
        let of = (AxisTime(from), AxisTime(to));
        a.removals(run, video, curves, of, &|| false, tx).unwrap();
        got.join().unwrap()
    })
}

/// Chaque retrait a le remplissage que la fenêtre fine donne juste avant lui, depuis le début comme depuis un
/// point de reprise.
#[test]
#[covers("EXP.TIMING.01")]
fn removals_match_the_fine_windows() {
    for name in ["h264_hrd_cbr", "mpeg2_vbv_cbr", "mp4_hevc", "es_h264"] {
        let media = open(&corpus_file(name));
        let a = media.buffers_analysis().unwrap();
        let video = media.videos()[0].id;
        let run = analysed(&a, media.as_ref(), video);
        let infos = media.store().curve_infos(run, video).unwrap();
        let curves: Vec<_> = infos.iter().filter(|i| i.stats.is_ok()).collect();
        let curves: Vec<_> = curves.iter().map(|i| i.curve).collect();
        let all = removed(&a, run, video, &curves, (0, i64::MAX));
        assert!(all.len() > 50, "{name}");
        assert!(
            (0..).zip(&all).all(|(i, r)| r.mark.decode_idx == i),
            "{name}"
        );
        let mut known = 0;
        for start in 0..4 {
            let (from, to) = (start * MAX_FINE, (start + 1) * MAX_FINE);
            let fine = a
                .fine(run, video, AxisTime(from), AxisTime(to - 1), &|| false)
                .unwrap();
            let part = removed(&a, run, video, &curves, (from, to));
            assert_eq!(part.len(), fine.pictures.len(), "{name} {start}");
            for (r, p) in part.iter().zip(&fine.pictures) {
                assert_eq!(r, &all[p.decode_idx as usize], "{name}");
                assert_eq!(r.mark, *p);
                for (id, level) in curves.iter().zip(&r.levels) {
                    let c = fine.curves.iter().find(|c| c.0 == *id);
                    let at = c.and_then(|c| c.1.iter().find(|q| q.0 == p.t));
                    if let Some(at) = at {
                        assert_eq!(*level, Some(at.1), "{name} {id:?} {p:?}");
                        known += 1;
                    }
                }
            }
        }
        assert!(known > 50, "{name} {known}");
        media.close();
    }
}

/// Remplissages de `id` au retrait de chaque image de toute la vidéo.
fn levels(media: &dyn MediaFile, id: CurveId) -> Vec<Option<u64>> {
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media, video);
    let all = removed(&a, run, video, &[id], (0, i64::MAX));
    all.iter().map(|r| r.levels[0]).collect()
}

/// Horloge du fichier à 0,1 ‰ de celle du HRD : les retraits du CPB tombent quelques ticks avant ou après
/// l'instant de leur image, et le remplissage reste celui d'avant le retrait.
#[test]
#[covers("EXP.TIMING.01")]
fn a_cpb_level_is_never_the_one_after_the_removal() {
    let bytes = std::fs::read(corpus_file("h264_hrd_cbr_mp4")).unwrap();
    let nal = CurveId::Cpb {
        vcl: false,
        index: 0,
    };
    let want = levels(open(&corpus_file("h264_hrd_cbr_mp4")).as_ref(), nal);
    assert!(want.iter().flatten().count() > 50);
    let at = bytes.windows(4).position(|w| w == b"mdhd").unwrap();
    // Version 0 : type, version et drapeaux, deux dates, puis l'échelle de temps.
    assert_eq!(bytes[at + 4], 0);
    let scale = u32::from_be_bytes(bytes[at + 16..at + 20].try_into().unwrap());
    let dir = tempfile::tempdir().unwrap();
    for by in [1, -1] {
        let off = i32::try_from(scale / 10_000).unwrap().max(1) * by;
        let mut bytes = bytes.clone();
        bytes[at + 16..at + 20].copy_from_slice(&scale.strict_add_signed(off).to_be_bytes());
        let path = dir.path().join(format!("t{by}.mp4"));
        std::fs::write(&path, bytes).unwrap();
        let got = levels(open(&path).as_ref(), nal);
        let wrong = got.iter().zip(&want).filter(|(g, w)| g != w).count();
        assert_eq!((got.len(), wrong), (want.len(), 0), "{by}");
    }
}

/// Une image abîmée n'a pas été simulée : aucun niveau, ni entre ceux de ses voisines, ni 0 en fin de flux.
#[test]
#[covers("EXP.TIMING.01")]
fn a_damaged_picture_has_no_level() {
    let mut unit = intra();
    unit.extend([0x55; 400]);
    let bad = [100, 101, 198, 199];
    let aus = (0..200_i64)
        .map(|i| TestAu {
            bytes: unit.clone(),
            pts: 90_000 + i * 3_600,
            dts: None,
            stamps: StampFlags::PTS.with(StampFlags::OWN_PES),
        })
        .collect();
    let made = TstdMux::constant(500_000).video(Codec::Mpeg2, aus);
    // Le deuxième paquet de chacune se perd.
    let (mut picture, mut rank) = (-1, 0);
    let mut kept = Vec::new();
    for p in made.build().0.chunks(188) {
        if u16::from_be_bytes([p[1] & 0x1F, p[2]]) == VIDEO_PID {
            let starts = p[1] & 0x40 != 0;
            picture += i32::from(starts);
            rank = if starts { 0 } else { rank + 1 };
            if rank == 1 && bad.contains(&picture) {
                continue;
            }
        }
        kept.extend(p);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.ts");
    std::fs::write(&path, kept).unwrap();
    let media = open(&path);
    for id in [CurveId::Tb, CurveId::Mb, CurveId::Eb] {
        let got = levels(media.as_ref(), id);
        assert_eq!(got.len(), 200, "{id:?}");
        for (i, level) in (0..).zip(&got) {
            assert!(level.is_none() || !bad.contains(&i), "{id:?} {i} {level:?}");
        }
        assert!(got.iter().flatten().count() > 150, "{id:?}");
    }
}

/// Qui n'écoute plus arrête la simulation, sans erreur.
#[test]
#[covers("EXP.TIMING.01")]
fn removals_stop_with_their_reader() {
    let media = open(&corpus_file("h264_hrd_cbr"));
    let a = media.buffers_analysis().unwrap();
    let video = media.videos()[0].id;
    let run = analysed(&a, media.as_ref(), video);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    drop(rx);
    let of = (AxisTime(0), AxisTime(i64::MAX));
    let done = a.removals(run, video, &[CurveId::Eb], of, &|| false, tx);
    assert_eq!(done, Ok(()));
    let (tx, _rx) = std::sync::mpsc::sync_channel(64);
    let done = a.removals(run, video, &[CurveId::Eb], of, &|| true, tx);
    assert_eq!(done, Err(ma_core::AuReadError::Cancelled));
}
