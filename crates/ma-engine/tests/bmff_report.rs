//! Famille de rapport MP4 (MP4.CHECK.01) de bout en bout : un défaut injecté dans un MP4 ouvert
//! par le moteur apparaît dans la famille `Mp4`, sous-famille juste, avec la boîte en cause et
//! son offset (`ReportRow::box_pos`) ; un défaut d'échantillon vidéo mène à son image.

mod common;

use std::time::{Duration, Instant};

use common::{TestEngine, WAIT, engine_with_ffmpeg, wait_index, wait_state};
use ma_core::Codec;
use ma_engine::api::{
    ApiError, FamilyName, JobResult, NotReadyReason, Reply, ReportFilter, ReportFrom, ReportPage,
    SessionId, SessionState, Severity,
};
use ma_testkit::bmff::{
    Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples, find_boxes, patch_u32,
};
use ma_testkit::corpus_file;

fn page(t: &TestEngine, s: SessionId, f: &ReportFilter) -> ReportPage {
    match t
        .report_page(s, f.clone(), ReportFrom::Start, 100)
        .expect("requête")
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
                    Ok(a) => return JobResult::into_report_page(a.value).expect("page"),
                    Err(e) => panic!("résultat différé : {e:?}"),
                }
            }
        }
    }
}

/// MP4 vidéo seule (`es_h264`), `moov` en fin ; la taille du dernier échantillon (`stsz`) est
/// agrandie : il déborde de son `mdat` sur le `moov`. Rend les octets, l'offset du `stsz` et le
/// nombre d'images.
fn stsz_defect() -> (Vec<u8>, u64, u32) {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let n = samples.len();
    let mut bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovLast,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let path = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsz"];
    let (stsz, _) = find_boxes(&bytes, &path)[0];
    let last = stsz + 8 + 12 + 4 * (n - 1);
    let size = u32::from_be_bytes(bytes[last..last + 4].try_into().unwrap());
    patch_u32(&mut bytes, last, size + 64);
    (bytes, stsz as u64, u32::try_from(n).unwrap())
}

#[ma_trace::covers("MP4.CHECK.01")]
#[test]
fn mp4_defect_in_family_with_box() {
    let (bytes, stsz, frames) = stsz_defect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stsz.mp4");
    std::fs::write(&path, bytes).unwrap();
    let t = engine_with_ffmpeg();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let mp4 = ReportFilter {
        families: vec![FamilyName::Mp4],
        ..ReportFilter::default()
    };
    let rows = page(&t, s, &mp4).rows;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let r = &rows[0];
    assert_eq!(r.description.id, "mp4-sample-outside-mdat");
    assert_eq!(r.family, FamilyName::Mp4);
    assert_eq!(r.severity, Severity::Error);
    assert_eq!(r.sub_family, "Samples");
    assert_eq!(r.segment, None);
    assert_eq!(r.offset, Some(stsz));
    let pos = r.box_pos.as_ref().expect("box_pos");
    assert_eq!(pos.path, "moov/trak/mdia/minf/stbl/stsz");
    assert_eq!(pos.offset, stsz);
    let frame = r.frame.expect("image de l'échantillon");
    assert_eq!((frame.video, frame.decode_idx), (1, frames - 1));
    // Aucune autre famille ne parle du MP4 : pas de message `File` « mp4 ».
    let all = page(&t, s, &ReportFilter::default()).rows;
    assert!(
        all.iter()
            .all(|r| r.family != FamilyName::File || !r.description.id.starts_with("mp4-")),
        "{all:#?}"
    );
}

/// MP4 de `stsz_defect` sans défaut de table, dont `stss` cite la 1re image P : rend les
/// octets et le rang de cette image.
fn stss_cites_p() -> (Vec<u8>, u32) {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut framer = ma_es::framer(Codec::H264);
    let mut aus = Vec::new();
    framer.push(&es, &mut aus);
    framer.finish(&mut aus);
    let k = aus
        .iter()
        .position(|a| a.meta.picture == ma_core::PictureType::P)
        .expect("une image P");
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    samples[k].sync = true;
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    (bytes, u32::try_from(k).unwrap())
}

#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn declared_row_in_report() {
    let (bytes, k) = stss_cites_p();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stss.mp4");
    std::fs::write(&path, bytes).unwrap();
    let t = engine_with_ffmpeg();
    let s = t.open(&path, None);
    assert_eq!(wait_state(&t.rx, SessionState::Ready, WAIT), Some(s));
    wait_index(&t, &t.rx);
    let mp4 = ReportFilter {
        families: vec![FamilyName::Mp4],
        ..ReportFilter::default()
    };
    let rows = page(&t, s, &mp4).rows;
    let declared: Vec<_> = rows.iter().filter(|r| r.sub_family == "Declared").collect();
    assert_eq!(declared.len(), 1, "{rows:#?}");
    let r = declared[0];
    assert_eq!(r.family, FamilyName::Mp4);
    assert_eq!(r.description.id, "mp4-decl-sync-not-rap");
    let pos = r.box_pos.as_ref().expect("box_pos");
    assert_eq!(pos.path, "moov/trak/mdia/minf/stbl/stss");
    assert_eq!(r.frame.map(|f| f.decode_idx), Some(k));
}
