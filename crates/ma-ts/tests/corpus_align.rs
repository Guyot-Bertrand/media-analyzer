//! Alignement des unités des autres pistes sur une image (DATA.ALIGN.01, spec M2b §3.2, §5,
//! §10.5) : recouvrement des trames audio comparé à `ffprobe`, dernier sous-titre, sections
//! SCTE-35 qui arrivent pendant l'image, épissure, MPTS, statut partiel tant que l'horizon n'est
//! pas validé, bouclage du PTS, sous-titres CEA-708, unités sans instant.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ma_bits::BitWriter;
use ma_core::{AlignRule, AlignStatus, Alignment, Pcr, TimeKind, TrackUnits, Unit, VecSink};
use ma_io::ReadAt;
use ma_io::testing::{LatencySource, MemSource, TruncatingSource};
use ma_store::{MAX_UNIT_TICKS, StoreOptions, Workspace};
use ma_testkit::{ProbeStreamPacket, corpus_file, ffprobe_stream_packets};
use ma_ts::testutil::{
    AfSpec, NewPes, OrigPes, packet, pat, pes_bytes, pes_packets, pmt, psi_packets,
    rewrite_video_pes, section, section_of,
};
use ma_ts::{
    AlignError, IndexOptions, MARGIN_TICKS, PacketFormat, Segment, TsFile, TsIndex, detect_format,
    index, probe,
};

const MASK_33: u64 = (1 << 33) - 1;
const WRAP: i64 = 1 << 33;
const AUDIO: [u16; 3] = [0x101, 0x102, 0x103];

// ------------------------------------------------------------------ outils

/// Index complet de `data` (en mémoire).
fn index_bytes(data: Vec<u8>) -> TsIndex {
    let (format, start) = detect_format(&data).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(data);
    let out = TsIndex::for_test(format, src.len());
    let mut sink = VecSink::default();
    index(
        &src,
        start as u64,
        &out,
        &IndexOptions::default(),
        &mut sink,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(out.progress().complete);
    out
}

fn index_file(name: &str) -> TsIndex {
    index_bytes(std::fs::read(corpus_file(name)).unwrap())
}

/// Unités validées du PID, par rang.
fn units(idx: &TsIndex, pid: u16) -> Vec<Unit> {
    idx.store().units(pid, 0..u64::MAX).unwrap()
}

fn published(idx: &TsIndex, video: u16) -> u32 {
    idx.with_video(video, ma_ts::VideoIndex::published).unwrap()
}

/// PTS de l'index de l'image `pres`.
fn index_pts(idx: &TsIndex, video: u16, pres: u32) -> Option<i64> {
    idx.with_video(video, |v| {
        v.decode_idx_of(pres)
            .and_then(|d| v.entry(d))
            .map(|e| e.pts)
    })
    .flatten()
}

fn decode_idx(idx: &TsIndex, video: u16, pres: u32) -> u32 {
    idx.with_video(video, |v| v.decode_idx_of(pres))
        .flatten()
        .unwrap()
}

/// Signé de `a − b` modulo 2^33.
fn wrap_diff(a: u64, b: u64) -> i64 {
    let d = (a.wrapping_sub(b) & MASK_33) as i64;
    if d >= 1 << 32 { d - WRAP } else { d }
}

/// Instants (repère de l'index, segment `seg`) des trames `ffprobe` qui recouvrent
/// `[from, to)` : leurs PTS sur 33 bits.
fn probe_overlapping(want: &[ProbeStreamPacket], seg: &Segment, from: i64, to: i64) -> Vec<u64> {
    want.iter()
        .filter_map(|p| {
            let pts33 = p.pts? as u64 & MASK_33;
            let t = seg.anchor + wrap_diff(pts33, seg.anchor_raw33);
            let d = p.duration.unwrap();
            (t < to && t + d > from).then_some(pts33)
        })
        .collect()
}

fn track(al: &Alignment, pid: u16) -> &TrackUnits {
    al.tracks
        .iter()
        .find(|t| t.pid == pid)
        .unwrap_or_else(|| panic!("piste {pid:#x} absente : {al:?}"))
}

fn pts_set(t: &TrackUnits) -> Vec<u64> {
    t.units.iter().map(|u| u.pts33.unwrap()).collect()
}

/// Segment (numéro) de l'image de rang de décodage `d`.
fn segment_of(segs: &[Segment], d: u32) -> &Segment {
    segs.iter().rev().find(|s| s.first_decode_idx <= d).unwrap()
}

// ------------------------------------------------------------------ corpus

/// Pour chaque image de `ts_tracks`, les trames MP2 (0x101), AC-3 (0x102) et AAC LATM (0x103)
/// rendues sont exactement celles de `ffprobe` qui recouvrent `[T, T + D)`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn audio_overlap_matches_ffprobe() {
    let path = corpus_file("ts_tracks");
    let idx = index_file("ts_tracks");
    let segs = idx.segments(0x100);
    assert_eq!(segs.len(), 1, "{segs:?}");
    // Un seul segment, décalage nul : PTS de l'index = PTS du flux.
    assert_eq!(segs[0].anchor, segs[0].anchor_raw33 as i64);
    let want: BTreeMap<u16, Vec<ProbeStreamPacket>> = AUDIO
        .iter()
        .map(|&pid| (pid, ffprobe_stream_packets(&path, pid)))
        .collect();
    let n = published(&idx, 0x100);
    assert_eq!(n, 100);
    for pres in 0..n {
        let al = idx.aligned(0x100, pres).unwrap();
        let t = index_pts(&idx, 0x100, pres).unwrap();
        let d = index_pts(&idx, 0x100, pres + 1).map_or_else(
            || t - index_pts(&idx, 0x100, pres - 1).unwrap(),
            |next| next - t,
        );
        assert_eq!(
            (al.video_pid, al.pres_idx, al.time, al.duration),
            (0x100, pres, t, d)
        );
        for pid in AUDIO {
            let tr = track(&al, pid);
            assert_eq!(tr.rule, AlignRule::Overlap);
            assert_eq!(tr.status, AlignStatus::Complete, "image {pres} {pid:#x}");
            assert_eq!(tr.unplaced, 0);
            let expected = probe_overlapping(&want[&pid], &segs[0], t, t + d);
            assert!(!expected.is_empty(), "image {pres} {pid:#x}");
            assert_eq!(pts_set(tr), expected, "image {pres} {pid:#x}");
        }
    }
}

/// Sous-titres DVB : le dernier PES de son segment dont l'instant est ≤ T (aucun avant l'image
/// 10) ; SCTE-35 : exactement les sections arrivées pendant `[T, T + D)`, marquées « arrivée ».
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn subtitles_last_at_or_before_and_scte35_starts_in() {
    let idx = index_file("ts_tracks");
    let subs = units(&idx, 0x104);
    assert_eq!(subs.len(), 4);
    let scte = units(&idx, 0x1F4);
    let mut sections = 0;
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let (t, end) = (al.time, al.time + al.duration);
        let sub = track(&al, 0x104);
        assert_eq!(sub.rule, AlignRule::LastAtOrBefore);
        assert_eq!(sub.status, AlignStatus::Complete, "image {pres}");
        let last: Vec<Unit> = subs
            .iter()
            .rfind(|u| u.time.unwrap() <= t)
            .cloned()
            .into_iter()
            .collect();
        assert_eq!(sub.units, last, "image {pres}");
        assert_eq!(sub.units.is_empty(), pres < 10, "image {pres}");
        let sc = track(&al, 0x1F4);
        assert_eq!(sc.rule, AlignRule::StartsIn);
        assert_eq!(sc.status, AlignStatus::Complete, "image {pres}");
        let arrived: Vec<Unit> = scte
            .iter()
            .filter(|u| (t..end).contains(&u.time.unwrap()))
            .cloned()
            .collect();
        assert_eq!(sc.units, arrived, "image {pres}");
        assert!(sc.units.iter().all(|u| u.time_kind == TimeKind::Arrival));
        sections += sc.units.len();
    }
    assert!(sections >= 3, "{sections}");
}

/// Trames non alignées au plus, par piste, sur `ts_tracks` bout à bout : la fenêtre de C15
/// (± `MARGIN_TICKS` d'arrivée autour du raccord, soit 4 s de trames) ; mesuré en Tâche 8 :
/// 166, 125 et 188 ; borne = mesure + 1 trame.
const SPLICE_UNALIGNED: [(u16, usize); 3] = [(0x101, 167), (0x102, 126), (0x103, 189)];

/// Épissure (`ts_tracks` mis deux fois bout à bout : le PTS recule de 4 s, deux segments qui
/// couvrent les mêmes PTS bruts) : chaque trame rendue a l'instant de son propre segment, celui
/// de l'image, jamais celui de l'autre copie ; les non alignées restent dans la fenêtre de C15 ;
/// une image à plus de 2 s du raccord est `Complete` sauf si une trame non alignée de sa copie
/// la recouvre, une image plus proche ou qui manque une trame est `NearDiscontinuity`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
#[ignore = "M8-0 Tâche 8"]
fn splice_never_aligns_a_unit_to_the_wrong_segment() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let idx = index_bytes([one.clone(), one].concat());
    let segs = idx.segments(0x100);
    assert_eq!(segs.len(), 2, "{segs:?}");
    for (pid, bound) in SPLICE_UNALIGNED {
        let unaligned = units(&idx, pid)
            .iter()
            .filter(|u| u.pts33.is_some() && u.time.is_none())
            .count();
        assert!(unaligned <= bound, "{pid:#x} : {unaligned} non alignées");
        assert!(unaligned > 0, "{pid:#x} : raccord sans trame ambiguë");
    }
    // Trames non alignées de chaque piste : (copie, instant qu'elles auraient dans le segment de
    // leur copie, durée).
    let ambiguous: BTreeMap<u16, Vec<(u32, i64, i64)>> = AUDIO
        .iter()
        .map(|&pid| {
            let v = units(&idx, pid)
                .iter()
                .filter(|u| u.pts33.is_some() && u.time.is_none())
                .map(|u| {
                    let copy = u32::from(u.offset >= cut);
                    let s = &segs[copy as usize];
                    let t = s.anchor + wrap_diff(u.pts33.unwrap(), s.anchor_raw33);
                    (copy, t, i64::from(u.duration.unwrap()))
                })
                .collect();
            (pid, v)
        })
        .collect();
    let (mut complete, mut near, mut missing_far) = (0, 0, 0);
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let s = segment_of(&segs, decode_idx(&idx, 0x100, pres));
        let far = (s.seg == 0 || al.time - s.lo >= MARGIN_TICKS)
            && (s.seg == 1 || s.hi - al.time >= MARGIN_TICKS);
        let end = al.time + al.duration;
        for pid in AUDIO {
            let tr = track(&al, pid);
            // Une trame non alignée de sa copie recouvre l'image : il lui manque une trame,
            // elle n'est jamais `Complete`, même à plus de 2 s du raccord (l'audio est
            // multiplexé en avance : la fenêtre d'arrivée de C15 déborde de 2 s en PTS).
            let missing = ambiguous[&pid]
                .iter()
                .any(|&(c, t, d)| c == s.seg && t < end && t + d > al.time);
            for u in &tr.units {
                let (Some(t), Some(seg), Some(p)) = (u.time, u.seg, u.pts33) else {
                    panic!("image {pres} : unité rendue non alignée {u:?}");
                };
                assert_eq!(seg, s.seg, "image {pres} {pid:#x} : mauvais segment");
                let us = &segs[seg as usize];
                let raw = t - (us.anchor - us.anchor_raw33 as i64);
                assert_eq!(raw.rem_euclid(WRAP) as u64, p, "image {pres} {pid:#x}");
                // Jamais la mauvaise copie.
                assert_eq!(u32::from(u.offset >= cut), seg, "image {pres} {pid:#x}");
            }
            if far && !missing {
                assert_eq!(tr.status, AlignStatus::Complete, "image {pres} {pid:#x}");
                complete += 1;
            } else if let AlignStatus::NearDiscontinuity { unaligned } = tr.status {
                assert!(unaligned > 0);
                near += 1;
                missing_far += usize::from(far);
            } else {
                panic!("image {pres} {pid:#x} près du raccord : {:?}", tr.status);
            }
        }
    }
    assert!(complete > 0 && near > 0, "{complete} {near}");
    // Sur ce corpus : 5 images (de 2 s à 2,16 s avant le raccord) × 3 pistes.
    assert!(missing_far > 0, "{missing_far}");
}

/// MPTS : l'image 10 de chaque vidéo n'a que les trames MPEG audio de son propre programme,
/// égales à `ffprobe`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn mpts_all_programs_aligned() {
    let name = "mpts_tracks";
    let path = corpus_file(name);
    let idx = index_file(name);
    let structure = idx.structure();
    assert_eq!(structure.programs.len(), 3);
    for prog in &structure.programs {
        let video = idx.reference_video(prog.number).unwrap();
        let al = idx.aligned(video, 10).unwrap();
        let own: BTreeSet<u16> = prog.streams.iter().map(|e| e.pid).collect();
        let segs = idx.segments(video);
        let mut audio = 0;
        for tr in &al.tracks {
            assert!(
                own.contains(&tr.pid),
                "{tr:?} hors du programme {}",
                prog.number
            );
            assert_eq!(tr.status, AlignStatus::Complete);
            if tr.rule == AlignRule::Overlap {
                let want = ffprobe_stream_packets(&path, tr.pid);
                let expected = probe_overlapping(&want, &segs[0], al.time, al.time + al.duration);
                assert!(!expected.is_empty(), "programme {}", prog.number);
                assert_eq!(pts_set(tr), expected, "programme {}", prog.number);
                audio += 1;
            }
        }
        assert_eq!(audio, 1, "programme {}", prog.number);
    }
}

/// Pendant l'indexation, avant toute validation de l'horizon, l'alignement est `Partial` ; après
/// `join`, la même requête est `Complete`.
#[test]
fn alignment_is_partial_until_horizon() {
    let workspace = Arc::new(Workspace::temporary().unwrap());
    let store = workspace
        .create_store(StoreOptions {
            commit_delay: Duration::from_millis(300),
            ..StoreOptions::default()
        })
        .unwrap();
    let (file, format, start) = probe(&corpus_file("ts_tracks")).unwrap();
    let mut ts = TsFile::start(file, format, start, store);
    let video = ts.wait_first_frame().unwrap();
    let idx = Arc::clone(ts.index());
    let last = published(&idx, video) - 1;
    let early = idx.aligned(video, last).unwrap();
    // Lus juste après la requête : l'horizon d'une piste ne recule jamais et `complete` ne
    // redevient jamais faux ; s'il est encore sous la fin de l'image, il l'était pendant la
    // requête (transitoire, Tâche 8 : instant de l'horizon de la piste comparé tel quel).
    let complete = idx.progress().complete;
    assert!(!early.tracks.is_empty(), "pistes en mémoire (C18)");
    let end = early.time + early.duration + MAX_UNIT_TICKS;
    for t in &early.tracks {
        let horizon = idx.store().unit_horizon(t.pid);
        if !complete && horizon.is_none_or(|h| h.time < end) {
            assert_eq!(t.status, AlignStatus::Partial, "{t:?}");
        }
    }
    ts.join().unwrap();
    let after = idx.aligned(video, last).unwrap();
    assert_eq!(after.tracks.len(), 7);
    for t in &after.tracks {
        assert_eq!(t.status, AlignStatus::Complete, "{t:?}");
    }
    // Une piste déjà `Complete` pendant l'indexation rendait les unités de l'index complet.
    for t in early
        .tracks
        .iter()
        .filter(|t| t.status == AlignStatus::Complete)
    {
        assert_eq!(t.units, track(&after, t.pid).units, "{:#x}", t.pid);
    }
    assert_eq!((after.time, after.duration), (early.time, early.duration));
}

/// Review Focus 5 : autour du bouclage du PTS (2^33), les trames 0x101 rendues ne sont jamais
/// vides et sont celles de `ffprobe`.
#[test]
fn alignment_across_pts_wrap() {
    let name = "ts_tracks_wrap";
    let path = corpus_file(name);
    let idx = index_file(name);
    let segs = idx.segments(0x100);
    assert_eq!(segs.len(), 1);
    let want = ffprobe_stream_packets(&path, 0x101);
    let (mut before, mut after) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let raw = idx
            .au(0x100, decode_idx(&idx, 0x100, pres))
            .unwrap()
            .unwrap()
            .pts_raw;
        // Images à moins d'1 s du bouclage, de chaque côté.
        if (raw - WRAP).abs() > 90_000 {
            continue;
        }
        if raw < WRAP {
            before += 1;
        } else {
            after += 1;
        }
        let al = idx.aligned(0x100, pres).unwrap();
        let tr = track(&al, 0x101);
        let expected = probe_overlapping(&want, &segs[0], al.time, al.time + al.duration);
        assert!(!tr.units.is_empty(), "image {pres}");
        assert_eq!(pts_set(tr), expected, "image {pres}");
        assert_eq!(tr.status, AlignStatus::Complete);
    }
    assert!(before > 0 && after > 0, "{before} {after}");
}

// ------------------------------------------------------------------ synthétiques

/// SEI H.264 `user_data_registered_itu_t_t35` « GA94 » de type 3 (CEA-708), NAL complet avec
/// son code de début.
fn ga94_sei() -> Vec<u8> {
    // En-tête T.35 (8 octets), `cc_data` : drapeaux et 2 paires, `em_data`, 2 × 3 octets, puis
    // `marker_bits` 0xFF (ATSC A/53) : 17 octets.
    let payload = [
        0xB5, 0x00, 0x31, b'G', b'A', b'9', b'4', 0x03, 0x42, 0xFF, 0xFC, 0x80, 0x80, 0xFC, 0x80,
        0x80, 0xFF,
    ];
    assert_eq!(payload.len(), 17);
    let mut v = vec![0, 0, 0, 1, 0x06, 4, payload.len() as u8];
    v.extend(payload);
    v.push(0x80);
    v
}

/// Insère `nal` avant la 1re tranche (NAL 1 ou 5) de l'AU `es`.
fn insert_before_first_slice(es: &[u8], nal: &[u8]) -> Vec<u8> {
    let at = (0..es.len().saturating_sub(3))
        .find(|&i| es[i..i + 3] == [0, 0, 1] && matches!(es[i + 3] & 0x1F, 1 | 5))
        .unwrap();
    // Code de début sur 4 octets si l'octet précédent est nul.
    let at = if at > 0 && es[at - 1] == 0 {
        at - 1
    } else {
        at
    };
    [&es[..at], nal, &es[at..]].concat()
}

/// `ts_tracks` (H.264, un PES par AU) dont l'AU 3 (décodage) porte un SEI CEA-708 : seule
/// cette image a `captions`.
#[test]
fn captions_flag_is_reported() {
    let original = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let data = rewrite_video_pes(&original, 0x100, |pes| {
        pes.into_iter()
            .enumerate()
            .map(|(k, p)| NewPes {
                payload: if k == 3 {
                    insert_before_first_slice(&p.payload, &ga94_sei())
                } else {
                    p.payload
                },
                ..p
            })
            .collect()
    });
    let idx = index_bytes(data);
    let n = published(&idx, 0x100);
    assert_eq!(n, 100);
    let mut with = Vec::new();
    for pres in 0..n {
        if idx.aligned(0x100, pres).unwrap().captions {
            with.push(decode_idx(&idx, 0x100, pres));
        }
    }
    assert_eq!(with, [3]);
}

const PMT_PID: u16 = 0x1000;

/// Programme à deux vidéos H.264 (0x100 puis 0x110) : PES copiés de `ts_tracks`.
fn two_videos() -> Vec<u8> {
    let original = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let mut aus = Vec::new();
    let _ = rewrite_video_pes(&original, 0x100, |pes| {
        aus.clone_from(&pes);
        pes
    });
    let mut packets: Vec<[u8; 188]> = Vec::new();
    packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), 0));
    packets.extend(psi_packets(
        PMT_PID,
        &pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x1B, 0x110, &[])]),
        0,
    ));
    let mut cc = [0u8; 2];
    for p in aus.iter().take(30) {
        for (k, pid) in [0x100, 0x110].into_iter().enumerate() {
            let pkts = pes_packets(pid, cc[k], &pes_bytes(p.pts, p.dts, &p.payload), 184);
            cc[k] = cc[k].wrapping_add(pkts.len() as u8) & 0x0F;
            packets.extend(pkts);
        }
    }
    packets.iter().flatten().copied().collect()
}

/// Programme d'une seule image H.264 (1re AU de `ts_tracks`) et d'une piste SCTE-35 sans unité.
fn single_frame() -> Vec<u8> {
    let original = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let mut first = None;
    let _ = rewrite_video_pes(&original, 0x100, |pes| {
        first = pes.first().map(|p| (p.pts, p.dts, p.payload.clone()));
        pes
    });
    let (pts, dts, payload) = first.unwrap();
    let mut packets: Vec<[u8; 188]> = Vec::new();
    packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), 0));
    packets.extend(psi_packets(
        PMT_PID,
        &pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x86, 0x1F4, &[])]),
        0,
    ));
    packets.extend(pes_packets(0x100, 0, &pes_bytes(pts, dts, &payload), 184));
    packets.iter().flatten().copied().collect()
}

/// Une seule image publiée : ni suivante ni précédente, D = 3600 (`DEFAULT_DURATION`).
#[test]
fn single_frame_has_the_default_duration() {
    let idx = index_bytes(single_frame());
    assert_eq!(published(&idx, 0x100), 1);
    let al = idx.aligned(0x100, 0).unwrap();
    assert_eq!(al.time, index_pts(&idx, 0x100, 0).unwrap());
    assert_eq!(al.duration, 3600);
    assert_eq!(al.tracks.len(), 1);
    assert_eq!(al.tracks[0].status, AlignStatus::Complete);
    assert!(al.tracks[0].units.is_empty(), "{al:?}");
}

#[test]
fn unknown_video_and_unpublished_frame_are_errors() {
    let idx = index_file("ts_tracks");
    assert!(matches!(
        idx.aligned(0x999, 0),
        Err(AlignError::UnknownVideo)
    ));
    // PID connu mais pas une vidéo indexée (piste audio).
    assert!(matches!(
        idx.aligned(0x101, 0),
        Err(AlignError::UnknownVideo)
    ));
    let n = published(&idx, 0x100);
    assert!(idx.aligned(0x100, n - 1).is_ok());
    assert!(matches!(
        idx.aligned(0x100, n),
        Err(AlignError::NotPublished)
    ));
    assert!(matches!(
        idx.aligned(0x100, u32::MAX),
        Err(AlignError::NotPublished)
    ));
    // Deuxième vidéo d'un programme : alignée sur la vidéo de référence (compromis M7, § 4).
    let idx = index_bytes(two_videos());
    assert_eq!(idx.reference_video(1), Some(0x100));
    assert_eq!(idx.program_of_video(0x110), Some(1));
    assert!(published(&idx, 0x110) > 0);
    let al = idx.aligned(0x110, 0).unwrap();
    let reference = idx.aligned(0x100, 0).unwrap();
    assert_eq!((al.video_pid, al.pres_idx), (0x110, 0));
    assert_eq!((al.time, al.duration), (reference.time, reference.duration));
}

// ------------------------------------------- vidéo secondaire d'un programme (M7, compromis)

/// `ts_tracks` dont la PMT déclare en plus une 2e vidéo H.264 0x110 (après 0x100) de PES
/// `f(PES de 0x100)` : le PES k de 0x110 précède le PES k de 0x100, ceux en plus vont à la fin.
fn with_second_video(f: impl FnOnce(Vec<OrigPes>) -> Vec<NewPes>) -> Vec<u8> {
    with_videos(|p| p, f)
}

/// Comme [`with_second_video`], les PES de 0x100 étant aussi réécrits (`f_ref`) ; `f` reçoit les
/// PES **d'origine** de 0x100.
fn with_videos(
    f_ref: impl FnOnce(Vec<OrigPes>) -> Vec<NewPes>,
    f: impl FnOnce(Vec<OrigPes>) -> Vec<NewPes>,
) -> Vec<u8> {
    let source = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let mut aus = Vec::new();
    let original = rewrite_video_pes(&source, 0x100, |pes| {
        aus.clone_from(&pes);
        f_ref(pes)
    });
    let second = f(aus);
    let mut queue = second.iter();
    let mut cc = 0u8;
    let mut emit = |p: &NewPes, out: &mut Vec<[u8; 188]>| {
        let pkts = pes_packets(0x110, cc, &pes_bytes(p.pts, p.dts, &p.payload), 184);
        cc = cc.wrapping_add(pkts.len() as u8) & 0x0F;
        out.extend(pkts);
    };
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let mut out: Vec<[u8; 188]> = Vec::new();
    for p in original.as_chunks::<188>().0 {
        match pid(p) {
            PMT_PID => {
                // PMT d'un seul paquet, `pointer_field` nul.
                assert!(p[1] & 0x40 != 0 && p[4] == 0);
                let len = 3 + (usize::from(p[6] & 0x0F) << 8 | usize::from(p[7]));
                let old = section_of(&p[5..5 + len]);
                let mut body = old.body.clone();
                body.extend([0x1B, 0xE1, 0x10, 0xF0, 0x00]);
                let new = section(0x02, old.table_id_ext, old.version, &body);
                let pkts = psi_packets(PMT_PID, &new, p[3] & 0x0F);
                assert_eq!(pkts.len(), 1);
                out.extend(pkts);
            }
            0x100 if p[1] & 0x40 != 0 => {
                if let Some(pes) = queue.next() {
                    emit(pes, &mut out);
                }
                out.push(*p);
            }
            _ => out.push(*p),
        }
    }
    for pes in queue {
        emit(pes, &mut out);
    }
    out.iter().flatten().copied().collect()
}

/// (segment, PTS du flux) → rang de présentation, pour chaque image publiée de `video`.
fn by_segment_and_pts(idx: &TsIndex, video: u16) -> BTreeMap<(u32, i64), u32> {
    let segs = idx.segments(video);
    (0..published(idx, video))
        .map(|pres| {
            let d = decode_idx(idx, video, pres);
            let au = idx.au(video, d).unwrap().unwrap();
            ((segment_of(&segs, d).seg, au.pts_raw), pres)
        })
        .collect()
}

/// Rang de présentation dans 0x100 de l'image de même numéro de segment (les deux vidéos de ces
/// multiplex ont les mêmes ruptures) et de même PTS du flux que
/// l'image `pres` de 0x110.
fn twin(idx: &TsIndex, reference: &BTreeMap<(u32, i64), u32>, pres: u32) -> Option<u32> {
    let d = decode_idx(idx, 0x110, pres);
    let seg = segment_of(&idx.segments(0x110), d).seg;
    let au = idx.au(0x110, d).unwrap().unwrap();
    reference.get(&(seg, au.pts_raw)).copied()
}

/// Compare l'alignement de l'image `pres` de 0x110 à celui de son image jumelle `m` de 0x100.
fn assert_shares(idx: &TsIndex, pres: u32, m: u32) -> Alignment {
    let al = idx.aligned(0x110, pres).unwrap();
    let reference = idx.aligned(0x100, m).unwrap();
    assert_eq!((al.video_pid, al.pres_idx), (0x110, pres));
    assert_eq!(al.order, reference.order);
    assert_eq!(al.time, reference.time, "image {pres}");
    assert_eq!(al.duration, reference.duration, "image {pres}");
    assert_eq!(al.tracks, reference.tracks, "image {pres}");
    al
}

/// Compromis M7 (spec partie 3, § 4) : chaque image publiée de la vidéo secondaire 0x110 reçoit
/// l'alignement (instant, durée, pistes) de l'image de même PTS de la vidéo de référence 0x100,
/// rendu pour 0x110.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_shares_the_reference_alignment() {
    let idx = index_bytes(with_second_video(|p| p));
    assert_eq!(idx.reference_video(1), Some(0x100));
    assert_eq!(idx.program_of_video(0x110), Some(1));
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    let reference = by_segment_and_pts(&idx, 0x100);
    let mut units = 0;
    for pres in 0..n {
        let m = twin(&idx, &reference, pres).unwrap();
        let al = assert_shares(&idx, pres, m);
        assert!(al.tracks.len() >= 3, "{al:?}");
        units += al.tracks.iter().map(|t| t.units.len()).sum::<usize>();
    }
    assert!(units > 0);
}

/// Les sous-titres CEA-608/708 se lisent dans l'image de la vidéo choisie : seule 0x110 en porte
/// (AU 3 en décodage).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_captions_come_from_its_own_frame() {
    let idx = index_bytes(with_second_video(|pes| {
        pes.into_iter()
            .enumerate()
            .map(|(k, p)| NewPes {
                payload: if k == 3 {
                    insert_before_first_slice(&p.payload, &ga94_sei())
                } else {
                    p.payload
                },
                ..p
            })
            .collect()
    }));
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    let mut with = Vec::new();
    for pres in 0..n {
        if idx.aligned(0x110, pres).unwrap().captions {
            with.push(decode_idx(&idx, 0x110, pres));
        }
        assert!(!idx.aligned(0x100, pres).unwrap().captions, "image {pres}");
    }
    assert_eq!(with, [3]);
}

/// Une image de 0x110 dont le PTS manque à 0x100 (image en plus, après la dernière) : refus
/// explicite, jamais une image voisine ; les autres images restent alignées.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_without_matching_pts_is_refused() {
    let idx = index_bytes(with_second_video(|mut pes| {
        let last = pes.iter().filter_map(|p| p.pts).max().unwrap();
        let extra = NewPes {
            pts: Some(last + 3600),
            dts: None,
            payload: pes[0].payload.clone(),
        };
        pes.push(extra);
        pes
    }));
    assert_eq!(published(&idx, 0x100), 100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 101);
    let reference = by_segment_and_pts(&idx, 0x100);
    for pres in 0..n - 1 {
        assert_shares(&idx, pres, twin(&idx, &reference, pres).unwrap());
    }
    assert!(twin(&idx, &reference, n - 1).is_none());
    assert!(matches!(
        idx.aligned(0x110, n - 1),
        Err(AlignError::NoReferenceFrame)
    ));
}

/// Épissure (le multiplex à deux vidéos mis deux fois bout à bout : chaque vidéo a deux
/// segments qui couvrent les mêmes PTS du flux) : l'image jumelle est cherchée dans le segment
/// de l'image de 0x110, jamais dans l'autre copie.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_match_stays_in_its_segment() {
    let one = with_second_video(|p| p);
    let idx = index_bytes([one.clone(), one].concat());
    assert_eq!(idx.segments(0x100).len(), 2);
    assert_eq!(idx.segments(0x110).len(), 2);
    let reference = by_segment_and_pts(&idx, 0x100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 200);
    let segs = idx.segments(0x110);
    let mut second = 0;
    for pres in 0..n {
        let m = twin(&idx, &reference, pres).unwrap();
        let seg = segment_of(&segs, decode_idx(&idx, 0x110, pres)).seg;
        // La même PTS du flux existe dans l'autre segment de 0x100.
        let au = idx
            .au(0x110, decode_idx(&idx, 0x110, pres))
            .unwrap()
            .unwrap();
        assert!(
            reference.contains_key(&(1 - seg, au.pts_raw)),
            "image {pres}"
        );
        let al = assert_shares(&idx, pres, m);
        if seg == 1 {
            second += 1;
            assert!(
                al.time > idx.aligned(0x100, 99).unwrap().time,
                "image {pres}"
            );
        }
    }
    assert_eq!(second, 100);
}

/// Jamais de partage entre programmes : dans un MPTS, chaque vidéo est la vidéo de référence de
/// son propre programme et n'a que ses pistes.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn videos_of_another_program_are_never_shared() {
    let idx = index_file("mpts_tracks");
    let structure = idx.structure();
    assert_eq!(structure.programs.len(), 3);
    for prog in &structure.programs {
        let video = idx.reference_video(prog.number).unwrap();
        assert_eq!(idx.program_of_video(video), Some(prog.number));
        let al = idx.aligned(video, 10).unwrap();
        assert_eq!((al.video_pid, al.pres_idx), (video, 10));
        let own: BTreeSet<u16> = prog.streams.iter().map(|e| e.pid).collect();
        assert_ne!(al.tracks.len(), 0);
        for tr in &al.tracks {
            assert!(
                own.contains(&tr.pid),
                "{tr:?} hors du programme {}",
                prog.number
            );
        }
    }
    assert_eq!(idx.program_of_video(0x999), None);
}

/// Rang de décodage k (> 10) d'un PES de `pes` qui suit, d'une image exactement, le PES
/// précédent en PTS (deux images B consécutives en décodage).
fn consecutive_b(pes: &[OrigPes]) -> usize {
    (11..pes.len())
        .find(|&k| match (pes[k - 1].pts, pes[k].pts) {
            (Some(a), Some(b)) => b == a + 3600,
            _ => false,
        })
        .unwrap()
}

/// Boucle (revue de la Tâche 6, I1) : 0x110 n'apparaît que dans la seconde copie ; son segment
/// 0 couvre les mêmes PTS du flux que le segment 0 de 0x100 (première copie). La jumelle est
/// cherchée d'après la position dans le fichier : celle de la seconde copie, jamais la première.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_joining_late_is_matched_by_file_position() {
    let first = with_second_video(|_| Vec::new());
    let second = with_second_video(|p| p);
    let idx = index_bytes([first, second].concat());
    assert_eq!(idx.segments(0x100).len(), 2);
    assert_eq!(idx.segments(0x110).len(), 1);
    assert_eq!(idx.segments(0x110)[0].seg, 0);
    let reference = by_segment_and_pts(&idx, 0x100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    for pres in 0..n {
        let au = idx
            .au(0x110, decode_idx(&idx, 0x110, pres))
            .unwrap()
            .unwrap();
        // Même PTS du flux dans les deux copies de 0x100 : la bonne est la seconde (segment 1).
        assert!(reference.contains_key(&(0, au.pts_raw)), "image {pres}");
        let m = reference[&(1, au.pts_raw)];
        assert!(m >= 100, "image {pres}");
        assert_shares(&idx, pres, m);
    }
}

/// Image intérieure de 0x110 dont le PTS (décalé d'un tick) n'existe pas dans 0x100 : refus ;
/// ses voisines restent appariées.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_inner_frame_without_twin_is_refused() {
    let mut k = 0;
    let idx = index_bytes(with_second_video(|mut pes| {
        k = consecutive_b(&pes);
        pes[k].pts = pes[k].pts.map(|p| p + 1);
        pes[k].dts = None;
        pes
    }));
    let reference = by_segment_and_pts(&idx, 0x100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    let mut refused = Vec::new();
    for pres in 0..n {
        if let Some(m) = twin(&idx, &reference, pres) {
            assert_shares(&idx, pres, m);
        } else {
            assert!(matches!(
                idx.aligned(0x110, pres),
                Err(AlignError::NoReferenceFrame)
            ));
            refused.push(decode_idx(&idx, 0x110, pres));
        }
    }
    assert_eq!(refused, [k as u32]);
}

/// PES d'origine de la vidéo 0x100 de `ts_tracks`.
fn ts_tracks_pes() -> Vec<OrigPes> {
    let mut original = Vec::new();
    let _ = rewrite_video_pes(
        &std::fs::read(corpus_file("ts_tracks")).unwrap(),
        0x100,
        |pes| {
            original.clone_from(&pes);
            pes
        },
    );
    original
}

/// Rang de présentation de l'image de rang de décodage `d` de `video`.
fn pres_of(idx: &TsIndex, video: u16, d: u32) -> u32 {
    (0..published(idx, video))
        .find(|&p| decode_idx(idx, video, p) == d)
        .unwrap()
}

/// Revue de la Tâche 6, tour 2 : boucle de deux copies dont la 2e a perdu une image B de 0x100.
/// La seule image de même PTS du flux est celle de la 1re copie, à une copie (4 s) de là, hors
/// de la borne de multiplexage : refus, jamais l'image d'un autre moment.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_frame_whose_twin_is_lost_is_refused() {
    let k = consecutive_b(&ts_tracks_pes());
    let first = with_second_video(|p| p);
    let second = with_videos(
        |mut pes| {
            pes.remove(k);
            pes
        },
        |p| p,
    );
    let idx = index_bytes([first, second].concat());
    assert_eq!(published(&idx, 0x110), 200);
    let d = 100 + k as u32;
    let pres = pres_of(&idx, 0x110, d);
    assert!(matches!(
        idx.aligned(0x110, pres),
        Err(AlignError::NoReferenceFrame)
    ));
    // Les autres images de la 2e copie restent appariées.
    assert!(idx.aligned(0x110, pres_of(&idx, 0x110, d + 2)).is_ok());
}

/// Même cas pendant l'indexation : la 2e copie de 0x100 n'est pas (encore) là, l'indexation
/// s'arrête avant la fin. La jumelle de la 1re copie, hors de la borne, n'est jamais prise :
/// `NotPublished` (l'index n'est pas complet), pas un alignement.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_frame_ahead_of_the_reference_is_not_published() {
    let first = with_second_video(|p| p);
    let second = with_videos(|_| Vec::new(), |p| p);
    let third = with_second_video(|p| p);
    let data = [first.clone(), second.clone(), third].concat();
    // Coupe au début de la 3e copie : la 2e copie de 0x110 est lue en entier.
    let cut = (first.len() + second.len() + 188 * 400) as u64;
    let src = TruncatingSource::new(MemSource::new(data), cut);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let mut sink = VecSink::default();
    let r = index(
        &src,
        0,
        &out,
        &IndexOptions::default(),
        &mut sink,
        &AtomicBool::new(false),
    );
    assert!(r.is_err());
    assert!(!out.progress().complete);
    let n = published(&out, 0x110);
    assert!(n > 150, "{n}");
    let reference = by_segment_and_pts(&out, 0x100);
    let (mut ahead, mut shared) = (0, 0);
    for pres in 0..n {
        let d = decode_idx(&out, 0x110, pres);
        let r = out.aligned(0x110, pres);
        if (100..200).contains(&d) {
            assert!(
                matches!(r, Err(AlignError::NotPublished)),
                "image {pres} : {r:?}"
            );
            ahead += 1;
        } else if d < 100 {
            // 1re copie : alignée sur sa jumelle, ou pas encore publiée quand 0x100 ne l'est pas
            // au-delà de la borne (fin de la copie, tour 3) ; jamais refusée.
            if r.is_ok() {
                assert_shares(&out, pres, twin(&out, &reference, pres).unwrap());
                shared += 1;
            } else {
                assert!(
                    matches!(r, Err(AlignError::NotPublished)),
                    "image {pres} : {r:?}"
                );
            }
        }
    }
    assert_eq!(ahead, 100);
    assert!(shared > 0);
}

/// Cause racine de l'instabilité du test précédent (Tâche 9b) : sur une erreur de lecture,
/// `index` (puits sans base) rendait la main avant que l'écrivain ait validé le dernier lot
/// d'unités ; deux requêtes successives lisaient deux états de la base. Au retour, tout ce
/// que l'indexation a envoyé est validé : rien ne change ensuite (écrivain ralenti pour que
/// l'écart soit certain).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn truncated_index_returns_with_its_units_committed() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    // Coupe au milieu de la 2e copie : la 1re est publiée (images clés de la 2e).
    let cut = (one.len() + one.len() / 2 / 188 * 188) as u64;
    let src = TruncatingSource::new(MemSource::new([one.clone(), one].concat()), cut);
    let workspace = Arc::new(Workspace::temporary().unwrap());
    let store = workspace
        .create_store(StoreOptions {
            commit_delay: Duration::from_millis(300),
            ..StoreOptions::default()
        })
        .unwrap();
    let out = TsIndex::new(PacketFormat::Ts188, src.len(), Arc::clone(&store));
    let r = index(
        &src,
        0,
        &out,
        &IndexOptions {
            chunk_size: 64 << 10,
            ..IndexOptions::default()
        },
        &mut VecSink::default(),
        &AtomicBool::new(false),
    );
    assert!(r.is_err());
    let read = || {
        (
            store.unit_horizon(0x101),
            store
                .units_overlapping(0x101, i64::MIN, i64::MAX)
                .unwrap()
                .len(),
        )
    };
    let at_return = read();
    store.flush().unwrap();
    assert_eq!(at_return, read());
    assert!(at_return.1 > 0, "{at_return:?}");
}

/// Deux jumelles dans la borne de multiplexage (boucle de 1,2 s, sans audio : la copie voisine
/// est à moins de 2 s de paquets) : refus, ambigu.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn two_twins_within_the_mux_limit_are_refused() {
    let one = two_videos();
    let idx = index_bytes([one.clone(), one].concat());
    assert_eq!(idx.segments(0x100).len(), 2);
    let n = published(&idx, 0x110);
    assert_eq!(n, 60);
    for pres in 0..n {
        let r = idx.aligned(0x110, pres);
        assert!(
            matches!(r, Err(AlignError::NoReferenceFrame)),
            "image {pres} : {r:?}"
        );
    }
}

/// Boucle courte (30 images, 1,2 s) dont la vidéo de référence 0x100 est multiplexée en
/// retard : copie 1 entrelacée, puis les copies 2 et 3 de 0x110, puis la copie 2 de 0x100. Rend
/// le flux et l'offset du début de la copie 2 de 0x100.
fn short_loop_late_reference() -> (Vec<u8>, usize) {
    let aus: Vec<OrigPes> = ts_tracks_pes().into_iter().take(30).collect();
    let mut packets: Vec<[u8; 188]> = Vec::new();
    packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), 0));
    packets.extend(psi_packets(
        PMT_PID,
        &pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x1B, 0x110, &[])]),
        0,
    ));
    let mut cc = [0u8; 2];
    let mut put = |packets: &mut Vec<[u8; 188]>, k: usize, p: &OrigPes| {
        let pid = [0x100, 0x110][k];
        let pkts = pes_packets(pid, cc[k], &pes_bytes(p.pts, p.dts, &p.payload), 184);
        cc[k] = cc[k].wrapping_add(pkts.len() as u8) & 0x0F;
        packets.extend(pkts);
    };
    for p in &aus {
        put(&mut packets, 0, p);
        put(&mut packets, 1, p);
    }
    for _ in 0..2 {
        for p in &aus {
            put(&mut packets, 1, p);
        }
    }
    let late = packets.len() * 188;
    for p in &aus {
        put(&mut packets, 0, p);
    }
    (packets.iter().flatten().copied().collect(), late)
}

/// Re-revue de la Tâche 6, tour 3 (I-A) : pendant l'indexation, la vraie jumelle (copie 2 de
/// 0x100) n'est pas encore publiée alors que celle de la copie 1, dans la borne, l'est : la
/// réponse est `NotPublished`, jamais l'image de la copie 1. Index complet : deux jumelles dans
/// la borne, refus.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn reference_not_yet_published_past_the_mux_limit_is_not_published() {
    let (data, late) = short_loop_late_reference();
    // Coupe au milieu de la copie 2 de 0x100 : son IDR est vu (la copie 1 est publiée), pas
    // l'image I suivante (rien de la copie 2 n'est publié).
    let cut = (late + (data.len() - late) / 2) as u64;
    let src = TruncatingSource::new(MemSource::new(data.clone()), cut);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let mut sink = VecSink::default();
    let r = index(
        &src,
        0,
        &out,
        &IndexOptions::default(),
        &mut sink,
        &AtomicBool::new(false),
    );
    assert!(r.is_err());
    assert!(!out.progress().complete);
    assert_eq!(published(&out, 0x100), 30);
    assert!(published(&out, 0x110) >= 60);
    let full = index_bytes(data);
    for d in 30..60 {
        let pres = pres_of(&out, 0x110, d);
        let r = out.aligned(0x110, pres);
        assert!(
            matches!(r, Err(AlignError::NotPublished)),
            "image {d} : {r:?}"
        );
        let r = full.aligned(0x110, pres_of(&full, 0x110, d));
        assert!(
            matches!(r, Err(AlignError::NoReferenceFrame)),
            "image {d} : {r:?}"
        );
    }
}

/// Une image sans PTS (PTS estimé, `pts_estimated`) n'est jamais une jumelle, de quelque côté
/// qu'elle soit, même si l'estimation tombe juste.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn estimated_pts_never_matches() {
    let k = consecutive_b(&ts_tracks_pes());
    let drop_pts = move |mut pes: Vec<OrigPes>| {
        pes[k].pts = None;
        pes[k].dts = None;
        pes
    };
    for (on_reference, data) in [
        (true, with_videos(drop_pts, |p| p)),
        (false, with_videos(|p| p, drop_pts)),
    ] {
        let idx = index_bytes(data);
        let (estimated, other) = if on_reference {
            (0x100, 0x110)
        } else {
            (0x110, 0x100)
        };
        let e = idx.au(estimated, k as u32).unwrap().unwrap();
        let o = idx.au(other, k as u32).unwrap().unwrap();
        assert!(e.pts_estimated && !o.pts_estimated);
        // L'estimation tombe juste : seul `pts_estimated` distingue les deux.
        assert_eq!(e.pts_raw, o.pts_raw);
        let pres = pres_of(&idx, 0x110, k as u32);
        let r = idx.aligned(0x110, pres);
        assert!(
            matches!(r, Err(AlignError::NoReferenceFrame)),
            "{on_reference} : {r:?}"
        );
    }
}

/// Revue de la Tâche 6, I2 : dans 0x100, l'image k reprend le PTS du flux X de l'image k − 1 ;
/// l'index rend l'une des deux unique à X + 1 (R20). L'image k de 0x110, de PTS du flux X + 1,
/// tombe sur ce PTS d'index relevé : elle est refusée, jamais appariée à cette image d'un autre
/// instant.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_frame_never_matches_a_raised_index_pts() {
    let mut original = Vec::new();
    let _ = rewrite_video_pes(
        &std::fs::read(corpus_file("ts_tracks")).unwrap(),
        0x100,
        |pes| {
            original.clone_from(&pes);
            pes
        },
    );
    let k = consecutive_b(&original);
    let x = original[k - 1].pts.unwrap();
    let data = with_videos(
        |mut pes| {
            pes[k].pts = Some(x);
            pes[k].dts = None;
            pes
        },
        |mut pes| {
            pes[k].pts = Some(x + 1);
            pes[k].dts = None;
            pes
        },
    );
    let idx = index_bytes(data);
    // L'index de 0x100 a bien relevé un PTS : X et X + 1 y sont tous deux, d'un PTS du flux X.
    let n = published(&idx, 0x100);
    let raised: Vec<u32> = (0..n)
        .filter(|&p| {
            let au = idx.au(0x100, decode_idx(&idx, 0x100, p)).unwrap().unwrap();
            au.pts_raw == x as i64
        })
        .collect();
    assert_eq!(raised.len(), 2, "{raised:?}");
    let pts: Vec<i64> = raised
        .iter()
        .map(|&p| index_pts(&idx, 0x100, p).unwrap())
        .collect();
    assert_eq!(pts[1], pts[0] + 1, "{pts:?}");
    let pres = (0..published(&idx, 0x110))
        .find(|&p| decode_idx(&idx, 0x110, p) == k as u32)
        .unwrap();
    let au = idx.au(0x110, k as u32).unwrap().unwrap();
    assert_eq!(au.pts_raw, x as i64 + 1);
    assert!(matches!(
        idx.aligned(0x110, pres),
        Err(AlignError::NoReferenceFrame)
    ));
}

/// C20 : `ts_tracks` privé d'un paquet de 0x101 : les trames sans instant qui suivent le trou
/// rendent `Partial` (avec leur nombre) toute image qu'elles peuvent recouvrir, jamais
/// `Complete` ; loin du trou, les images restent `Complete`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn unplaced_frames_make_the_image_partial() {
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let packets: Vec<&[u8]> = data.chunks(188).collect();
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let audio: Vec<usize> = (0..packets.len())
        .filter(|&i| pid(packets[i]) == 0x101)
        .collect();
    let starts: Vec<usize> = audio
        .iter()
        .copied()
        .filter(|&i| packets[i][1] & 0x40 != 0)
        .collect();
    let k = audio.iter().position(|&i| i == starts[10]).unwrap();
    let removed = audio[k + 1];
    let cut: Vec<u8> = packets
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != removed)
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    let idx = index_bytes(cut);
    let got = units(&idx, 0x101);
    let unplaced: Vec<&Unit> = got.iter().filter(|u| u.pts33.is_none()).collect();
    assert!(!unplaced.is_empty(), "aucune trame sans instant");
    // Instants des trames alignées qui encadrent les non placées.
    let first = unplaced[0].seq as usize;
    let last = unplaced[unplaced.len() - 1].seq as usize;
    let before = got[..first].iter().rev().find_map(|u| u.time).unwrap();
    let after = got[last + 1..].iter().find_map(|u| u.time).unwrap();
    let (mut partial, mut complete) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let tr = track(&al, 0x101);
        let end = al.time + al.duration;
        // L'image peut recouvrir une trame non placée : entre les deux trames qui les encadrent.
        if end > before && al.time < after {
            assert_eq!(tr.status, AlignStatus::Partial, "image {pres}");
            assert_eq!(tr.unplaced as usize, unplaced.len(), "image {pres}");
            partial += 1;
        } else if end + MARGIN_TICKS < before || al.time > after + MARGIN_TICKS {
            assert_eq!(tr.status, AlignStatus::Complete, "image {pres}");
            assert_eq!(tr.unplaced, 0);
            complete += 1;
        }
        // Les autres pistes ne sont pas touchées.
        assert_eq!(track(&al, 0x102).status, AlignStatus::Complete);
    }
    assert!(partial > 0 && complete > 0, "{partial} {complete}");
}

/// Indexation arrêtée (erreur de lecture aux trois quarts d'un flux de 60 s) : c'est terminal, l'index n'est
/// jamais `complete` et l'horizon reste figé ; au-delà de l'horizon, toute piste est `Partial`.
#[test]
fn stopped_indexing_stays_partial() {
    // 60 s (sur `ts_tracks`, 4 s, l'horizon reste sous la 1re image jusqu'à la fin : les unités
    // en attente le tiennent à plus de 4 s sous `hi`, rien ne serait `Complete` à comparer).
    let data = delayed_video_with_sections(1500);
    let full = index_bytes(data.clone());
    // Aux trois quarts : l'indexation s'arrête sur une erreur de lecture.
    let cut = data.len() as u64 * 3 / 4;
    let src = TruncatingSource::new(MemSource::new(data), cut);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    let r = index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false));
    assert!(r.is_err());
    assert!(!out.progress().complete);
    // Lots déjà envoyés validés : l'horizon lu ici est celui que voient les requêtes.
    out.store().flush().unwrap();
    let n = published(&out, 0x100);
    assert!(n > 0);
    let mut partial = 0;
    for pres in 0..n {
        let al = out.aligned(0x100, pres).unwrap();
        let end = al.time + al.duration + MAX_UNIT_TICKS;
        let mut beyond = false;
        for t in &al.tracks {
            let horizon = out.store().unit_horizon(t.pid);
            if horizon.is_none_or(|h| h.time < end) {
                assert_eq!(t.status, AlignStatus::Partial, "image {pres} {t:?}");
                beyond = true;
            }
        }
        partial += usize::from(beyond);
    }
    // La dernière image publiée est au-delà de l'horizon figé.
    assert!(partial > 0);
    let last = out.aligned(0x100, n - 1).unwrap();
    assert!(last.tracks.iter().all(|t| t.status == AlignStatus::Partial));
    // Sous l'horizon figé, une piste `Complete` rend les unités de l'index complet du fichier.
    let mut complete = 0;
    for pres in 0..n {
        let al = out.aligned(0x100, pres).unwrap();
        let fin = full.aligned(0x100, pres).unwrap();
        assert_eq!((al.time, al.duration), (fin.time, fin.duration));
        for t in al
            .tracks
            .iter()
            .filter(|t| t.status == AlignStatus::Complete)
        {
            assert_eq!(
                t.units,
                track(&fin, t.pid).units,
                "image {pres} {:#x}",
                t.pid
            );
            complete += 1;
        }
    }
    assert!(complete > 0, "aucune piste complète sous l'horizon figé");
}

/// Source qui demande l'annulation de l'indexation dès qu'une lecture atteint `at`.
struct CancelAt {
    inner: MemSource,
    at: u64,
    cancel: Arc<AtomicBool>,
}

impl ReadAt for CancelAt {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        if offset + buf.len() as u64 >= self.at {
            self.cancel.store(true, Ordering::SeqCst);
        }
        self.inner.read_at(offset, buf)
    }
}

/// Indexation de `ts_tracks` annulée à mi-fichier (M8-0, Tâche 7) : l'horizon de chaque piste,
/// dans son repère, est figé (rien ne le fait plus bouger, aucun n'est celui d'une indexation
/// finie) ; au-delà de lui, une piste est `Partial`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn stopped_index_freezes_track_horizons() {
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let src = CancelAt {
        // 60 % : la 1re moitié ne publie encore aucune image.
        at: data.len() as u64 * 6 / 10,
        inner: MemSource::new(data),
        cancel: Arc::clone(&cancel),
    };
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    assert!(index(&src, 0, &out, &opts, &mut sink, &cancel).is_err());
    assert!(!out.progress().complete);
    let pids: Vec<u16> = out.tracks().unwrap().iter().map(|r| r.pid).collect();
    assert_eq!(pids.len(), 7);
    let read = || {
        pids.iter()
            .map(|&p| out.store().unit_horizon(p))
            .collect::<Vec<_>>()
    };
    // Une annulation rend la main sans attendre l'écrivain : ce qui était envoyé est validé,
    // puis plus rien ne bouge.
    out.store().flush().unwrap();
    let at_return = read();
    std::thread::sleep(Duration::from_millis(100));
    out.store().flush().unwrap();
    assert_eq!(at_return, read(), "horizons qui bougent après l'arrêt");
    assert!(at_return.iter().any(Option::is_some), "{at_return:?}");
    assert!(
        at_return.iter().flatten().all(|h| h.time < i64::MAX),
        "{at_return:?}"
    );
    // Au-delà de l'horizon figé de sa piste, une piste est `Partial` ; en deçà, une piste
    // `Complete` rend les unités de l'index complet (une image en retard sur le PCR peut l'être).
    let full = index_file("ts_tracks");
    let n = published(&out, 0x100);
    assert!(n > 0, "{:?} {:?}", out.videos(), out.progress());
    let (mut partial, mut beyond, mut complete) = (0, 0, 0);
    for pres in 0..n {
        let al = out.aligned(0x100, pres).unwrap();
        let fin = full.aligned(0x100, pres).unwrap();
        let end = al.time + al.duration + MAX_UNIT_TICKS;
        assert_eq!(al.tracks.len(), 7);
        for t in &al.tracks {
            let horizon = pids
                .iter()
                .position(|&p| p == t.pid)
                .and_then(|i| at_return[i]);
            if horizon.is_none_or(|h| h.time < end) {
                assert_eq!(t.status, AlignStatus::Partial, "image {pres} {t:?}");
                partial += 1;
                beyond += usize::from(horizon.is_some());
            } else if t.status == AlignStatus::Complete {
                assert_eq!(
                    t.units,
                    track(&fin, t.pid).units,
                    "image {pres} {:#x}",
                    t.pid
                );
                complete += 1;
            }
        }
    }
    // Des pistes au-delà de leur horizon (et pas seulement sans horizon) et des pistes complètes.
    assert!(beyond > 0 && complete > 0, "{partial} {beyond} {complete}");
}

/// Source pas à pas : chaque lecture attend que la boucle d'observation ait fini un tour depuis
/// la lecture précédente (délai de garde [`Lockstep::GUARD`], jamais d'interblocage). Chaque bloc
/// lu est ainsi observé au moins une fois, quelle que soit la charge de la machine (une latence
/// fixe ne le garantissait pas).
struct Lockstep {
    inner: MemSource,
    /// Tours d'observation finis.
    rounds: AtomicU64,
    /// Tours vus à la lecture précédente.
    seen: AtomicU64,
}

impl Lockstep {
    const GUARD: Duration = Duration::from_secs(2);

    fn new(inner: MemSource) -> Self {
        Lockstep {
            inner,
            rounds: AtomicU64::new(0),
            seen: AtomicU64::new(0),
        }
    }

    fn round_done(&self) {
        self.rounds.fetch_add(1, Ordering::SeqCst);
    }
}

impl ReadAt for Lockstep {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        let seen = self.seen.load(Ordering::SeqCst);
        let t0 = Instant::now();
        while self.rounds.load(Ordering::SeqCst) <= seen && t0.elapsed() < Self::GUARD {
            std::thread::sleep(Duration::from_micros(200));
        }
        self.seen
            .store(self.rounds.load(Ordering::SeqCst), Ordering::SeqCst);
        self.inner.read_at(offset, buf)
    }
}

/// Important 1 (T9, tour 1) : `ts_tracks` sans ses PID audio (sous-titres, Teletext, SCTE-35 et
/// sections seulement : aucune traîne audio ne borne l'horizon), indexé pas à pas. À chaque
/// observation pendant l'indexation, toute piste `Complete` d'une image rend exactement les
/// unités de l'index complet : une section ou un PES encore à lire n'est jamais oublié.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn sparse_tracks_are_never_complete_too_early() {
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let data: Vec<u8> = data
        .chunks(188)
        .filter(|p| !AUDIO.contains(&pid(p)))
        .flatten()
        .copied()
        .collect();
    let src = Lockstep::new(MemSource::new(data));
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut seen: Vec<(u32, TrackUnits)> = Vec::new();
    let mut passes = 0;
    std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            let mut sink = VecSink::default();
            index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false))
        });
        while !h.is_finished() {
            let n = out
                .with_video(0x100, ma_ts::VideoIndex::published)
                .unwrap_or(0);
            if out.progress().complete {
                break;
            }
            for pres in 0..n {
                let al = out.aligned(0x100, pres).unwrap();
                seen.extend(
                    al.tracks
                        .into_iter()
                        .filter(|t| t.status == AlignStatus::Complete)
                        .map(|t| (pres, t)),
                );
            }
            passes += 1;
            src.round_done();
        }
        h.join().unwrap().unwrap();
    });
    assert!(out.progress().complete);
    assert!(passes > 1, "{passes}");
    assert!(
        seen.iter().any(|(_, t)| !t.units.is_empty()),
        "aucune piste complète non vide pendant l'indexation"
    );
    for (pres, t) in &seen {
        let fin = out.aligned(0x100, *pres).unwrap();
        assert_eq!(
            &t.units,
            &track(&fin, t.pid).units,
            "image {pres} {:#x}",
            t.pid
        );
    }
}

// ------------------------------------------------------------------ flux synthétique à délai vidéo

const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];

fn start_code(bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 1];
    v.extend_from_slice(bytes);
    v
}

/// AU MPEG-2 intra avec en-tête de séquence et GOP fermé (chaque image est un RAP).
fn mpeg2_intra(pad: usize) -> Vec<u8> {
    let mut v = Vec::new();
    let mut w = BitWriter::new();
    w.u(25, 0x0800);
    w.u(1, 1);
    w.u(1, 0);
    w.u(5, 0);
    let mut gop = vec![0xB8];
    gop.extend(w.finish());
    v.extend(start_code(&SH));
    v.extend(start_code(&SEQ_EXT));
    v.extend(start_code(&gop));
    let mut w = BitWriter::new();
    w.u(10, 5);
    w.u(3, 1);
    w.u(16, 0xFFFF);
    let mut pic = vec![0x00];
    pic.extend(w.finish());
    v.extend(start_code(&pic));
    let mut w = BitWriter::new();
    w.u(4, 8);
    w.u(16, 0xFFFF);
    w.u(2, 0);
    w.u(2, 3);
    w.u(8, 0x80);
    let mut pce = vec![0xB5];
    pce.extend(w.finish());
    v.extend(start_code(&pce));
    v.extend(start_code(&SLICE));
    v.extend(std::iter::repeat_n(0x55, pad));
    v
}

/// Vidéo MPEG-2 toute intra (0x100) dont le PTS a 2 s d'avance sur le PCR, et une section
/// SCTE-35 (0x1F4) toutes les 4 s : une section encore à lire arrive 2 s avant le PTS de la
/// vidéo lue au même moment, donc sous `hi` du préfixe publié, et la file est vide entre deux
/// sections (rien d'autre ne borne l'horizon).
fn delayed_video_with_sections(frames: u64) -> Vec<u8> {
    delayed_video(frames, Scte::Short)
}

/// Section SCTE-35 de 3 600 octets : 20 paquets.
fn long_section() -> Vec<u8> {
    let len: usize = 3600 - 3;
    let mut v = vec![0xFC, 0x30 | (len >> 8) as u8, (len & 0xFF) as u8];
    v.resize(3600, 0x42);
    v
}

/// Section SCTE-35 courte (20 octets).
const SHORT_SECTION: [u8; 20] = [
    0xFC, 0x30, 0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// Sections SCTE-35 du flux synthétique à délai vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scte {
    /// Une section courte toutes les 4 s.
    Short,
    /// Une section de 20 paquets toutes les 16 s, étalée sur 1 s.
    Long,
    /// Toutes les 16 s, un paquet à PUSI qui porte une section courte entière puis le début
    /// d'une section de 20 paquets (étalée sur 1 s).
    ShortThenLong,
    /// Comme `ShortThenLong`, avec un PCR à discontinuité (+100 s) au milieu de l'envoi de la 1re
    /// section longue.
    ShortThenLongWithJump,
    /// Une seule section longue, cassée : son 6e paquet manque, les 4 suivants arrivent, puis
    /// plus rien sur le PID.
    Broken,
    /// Une section courte (image 2), puis comme `Broken`.
    ShortThenBroken,
}

/// Paquets d'une section courte puis d'une section longue commencée dans le même paquet à PUSI.
fn short_then_long(cc: u8) -> Vec<[u8; 188]> {
    const PID: u16 = 0x1F4;
    let long = long_section();
    let mut first = vec![0u8];
    first.extend_from_slice(&SHORT_SECTION);
    let head = 183 - SHORT_SECTION.len();
    first.extend_from_slice(&long[..head]);
    let mut out = vec![packet(PID, true, cc, None, &first)];
    for (k, chunk) in long[head..].chunks(184).enumerate() {
        out.push(packet(
            PID,
            false,
            cc.wrapping_add(k as u8 + 1),
            None,
            chunk,
        ));
    }
    out
}

/// Vidéo MPEG-2 toute intra (0x100) dont le PTS a 2 s d'avance sur le PCR, et des sections
/// SCTE-35 (0x1F4) selon `scte` : une section encore à lire arrive 2 s avant le PTS de la vidéo
/// lue au même moment, donc sous `hi` du préfixe publié.
fn delayed_video(frames: u64, scte: Scte) -> Vec<u8> {
    const SCTE: u16 = 0x1F4;
    let mut packets: Vec<[u8; 188]> = Vec::new();
    packets.extend(psi_packets(0, &pat(1, 0, &[(1, PMT_PID)]), 0));
    packets.extend(psi_packets(
        PMT_PID,
        &pmt(1, 0, 0x100, &[], &[(0x02, 0x100, &[]), (0x86, SCTE, &[])]),
        0,
    ));
    let (mut cc_v, mut cc_s) = (0u8, 0u8);
    // Images de 6 Kio pour les sections longues : une lecture de 16 Kio couvre ~2,6 images, on
    // observe plusieurs fois pendant leur envoi (1 s).
    let au = mpeg2_intra(if scte == Scte::Short { 600 } else { 6000 });
    // Paquets de la section longue en cours d'envoi.
    let mut sending: Vec<[u8; 188]> = Vec::new();
    let mut sent = 0usize;
    let (mut jump, mut jumped) = (0u64, false);
    for i in 0..frames {
        let discontinuity = scte == Scte::ShortThenLongWithJump && !jumped && sent >= 10;
        if discontinuity {
            jumped = true;
            jump = 9_000_000;
        }
        let base = 90_000 + i * 3600;
        let af = AfSpec {
            discontinuity,
            random_access: false,
            pcr: Some(Pcr {
                base: base + jump,
                ext: 0,
            }),
        };
        packets.push(packet(0x100, false, cc_v, Some(af), &[]));
        let pkts = pes_packets(
            0x100,
            cc_v,
            &pes_bytes(Some(base + 180_000), None, &au),
            184,
        );
        cc_v = cc_v.wrapping_add(pkts.len() as u8) & 0x0F;
        packets.extend(pkts);
        if scte == Scte::Short {
            if i % 100 == 2 {
                let pkts = psi_packets(SCTE, &SHORT_SECTION, cc_s);
                cc_s = cc_s.wrapping_add(pkts.len() as u8) & 0x0F;
                packets.extend(pkts);
            }
            continue;
        }
        let broken = matches!(scte, Scte::Broken | Scte::ShortThenBroken);
        if scte == Scte::ShortThenBroken && i == 2 {
            // La piste a une unité, donc un segment et un horizon (M8-0, Tâche 7).
            let pkts = psi_packets(SCTE, &SHORT_SECTION, cc_s);
            cc_s = cc_s.wrapping_add(pkts.len() as u8) & 0x0F;
            packets.extend(pkts);
        }
        let begins = if broken { i == 200 } else { i % 400 == 200 };
        if begins {
            sending = match scte {
                Scte::Long | Scte::Broken | Scte::ShortThenBroken => {
                    psi_packets(SCTE, &long_section(), cc_s)
                }
                _ => short_then_long(cc_s),
            };
            assert_eq!(sending.len(), 20);
            cc_s = cc_s.wrapping_add(20) & 0x0F;
            if broken {
                sending.truncate(10);
                sending.remove(5);
            }
            sent = 0;
        }
        // Paquet k à l'image début + ⌊k × 25 / 20⌋ : 20 paquets sur 25 images (1 s).
        let start = (i - i % 400 + 200).min(i);
        while sent < sending.len() && (i - start) as usize >= sent * 25 / 20 {
            packets.push(sending[sent]);
            sent += 1;
        }
    }
    packets.iter().flatten().copied().collect()
}

/// Indexe `data` pas à pas et rend, pour la piste `pid`, les observations `Complete` faites
/// pendant l'indexation (les `window` dernières images publiées à chaque passage) et le nombre
/// d'observations non complètes ; l'index est complet au retour.
fn observe(data: Vec<u8>, pid: u16, window: u32) -> (TsIndex, Vec<(u32, TrackUnits)>, usize) {
    let src = LatencySource::new(MemSource::new(data), Duration::from_millis(2));
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut seen: Vec<(u32, TrackUnits)> = Vec::new();
    let mut partial = 0;
    std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            let mut sink = VecSink::default();
            index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false))
        });
        while !h.is_finished() && !out.progress().complete {
            let n = out
                .with_video(0x100, ma_ts::VideoIndex::published)
                .unwrap_or(0);
            for pres in n.saturating_sub(window)..n {
                let al = out.aligned(0x100, pres).unwrap();
                let t = track(&al, pid).clone();
                if t.status == AlignStatus::Complete {
                    seen.push((pres, t));
                } else {
                    partial += 1;
                }
            }
        }
        h.join().unwrap().unwrap();
    });
    assert!(out.progress().complete);
    (out, seen, partial)
}

/// Toute observation `Complete` rend les unités de l'index complet.
fn check_observed(out: &TsIndex, seen: &[(u32, TrackUnits)], pid: u16) {
    for (pres, t) in seen {
        let fin = out.aligned(0x100, *pres).unwrap();
        assert_eq!(&t.units, &track(&fin, pid).units, "image {pres}");
    }
}

/// Important 1 (T9, tour 1), cas qui ouvre la fenêtre : publication qui suit la lecture de près
/// (tout intra) et vidéo en avance de 2 s sur l'arrivée. Pendant l'indexation, une piste SCTE-35
/// `Complete` rend exactement les sections de l'index complet.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn sections_still_to_read_keep_the_image_partial() {
    let (out, seen, partial) = observe(delayed_video_with_sections(1500), 0x1F4, 100);
    assert!(partial > 0 && !seen.is_empty(), "{partial} {}", seen.len());
    check_observed(&out, &seen, 0x1F4);
}

/// N1 (T9, tour 2) : section de 20 paquets étalés sur 1 s, datée par l'arrivée de son 1er
/// paquet mais émise une fois complète. Pendant son assemblage, elle borne l'horizon : aucune
/// image où elle arrive n'est `Complete` sans elle.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn section_being_assembled_keeps_the_image_partial() {
    let (out, seen, partial) = observe(delayed_video(1500, Scte::Long), 0x1F4, 300);
    let sections = units(&out, 0x1F4);
    assert_eq!(sections.len(), 4);
    assert!(sections.iter().all(|u| u.size == 3600 && u.time.is_some()));
    assert!(partial > 0 && !seen.is_empty(), "{partial} {}", seen.len());
    // Une observation `Complete` au moins rend une section (sinon le test n'affirme rien).
    assert!(seen.iter().any(|(_, t)| !t.units.is_empty()));
    check_observed(&out, &seen, 0x1F4);
}

/// N1-bis (T9, tour 3) : un paquet à PUSI porte une section courte entière puis le début d'une
/// section de 20 paquets étalée sur 1 s. L'émission de la courte ne fait pas oublier la longue :
/// aucune image où elle arrive n'est `Complete` sans elle.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn section_started_after_another_in_the_same_packet_keeps_the_image_partial() {
    let (out, seen, partial) = observe(delayed_video(1500, Scte::ShortThenLong), 0x1F4, 300);
    let sections = units(&out, 0x1F4);
    assert_eq!(
        sections.iter().map(|u| u.size).collect::<Vec<_>>(),
        [20, 3600, 20, 3600, 20, 3600, 20, 3600]
    );
    // La courte et la longue commencent dans le même paquet : même arrivée.
    for pair in sections.chunks(2) {
        assert_eq!(pair[0].offset, pair[1].offset);
        assert_eq!(pair[0].pts33, pair[1].pts33);
    }
    assert!(partial > 0 && !seen.is_empty(), "{partial} {}", seen.len());
    assert!(
        seen.iter()
            .any(|(_, t)| t.units.iter().any(|u| u.size == 3600))
    );
    check_observed(&out, &seen, 0x1F4);
}

/// Instant d'arrivée recalculé : deux derniers PCR avant `offset` (spec §10.3).
fn arrival(pcrs: &[(u64, i64)], offset: u64) -> u64 {
    let k = pcrs.partition_point(|p| p.0 <= offset);
    let (o1, c1) = pcrs[k - 1];
    let (o0, c0) = pcrs[k - 2];
    let c = c1 + (offset - o1) as i64 * (c1 - c0) / (o1 - o0) as i64;
    (c.div_euclid(300) as u64) & MASK_33
}

/// N1-bis : une section dont l'assemblage traverse un PCR à discontinuité est datée par
/// l'arrivée de son début (base de temps d'avant le saut), jamais par l'horloge de son émission.
#[test]
fn section_keeps_the_time_base_of_its_start() {
    let idx = index_bytes(delayed_video(700, Scte::ShortThenLongWithJump));
    let all = idx.store().pcrs(0x100, 0, u64::MAX).unwrap();
    let pcrs: Vec<(u64, i64)> = all.iter().map(|p| (p.offset, p.pcr)).collect();
    assert!(all.iter().any(|p| p.discontinuity));
    let sections = units(&idx, 0x1F4);
    assert_eq!(sections.len(), 4);
    let long = &sections[1];
    assert_eq!(long.size, 3600);
    // Début avant le saut, fin après.
    let jump = all.iter().find(|p| p.discontinuity).unwrap().offset;
    assert!(long.offset < jump);
    let want = arrival(&pcrs, long.offset);
    let got = long.pts33.unwrap();
    assert!(got.abs_diff(want) <= 1, "{got} contre {want}");
    assert_eq!(sections[0].pts33, long.pts33);
}

/// N1-bis : section cassée (un paquet perdu), puis plus rien sur le PID ; l'assembleur l'abandonne
/// et son début n'est plus compté : l'horizon n'est pas figé à son arrivée.
#[test]
fn broken_section_never_freezes_the_horizon() {
    let data = delayed_video(1500, Scte::ShortThenBroken);
    // Arrêt aux trois quarts (≈ 45 s) : l'horizon reste celui de la dernière publication.
    let cut = data.len() as u64 * 3 / 4;
    let src = TruncatingSource::new(MemSource::new(data), cut);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    assert!(index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false)).is_err());
    out.store().flush().unwrap();
    assert_eq!(
        units(&out, 0x1F4).len(),
        1,
        "seule la section courte est émise, jamais la cassée"
    );
    assert!(sink.messages.iter().any(|m| m.id == "ts-psi-incomplete"));
    // Arrivée de son début : image 200 (PCR 90 000 + 200 × 3 600) ; l'horizon de la piste
    // (repère de la piste : arrivée de sa 1re section, son ancre) suit le PCR au-delà.
    let broken = 90_000 + 200 * 3600;
    let horizon = out.store().unit_horizon(0x1F4).unwrap();
    assert_eq!(horizon.seg, 0);
    assert!(
        horizon.time > broken + 20 * 90_000,
        "{horizon:?} figé près de {broken}"
    );
}

/// Index de `data` arrêté par une erreur de lecture à l'octet `cut`, base validée.
fn index_cut(data: Vec<u8>, cut: u64) -> TsIndex {
    let src = TruncatingSource::new(MemSource::new(data), cut);
    let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    assert!(index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false)).is_err());
    out.store().flush().unwrap();
    out
}

/// Offsets des paquets du PID `pid`.
fn packets_of(data: &[u8], pid: u16) -> Vec<u64> {
    data.chunks(188)
        .enumerate()
        .filter(|(_, p)| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]) == pid)
        .map(|(i, _)| i as u64 * 188)
        .collect()
}

/// Section cassée sur une piste sans aucune unité (M8-0, Tâche 7) : la piste a un horizon
/// `(0, MIN)` dont la position ne dépasse pas le début de la section tant qu'elle s'assemble, et
/// le dépasse une fois l'assembleur l'ayant abandonnée.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn broken_section_holds_the_offset_until_abandoned() {
    let data = delayed_video(1500, Scte::Broken);
    let scte = packets_of(&data, 0x1F4);
    assert_eq!(scte.len(), 9);
    let start = scte[0];
    // Coupé après son 3e paquet : en cours d'assemblage.
    let during = index_cut(data.clone(), scte[2] + 188);
    let h = during.store().unit_horizon(0x1F4).unwrap();
    assert_eq!((h.seg, h.time), (0, i64::MIN));
    assert!(h.offset <= start, "{h:?} au-delà de {start}");
    assert!(h.offset > 0);
    // Aux trois quarts : abandonnée, jamais émise ; la position la dépasse largement.
    let after = index_cut(data.clone(), data.len() as u64 * 3 / 4);
    assert!(units(&after, 0x1F4).is_empty(), "section cassée émise");
    let h = after.store().unit_horizon(0x1F4).unwrap();
    assert_eq!((h.seg, h.time), (0, i64::MIN));
    assert!(
        h.offset > scte[8] + 20 * 188 * 50,
        "{h:?} figé près de {start}"
    );
}

/// Piste de `ts_tracks` (0x105) avant sa 1re unité : son horizon `(0, MIN)` existe pendant
/// l'indexation et sa position avance avec la lecture.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn empty_track_offset_advances() {
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let len = data.len() as u64;
    let full = index_bytes(data.clone());
    // Indexation finie : position = fin du fichier.
    assert_eq!(full.store().unit_horizon(0x105).unwrap().offset, len);
    let first = units(&full, 0x105).first().map_or(len, |u| u.offset);
    assert!(first > 400_000, "{first}");
    let mut last = 0;
    for cut in [first * 3 / 10, first * 6 / 10, first * 9 / 10] {
        let out = index_cut(data.clone(), cut);
        assert_eq!(units(&out, 0x105), Vec::new());
        let h = out.store().unit_horizon(0x105).unwrap();
        assert_eq!((h.seg, h.time), (0, i64::MIN));
        assert!(h.offset > last && h.offset <= cut, "{h:?} {last} {cut}");
        last = h.offset;
    }
}

// ------------------------------------- chaque vidéo dans son repère (M8-0, spec §1 et §8)

const TWO: u16 = 0x110;
const TWO_AUDIO: u16 = 0x101;
/// Rang de décodage de la 1re image de 0x110 après sa rupture de PTS (`corpus/manifest.toml`,
/// `[file.two_videos]`).
const TWO_BREAK_DECODE_IDX: u32 = 525;

/// Trames audio de `ts_two_videos` vues par `ffprobe`.
fn two_videos_audio() -> Vec<ProbeStreamPacket> {
    ffprobe_stream_packets(&corpus_file("ts_two_videos"), TWO_AUDIO)
}

/// Les trames audio de `ffprobe` qui recouvrent `[raw, raw + d)` (PTS du flux sur 33 bits).
fn audio_overlapping_raw(want: &[ProbeStreamPacket], raw: i64, d: i64) -> Vec<u64> {
    want.iter()
        .filter_map(|p| {
            let pts33 = p.pts? as u64 & MASK_33;
            let off = wrap_diff(pts33, raw as u64 & MASK_33);
            (off < d && off + p.duration? > 0).then_some(pts33)
        })
        .collect()
}

/// `ts_two_videos` : pour chaque image publiée de 0x100 (25 i/s) et de 0x110 (50 i/s, décalée de
/// 1,5 s, PTS reculant de 10 s à l'image 525 en décodage), l'alignement est dans le repère de
/// l'image de la vidéo demandée : instant et durée de ses propres images, trames audio de `ffprobe`
/// qui recouvrent le PTS du flux de l'image, jointives et couvrant toute sa durée. Le statut est
/// `Complete`, sauf pour 0x110 à moins de 2 s de sa rupture (`Complete` ou `NearDiscontinuity`).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
#[ignore = "M8-0 Tâche 8"]
fn two_videos_each_aligned_in_its_own_frame() {
    let idx = index_file("ts_two_videos");
    let want = two_videos_audio();
    let mut near_checked = 0;
    for (video, count) in [(0x100, 500), (TWO, 1000)] {
        let segs = idx.segments(video);
        assert_eq!(segs.len(), if video == TWO { 2 } else { 1 }, "{segs:?}");
        assert_eq!(published(&idx, video), count);
        for pres in 0..count {
            let al = idx.aligned(video, pres).unwrap();
            let t = index_pts(&idx, video, pres).unwrap();
            let d = index_pts(&idx, video, pres + 1).map_or_else(
                || t - index_pts(&idx, video, pres - 1).unwrap(),
                |next| next - t,
            );
            assert_eq!(
                (al.video_pid, al.pres_idx, al.time, al.duration),
                (video, pres, t, d),
                "{video:#x} image {pres}"
            );
            let dec = decode_idx(&idx, video, pres);
            let raw = idx.au(video, dec).unwrap().unwrap().pts_raw;
            let tr = track(&al, TWO_AUDIO);
            assert_eq!(tr.rule, AlignRule::Overlap);
            let near = video == TWO
                && segs.windows(2).any(|w| {
                    (t - w[0].hi).abs() < MARGIN_TICKS || (t - w[1].lo).abs() < MARGIN_TICKS
                });
            if near {
                near_checked += 1;
                assert!(
                    matches!(
                        tr.status,
                        AlignStatus::Complete | AlignStatus::NearDiscontinuity { .. }
                    ),
                    "{video:#x} image {pres} : {:?}",
                    tr.status
                );
            } else {
                assert_eq!(tr.status, AlignStatus::Complete, "{video:#x} image {pres}");
                assert_eq!(tr.unplaced, 0, "{video:#x} image {pres}");
            }
            if tr.status != AlignStatus::Complete {
                continue;
            }
            let expected = audio_overlapping_raw(&want, raw, d);
            assert!(!expected.is_empty(), "{video:#x} image {pres}");
            assert_eq!(pts_set(tr), expected, "{video:#x} image {pres}");
            // Jointives, et la 1re commence au plus tard à l'image, la dernière finit au plus
            // tôt à sa fin : toute la durée de l'image est couverte.
            let span: Vec<(i64, i64)> = tr
                .units
                .iter()
                .map(|u| {
                    let s = wrap_diff(u.pts33.unwrap(), raw as u64 & MASK_33);
                    (s, s + i64::from(u.duration.unwrap()))
                })
                .collect();
            assert!(span[0].0 <= 0 && span[span.len() - 1].1 >= d, "{span:?}");
            assert!(span.windows(2).all(|w| w[0].1 == w[1].0), "{span:?}");
        }
    }
    assert!(near_checked > 0, "aucune image de 0x110 près de la rupture");
}

/// Après la rupture de 0x110, l'instant `time` de chaque trame audio rendue est dans le repère de
/// l'image de 0x110 : dans `[T − durée de la trame, T + D)`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
#[ignore = "M8-0 Tâche 8"]
fn two_videos_unit_time_is_in_the_chosen_video_frame() {
    let idx = index_file("ts_two_videos");
    let mut checked = 0;
    for pres in 0..published(&idx, TWO) {
        if decode_idx(&idx, TWO, pres) < TWO_BREAK_DECODE_IDX {
            continue;
        }
        let al = idx.aligned(TWO, pres).unwrap();
        let tr = track(&al, TWO_AUDIO);
        for u in &tr.units {
            let time = u
                .time
                .unwrap_or_else(|| panic!("image {pres} : trame sans instant {u:?}"));
            let frame = i64::from(u.duration.unwrap());
            assert!(
                (al.time - frame..al.time + al.duration).contains(&time),
                "image {pres} : instant {time} hors de [{} − {frame}, {})",
                al.time,
                al.time + al.duration
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{checked}");
}

/// Défaut 9b (réserve de la Tâche 9b de M7) : `ts_tracks` mis bout à bout avec `ts_tracks` privé de
/// sa vidéo 0x100. La seconde copie, sans aucune image de la vidéo, reprend les PTS de la
/// première : ses unités ne sont rattachées à aucune image de 0x100 et ne rendent aucune image
/// `Complete` à tort.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
#[ignore = "M8-0 Tâche 8"]
fn copied_portion_without_reference_lends_nothing() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let without_video: Vec<u8> = one
        .as_chunks::<188>()
        .0
        .iter()
        .filter(|p| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]) != 0x100)
        .flatten()
        .copied()
        .collect();
    let idx = index_bytes([one, without_video].concat());
    assert_eq!(published(&idx, 0x100), 100);
    // 2 s au débit moyen du fichier (`ts_tracks` dure 4 s) : en deçà de cette distance du raccord,
    // une image peut être `NearDiscontinuity`.
    let near_bytes = cut / 4 * 2;
    let mut far = 0;
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let pos = idx
            .au(0x100, decode_idx(&idx, 0x100, pres))
            .unwrap()
            .unwrap()
            .start
            .packet_offset;
        let is_far = cut - pos > near_bytes;
        for tr in &al.tracks {
            if let Some(u) = tr.units.iter().find(|u| u.offset >= cut) {
                panic!(
                    "image {pres} {:#x} : unité de la seconde copie {u:?}",
                    tr.pid
                );
            }
            if is_far {
                assert_eq!(
                    tr.status,
                    AlignStatus::Complete,
                    "image {pres} {:#x}",
                    tr.pid
                );
            } else {
                assert!(
                    matches!(
                        tr.status,
                        AlignStatus::Complete | AlignStatus::NearDiscontinuity { .. }
                    ),
                    "image {pres} {:#x} : {:?}",
                    tr.pid,
                    tr.status
                );
            }
        }
        if is_far {
            // Pas de réussite à vide : l'audio rendu couvre toute l'image.
            far += 1;
            let units = &track(&al, 0x101).units;
            let (first, last) = (units.first().unwrap(), units.last().unwrap());
            assert!(
                first.time.unwrap() <= al.time
                    && last.time.unwrap() + i64::from(last.duration.unwrap())
                        >= al.time + al.duration,
                "image {pres} : audio qui ne couvre pas l'image"
            );
        }
    }
    assert!(far >= 25, "{far} images loin du raccord");
}
