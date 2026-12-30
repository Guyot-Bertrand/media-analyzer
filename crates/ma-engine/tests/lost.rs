//! Images perdues ou dégradées au contrat (M8f-bis) : fenêtre des images, horodatage inconnu jamais inventé, raison
//! d'un échec de décodage, message du rapport qui mène à la case.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

mod common;

use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_ffmpeg, wait_index, wait_job, wait_state};
use ma_engine::api::{
    ApiError, CountDoubtName, DegradedBy, Event, ExportFormat, ExportedView, FrameItem,
    FrameOutcome, FrameRequest, JobResult, JobState, Locale, LostCountView, LostPicture,
    LostWhyName, MAX_PAGE, NavMode, NotDecodableReason, NotReadyReason, ParamValue, PictureKind,
    Reply, ReportFilter, ReportFrom, SessionId, SessionState, ViewExport,
};
use ma_testkit::corpus_file;
use ma_testkit::cut::{
    SourcePicture, coded_pictures, cut_before, drop_packets, picture_map, pmt_after, split_heads,
};
use ma_testkit::tstd_mux::VIDEO_PID;
use ma_trace::covers;

const VIDEO: u32 = VIDEO_PID as u32;

fn load(name: &str) -> (Vec<u8>, Vec<SourcePicture>) {
    let ts = split_heads(&std::fs::read(corpus_file(name)).unwrap(), VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    (ts, map)
}

/// Paquets à retirer pour perdre le début de tranche de `p`, son en-tête de PES restant.
fn slice_start(p: &SourcePicture) -> Vec<u64> {
    let slice = p.packets.iter().position(|&n| n == p.first_slice).unwrap();
    p.packets[1..=slice].to_vec()
}

/// Paquets des images `pictures` ; le compteur de continuité en montre la perte.
fn whole(pictures: &[SourcePicture]) -> Vec<u64> {
    let gone: Vec<u64> = pictures.iter().flat_map(|p| p.packets.clone()).collect();
    assert!(
        !gone.len().is_multiple_of(16),
        "perte invisible au compteur"
    );
    gone
}

/// `ts` commencé au milieu de l'image `p`, tables remises en tête.
fn cut_inside(ts: &[u8], p: &SourcePicture) -> Vec<u8> {
    cut_before(ts, p.packets[p.packets.len() / 2])
}

fn open(t: &TestEngine, ts: &[u8]) -> SessionId {
    let path = t.files.path().join("t.ts");
    std::fs::write(&path, ts).unwrap();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(t, &t.rx);
    s
}

fn value<T>(
    t: &TestEngine,
    s: SessionId,
    r: Result<Reply<T>, ApiError>,
    take: fn(JobResult) -> Option<T>,
) -> Result<T, ApiError> {
    let job = match r? {
        Reply::Ready { value, .. } => return Ok(value),
        Reply::Deferred { job, .. } => job,
    };
    let deadline = Instant::now() + WAIT;
    loop {
        match t.job_result(s, job) {
            Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning,
            }) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
            r => return r.map(|a| take(a.value).expect("résultat d'une autre requête")),
        }
    }
}

fn window(t: &TestEngine, s: SessionId) -> Vec<FrameItem> {
    let r = t.frames_window(s, VIDEO, NavMode::All, 0, 512);
    value(t, s, r, JobResult::into_frames_window).unwrap().items
}

fn export(
    t: &TestEngine,
    s: SessionId,
    view: ExportedView,
    format: ExportFormat,
) -> Result<String, ApiError> {
    let path = t.files.path().join("export.out");
    let _ = std::fs::remove_file(&path);
    let req = ViewExport {
        path: path.to_str().unwrap().to_owned(),
        format,
        lang: Some(Locale::En),
        view,
    };
    let end = wait_job(&t.rx, t.export_view(s, req)?.value.job, WAIT);
    match end.state {
        JobState::Done => Ok(std::fs::read_to_string(path).unwrap()),
        JobState::Failed => Err(end.error.unwrap()),
        other => panic!("{other:?}"),
    }
}

/// Issue de l'image `pres_idx`, rendue par le vrai décodeur.
fn decoded(t: &TestEngine, s: SessionId, pres_idx: u32) -> Result<(), ApiError> {
    let req = FrameRequest {
        video: VIDEO,
        pres_idx,
        region: None,
        out_width: 128,
        out_height: 72,
    };
    let ticket = t.request_frame(s, req).unwrap().value;
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match t.rx.recv_timeout(left).expect("issue de l'image") {
            Event::Frame {
                ticket: got,
                outcome,
                ..
            } if got == ticket => {
                return match outcome {
                    FrameOutcome::Ready { .. } => Ok(()),
                    FrameOutcome::Failed { error } => Err(error),
                };
            }
            _ => {}
        }
    }
}

fn lost(why: LostWhyName, packets_min: Option<u8>) -> LostPicture {
    LostPicture {
        why,
        count: LostCountView::One,
        packets_min,
    }
}

/// Chaque sorte d'image perdue a son entrée, avec ce qu'on en sait ; un flux sain n'a rien de plus qu'avant.
#[covers("LOST.UI.01")]
#[test]
fn window_shows_lost_pictures() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let gone = [slice_start(&map[50]), whole(&map[85..87])].concat();
    let s = open(&t, &drop_packets(&ts, &gone));
    let all = window(&t, s);
    assert_eq!(all.len(), map.len());

    let read = &all[50];
    let packets = slice_start(&map[50]).len() as u8;
    assert_eq!(
        read.lost,
        Some(lost(LostWhyName::SliceStart, Some(packets)))
    );
    assert_eq!(
        (read.pts, read.pts_estimated, read.pts_unknown),
        (Some(map[50].pts), false, false)
    );
    assert!(read.size > 0 && read.damaged && !read.decodable);
    assert_eq!(read.picture, PictureKind::Unknown);

    for k in [85, 86] {
        let it = &all[k];
        let LostPicture { why, count, .. } = it.lost.expect("perdue");
        assert_eq!(
            (why, count),
            (LostWhyName::Nothing, LostCountView::One),
            "{k}"
        );
        assert_eq!(
            (it.pts, it.pts_estimated, it.pts_unknown),
            (Some(map[k].pts), true, false),
            "{k}"
        );
        assert_eq!(
            (it.dts, it.dts_estimated, it.size),
            (None, Some(map[k].dts), 0),
            "{k}"
        );
    }
    let ordinary = |i: &FrameItem| i.lost.is_none() && !i.pts_unknown && i.dts_estimated.is_none();
    let others = all.iter().filter(|i| ![50, 85, 86].contains(&i.pres_idx));
    assert!(others.clone().all(ordinary));
    assert_eq!(others.count(), map.len() - 3);

    let s = open(&t, &cut_inside(&ts, &map[5]));
    let all = window(&t, s);
    assert_eq!(all[0].lost, Some(lost(LostWhyName::CaptureStart, None)));
    assert!(all[0].size > 0);
    assert!(all[1..].iter().all(ordinary));

    let s = open(&t, &ts);
    let json = serde_json::to_string(&window(&t, s)).unwrap();
    for name in [
        "lost",
        "unknown",
        "dts_estimated",
        "degraded_by",
        "absent_segment",
    ] {
        assert!(!json.contains(name), "{name}");
    }
}

/// Le nombre d'images perdues, quand il n'est qu'approché ou inconnu.
#[covers("LOST.UI.01")]
#[test]
fn window_says_how_many_are_lost() {
    let t = engine_with_ffmpeg();
    for (ts, at, count) in [long_loss(), several_losses()] {
        let s = open(&t, &ts);
        let all = window(&t, s);
        let it = all.iter().find(|i| i.lost.is_some()).expect("perdue");
        assert_eq!((it.decode_idx, it.lost.unwrap().count), (at, count));
        assert!(it.pts_unknown && it.pts.is_none());
    }
}

/// 11 s perdues à 25 images par seconde ; rang de l'entrée et nombre attendus.
fn long_loss() -> (Vec<u8>, u32, LostCountView) {
    let ts = coded_pictures((0..400).map(|_| (false, 3600)));
    let map = picture_map(&ts, VIDEO_PID);
    let n = (275..340).find(|n| {
        let packets: usize = map[30..30 + n].iter().map(|p| p.packets.len()).sum();
        !packets.is_multiple_of(16)
    });
    let n = n.unwrap();
    let count = LostCountView::About { pictures: n as u32 };
    (drop_packets(&ts, &whole(&map[30..30 + n])), 30, count)
}

/// Une perte au milieu d'une image datée, puis un PES de deux images perdu.
fn several_losses() -> (Vec<u8>, u32, LostCountView) {
    let ts = std::fs::read(corpus_file("h264_720p_pes_grouped")).unwrap();
    let map = picture_map(&ts, VIDEO_PID);
    let opens = |k: usize| ts[map[k].packets[0] as usize * 188 + 1] & 0x40 != 0;
    let pid =
        |n: u64| u16::from_be_bytes([ts[n as usize * 188 + 1] & 0x1F, ts[n as usize * 188 + 2]]);
    let pes = |k: usize| -> Vec<u64> {
        let own = map[k].packets[0]..map[k + 2].packets[0];
        own.filter(|&n| pid(n) == VIDEO_PID).collect()
    };
    let k = (30..map.len() - 6)
        .find(|&k| opens(k) && opens(k + 2) && opens(k + 4) && !pes(k + 2).len().is_multiple_of(16))
        .unwrap();
    let mut gone = vec![map[k].packets[map[k].packets.len() / 2]];
    gone.extend(pes(k + 2));
    let why = CountDoubtName::SeveralLosses;
    (
        drop_packets(&ts, &gone),
        k as u32 + 1,
        LostCountView::Unknown { why },
    )
}

/// PTS inconnu : ni la clé interne ni une valeur inventée ne sortent, dans aucune vue.
#[covers("LOST.UI.01")]
#[test]
fn unknown_pts_is_null_everywhere() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let s = open(&t, &cut_inside(&ts, &map[5]));
    let media = t.test_media(s).unwrap();
    let key = media.source(VIDEO).unwrap().entry(0).unwrap().pts;
    let info = media.frame_info(VIDEO, 0).unwrap().unwrap();
    assert_eq!((info.pts, info.dts), (None, None));

    let head = window(&t, s).remove(0);
    assert_eq!((head.pts, head.dts), (None, None));
    assert!(head.pts_unknown);

    let data = value(&t, s, t.frame_data(s, VIDEO, 0), JobResult::into_frame_data).unwrap();
    assert_eq!((data.entry.time, data.entry.pts_unknown), (0, true));
    assert_eq!(data.pic.picture, PictureKind::Unknown);
    let next = value(&t, s, t.frame_data(s, VIDEO, 1), JobResult::into_frame_data).unwrap();
    assert!(next.entry.time != 0 && !next.entry.pts_unknown);

    let around = value(&t, s, t.alignment(s, VIDEO, 0), JobResult::into_alignment).unwrap();
    assert_eq!(
        (around.time, around.duration, around.pts_unknown),
        (0, 0, true)
    );
    let next = value(&t, s, t.alignment(s, VIDEO, 1), JobResult::into_alignment).unwrap();
    assert!(next.duration == 3600 && !next.pts_unknown);

    let view = ExportedView::FrameData {
        video: VIDEO,
        decode_idx: 0,
    };
    let csv = export(&t, s, view.clone(), ExportFormat::Csv).unwrap();
    assert!(csv.lines().any(|l| l == "picture,entry.time,"), "{csv}");
    let text = export(&t, s, view, ExportFormat::Text).unwrap();
    let timing = ExportedView::Timing {
        video: VIDEO,
        audio: None,
        from: None,
        to: None,
    };
    let timing = export(&t, s, timing, ExportFormat::Csv).unwrap();
    let row: Vec<&str> = timing.lines().nth(1).unwrap().split(',').collect();
    assert_eq!(
        row[..8],
        ["0", "UNKNOWN", "", "", "", "", "", ""],
        "{row:?}"
    );
    for (what, out) in [("CSV", &csv), ("texte", &text)] {
        assert!(
            !out.contains(&key.to_string()),
            "{what} : {key} dans\n{out}"
        );
    }
}

/// Après une image perdue, celles qui en dépendent la nomment, jusqu'au point d'accès suivant.
#[covers("LOST.UI.02")]
#[test]
fn degraded_names_the_cause() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_closed");
    let access = (60..map.len()).find(|&k| map[k].kind == 'I').unwrap();
    let end = (access + 1..map.len())
        .find(|&k| map[k].kind == 'I')
        .unwrap();
    for start_lost in [true, false] {
        let gone = if start_lost {
            slice_start(&map[access])
        } else {
            vec![map[access].packets[map[access].packets.len() - 2]]
        };
        let s = open(&t, &drop_packets(&ts, &gone));
        let cause = DegradedBy {
            pres_idx: map[access].pres,
            decode_idx: access as u32,
            lost: start_lost,
        };
        for i in window(&t, s) {
            let inside = (access + 1..end).contains(&(i.decode_idx as usize));
            assert_eq!(i.degraded_by, inside.then_some(cause), "{i:?}");
        }
    }
}

/// I perdue, vrai décodeur : une image qu'il ne rend pas nomme l'image manquante, jamais « échec du décodeur ».
#[covers("LOST.UI.02")]
#[test]
fn missing_reference_names_the_picture() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let s = open(&t, &drop_packets(&ts, &slice_start(&map[50])));
    let missing = ApiError::NotDecodable {
        reason: NotDecodableReason::MissingReference,
        missing: Some(50),
    };
    let mut refused = 0;
    for pres in 51..75 {
        if let Err(e) = decoded(&t, s, pres) {
            assert_eq!(e, missing, "image {pres}");
            refused += 1;
        }
    }
    assert!(refused > 0, "aucune image refusée");
    let said = missing.message();
    assert_eq!(said.id, "api-not-decodable-missing-reference");
    assert_eq!(said.params, [("missing".to_owned(), ParamValue::UInt(50))]);
    assert_eq!(
        decoded(&t, s, 50),
        Err(ApiError::NotDecodable {
            reason: NotDecodableReason::StartLost,
            missing: None
        })
    );
    for pres in [49, 75] {
        assert_eq!(decoded(&t, s, pres), Ok(()), "image {pres}");
    }
}

/// Segment absent, puis reprise au milieu d'un GOP ou sur un point d'accès à images de tête : les images qui en
/// dépendent sont dites dégradées, et celles que le décodeur ne rend pas disent pourquoi.
#[covers("LOST.UI.02", "SEG.MISSING.01")]
#[test]
fn an_absent_segment_is_named() {
    let mut refused = 0;
    for (name, inside) in [
        ("h264_720p_nob", true),
        ("hevc_720p_open_gop", false),
        ("hevc_720p_open_gop", true),
    ] {
        let t = engine_with_ffmpeg();
        let (ts, map) = load(name);
        let access: Vec<usize> = (1..map.len()).filter(|&i| map[i].kind == 'I').collect();
        let (from, to) = (access[0], access[1] + if inside { 7 } else { 0 });
        let next = if inside { access[2] } else { to };
        let at = |k: usize| map[k].packets[0] as usize * 188;
        let dir = t.files.path();
        std::fs::write(dir.join("0.ts"), &ts[..at(from)]).unwrap();
        std::fs::write(dir.join("2.ts"), &ts[at(to)..]).unwrap();
        let list = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:10\n#EXT-X-PLAYLIST-TYPE:VOD\n\
                    #EXTINF:1,\n0.ts\n#EXTINF:1,\n1.ts\n#EXTINF:8,\n2.ts\n#EXT-X-ENDLIST\n";
        std::fs::write(dir.join("v.m3u8"), list).unwrap();
        let main = dir.join("main.m3u8");
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5000000\nv.m3u8\n";
        std::fs::write(&main, master).unwrap();
        let s = t.open(&main, None);
        assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
        let s = t.analyze_variant(s, Some(0)).unwrap();
        while wait_state(&t.rx, SessionState::Ready, WAIT) != Some(s) {}
        wait_index(&t, &t.rx);

        let what = format!("{name}, reprise en {to}");
        let all = window(&t, s);
        assert_eq!(all.len(), map.len() - (to - from), "{what}");
        let mut marked = 0;
        for item in &all {
            let rank = item.decode_idx as usize;
            let k = if rank < from { rank } else { rank + to - from };
            let needs = k >= to && k != next && (k < next || map[k].pres < map[next].pres);
            assert_eq!(item.absent_segment, needs, "{what}, image {k}");
            assert_eq!(
                (item.degraded_by, item.lost),
                (None, None),
                "{what}, image {k}"
            );
            marked += u32::from(needs);
            if (from.saturating_sub(2)..from + 20).contains(&rank) {
                match decoded(&t, s, item.pres_idx) {
                    Ok(()) => {}
                    Err(e) => {
                        let reason = NotDecodableReason::AbsentSegment;
                        let absent = ApiError::NotDecodable {
                            reason,
                            missing: None,
                        };
                        assert!(needs, "{what}, image {k} : {e:?}");
                        assert_eq!(e, absent, "{what}, image {k}");
                        refused += 1;
                    }
                }
            }
        }
        assert!(marked > 0, "{what}");
    }
    assert!(refused > 0, "aucune image refusée");
}

/// Deux pertes dans un GOP : la seconde image, elle-même abîmée et refusée par le décodeur, n'accuse pas la première.
#[covers("LOST.UI.02")]
#[test]
fn a_damaged_picture_does_not_blame_another() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let own = map[51].packets[map[51].packets.len() - 2];
    let gone = [slice_start(&map[50]), vec![own]].concat();
    let s = open(&t, &drop_packets(&ts, &gone));
    let it = window(&t, s).remove(51);
    assert!(it.damaged && it.lost.is_none(), "{it:?}");
    assert_eq!(it.degraded_by.map(|d| d.pres_idx), Some(50));
    match decoded(&t, s, 51) {
        Err(ApiError::Decode { message }) => assert_eq!(message.id, "decode-failed"),
        other => panic!("{other:?}"),
    }
}

/// Une image dont rien n'est reçu n'a ni syntaxe ni données : c'est dit, sans erreur interne.
#[covers("LOST.UI.01")]
#[test]
fn syntax_of_an_empty_entry() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let s = open(&t, &drop_packets(&ts, &whole(&map[60..61])));
    let refused = ApiError::NotDecodable {
        reason: NotDecodableReason::StartLost,
        missing: None,
    };
    let (video, decode_idx) = (VIDEO, 60);
    let tree = value(
        &t,
        s,
        t.syntax_frame(s, VIDEO, 60),
        JobResult::into_syntax_frame,
    );
    assert_eq!(tree.unwrap_err(), refused);
    let data = value(
        &t,
        s,
        t.frame_data(s, VIDEO, 60),
        JobResult::into_frame_data,
    );
    assert_eq!(data.unwrap_err(), refused);
    for view in [
        ExportedView::SyntaxTree { video, decode_idx },
        ExportedView::FrameData { video, decode_idx },
    ] {
        assert_eq!(export(&t, s, view, ExportFormat::Csv).unwrap_err(), refused);
    }
    // Les suivantes se lisent.
    for k in [61, 80] {
        value(
            &t,
            s,
            t.syntax_frame(s, VIDEO, k),
            JobResult::into_syntax_frame,
        )
        .unwrap();
        value(&t, s, t.frame_data(s, VIDEO, k), JobResult::into_frame_data).unwrap();
    }
}

/// Chaque message d'image perdue mène à sa case ; celui des images d'avant la PMT, qui n'en ont pas, à aucune.
#[covers("LOST.UI.01", "LOST.MSG.01")]
#[test]
fn report_message_leads_to_the_picture() {
    let t = engine_with_ffmpeg();
    let (ts, map) = load("h264_720p_nob");
    let (about, about_at, _) = long_loss();
    let (several, several_at, _) = several_losses();
    let late = pmt_after(&ts, map[7].packets[0]);
    for (id, ts, at) in [
        (
            "ts-picture-start-lost",
            drop_packets(&ts, &slice_start(&map[50])),
            Some(50),
        ),
        (
            "ts-picture-missing",
            drop_packets(&ts, &whole(&map[85..87])),
            Some(85),
        ),
        ("ts-picture-missing-about", about, Some(about_at)),
        ("ts-picture-missing-unknown", several, Some(several_at)),
        (
            "ts-capture-starts-mid-picture",
            cut_inside(&ts, &map[5]),
            Some(0),
        ),
        ("ts-pictures-before-pmt", late, None),
    ] {
        let s = open(&t, &ts);
        let r = t.report_page(s, ReportFilter::default(), ReportFrom::Start, MAX_PAGE);
        let rows = value(&t, s, r, JobResult::into_report_page).unwrap().rows;
        let row = rows
            .iter()
            .find(|r| r.description.id == id)
            .unwrap_or_else(|| panic!("{id} absent"));
        let target = value(
            &t,
            s,
            t.report_target(s, row.seq),
            JobResult::into_report_target,
        )
        .unwrap();
        assert_eq!(
            target.map(|f| (f.video, f.decode_idx)),
            at.map(|d| (VIDEO, d)),
            "{id}"
        );
        if let Some(f) = target {
            let all = window(&t, s);
            let shown = all.iter().find(|i| Some(i.pres_idx) == f.pres_idx).unwrap();
            assert!(shown.lost.is_some(), "{id} : {shown:?}");
        }
    }
}
