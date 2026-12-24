//! MP4 déclaré contre mesuré (M8c, Tâche 6 ; MP4.DECL.04) : durées de `mvhd`, `tkhd`, `mdhd` et
//! `mehd` contre la somme des durées des échantillons, liste d'édition vidéo contre les instants
//! de composition des échantillons. Chaque cas modifie une source propre (`mp4_h264_aac`,
//! `fmp4_decl`) et vérifie qu'elle lève exactement son message.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ma_core::Param;
use ma_open::{
    BmffReader, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::top_level;
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply, box_range};
use ma_testkit::corpus_file;

#[path = "common/gated.rs"]
mod gated;
use gated::{Gated, open_gated};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(120);

const DURATION: &str = "mp4-decl-duration";
const ELST: &str = "mp4-decl-elst-not-on-sample";

const VIDEO_MDHD: &str = "moov/trak/mdia/mdhd";
const AUDIO_MDHD: &str = "moov/trak[1]/mdia/mdhd";
const VIDEO_STTS: &str = "moov/trak/mdia/minf/stbl/stts";
const AUDIO_STTS: &str = "moov/trak[1]/mdia/minf/stbl/stts";

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &Arc::new(Workspace::temporary().unwrap()),
        StoreOptions::default(),
    )
    .unwrap()
}

/// Fin de l'indexation (au plus `WAIT`).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Messages de sous-famille `Declared`.
fn declared(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
        .into_iter()
        .filter(|x| x.sub_family == "Declared")
        .collect()
}

/// Messages `Declared` de `bytes` (fichier écrit dans un dossier temporaire, indexé).
fn declared_of(bytes: &[u8]) -> Vec<StoredMessage> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.mp4");
    std::fs::write(&path, bytes).unwrap();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    declared(&*m)
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> &'a Param {
    m.params
        .iter()
        .find(|(k, _)| k == name)
        .map_or_else(|| panic!("paramètre {name} absent : {m:#?}"), |(_, v)| v)
}

fn text(m: &StoredMessage, name: &str) -> String {
    match param(m, name) {
        Param::Text(t) => t.clone(),
        p => panic!("{name} : {p:?}"),
    }
}

fn uint(m: &StoredMessage, name: &str) -> u64 {
    match param(m, name) {
        Param::UInt(v) => *v,
        p => panic!("{name} : {p:?}"),
    }
}

fn int(m: &StoredMessage, name: &str) -> i64 {
    match param(m, name) {
        Param::Int(v) => *v,
        Param::UInt(v) => i64::try_from(*v).unwrap(),
        p => panic!("{name} : {p:?}"),
    }
}

/// Le seul message de `d`, d'identifiant `id`, de champ `field` et de piste `track`.
fn only<'a>(d: &'a [StoredMessage], id: &str, field: &str, track: u64) -> &'a StoredMessage {
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, id, "{x:#?}");
    assert_eq!(text(x, "field"), field, "{x:#?}");
    assert_eq!(uint(x, "track"), track, "{x:#?}");
    x
}

fn sel(s: &str) -> BoxSel {
    BoxSel::parse(s).unwrap()
}

fn set(at: &str, field: &str, value: i64) -> BoxEdit {
    BoxEdit::Set {
        at: sel(at),
        field: field.to_owned(),
        value,
    }
}

/// Corps de la boîte `at` de `bytes` (en-tête de 8 octets).
fn body<'a>(bytes: &'a [u8], at: &str) -> &'a [u8] {
    let (o, size) = box_range(bytes, &sel(at)).unwrap();
    &bytes[o + 8..o + size]
}

fn be32(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_be_bytes(b[at..at + 4].try_into().unwrap()))
}

/// `mdhd` (version 0) : timescale, durée.
fn mdhd(bytes: &[u8], at: &str) -> (u64, u64) {
    let b = body(bytes, at);
    assert_eq!(b[0], 0, "mdhd de version 0");
    (be32(b, 12), be32(b, 16))
}

/// Durée d'échantillon la plus fréquente d'un `stts` (l'« image » de la piste).
fn frame_of(bytes: &[u8], at: &str) -> u64 {
    let b = body(bytes, at);
    let n = be32(b, 4) as usize;
    (0..n)
        .map(|k| (be32(b, 8 + 8 * k), be32(b, 12 + 8 * k)))
        .max_by_key(|&(count, _)| count)
        .unwrap()
        .1
}

fn h264_aac() -> Vec<u8> {
    std::fs::read(corpus_file("mp4_h264_aac")).unwrap()
}

fn fmp4_decl() -> Vec<u8> {
    std::fs::read(corpus_file("fmp4_decl")).unwrap()
}

/// `mp4_h264_aac` dont le `mdhd` vidéo est augmenté de `extra` ticks.
fn video_mdhd_plus(extra: u64) -> (Vec<u8>, u64, u64) {
    let src = h264_aac();
    let (_, d) = mdhd(&src, VIDEO_MDHD);
    let bytes = apply(&src, &[set(VIDEO_MDHD, "duration", (d + extra) as i64)]).unwrap();
    (bytes, d + extra, d)
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mdhd_beyond_one_frame() {
    let f = frame_of(&h264_aac(), VIDEO_STTS);
    let (bytes, declared, measured) = video_mdhd_plus(2 * f);
    let d = declared_of(&bytes);
    let x = only(&d, DURATION, "mdhd", 1);
    let (ts, _) = mdhd(&bytes, VIDEO_MDHD);
    assert_eq!(uint(x, "declared_ticks"), declared);
    assert_eq!(uint(x, "measured_ticks"), measured);
    assert_eq!(uint(x, "timescale"), ts);
    assert_eq!(uint(x, "declared"), (declared * 1000 + ts / 2) / ts);
    assert_eq!(uint(x, "measured"), (measured * 1000 + ts / 2) / ts);
    assert_eq!(text(x, "box"), VIDEO_MDHD);
    assert_eq!(x.severity, ma_core::Severity::Warning);
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mdhd_exactly_one_frame_ok() {
    let f = frame_of(&h264_aac(), VIDEO_STTS);
    let (bytes, _, _) = video_mdhd_plus(f);
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mdhd_below_one_frame_ok() {
    let f = frame_of(&h264_aac(), VIDEO_STTS);
    let (bytes, _, _) = video_mdhd_plus(f - 1);
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

/// Durée « inconnue » (tous les bits à 1) : pas jugée.
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mdhd_unknown_duration_not_judged() {
    let bytes = apply(
        &h264_aac(),
        &[set(VIDEO_MDHD, "duration", i64::from(u32::MAX))],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn audio_mdhd_beyond_one_aac_frame() {
    let src = h264_aac();
    let (ts, dur) = mdhd(&src, AUDIO_MDHD);
    assert_eq!(ts, 48_000);
    assert_eq!(frame_of(&src, AUDIO_STTS), 1024, "trame AAC");
    let bytes = apply(&src, &[set(AUDIO_MDHD, "duration", (dur + 1025) as i64)]).unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, DURATION, "mdhd", 2);
    assert_eq!(uint(x, "declared_ticks"), dur + 1025);
    assert_eq!(uint(x, "measured_ticks"), dur);
    assert_eq!(text(x, "box"), AUDIO_MDHD);
    let bytes = apply(&src, &[set(AUDIO_MDHD, "duration", (dur + 1024) as i64)]).unwrap();
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn tkhd_duration_mismatch() {
    let src = h264_aac();
    let tkhd = body(&src, "moov/trak/tkhd");
    assert_eq!(tkhd[0], 0, "tkhd de version 0");
    let dur = be32(tkhd, 20);
    let bytes = apply(
        &src,
        &[set("moov/trak/tkhd", "duration", (dur + 1000) as i64)],
    )
    .unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, DURATION, "tkhd", 1);
    assert_eq!(uint(x, "declared_ticks"), dur + 1000);
    assert_eq!(uint(x, "measured_ticks"), dur);
    assert_eq!(uint(x, "timescale"), 1000);
    assert_eq!(uint(x, "declared"), dur + 1000);
    assert_eq!(uint(x, "measured"), dur);
    assert_eq!(text(x, "box"), "moov/trak/tkhd");
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mvhd_duration_mismatch() {
    let src = h264_aac();
    let mvhd = body(&src, "moov/mvhd");
    assert_eq!(mvhd[0], 0, "mvhd de version 0");
    let (ts, dur) = (be32(mvhd, 12), be32(mvhd, 16));
    let bytes = apply(&src, &[set("moov/mvhd", "duration", (dur + ts) as i64)]).unwrap();
    let d = declared_of(&bytes);
    // Les deux pistes durent autant : la 1re donne la mesure.
    let x = only(&d, DURATION, "mvhd", 1);
    assert_eq!(uint(x, "declared_ticks"), dur + ts);
    assert_eq!(uint(x, "measured_ticks"), dur);
    assert_eq!(uint(x, "timescale"), ts);
    assert_eq!(text(x, "box"), "moov/mvhd");
}

/// Durée des fragments de `fmp4_decl`, au timescale du film (1 000) : la plus longue piste est
/// l'audio (195 840 / 48 000 s, `trun` du fichier).
const FMP4_DECL_MS: u64 = 4080;

/// `fmp4_decl` (sans `mehd`) avec un `mehd` de `duration`.
fn fmp4_with_mehd(duration: u64) -> Vec<u8> {
    let src = fmp4_decl();
    assert!(
        box_range(&src, &sel("moov/mvex/mehd")).is_err(),
        "fmp4_decl a déjà un mehd"
    );
    let mut mehd = Vec::new();
    mehd.extend(16u32.to_be_bytes());
    mehd.extend(b"mehd");
    mehd.extend([0u8; 4]);
    mehd.extend(u32::try_from(duration).unwrap().to_be_bytes());
    apply(
        &src,
        &[BoxEdit::Insert {
            parent: Some(sel("moov/mvex")),
            after: None,
            bytes: mehd,
        }],
    )
    .unwrap()
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn mehd_vs_fragments() {
    let d = declared_of(&fmp4_with_mehd(FMP4_DECL_MS + 5000));
    let x = only(&d, DURATION, "mehd", 2);
    assert_eq!(uint(x, "declared_ticks"), FMP4_DECL_MS + 5000);
    assert_eq!(uint(x, "measured_ticks"), FMP4_DECL_MS);
    assert_eq!(uint(x, "timescale"), 1000);
    assert_eq!(text(x, "box"), "moov/mvex/mehd");
    let d = declared_of(&fmp4_with_mehd(FMP4_DECL_MS));
    assert!(d.is_empty(), "{d:#?}");
}

/// `mvhd`, `mdhd`, `tkhd` d'un `moov` fragmenté : pas jugés (ils ne décrivent que ses tables).
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn fragmented_moov_durations_not_checked() {
    let bytes = apply(
        &fmp4_decl(),
        &[
            set("moov/mvhd", "duration", 12_345),
            set("moov/trak/tkhd", "duration", 12_345),
            set(VIDEO_MDHD, "duration", 12_345),
        ],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn elst_not_on_sample() {
    let src = h264_aac();
    let elst = body(&src, "moov/trak/edts/elst");
    assert_eq!(elst[0], 0, "elst de version 0");
    let media_time = be32(elst, 12);
    let bytes = apply(
        &src,
        &[BoxEdit::Entry {
            at: sel("moov/trak/edts/elst"),
            entry: 0,
            column: "media_time".to_owned(),
            value: media_time as i64 + 1,
        }],
    )
    .unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, ELST, "media_time", 1);
    assert_eq!(uint(x, "entry"), 0);
    assert_eq!(int(x, "declared"), media_time as i64 + 1);
    // L'échantillon le plus proche : celui sur lequel l'entrée tombait.
    assert_eq!(int(x, "measured"), media_time as i64);
    assert_eq!(text(x, "box"), "moov/trak/edts/elst");
}

/// Point d'attention 3 : liste d'édition audio de pré-roulement AAC (2 112, pas sur une trame de
/// 1 024) : jamais signalée.
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn aac_priming_edit_not_flagged() {
    let bytes = apply(
        &h264_aac(),
        &[BoxEdit::Entry {
            at: sel("moov/trak[1]/edts/elst"),
            entry: 0,
            column: "media_time".to_owned(),
            value: 2112,
        }],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

/// Point d'attention 2 : `mehd` faux, indexation annulée après la 1re image publiée, barrière
/// d'abord à la fin du 2e `moof`+`mdat` (avancée d'un fragment à la fois, sur état, si rien
/// n'est encore publié ; jamais jusqu'au dernier) : aucune durée jugée sur une partie.
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn cancelled_fmp4_index_no_duration_findings() {
    let bytes = fmp4_with_mehd(FMP4_DECL_MS + 5000);
    let ends: Vec<u64> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"mdat")
        .map(|b| (b.0 + b.2) as u64)
        .collect();
    assert!(ends.len() >= 3, "{} fragments", ends.len());
    let src = Arc::new(Gated {
        gate: AtomicU64::new(ends[1]),
        data: bytes,
    });
    let m = open_gated(&src, &BmffReader::default());
    let mut k = 1;
    while m.index().published(1) == 0 {
        let t0 = Instant::now();
        while (m.fragments().len() as usize) <= k && m.index().published(1) == 0 {
            assert!(t0.elapsed() < WAIT, "fragment {k} jamais lu");
            std::thread::sleep(Duration::from_millis(2));
        }
        if m.index().published(1) > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
        if m.index().published(1) > 0 {
            break;
        }
        k += 1;
        assert!(
            k + 1 < ends.len(),
            "aucune image publiée avant le dernier fragment"
        );
        src.gate.store(ends[k], Ordering::SeqCst);
    }
    m.cancel_index();
    src.release();
    assert!(m.index().wait_pass_end(Duration::from_secs(10)));
    assert!(
        !m.progress().complete,
        "indexation complète malgré l'annulation"
    );
    let d = declared(&m);
    assert!(d.is_empty(), "{d:#?}");
}

/// Liste d'édition vidéo de plus de `MAX_EDITS` (64) entrées non vides : les 64 premières sont
/// comparées, `mp4-decl-limit` (`edits`) le dit une fois ; durée totale inchangée.
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn long_video_edit_list_limit_warned() {
    let src = h264_aac();
    let elst = body(&src, "moov/trak/edts/elst");
    let (duration, media_time) = (be32(elst, 8) as i64, be32(elst, 12) as i64);
    let mut rows = vec![vec![duration, media_time, 1]];
    rows.extend((0..69).map(|_| vec![0, media_time, 1]));
    let bytes = apply(
        &src,
        &[BoxEdit::Table {
            at: sel("moov/trak/edts/elst"),
            rows,
        }],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, "mp4-decl-limit");
    assert_eq!(text(x, "kind"), "edits");
    assert_eq!(uint(x, "limit"), 64);
    assert_eq!(uint(x, "track"), 1);
    assert_eq!(text(x, "box"), "moov/trak/edts/elst");
    assert_eq!(x.severity, ma_core::Severity::Warning);
}

/// Revue de la Tâche 6 (⚠️) : une vidéo au-delà du plafond des vidéos lues (`cap_videos`, 16)
/// garde ses tables (piste « autre », `mp4-video-tracks-limit`) : `mvhd` reste jugé contre
/// toutes les pistes.
#[ma_trace::covers("MP4.DECL.04")]
#[test]
fn capped_videos_still_judge_mvhd() {
    use ma_core::Codec;
    use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples};
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    // 17 vidéos, la 17e la plus longue (20 images contre 10) : c'est elle qui donne `mvhd`.
    let tracks: Vec<TrackSpec> = (1..=17u32)
        .map(|id| TrackSpec {
            track_id: id,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config: config.clone(),
                width: 1280,
                height: 720,
            }],
            samples: samples
                .iter()
                .take(if id == 17 { 20 } else { 10 })
                .cloned()
                .collect(),
            edits: Vec::new(),
            length_size: 4,
        })
        .collect();
    let bytes = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let mvhd = body(&bytes, "moov/mvhd");
    let dur = be32(mvhd, 16);
    assert_eq!(dur, 800, "20 images de 40 ms");
    let clean = declared_of(&bytes);
    assert!(clean.is_empty(), "{clean:#?}");
    let bytes = apply(&bytes, &[set("moov/mvhd", "duration", (dur + 1000) as i64)]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.mp4");
    std::fs::write(&path, &bytes).unwrap();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    m.store().flush().unwrap();
    let all = m
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap();
    assert_eq!(
        all.iter()
            .filter(|x| x.id == "mp4-video-tracks-limit")
            .count(),
        1
    );
    let d = declared(&*m);
    let x = only(&d, DURATION, "mvhd", 17);
    assert_eq!(uint(x, "declared_ticks"), dur + 1000);
    assert_eq!(uint(x, "measured_ticks"), dur);
}
