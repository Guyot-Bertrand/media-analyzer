//! Fenêtres fines et points de reprise, un par seconde ici.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::AxisTime;
use ma_store::{CurveId, ReadLane, RunId, RunKind, RunStatus, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_trace::covers;

use super::out::Window;
use super::{BuffersAnalysis, FineCurves, MAX_FINE};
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
    let run = a.run(video, &|| false, &|_| {}).unwrap();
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
    let done = a.with_job(None, video, &stop, &|_| {}, |job| {
        job.fine(Window::new(from, to), None)
    });
    let (window, pictures) = done.unwrap_or_else(|_| panic!("simulation"));
    FineCurves {
        curves: window.curves,
        pictures,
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
        let a = media.buffers_analysis().unwrap();
        let video = media.videos()[0].id;
        let run = analysed(&a, media.as_ref(), video);
        let store = media.store();
        let (mut seen, mut resumed) = (0, 0);
        for half in 0..12 {
            let from = half * MAX_FINE / 2 + 1_234_567;
            let to = from + MAX_FINE;
            let (start, end) = (AxisTime(from), AxisTime(to));
            let got = a.fine(run, video, start, end, &|| false).unwrap();
            let point = store.curve_checkpoint(run, video, start).unwrap();
            resumed += usize::from(point.is_some());
            let want = from_start(&a, video, from, to);
            assert_eq!(got.pictures, want.pictures, "{name} {half}");
            for (g, w) in got.curves.iter().zip(&want.curves) {
                assert_eq!(g.0, w.0, "{name} {half}");
                let at = g.1.iter().zip(&w.1).position(|(a, b)| a != b);
                assert_eq!(
                    (at, g.1.len()),
                    (None, w.1.len()),
                    "{name} {half} {:?}",
                    g.0
                );
            }
            assert_eq!(got, want, "{name} {half}");
            assert!(got.pictures.iter().all(|p| (from..=to).contains(&p.t)));
            seen += got.pictures.len();
        }
        assert!(seen > 0 && resumed > 0, "{name} : {seen} {resumed}");
        media.close();
    }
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
