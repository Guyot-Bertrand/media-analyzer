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
use ma_core::{
    AlignRule, AlignStatus, Alignment, Pcr, TimeKind, TrackHorizon, TrackUnits, Unit, VecSink,
};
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

/// Condition nécessaire d'une piste `Complete` pendant l'indexation (spec M8-0 §6.3) : l'horizon
/// `horizon` de la piste `pid` couvre l'image `al` (rang `pres` de `video`). Si un segment de la piste
/// contient la position de l'image : (segment, instant) de l'horizon au-delà de la fin de la
/// fenêtre traduite dans ce segment plus `MAX_UNIT_TICKS` ; sinon, position de l'horizon au-delà
/// de celle de l'image plus l'écart de multiplexage. Débit inconnu : jamais.
fn horizon_covers(
    idx: &TsIndex,
    video: u16,
    al: &Alignment,
    pid: u16,
    horizon: Option<TrackHorizon>,
) -> bool {
    let (Some(h), Some(rate)) = (horizon, idx.ts_rate_bps()) else {
        return false;
    };
    let d = decode_idx(idx, video, al.pres_idx);
    let o = idx.au(video, d).unwrap().unwrap().start.packet_offset;
    let vseg = *segment_of(&idx.segments(video), d);
    let k = idx
        .store()
        .track_segments(pid)
        .unwrap()
        .into_iter()
        .find(|k| k.first_offset <= o && k.end_offset.is_none_or(|e| o < e));
    match k {
        Some(k) => {
            let delta = k.anchor - vseg.anchor + wrap_diff(vseg.anchor_raw33, k.anchor_raw33);
            let end = al.time + al.duration + delta + MAX_UNIT_TICKS;
            h.seg > k.seg || (h.seg == k.seg && h.time >= end)
        }
        None => h.offset >= o + rate / 4,
    }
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

/// Épissure (`ts_tracks` mis deux fois bout à bout : PTS et PCR reculent de 4 s ; la vidéo et
/// chaque piste audio ont deux segments qui couvrent les mêmes PTS bruts). Réécrit en M8-0
/// (Tâche 8, Ruling 7) : les unités ne sont plus jamais stockées « non alignées », l'ambiguïté
/// se calcule à la requête. Intention gardée :
///
/// - une trame rendue l'est dans le repère de l'image (segment de l'image, instant de son PTS
///   brut) et vient de la copie de l'image, jamais de l'autre ;
/// - près du raccord (à moins de l'écart de multiplexage, 2 s au débit médian), l'image peut être
///   `NearDiscontinuity` (trames de l'autre copie comptées non alignées), jamais `Complete` avec
///   une trame de l'autre copie ;
/// - loin du raccord, `Complete` avec exactement les trames de `ffprobe` qui recouvrent l'image.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn splice_never_aligns_a_unit_to_the_wrong_segment() {
    let path = corpus_file("ts_tracks");
    let one = std::fs::read(&path).unwrap();
    let cut = one.len() as u64;
    let idx = index_bytes([one.clone(), one].concat());
    let segs = idx.segments(0x100);
    assert_eq!(segs.len(), 2, "{segs:?}");
    let want: BTreeMap<u16, Vec<ProbeStreamPacket>> = AUDIO
        .iter()
        .map(|&pid| {
            assert_eq!(idx.store().track_segments(pid).unwrap().len(), 2);
            (pid, ffprobe_stream_packets(&path, pid))
        })
        .collect();
    // Écart de multiplexage : 2 s au débit TS médian.
    let skew = idx.ts_rate_bps().unwrap() / 4;
    let (mut complete, mut near) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let d = decode_idx(&idx, 0x100, pres);
        let s = segment_of(&segs, d);
        let au = idx.au(0x100, d).unwrap().unwrap();
        let o = au.start.packet_offset;
        for pid in AUDIO {
            let tr = track(&al, pid);
            for u in &tr.units {
                assert_eq!(
                    u.seg,
                    Some(s.seg),
                    "image {pres} {pid:#x} : mauvais segment"
                );
                let off = wrap_diff(u.pts33.unwrap(), au.pts_raw as u64 & MASK_33);
                assert_eq!(u.time, Some(al.time + off), "image {pres} {pid:#x}");
                // Jamais la mauvaise copie.
                assert_eq!(u32::from(u.offset >= cut), s.seg, "image {pres} {pid:#x}");
            }
            match tr.status {
                AlignStatus::Complete => {
                    let expected = audio_overlapping_raw(&want[&pid], au.pts_raw, al.duration);
                    assert_eq!(pts_set(tr), expected, "image {pres} {pid:#x}");
                    complete += 1;
                }
                AlignStatus::NearDiscontinuity { unaligned } => {
                    assert!(unaligned > 0);
                    assert!(o.abs_diff(cut) <= skew + 188 * 200, "image {pres} {pid:#x}");
                    near += 1;
                }
                AlignStatus::Partial => panic!("image {pres} {pid:#x} : Partial"),
            }
        }
    }
    assert!(complete > 0 && near > 0, "{complete} {near}");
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
    let video = ts
        .wait_first_frame(Duration::from_secs(60))
        .unwrap()
        .unwrap();
    let video = u16::try_from(video).unwrap();
    let idx = Arc::clone(ts.index());
    let last = published(&idx, video) - 1;
    let early = idx.aligned(video, last).unwrap();
    // Lus juste après la requête : l'horizon d'une piste ne recule jamais et `complete` ne
    // redevient jamais faux ; s'il ne couvre pas encore l'image (dans le repère de la piste), il
    // ne la couvrait pas pendant la requête.
    let complete = idx.progress().complete;
    assert!(!early.tracks.is_empty(), "pistes en mémoire (C18)");
    for t in &early.tracks {
        let horizon = idx.store().unit_horizon(t.pid);
        if !complete && !horizon_covers(&idx, video, &early, t.pid, horizon) {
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
    // Deuxième vidéo d'un programme : alignée dans son propre repère (M8-0), sans PCR ni
    // débit connu (index complet).
    let idx = index_bytes(two_videos());
    assert_eq!(idx.program_of_video(0x110), Some(1));
    assert!(published(&idx, 0x110) > 0);
    let al = idx.aligned(0x110, 0).unwrap();
    assert_eq!((al.video_pid, al.pres_idx), (0x110, 0));
    assert_eq!(al.time, index_pts(&idx, 0x110, 0).unwrap());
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

/// Rang de présentation dans 0x100 de l'image de même numéro de segment et de même PTS du flux
/// que l'image `pres` de 0x110 (les deux vidéos de ces multiplex ont les mêmes PES).
fn counterpart(idx: &TsIndex, by_pts: &BTreeMap<(u32, i64), u32>, pres: u32) -> Option<u32> {
    let d = decode_idx(idx, 0x110, pres);
    let seg = segment_of(&idx.segments(0x110), d).seg;
    let au = idx.au(0x110, d).unwrap().unwrap();
    by_pts.get(&(seg, au.pts_raw)).copied()
}

/// L'image `pres` de 0x110 est alignée dans son propre repère (instant et durée de ses propres
/// images, unités dans son repère) ; rend son alignement.
fn assert_own_frame(idx: &TsIndex, pres: u32) -> Alignment {
    let al = idx.aligned(0x110, pres).unwrap();
    assert_eq!((al.video_pid, al.pres_idx), (0x110, pres));
    assert_eq!(
        al.time,
        index_pts(idx, 0x110, pres).unwrap(),
        "image {pres}"
    );
    let seg = segment_of(&idx.segments(0x110), decode_idx(idx, 0x110, pres)).seg;
    for t in &al.tracks {
        assert!(
            t.units.iter().all(|u| u.seg == Some(seg)),
            "image {pres} : {t:?}"
        );
    }
    al
}

/// Vidéo secondaire d'un programme (M8-0 : chaque vidéo dans son propre repère, aucune vidéo de
/// référence) : 0x110 porte les mêmes PES que 0x100 ; chacune de ses images est alignée dans son
/// propre repère, et reçoit donc les mêmes instant, durée et pistes que l'image de même PTS de
/// 0x100.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_is_aligned_in_its_own_frame() {
    let idx = index_bytes(with_second_video(|p| p));
    assert_eq!(idx.program_of_video(0x110), Some(1));
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    let by_pts = by_segment_and_pts(&idx, 0x100);
    let mut units = 0;
    for pres in 0..n {
        let al = assert_own_frame(&idx, pres);
        let other = idx
            .aligned(0x100, counterpart(&idx, &by_pts, pres).unwrap())
            .unwrap();
        assert_eq!(
            (al.time, al.duration, &al.tracks),
            (other.time, other.duration, &other.tracks),
            "image {pres}"
        );
        assert!(al.tracks.len() >= 3, "{al:?}");
        assert!(
            al.tracks.iter().all(|t| t.status == AlignStatus::Complete),
            "{al:?}"
        );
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

/// Les unités rendues pour l'image `pres` de 0x110 viennent toutes de la copie `copy` (octets
/// `[copies[copy], copies[copy + 1])`) ; rend leur nombre.
fn units_from_copy(al: &Alignment, copies: &[u64], copy: usize) -> usize {
    let mut n = 0;
    for t in &al.tracks {
        for u in &t.units {
            assert!(
                (copies[copy]..copies[copy + 1]).contains(&u.offset),
                "image {} {:#x} : unité d'une autre copie que la {copy} : {u:?}",
                al.pres_idx,
                t.pid
            );
            n += 1;
        }
    }
    n
}

/// Épissure (le multiplex à deux vidéos mis deux fois bout à bout : chaque vidéo et chaque piste
/// ont deux segments qui couvrent les mêmes PTS du flux) : chaque image de 0x110 est alignée dans
/// son propre segment, avec les unités de sa copie, jamais de l'autre ; loin du raccord, ce sont
/// celles de l'image de même PTS de 0x100 dans la même copie.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_stays_in_its_segment() {
    let one = with_second_video(|p| p);
    let cut = one.len() as u64;
    let idx = index_bytes([one.clone(), one].concat());
    assert_eq!(idx.segments(0x100).len(), 2);
    assert_eq!(idx.segments(0x110).len(), 2);
    let by_pts = by_segment_and_pts(&idx, 0x100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 200);
    let segs = idx.segments(0x110);
    let skew = idx.ts_rate_bps().unwrap() / 4;
    let (mut second, mut units, mut same, mut far) = (0, 0, 0, 0);
    for pres in 0..n {
        let d = decode_idx(&idx, 0x110, pres);
        let seg = segment_of(&segs, d).seg;
        let al = assert_own_frame(&idx, pres);
        // Loin du raccord (à plus de l'écart, plus une marge de paquets) : tout est complet.
        let o = idx.au(0x110, d).unwrap().unwrap().start.packet_offset;
        if o.abs_diff(cut) > skew + 188 * 200 {
            far += 1;
            for t in &al.tracks {
                assert_eq!(t.status, AlignStatus::Complete, "image {pres} {:#x}", t.pid);
            }
        }
        units += units_from_copy(&al, &[0, cut, 2 * cut], seg as usize);
        let other = idx
            .aligned(0x100, counterpart(&idx, &by_pts, pres).unwrap())
            .unwrap();
        let complete = |a: &Alignment| a.tracks.iter().all(|t| t.status == AlignStatus::Complete);
        if complete(&al) && complete(&other) {
            assert_eq!(al.tracks, other.tracks, "image {pres}");
            same += 1;
        }
        if seg == 1 {
            second += 1;
            assert!(
                al.time > idx.aligned(0x100, 99).unwrap().time,
                "image {pres}"
            );
        }
    }
    assert_eq!(second, 100);
    // Loin des raccords (à plus de l'écart de multiplexage), les deux vidéos ont les mêmes
    // unités.
    assert!(units > 0 && same > 0 && far > 0, "{units} {same} {far}");
}

/// Jamais de partage entre programmes : dans un MPTS, chaque vidéo n'a que les pistes de son
/// propre programme.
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

/// Boucle (revue de la Tâche 6 de M7, I1) : 0x110 n'apparaît que dans la seconde copie ; son
/// segment 0 couvre les mêmes PTS du flux que le segment 0 des pistes (première copie). Les
/// unités de ses images sont choisies d'après la position dans le fichier : celles de la seconde
/// copie, jamais de la première, index complet comme pendant l'indexation (arrêtée au milieu,
/// puis aux trois quarts de la seconde copie).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn secondary_video_joining_late_is_matched_by_file_position() {
    let first = with_second_video(|_| Vec::new());
    let second = with_second_video(|p| p);
    let cut = first.len() as u64;
    let end = cut + second.len() as u64;
    let data = [first, second].concat();
    let idx = index_bytes(data.clone());
    assert_eq!(idx.segments(0x100).len(), 2);
    assert_eq!(idx.segments(0x110).len(), 1);
    assert_eq!(idx.segments(0x110)[0].seg, 0);
    let by_pts = by_segment_and_pts(&idx, 0x100);
    let n = published(&idx, 0x110);
    assert_eq!(n, 100);
    let mut units = 0;
    for pres in 0..n {
        let au = idx
            .au(0x110, decode_idx(&idx, 0x110, pres))
            .unwrap()
            .unwrap();
        // Même PTS du flux dans les deux copies de 0x100.
        assert!(by_pts.contains_key(&(0, au.pts_raw)), "image {pres}");
        assert!(by_pts.contains_key(&(1, au.pts_raw)), "image {pres}");
        let al = assert_own_frame(&idx, pres);
        units += units_from_copy(&al, &[0, cut, end], 1);
    }
    assert!(units > 0);
    // Pendant l'indexation, arrêtée au milieu de la seconde copie : jamais d'unité de la
    // première ; aux trois quarts : des unités rendues (pas de réussite à vide).
    for (stop, need) in [
        (cut + (end - cut) / 2, false),
        (cut + (end - cut) * 3 / 4, true),
    ] {
        let out = index_cut(data.clone(), stop);
        let mut units = 0;
        for pres in 0..published(&out, 0x110) {
            let al = out.aligned(0x110, pres).unwrap();
            units += units_from_copy(&al, &[0, cut, end], 1);
        }
        assert!(!need || units > 0, "{stop} : {units}");
    }
}

/// Cause racine de l'instabilité d'un ancien test du compromis de M7 (Tâche 9b de M7) : sur
/// une erreur de lecture, `index` (puits sans base) rendait la main avant que l'écrivain ait
/// validé le dernier lot d'unités ; deux requêtes successives lisaient deux états de la base.
/// Au retour, tout ce que l'indexation a envoyé est validé : rien ne change ensuite (écrivain
/// ralenti pour que l'écart soit certain).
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
        let mut beyond = false;
        for t in &al.tracks {
            let horizon = out.store().unit_horizon(t.pid);
            if !horizon_covers(&out, 0x100, &al, t.pid, horizon) {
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
        assert_eq!(al.tracks.len(), 7);
        for t in &al.tracks {
            let horizon = pids
                .iter()
                .position(|&p| p == t.pid)
                .and_then(|i| at_return[i]);
            if !horizon_covers(&out, 0x100, &al, t.pid, horizon) {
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

/// I1 (revue finale de M8-0) : `ts_tracks` mis bout à bout, indexation arrêtée à plusieurs
/// points de la 2e copie. Une piste `Complete` dans l'index arrêté l'est encore dans l'index
/// complet, avec les mêmes unités (spec §4 : un `Complete` ne change jamais). Le segment de la
/// 2e copie, encore ouvert, voit son `hi` monter : l'écarter par le temps « par le haut » n'est
/// pas définitif.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn complete_during_indexing_stays_complete_across_a_splice() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let data = [one.clone(), one].concat();
    let full = index_bytes(data.clone());
    let len = data.len() as u64;
    let mut complete = 0;
    for step in 20..40u64 {
        let cancel = Arc::new(AtomicBool::new(false));
        let src = CancelAt {
            at: len * step / 40,
            inner: MemSource::new(data.clone()),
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
        out.store().flush().unwrap();
        for pres in 0..published(&out, 0x100) {
            let al = out.aligned(0x100, pres).unwrap();
            let fin = full.aligned(0x100, pres).unwrap();
            for t in al
                .tracks
                .iter()
                .filter(|t| t.status == AlignStatus::Complete)
            {
                let f = track(&fin, t.pid);
                assert_eq!(
                    (&f.status, &f.units),
                    (&t.status, &t.units),
                    "arrêt à {step}/40, image {pres}, piste {:#x}",
                    t.pid
                );
                complete += 1;
            }
        }
    }
    assert!(complete > 0);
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
///
/// Le PCR de `ts_tracks` est porté par 0x100 : la seconde copie garde ses PCR dans des paquets
/// 0x100 réduits à leur champ d'adaptation (sans charge utile ; leur compteur de continuité
/// n'avance pas, ISO 13818-1 §2.4.3.3), cas réel d'une vidéo retirée dont le PCR reste : la
/// copie ouvre une nouvelle époque (spec M8-0 §6.1). Une copie sans aucun PCR ne se distingue
/// pas d'une suite (limite documentée dans le module `align`).
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn copied_portion_without_reference_lends_nothing() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let pid_of = |p: &[u8; 188]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    // Dernier compteur de continuité de 0x100 dans la première copie.
    let cc = one
        .as_chunks::<188>()
        .0
        .iter()
        .rfind(|p| pid_of(p) == 0x100)
        .map(|p| p[3] & 0x0F)
        .unwrap();
    let without_video: Vec<u8> = one
        .as_chunks::<188>()
        .0
        .iter()
        .filter_map(|p| {
            if pid_of(p) != 0x100 {
                return Some(*p);
            }
            // Champ d'adaptation avec PCR : gardé seul ; sinon le paquet disparaît.
            let has_af = p[3] & 0x20 != 0 && p[4] >= 7 && p[5] & 0x10 != 0;
            has_af.then(|| {
                let mut q = [0xFFu8; 188];
                q[..3].copy_from_slice(&[0x47, p[1] & 0x1F, p[2]]);
                q[3] = 0x20 | cc;
                q[4] = 183;
                q[5] = 0x10;
                q[6..12].copy_from_slice(&p[6..12]);
                q
            })
        })
        .flatten()
        .collect();
    let idx = index_bytes([one, without_video].concat());
    assert_eq!(published(&idx, 0x100), 100);
    // La copie ouvre une nouvelle époque, à sa 1re position de PCR.
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    assert!(epochs[1].first_offset >= cut, "{epochs:?}");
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

// ------------------------------------- pistes et vidéos qui apparaissent, bouclage (M8-0, Tâche 8)

fn pid_of(p: &[u8]) -> u16 {
    u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
}

/// Offset du `k`-ième paquet à PUSI (0 : le premier) du PID `pid`.
fn pusi_offset(data: &[u8], pid: u16, k: usize) -> u64 {
    let i = data
        .chunks(188)
        .enumerate()
        .filter(|(_, p)| pid_of(p) == pid && p[1] & 0x40 != 0)
        .nth(k)
        .unwrap()
        .0;
    i as u64 * 188
}

/// Flux du programme 1 de `ts_two_videos` (PCR sur 0x100) : `(stream_type, PID)`.
fn two_videos_streams(pids: &[u16]) -> Vec<(u8, u16, &'static [u8])> {
    pids.iter()
        .map(|&pid| (if pid == TWO_AUDIO { 0x03 } else { 0x1B }, pid, &[][..]))
        .collect()
}

/// `data` (programme 1, PMT d'un paquet sur `PMT_PID`) dont les PMT sont remplacées : avant
/// l'octet `at`, une PMT de version 0 qui déclare `before`, et aucun paquet du PID `late` ; à
/// partir de `at`, une PMT de version 1 qui déclare `after`. Rend le flux et la position de `at`
/// dans ce flux.
fn with_pmt_update(
    data: &[u8],
    at: u64,
    late: u16,
    before: &[(u8, u16, &[u8])],
    after: &[(u8, u16, &[u8])],
) -> (Vec<u8>, u64) {
    let mut out = Vec::with_capacity(data.len());
    let mut at_out = 0;
    for (i, p) in data.chunks(188).enumerate() {
        let early = (i as u64 * 188) < at;
        if i as u64 * 188 == at {
            at_out = out.len() as u64;
        }
        match pid_of(p) {
            PMT_PID => {
                // PMT d'un seul paquet, `pointer_field` nul.
                assert!(p[1] & 0x40 != 0 && p[4] == 0);
                let (version, streams) = if early { (0, before) } else { (1, after) };
                let pkts = psi_packets(PMT_PID, &pmt(1, version, 0x100, &[], streams), p[3] & 0x0F);
                assert_eq!(pkts.len(), 1);
                out.extend(pkts[0]);
            }
            pid if pid == late && early => {}
            _ => out.extend_from_slice(p),
        }
    }
    (out, at_out)
}

/// Décale de `shift` ticks (modulo 2^33) le PTS et le DTS de chaque PES du PID `pid`, en place
/// (en-tête PES entier dans le paquet à PUSI).
fn shift_pes_pts(data: &mut [u8], pid: u16, shift: u64) {
    for p in data.chunks_mut(188) {
        if pid_of(p) != pid || p[1] & 0x40 == 0 {
            continue;
        }
        let start = match (p[3] >> 4) & 3 {
            1 => 4,
            3 => 5 + usize::from(p[4]),
            _ => continue,
        };
        let h = &mut p[start..];
        assert_eq!(h[..3], [0, 0, 1]);
        let fields = match h[7] >> 6 {
            2 => 1,
            3 => 2,
            _ => 0,
        };
        for f in 0..fields {
            let b = &mut h[9 + 5 * f..14 + 5 * f];
            let v = u64::from(b[0] >> 1 & 7) << 30
                | u64::from(b[1]) << 22
                | u64::from(b[2] >> 1) << 15
                | u64::from(b[3]) << 7
                | u64::from(b[4] >> 1);
            let v = (v + shift) & MASK_33;
            b[0] = (b[0] & 0xF1) | ((v >> 29) as u8 & 0x0E);
            b[1] = (v >> 22) as u8;
            b[2] = ((v >> 14) as u8 & 0xFE) | 1;
            b[3] = (v >> 7) as u8;
            b[4] = ((v << 1) as u8 & 0xFE) | 1;
        }
    }
}

/// PTS bruts des unités de `units` qui recouvrent `[raw, raw + d)` (PTS du flux sur 33 bits).
fn units_overlapping_raw(units: &[Unit], raw: i64, d: i64) -> Vec<u64> {
    units
        .iter()
        .filter_map(|u| {
            let p = u.pts33?;
            let off = wrap_diff(p, raw as u64 & MASK_33);
            (off < d && off + i64::from(u.duration?) > 0).then_some(p)
        })
        .collect()
}

/// Durée de l'image `pres` de `video` : jusqu'à la suivante, sinon depuis la précédente.
fn frame_duration(idx: &TsIndex, video: u16, pres: u32) -> i64 {
    let t = index_pts(idx, video, pres).unwrap();
    index_pts(idx, video, pres + 1).map_or_else(
        || t - index_pts(idx, video, pres - 1).unwrap(),
        |next| next - t,
    )
}

/// Point d'attention 2 (spec M8-0 §6.3) : l'audio 0x101 n'apparaît qu'à 5 s, par une mise à
/// jour de PMT. Les images de 0x100 d'avant son 1er PTS n'ont aucune unité audio et sont
/// `Complete` une fois l'index complet ; les suivantes ont exactement les trames qui recouvrent
/// leur PTS du flux.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn track_appearing_mid_file_is_complete_before() {
    let data = std::fs::read(corpus_file("ts_two_videos")).unwrap();
    let at = pusi_offset(&data, 0x100, 125);
    let (data, at) = with_pmt_update(
        &data,
        at,
        TWO_AUDIO,
        &two_videos_streams(&[0x100, TWO]),
        &two_videos_streams(&[0x100, TWO, TWO_AUDIO]),
    );
    let idx = index_bytes(data);
    let audio = units(&idx, TWO_AUDIO);
    assert!(!audio.is_empty() && audio.iter().all(|u| u.offset >= at));
    let (mut before, mut with) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let al = idx.aligned(0x100, pres).unwrap();
        let d = frame_duration(&idx, 0x100, pres);
        assert_eq!(al.time, index_pts(&idx, 0x100, pres).unwrap());
        let raw = idx
            .au(0x100, decode_idx(&idx, 0x100, pres))
            .unwrap()
            .unwrap()
            .pts_raw;
        let tr = track(&al, TWO_AUDIO);
        assert_eq!(tr.status, AlignStatus::Complete, "image {pres}");
        let expected = units_overlapping_raw(&audio, raw, d);
        assert_eq!(pts_set(tr), expected, "image {pres}");
        if expected.is_empty() {
            before += 1;
        } else {
            with += 1;
        }
    }
    assert!(before >= 75 && with > 100, "{before} {with}");
}

/// Point d'attention 3 : `ts_tracks_wrap` dont l'audio 0x101 a 1 s d'avance (PTS + 1 s) :
/// son PTS boucle environ 1 s avant celui de la vidéo dans le fichier. Autour du bouclage de la
/// vidéo, les trames rendues sont celles de `ffprobe` (PTS décalés), situées 1 s plus tôt
/// dans le fichier, et couvrent toute l'image.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn mapping_survives_wrap_at_different_offsets() {
    const SHIFT: u64 = 90_000;
    let mut data = std::fs::read(corpus_file("ts_tracks_wrap")).unwrap();
    shift_pes_pts(&mut data, 0x101, SHIFT);
    let want: Vec<ProbeStreamPacket> =
        ffprobe_stream_packets(&corpus_file("ts_tracks_wrap"), 0x101)
            .into_iter()
            .map(|p| ProbeStreamPacket {
                pts: p.pts.map(|t| (t + SHIFT as i64).rem_euclid(WRAP)),
                ..p
            })
            .collect();
    let idx = index_bytes(data);
    // Bouclages dans le fichier : 1re trame audio de PTS plus petit que la précédente, 1re image
    // de PTS du flux au-delà de 2^33.
    let audio = units(&idx, 0x101);
    let audio_wrap = audio
        .windows(2)
        .find(|w| w[1].pts33.unwrap() < w[0].pts33.unwrap())
        .unwrap()[1]
        .offset;
    let video_wrap = (0..published(&idx, 0x100))
        .map(|d| idx.au(0x100, d).unwrap().unwrap())
        .filter(|a| a.pts_raw >= WRAP)
        .map(|a| a.start.packet_offset)
        .min()
        .unwrap();
    // ts_tracks : environ 500 000 octets par seconde.
    assert!(
        video_wrap > audio_wrap + 300_000,
        "{audio_wrap} {video_wrap}"
    );
    let (mut before, mut after) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let au = idx
            .au(0x100, decode_idx(&idx, 0x100, pres))
            .unwrap()
            .unwrap();
        if (au.pts_raw - WRAP).abs() > 90_000 {
            continue;
        }
        if au.pts_raw < WRAP {
            before += 1;
        } else {
            after += 1;
        }
        let al = idx.aligned(0x100, pres).unwrap();
        let tr = track(&al, 0x101);
        assert_eq!(tr.status, AlignStatus::Complete, "image {pres}");
        let expected = audio_overlapping_raw(&want, au.pts_raw, al.duration);
        assert!(!expected.is_empty(), "image {pres}");
        assert_eq!(pts_set(tr), expected, "image {pres}");
        // Dans le repère de l'image, jointives, couvrant toute sa durée.
        let first = &tr.units[0];
        let last = &tr.units[tr.units.len() - 1];
        assert!(first.time.unwrap() <= al.time, "image {pres}");
        assert!(
            last.time.unwrap() + i64::from(last.duration.unwrap()) >= al.time + al.duration,
            "image {pres}"
        );
        // Ces trames sont environ 1 s plus tôt dans le fichier que l'image.
        assert!(
            tr.units
                .iter()
                .all(|u| u.offset + 300_000 < au.start.packet_offset),
            "image {pres}"
        );
    }
    assert!(before > 0 && after > 0, "{before} {after}");
}

/// Point d'attention 4 : la vidéo 0x110 de `ts_two_videos` n'apparaît qu'à 5 s, par une mise à
/// jour de PMT. Ses premières images ont exactement les trames audio de `ffprobe` qui recouvrent
/// leur PTS du flux (même contrôle que `audio_overlap_matches_ffprobe`), dans leur propre repère.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn video_added_by_pmt_update_is_aligned() {
    let data = std::fs::read(corpus_file("ts_two_videos")).unwrap();
    let at = pusi_offset(&data, 0x100, 125);
    let (data, at) = with_pmt_update(
        &data,
        at,
        TWO,
        &two_videos_streams(&[0x100, TWO_AUDIO]),
        &two_videos_streams(&[0x100, TWO, TWO_AUDIO]),
    );
    let idx = index_bytes(data);
    assert_eq!(idx.program_of_video(TWO), Some(1));
    assert!(published(&idx, TWO) > 100);
    assert!(idx.au(TWO, 0).unwrap().unwrap().start.packet_offset >= at);
    let want = two_videos_audio();
    for pres in 0..50 {
        let al = idx.aligned(TWO, pres).unwrap();
        let d = frame_duration(&idx, TWO, pres);
        assert_eq!(
            (al.video_pid, al.pres_idx, al.time, al.duration),
            (TWO, pres, index_pts(&idx, TWO, pres).unwrap(), d)
        );
        let raw = idx
            .au(TWO, decode_idx(&idx, TWO, pres))
            .unwrap()
            .unwrap()
            .pts_raw;
        let tr = track(&al, TWO_AUDIO);
        assert_eq!(tr.status, AlignStatus::Complete, "image {pres}");
        let expected = audio_overlapping_raw(&want, raw, d);
        assert!(!expected.is_empty(), "image {pres}");
        assert_eq!(pts_set(tr), expected, "image {pres}");
    }
}

/// Spec M8-0 §6.3, statut 1 : des unités sans instant qui peuvent tomber dans l'image rendent la
/// piste `Partial`, même quand plusieurs candidats la rendent ambiguë (rien n'est rendu) :
/// `ts_tracks` mis bout à bout avec lui-même, un paquet audio de la fin de la 1re copie retiré.
/// Les dernières images de la 1re copie ont deux candidats audio (les deux copies, à moins de
/// l'écart l'une de l'autre) ; celles qui recouvrent les trames non placées sont `Partial`.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn untimed_units_keep_an_ambiguous_image_partial() {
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
    let k = audio
        .iter()
        .position(|&i| i == starts[starts.len() - 4])
        .unwrap();
    let removed = audio[k + 1];
    let first: Vec<u8> = packets
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != removed)
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    let cut = first.len() as u64;
    let idx = index_bytes([first, data.clone()].concat());
    let got = units(&idx, 0x101);
    let unplaced: Vec<&Unit> = got
        .iter()
        .filter(|u| u.pts33.is_none() && u.offset < cut)
        .collect();
    assert!(!unplaced.is_empty(), "aucune trame sans instant");
    let lo = unplaced[0].seq as usize;
    let hi = unplaced[unplaced.len() - 1].seq as usize;
    let before = got[..lo].iter().rev().find_map(|u| u.time).unwrap();
    let after = got[hi + 1..].iter().find_map(|u| u.time).unwrap();
    let mut partial = 0;
    for pres in 0..published(&idx, 0x100) {
        let d = decode_idx(&idx, 0x100, pres);
        if idx.au(0x100, d).unwrap().unwrap().start.packet_offset >= cut {
            continue;
        }
        let al = idx.aligned(0x100, pres).unwrap();
        let tr = track(&al, 0x101);
        if al.time + al.duration > before && al.time < after {
            assert_eq!(tr.status, AlignStatus::Partial, "image {pres}");
            assert!(tr.unplaced > 0, "image {pres}");
            partial += 1;
        }
    }
    assert!(partial > 0, "aucune image sur les trames non placées");
}

/// Fenêtre des unités sans instant bornée par la position (spec M8-0 §6.3) : `ts_tracks` dont
/// l'audio 0x101 s'arrête tôt, sa dernière PES abîmée (trames sans instant en fin de piste).
/// Après l'indexation, une image à moins de l'écart de ces trames est `Partial` ; une image plus
/// loin est `Complete`, pas `Partial` pour toujours.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn trailing_untimed_unit_bounds_partial_by_position() {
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
    let k = audio.iter().position(|&i| i == starts[2]).unwrap();
    let removed = audio[k + 1];
    let kept: Vec<u8> = packets
        .iter()
        .enumerate()
        .filter(|&(i, p)| i != removed && !(pid(p) == 0x101 && i >= starts[3]))
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    let idx = index_bytes(kept);
    let got = units(&idx, 0x101);
    let last = got.last().unwrap();
    assert!(
        last.pts33.is_none(),
        "dernière trame avec instant : {last:?}"
    );
    let x = last.offset;
    let skew = idx.ts_rate_bps().unwrap() / 4;
    let (mut near, mut far) = (0, 0);
    for pres in 0..published(&idx, 0x100) {
        let d = decode_idx(&idx, 0x100, pres);
        let o = idx.au(0x100, d).unwrap().unwrap().start.packet_offset;
        let al = idx.aligned(0x100, pres).unwrap();
        let tr = track(&al, 0x101);
        if o.abs_diff(x) <= skew && al.time >= last_time(&got) {
            assert_eq!(tr.status, AlignStatus::Partial, "image {pres}");
            near += 1;
        } else if o > x + skew {
            assert_eq!(tr.status, AlignStatus::Complete, "image {pres}");
            assert_eq!(tr.unplaced, 0, "image {pres}");
            far += 1;
        }
    }
    assert!(near > 0 && far > 0, "{near} {far} x {x} skew {skew}");
}

/// Instant de la dernière unité horodatée.
fn last_time(units: &[Unit]) -> i64 {
    units.iter().rev().find_map(|u| u.time).unwrap()
}
