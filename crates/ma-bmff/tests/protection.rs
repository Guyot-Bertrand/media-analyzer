//! Chiffrement signalé : `sinf` (`frma`, `schm`, `tenc`) des entrées, `pssh` du `moov`, systèmes
//! DRM nommés ; corpus `mp4_cenc` et fichiers construits par `ma_testkit::bmff`.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{DrmSystem, Limits, Movie, drm_system, parse_movie, read_tree};
use ma_testkit::bmff::{Layout, Mp4Spec, PsshSpec, SampleEntrySpec, SampleSpec, TrackSpec, build};
use ma_testkit::{corpus_file, manifest};
use ma_trace::covers;

fn movie_with(bytes: &[u8], limits: &Limits) -> Movie {
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, limits, &cancel).unwrap();
    parse_movie(&bytes, &tree, limits, &cancel).unwrap()
}

fn uuid(s: &str) -> [u8; 16] {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    let mut out = [0; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

#[test]
#[covers("MP4.ENC.01")]
fn pssh_systems_named() {
    let cases = [
        (
            "edef8ba9-79d6-4ace-a3c8-27dcd51d21ed",
            DrmSystem::Widevine,
            "Widevine",
        ),
        (
            "9a04f079-9840-4286-ab92-e65be0885f95",
            DrmSystem::PlayReady,
            "PlayReady",
        ),
        (
            "94ce86fb-07ff-4f43-adb8-93d2fa968ca2",
            DrmSystem::FairPlay,
            "FairPlay",
        ),
        (
            "1077efec-c0b2-4d02-ace3-3c1e52e2fb4b",
            DrmSystem::ClearKey,
            "ClearKey",
        ),
    ];
    for (id, sys, name) in cases {
        assert_eq!(drm_system(&uuid(id)), sys);
        assert_eq!(sys.name(), Some(name));
    }
    assert_eq!(drm_system(&[0; 16]), DrmSystem::Other);
    assert_eq!(DrmSystem::Other.name(), None);
}

#[test]
#[covers("MP4.ENC.01")]
fn cenc_corpus_protection() {
    let bytes = std::fs::read(corpus_file("mp4_cenc")).unwrap();
    let m = movie_with(&bytes, &Limits::default());
    assert!(m.findings.is_empty(), "{:?}", m.findings);
    let entry = manifest("mp4_cenc");
    let cenc = entry.cenc().unwrap();
    let kid: [u8; 16] = cenc.kid_bytes().try_into().unwrap();
    let video = &m.tracks[0].entries[0];
    assert_eq!((&video.format, &video.original), (b"encv", b"avc1"));
    let audio = &m.tracks[1].entries[0];
    assert_eq!((&audio.format, &audio.original), (b"enca", b"mp4a"));
    for e in [video, audio] {
        let p = e.protection.as_ref().unwrap();
        assert_eq!(p.scheme, *cenc.scheme.as_bytes());
        assert_eq!(p.scheme_version, 0x0001_0000);
        assert_eq!(p.original, e.original);
        assert_eq!(p.default_kid, Some(kid));
        assert_eq!(p.per_sample_iv, 8);
        assert!(p.protected);
    }
    let names: Vec<Option<&str>> = m
        .pssh
        .iter()
        .map(|p| drm_system(&p.system).name())
        .collect();
    let want: Vec<Option<&str>> = cenc.systems.iter().map(|s| Some(s.as_str())).collect();
    assert_eq!(names, want);
    for p in &m.pssh {
        assert_eq!(p.kids, [kid]);
        assert_eq!(p.data_len, 0);
        assert_eq!(
            &bytes[p.offset as usize + 4..p.offset as usize + 8],
            b"pssh"
        );
    }
    // Entrées en clair : pas de protection.
    let plain = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    let m = movie_with(&plain, &Limits::default());
    assert!(
        m.tracks
            .iter()
            .flat_map(|t| &t.entries)
            .all(|e| e.protection.is_none())
    );
    assert!(m.pssh.is_empty());
}

fn encrypted(scheme: [u8; 4], pssh: Vec<PsshSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 1000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Encrypted {
                inner: Box::new(SampleEntrySpec::Avc {
                    config: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
                    width: 320,
                    height: 240,
                }),
                scheme,
                kid: [9; 16],
            }],
            samples: vec![SampleSpec {
                data: vec![1; 4],
                duration: 40,
                cts: 0,
                sync: true,
                entry: 1,
            }],
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh,
    })
}

#[test]
#[covers("MP4.ENC.01")]
fn cbcs_and_pssh_v0() {
    let bytes = encrypted(
        *b"cbcs",
        vec![
            PsshSpec {
                system: uuid("1077efec-c0b2-4d02-ace3-3c1e52e2fb4b"),
                kids: Vec::new(),
            },
            PsshSpec {
                system: [7; 16],
                kids: vec![[1; 16], [2; 16]],
            },
        ],
    );
    let m = movie_with(&bytes, &Limits::default());
    let p = m.tracks[0].entries[0].protection.as_ref().unwrap();
    assert_eq!(&p.scheme, b"cbcs");
    // `cbcs` de l'écrivain : IV constant, pas d'IV par échantillon.
    assert_eq!((p.per_sample_iv, p.default_kid), (0, Some([9; 16])));
    assert_eq!(m.pssh.len(), 2);
    assert_eq!(drm_system(&m.pssh[0].system), DrmSystem::ClearKey);
    assert!(m.pssh[0].kids.is_empty());
    assert_eq!(m.pssh[1].kids, [[1; 16], [2; 16]]);
}

#[test]
fn pssh_count_limit_is_a_finding() {
    let many: Vec<PsshSpec> = (0..5)
        .map(|k| PsshSpec {
            system: [k; 16],
            kids: Vec::new(),
        })
        .collect();
    let bytes = encrypted(*b"cenc", many);
    let limits = Limits {
        max_side_boxes: 3,
        ..Limits::default()
    };
    let m = movie_with(&bytes, &limits);
    assert_eq!(m.pssh.len(), 3);
    assert!(m.findings.iter().any(|f| f.def.id == "mp4-count-limit"));
}
