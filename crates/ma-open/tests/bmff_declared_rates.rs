//! MP4 déclaré contre mesuré (M8c, Tâche 7 ; MP4.DECL.05) : débits déclarés (`btrt`, `esds`)
//! contre les débits mesurés sur les échantillons (`ma_bmff::rates`), fréquence d'images du flux
//! (VUI) contre les durées d'échantillons (`stts` constant), tolérance réglable. Chaque cas
//! modifie une source propre (`mp4_decl`, `fmp4_decl`) et vérifie qu'elle lève exactement son
//! message.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_bmff::rates::{SlidingMax, avg_bitrate};
use ma_bmff::{FragmentReader, Limits, SampleBudget};
use ma_core::{Codec, Param, Severity};
use ma_open::{
    BmffReader, DeclaredOptions, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions,
    Registry,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples, top_level};
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply};
use ma_testkit::corpus_file;
use ma_testkit::hevc::{self, HevcClock};

#[path = "common/gated.rs"]
mod gated;
use gated::{Gated, advance_until, open_gated};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(120);

const BITRATE: &str = "mp4-decl-bitrate";
const FRAME_RATE: &str = "mp4-decl-frame-rate";

const VIDEO_BTRT: &str = "moov/trak/mdia/minf/stbl/stsd/avc1/btrt";
const AUDIO_ESDS: &str = "moov/trak[1]/mdia/minf/stbl/stsd/mp4a/esds";
const AUDIO_BTRT: &str = "moov/trak[1]/mdia/minf/stbl/stsd/mp4a/btrt";
const VIDEO_STTS: &str = "moov/trak/mdia/minf/stbl/stts";
const VIDEO_MDHD: &str = "moov/trak/mdia/mdhd";
const VIDEO_AVCC: &str = "moov/trak/mdia/minf/stbl/stsd/avc1/avcC";

fn open_file(path: &Path, tolerance: u8) -> Box<dyn MediaFile> {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        declared: DeclaredOptions {
            bitrate_tolerance_pct: tolerance,
            ..DeclaredOptions::default()
        },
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

/// Messages `Declared` de `bytes` (fichier écrit dans un dossier temporaire, indexé sous la
/// tolérance `tolerance`).
fn declared_tol(bytes: &[u8], tolerance: u8) -> Vec<StoredMessage> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.mp4");
    std::fs::write(&path, bytes).unwrap();
    let m = open_file(&path, tolerance);
    wait_end(&*m).unwrap();
    declared(&*m)
}

/// [`declared_tol`] sous la tolérance par défaut (10 %).
fn declared_of(bytes: &[u8]) -> Vec<StoredMessage> {
    declared_tol(bytes, DeclaredOptions::default().bitrate_tolerance_pct)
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

fn set(at: &str, field: &str, value: u64) -> BoxEdit {
    BoxEdit::Set {
        at: sel(at),
        field: field.to_owned(),
        value: value as i64,
    }
}

fn mp4_decl() -> Vec<u8> {
    std::fs::read(corpus_file("mp4_decl")).unwrap()
}

fn fmp4_decl() -> Vec<u8> {
    std::fs::read(corpus_file("fmp4_decl")).unwrap()
}

/// Débits mesurés d'une piste (bit/s) : max sur fenêtres glissantes d'une seconde, moyen.
#[derive(Debug, Clone, Copy)]
struct Measured {
    max: u64,
    avg: u64,
}

/// Débits mesurés de chaque piste de `b` (ordre du `moov`), par `ma_bmff` : échantillons des
/// tables (`ma_bmff::samples`), puis ceux des fragments.
fn measured(b: &[u8]) -> Vec<Measured> {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let len = b.len() as u64;
    let tree = ma_bmff::read_tree(&b, 0..len, &limits, &cancel).unwrap();
    let movie = ma_bmff::parse_movie(&b, &tree, &limits, &cancel).unwrap();
    let mut budget = SampleBudget::new(&limits);
    let mut acc: Vec<(u32, u32, SlidingMax, u128, u128)> = Vec::new();
    for t in &movie.tracks {
        let mut w = SlidingMax::new(t.timescale);
        let (mut bytes, mut ticks) = (0u128, 0u128);
        let list = ma_bmff::samples(&b, &tree, t, &limits, &mut budget, &cancel).unwrap();
        for s in &list.samples {
            w.push(s.dts, s.size);
            bytes += u128::from(s.size);
            ticks += u128::from(s.duration);
        }
        acc.push((t.track_id, t.timescale, w, bytes, ticks));
    }
    if movie.extends.is_some() {
        let mut r = FragmentReader::new(Some(&movie));
        let mut at = 0;
        while let Some(f) = r.next(&b, at, len, &limits, &cancel).unwrap() {
            at = f.range.end;
            for traf in &f.trafs {
                let a = acc.iter_mut().find(|a| a.0 == traf.track_id).unwrap();
                for s in &traf.samples {
                    a.2.push(s.dts, s.size);
                    a.3 += u128::from(s.size);
                    a.4 += u128::from(s.duration);
                }
            }
        }
    }
    acc.iter()
        .map(|(_, ts, w, bytes, ticks)| Measured {
            max: w.max_bps(),
            avg: avg_bitrate(*bytes, *ticks, *ts),
        })
        .collect()
}

/// `src` dont le débit moyen du `btrt` vidéo vaut `avg`.
fn video_btrt_avg(src: &[u8], avg: u64) -> Vec<u8> {
    apply(src, &[set(VIDEO_BTRT, "avg_bitrate", avg)]).unwrap()
}

#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn btrt_half_measured_bitrate() {
    let src = mp4_decl();
    let m = measured(&src)[0];
    let bytes = video_btrt_avg(&src, m.avg / 2);
    let d = declared_of(&bytes);
    let x = only(&d, BITRATE, "avgBitrate", 1);
    assert_eq!(text(x, "source"), "btrt");
    assert_eq!(uint(x, "declared"), m.avg / 2);
    assert_eq!(uint(x, "measured"), m.avg);
    assert_eq!(uint(x, "tolerance_pct"), 10);
    assert_eq!(text(x, "box"), VIDEO_BTRT);
    assert_eq!(x.severity, Severity::Warning);
}

#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn within_tolerance_no_message() {
    let src = mp4_decl();
    let m = measured(&src)[0];
    let d = declared_of(&video_btrt_avg(&src, m.avg * 109 / 100));
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn tolerance_option_applied() {
    let src = mp4_decl();
    let m = measured(&src)[0];
    let bytes = video_btrt_avg(&src, m.avg * 107 / 100);
    let d = declared_tol(&bytes, 5);
    let x = only(&d, BITRATE, "avgBitrate", 1);
    assert_eq!(text(x, "source"), "btrt");
    assert_eq!(uint(x, "declared"), m.avg * 107 / 100);
    assert_eq!(uint(x, "measured"), m.avg);
    assert_eq!(uint(x, "tolerance_pct"), 5);
    // Sous la tolérance par défaut, le même fichier ne lève rien.
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn esds_max_below_sliding_max() {
    let src = mp4_decl();
    let m = measured(&src)[1];
    let bytes = apply(&src, &[set(AUDIO_ESDS, "max_bitrate", m.max / 4)]).unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, BITRATE, "maxBitrate", 2);
    assert_eq!(text(x, "source"), "esds");
    assert_eq!(uint(x, "declared"), m.max / 4);
    assert_eq!(uint(x, "measured"), m.max);
    assert_eq!(text(x, "box"), AUDIO_ESDS);
}

/// Un `maxBitrate` déclaré plus haut que le max mesuré n'est pas une faute.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn max_declared_above_measured_ok() {
    let src = mp4_decl();
    let m = measured(&src)[0];
    let d = declared_of(&apply(&src, &[set(VIDEO_BTRT, "max_bitrate", m.max * 3)]).unwrap());
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn zero_declared_means_unknown() {
    let src = mp4_decl();
    let bytes = apply(
        &src,
        &[
            set(VIDEO_BTRT, "avg_bitrate", 0),
            set(VIDEO_BTRT, "max_bitrate", 0),
            set(AUDIO_ESDS, "avg_bitrate", 0),
        ],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
}

/// Ruling 15 : `FFmpeg` 6.1 écrit `maxBitrate` = `avgBitrate` dans `btrt` et `esds` (sortie brute,
/// sans la réécriture des sources propres). Un max égal au moyen ne dit rien du pic (ISO/IEC
/// 14496-1 §7.2.6.6 : max sur toute fenêtre d'une seconde) : il n'est pas comparé. Le moyen,
/// lui, l'est encore.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn ffmpeg_max_equals_avg_not_flagged() {
    let src = mp4_decl();
    let m = measured(&src);
    // Le cas discrimine : le pic vidéo dépasse le moyen de plus de 5 %.
    assert!(m[0].max * 100 > m[0].avg * 105, "{m:?}");
    let raw = |avg: [u64; 2]| {
        apply(
            &src,
            &[
                set(VIDEO_BTRT, "max_bitrate", avg[0]),
                set(VIDEO_BTRT, "avg_bitrate", avg[0]),
                set(AUDIO_BTRT, "max_bitrate", avg[1]),
                set(AUDIO_BTRT, "avg_bitrate", avg[1]),
                set(AUDIO_ESDS, "max_bitrate", avg[1]),
                set(AUDIO_ESDS, "avg_bitrate", avg[1]),
            ],
        )
        .unwrap()
    };
    let d = declared_tol(&raw([m[0].avg, m[1].avg]), 5);
    assert!(d.is_empty(), "{d:#?}");
    // Un moyen faux est encore signalé, une fois (le max égal n'ajoute rien).
    let d = declared_tol(&raw([m[0].avg / 2, m[1].avg]), 5);
    let x = only(&d, BITRATE, "avgBitrate", 1);
    assert_eq!(text(x, "source"), "btrt");
}

/// `stts` vidéo réécrit à 30 i/s (durée 256 au timescale 7 680 du `mdhd`), flux à 25 i/s.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn frame_rate_vui_vs_stts() {
    let src = mp4_decl();
    let bytes = apply(
        &src,
        &[
            BoxEdit::Table {
                at: sel(VIDEO_STTS),
                rows: vec![vec![100, 256]],
            },
            set(VIDEO_MDHD, "timescale", 7680),
        ],
    )
    .unwrap();
    let d = declared_of(&bytes);
    let f: Vec<&StoredMessage> = d.iter().filter(|x| x.id == FRAME_RATE).collect();
    assert_eq!(f.len(), 1, "{d:#?}");
    let x = f[0];
    assert_eq!(uint(x, "track"), 1);
    assert_eq!(text(x, "field"), "frame_rate");
    assert_eq!(text(x, "declared"), "25/1");
    assert_eq!(text(x, "measured"), "30/1");
    assert_eq!(text(x, "box"), VIDEO_AVCC);
    assert_eq!(x.severity, Severity::Warning);
}

/// HEVC de cadence fixe, 50 tics par seconde, dont le SPS annonce `pic_struct` : 25 images par seconde ne
/// contredisent le flux que si une image dure un tic. Sans `pic_struct`, pour une image répétée, ou sans cadence
/// fixe (le tic n'est alors qu'une unité de temps), rien ne se dit.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn hevc_frame_rate_follows_pic_struct() {
    for (fixed, shown, wrong) in [
        (true, Some(0), true),
        (true, Some(3), false),
        (true, Some(7), false),
        (true, None, false),
        (false, Some(0), false),
        (false, Some(3), false),
    ] {
        let clock = Some(HevcClock {
            fixed,
            pic_struct: true,
        });
        let es = hevc::picture(clock, shown).repeat(10);
        let (config, samples) = es_samples(&es, Codec::Hevc, 4, 3_600);
        let bytes = build(&Mp4Spec {
            ftyp: Some((*b"isom", vec![*b"isom", *b"hvc1"])),
            movie_timescale: 1000,
            tracks: vec![TrackSpec {
                track_id: 1,
                handler: *b"vide",
                timescale: 90_000,
                language: *b"und",
                entries: vec![SampleEntrySpec::Hvc {
                    config,
                    width: 640,
                    height: 360,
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
        let d = declared_of(&bytes);
        let found: Vec<_> = d.iter().filter(|x| x.id == FRAME_RATE).collect();
        assert_eq!(found.len(), usize::from(wrong), "{fixed} {shown:?} {d:#?}");
        for x in found {
            assert_eq!(text(x, "declared"), "50/1");
            assert_eq!(text(x, "measured"), "25/1");
        }
    }
}

/// Durées alternées : pas de fréquence mesurée, pas de comparaison.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn variable_stts_no_frame_rate_check() {
    let src = mp4_decl();
    let rows: Vec<Vec<i64>> = (0..100)
        .map(|k| vec![1, if k % 2 == 0 { 256 } else { 768 }])
        .collect();
    let bytes = apply(
        &src,
        &[BoxEdit::Table {
            at: sel(VIDEO_STTS),
            rows,
        }],
    )
    .unwrap();
    let d = declared_of(&bytes);
    assert!(d.iter().all(|x| x.id != FRAME_RATE), "{d:#?}");
}

/// Dernière durée différente (fin de piste) : le `stts` reste constant, la fréquence est jugée.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn last_sample_duration_ignored() {
    let src = mp4_decl();
    let bytes = apply(
        &src,
        &[
            BoxEdit::Table {
                at: sel(VIDEO_STTS),
                rows: vec![vec![99, 256], vec![1, 100]],
            },
            set(VIDEO_MDHD, "timescale", 7680),
        ],
    )
    .unwrap();
    let d = declared_of(&bytes);
    let f: Vec<&StoredMessage> = d.iter().filter(|x| x.id == FRAME_RATE).collect();
    assert_eq!(f.len(), 1, "{d:#?}");
    assert_eq!(text(f[0], "measured"), "30/1");
}

/// fMP4 : débits jugés à la fin d'une indexation complète (tables du `moov` et fragments).
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn fmp4_bitrate_judged_at_end() {
    let src = fmp4_decl();
    let m = measured(&src)[0];
    let bytes = video_btrt_avg(&src, m.avg / 2);
    let d = declared_of(&bytes);
    let x = only(&d, BITRATE, "avgBitrate", 1);
    assert_eq!(text(x, "source"), "btrt");
    assert_eq!(uint(x, "declared"), m.avg / 2);
    assert_eq!(uint(x, "measured"), m.avg);
    assert_eq!(text(x, "box"), VIDEO_BTRT);
}

/// Point d'attention 2 : `btrt` faux, indexation annulée après la 1re image publiée, barrière
/// d'abord à la fin du 2e `moof`+`mdat` (avancée d'un fragment à la fois, sur état, si rien
/// n'est encore publié ; jamais jusqu'au dernier) : aucun débit jugé sur une partie.
#[ma_trace::covers("MP4.DECL.05")]
#[test]
fn cancelled_fmp4_no_bitrate_findings() {
    let src = fmp4_decl();
    let m = measured(&src)[0];
    let bytes = video_btrt_avg(&src, m.avg / 2);
    let ends: Vec<u64> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"mdat")
        .map(|b| (b.0 + b.2) as u64)
        .collect();
    assert!(ends.len() >= 3, "{} fragments", ends.len());
    let src = Arc::new(Gated::new(bytes, ends[1]));
    let m = open_gated(&src, &BmffReader::default());
    advance_until(
        &src,
        &ends,
        1,
        ends.len() - 2,
        |k| m.fragments().len() as usize > k,
        || m.index().published(1) > 0,
    );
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
