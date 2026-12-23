//! Unités horodatées des pistes autres que la vidéo (spec M2b §3.2, §10.3, §10.5) : trames audio
//! comparées à `ffprobe`, PES de sous-titres et de Teletext, sections SCTE-35 et privées, instant
//! d'arrivée interpolé sur le PCR, repère de l'index, file d'attente bornée, robustesse.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use ma_bits::BitWriter;
use ma_core::{AudioCodec, Pcr, TimeKind, TrackHorizon, TrackKind, Unit, UnitKind, VecSink};
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_testkit::{corpus_file, ffprobe_stream_packets};
use ma_ts::testutil::{
    AfSpec, descriptor, packet, pat, pes_bytes, pes_bytes_with_id, pes_packets, pmt, psi_packets,
};
use ma_ts::{
    IndexOptions, MARGIN_TICKS, MESSAGES, PacketFormat, PacketScanner, TsIndex, detect_format,
    index, probe,
};
use proptest::prelude::*;

const MASK_33: u64 = (1 << 33) - 1;
const WRAP: i64 = 1 << 33;

// ------------------------------------------------------------------ indexation

/// Index complet de `data` (en mémoire) et ses messages.
fn index_bytes(data: Vec<u8>, opts: &IndexOptions) -> (TsIndex, VecSink) {
    let (format, start) = detect_format(&data).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(data);
    let out = TsIndex::for_test(format, src.len());
    let mut sink = VecSink::default();
    index(
        &src,
        start as u64,
        &out,
        opts,
        &mut sink,
        &AtomicBool::new(false),
    )
    .unwrap();
    (out, sink)
}

fn index_file(name: &str) -> (TsIndex, VecSink) {
    index_bytes(
        std::fs::read(corpus_file(name)).unwrap(),
        &IndexOptions::default(),
    )
}

/// Unités validées du PID, par rang.
fn units(idx: &TsIndex, pid: u16) -> Vec<Unit> {
    idx.store().units(u32::from(pid), 0..u64::MAX).unwrap()
}

/// PTS de présentation (flux, modulo 2^33) de l'image `pres` de la vidéo `pid`.
fn video_pts33(idx: &TsIndex, pid: u16, pres: u32) -> u64 {
    let d = idx
        .with_video(pid, |v| v.decode_idx_of(pres))
        .flatten()
        .unwrap();
    idx.au(pid, d).unwrap().unwrap().pts_raw.rem_euclid(WRAP) as u64
}

/// Paquets à PUSI du PID dans le fichier.
fn pusi_count(path: &Path, pid: u16) -> usize {
    let (src, format, start) = probe(path).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut n = 0;
    while let Some(p) = sc.next(&mut sink).unwrap() {
        n += usize::from(p.packet.header.pid == pid && p.packet.header.pusi);
    }
    n
}

/// Trames d'un PID audio égales aux paquets `ffprobe` : PTS (modulo 2^33), taille, durée, et
/// `Pts` pour la 1re trame de chaque PES (`pos` connu), `Derived` sinon.
fn check_frames(name: &str, idx: &TsIndex, pid: u16, duration: u32) {
    let got = units(idx, pid);
    let want = ffprobe_stream_packets(&corpus_file(name), pid);
    assert!(want.len() > 50, "{name} {pid:#x} : {} paquets", want.len());
    assert_eq!(got.len(), want.len(), "{name} {pid:#x} : nombre de trames");
    for (k, (u, p)) in got.iter().zip(&want).enumerate() {
        let at = format!("{name} {pid:#x} trame {k}");
        assert_eq!(u.seq, k as u64, "{at}");
        assert_eq!(u.kind, UnitKind::AudioFrame, "{at}");
        assert_eq!(u.pts33, p.pts.map(|t| t as u64 & MASK_33), "{at}");
        assert_eq!(u.size, p.size, "{at}");
        assert_eq!(u.duration, Some(duration), "{at}");
        assert!(!u.damaged, "{at}");
        let kind = if p.pos.is_some() {
            TimeKind::Pts
        } else {
            TimeKind::Derived
        };
        assert_eq!(u.time_kind, kind, "{at}");
    }
}

/// Unités horodatées dans le repère de leur piste : `time = anchor + wrap_diff(pts33,
/// anchor_raw33)` de leur segment de piste, dans ses bornes, et `seg_hint == seg`.
fn check_in_track_frame(idx: &TsIndex, pid: u16) {
    let segs = idx.store().track_segments(u32::from(pid)).unwrap();
    for u in units(idx, pid) {
        let (Some(t), Some(seg), Some(p)) = (u.time, u.seg, u.pts33) else {
            panic!("{pid:#x} unité {} sans instant : {u:?}", u.seq);
        };
        let s = segs.iter().find(|s| s.seg == seg).unwrap();
        let d = (p.wrapping_sub(s.anchor_raw33) & MASK_33) as i64;
        let d = if d >= 1 << 32 { d - WRAP } else { d };
        assert_eq!(t, s.anchor + d, "{pid:#x} unité {}", u.seq);
        assert!((s.lo..=s.hi).contains(&t), "{pid:#x} unité {}", u.seq);
        assert_eq!(u.seg_hint, seg, "{pid:#x} unité {}", u.seq);
        assert!(u.offset >= s.first_offset);
        assert!(s.end_offset.is_none_or(|e| u.offset < e));
    }
}

// ------------------------------------------------------------------ corpus

#[test]
fn audio_frames_match_ffprobe() {
    let (idx, sink) = index_file("ts_tracks");
    check_frames("ts_tracks", &idx, 0x101, 2160);
    check_frames("ts_tracks", &idx, 0x102, 2880);
    check_frames("ts_tracks", &idx, 0x103, 1920);
    for pid in [0x101, 0x102, 0x103] {
        check_in_track_frame(&idx, pid);
    }
    assert!(
        sink.messages.iter().all(|m| m.id != "ts-audio-resync"),
        "{:?}",
        sink.messages
    );
    let (idx, _) = index_file("ts_ref");
    check_frames("ts_ref", &idx, 0x101, 1920);
    check_frames("ts_ref", &idx, 0x102, 2880);
}

#[test]
fn tracks_follow_the_pmt() {
    let (idx, _) = index_file("ts_tracks");
    let tracks = idx.tracks().unwrap();
    let got: Vec<(u32, u16, u8, TrackKind, UnitKind)> = tracks
        .iter()
        .map(|t| (t.pid, t.program, t.stream_type, t.kind, t.unit))
        .collect();
    assert_eq!(
        got,
        [
            (
                0x101,
                1,
                0x03,
                TrackKind::Audio(Some(AudioCodec::MpegAudio)),
                UnitKind::AudioFrame
            ),
            (
                0x102,
                1,
                0x81,
                TrackKind::Audio(Some(AudioCodec::Ac3)),
                UnitKind::AudioFrame
            ),
            (
                0x103,
                1,
                0x11,
                TrackKind::Audio(Some(AudioCodec::AacLatm)),
                UnitKind::AudioFrame
            ),
            (0x104, 1, 0x06, TrackKind::Subtitles, UnitKind::Pes),
            (0x105, 1, 0x06, TrackKind::Teletext, UnitKind::Pes),
            (0x106, 1, 0x05, TrackKind::Data, UnitKind::Section),
            (0x1F4, 1, 0x86, TrackKind::Scte35, UnitKind::Section),
        ]
    );
    // Écrites aussi en base.
    assert_eq!(idx.store().tracks().unwrap(), tracks);
    assert_eq!(idx.reference_video(1), Some(0x100));
    assert_eq!(idx.reference_video(2), None);
}

#[test]
fn subtitle_and_teletext_units_are_pes() {
    let (idx, _) = index_file("ts_tracks");
    let subs = units(&idx, 0x104);
    assert_eq!(subs.len(), 4);
    for (u, frame) in subs.iter().zip([10, 35, 60, 85]) {
        assert_eq!(u.kind, UnitKind::Pes);
        assert_eq!(u.time_kind, TimeKind::Pts);
        assert_eq!(
            u.pts33,
            Some(video_pts33(&idx, 0x100, frame)),
            "image {frame}"
        );
        assert!(u.size > 0);
    }
    let tt = units(&idx, 0x105);
    assert_eq!(tt.len(), 2);
    assert_eq!(tt[0].kind, UnitKind::Pes);
    assert_eq!(tt[0].time_kind, TimeKind::Pts);
    assert_eq!(tt[0].pts33, Some(video_pts33(&idx, 0x100, 50)));
    assert_eq!(tt[1].time_kind, TimeKind::Arrival);
    assert!(tt[1].pts33.is_some());
    for pid in [0x104, 0x105] {
        check_in_track_frame(&idx, pid);
    }
}

/// Instant d'arrivée recalculé : deux derniers PCR avant `offset` (spec §10.3).
fn arrival(pcrs: &[(u64, i64)], offset: u64) -> u64 {
    let k = pcrs.partition_point(|p| p.0 <= offset);
    assert!(k >= 1, "aucun PCR avant {offset}");
    let (o1, c1) = pcrs[k - 1];
    let c = if k >= 2 {
        let (o0, c0) = pcrs[k - 2];
        if o1 > o0 && c1 > c0 {
            c1 + (offset - o1) as i64 * (c1 - c0) / (o1 - o0) as i64
        } else {
            c1
        }
    } else {
        c1
    };
    (c.div_euclid(300) as u64) & MASK_33
}

#[test]
fn scte35_sections_have_arrival_time() {
    let path = corpus_file("ts_tracks");
    let (idx, _) = index_file("ts_tracks");
    let pcr_pid = idx.structure().programs[0].pcr_pid.unwrap();
    let pcrs: Vec<(u64, i64)> = idx
        .store()
        .pcrs(pcr_pid, 0, u64::MAX)
        .unwrap()
        .iter()
        .map(|p| (p.offset, p.pcr))
        .collect();
    let scte = units(&idx, 0x1F4);
    assert_eq!(scte.len(), pusi_count(&path, 0x1F4));
    assert!(scte.len() >= 3);
    for u in &scte {
        assert_eq!(u.kind, UnitKind::Section);
        assert_eq!(u.time_kind, TimeKind::Arrival);
        let want = arrival(&pcrs, u.offset);
        let got = u.pts33.unwrap();
        assert!(got.abs_diff(want) <= 1, "{got} contre {want}");
        assert!(!u.damaged);
    }
    let private = units(&idx, 0x106);
    assert_eq!(private.len(), 1);
    assert_eq!(private[0].kind, UnitKind::Section);
    assert_eq!(private[0].time_kind, TimeKind::Arrival);
    check_in_track_frame(&idx, 0x1F4);
}

#[test]
fn all_programs_have_units() {
    let name = "mpts_tracks";
    let (idx, _) = index_file(name);
    let structure = idx.structure();
    let mut audio = 0;
    for prog in &structure.programs {
        assert!(idx.reference_video(prog.number).is_some());
        for es in &prog.streams {
            if es.stream_type == 0x03 || es.stream_type == 0x04 {
                check_frames(name, &idx, es.pid, 2160);
                check_in_track_frame(&idx, es.pid);
                audio += 1;
            }
        }
    }
    assert_eq!(audio, 3);
}

/// `ts_tracks` privé d'un paquet de 0x101 au milieu de son 10e PES : rang du paquet retiré et
/// offset (dans le flux réduit) du PUSI du PES suivant.
fn without_one_audio_packet() -> (Vec<u8>, usize, u64) {
    let data = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let packets: Vec<&[u8]> = data.chunks(188).collect();
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let pusi = |p: &[u8]| p[1] & 0x40 != 0;
    let audio: Vec<usize> = (0..packets.len())
        .filter(|&i| pid(packets[i]) == 0x101)
        .collect();
    let starts: Vec<usize> = audio
        .iter()
        .copied()
        .filter(|&i| pusi(packets[i]))
        .collect();
    // 10e PES : son 2e paquet (le PES en compte au moins 3).
    let k = audio.iter().position(|&i| i == starts[10]).unwrap();
    assert!(audio[k + 2] < starts[11]);
    let removed = audio[k + 1];
    let mut out = Vec::with_capacity(data.len());
    for (i, p) in packets.iter().enumerate() {
        if i != removed {
            out.extend_from_slice(p);
        }
    }
    // Le paquet retiré précède le PUSI suivant : celui-ci recule d'un paquet.
    (out, removed, (starts[11] as u64 - 1) * 188)
}

#[test]
fn lost_audio_packet_damages_one_frame_and_reanchors() {
    let (data, removed, next_pusi) = without_one_audio_packet();
    let (idx, sink) = index_bytes(data, &IndexOptions::default());
    assert!(
        sink.messages
            .iter()
            .any(|m| m.id == "ts-cc-gap" && m.pid == Some(0x101)),
        "{:?}",
        sink.messages
    );
    let got = units(&idx, 0x101);
    let want = ffprobe_stream_packets(&corpus_file("ts_tracks"), 0x101);
    // Aucune trame perdue : la trame touchée couvre les octets restants jusqu'à la suivante.
    assert_eq!(got.len(), want.len());
    let damaged: Vec<usize> = (0..got.len()).filter(|&k| got[k].damaged).collect();
    assert_eq!(damaged.len(), 1, "{damaged:?}");
    let d = damaged[0];
    // La trame touchée commence avant le paquet retiré, dans le 10e PES.
    assert!(got[d].offset < removed as u64 * 188);
    // Trames du même PES après le trou : non placées ; puis le PES suivant repart au PTS.
    let next = (d + 1..got.len())
        .find(|&k| got[k].time_kind == TimeKind::Pts)
        .unwrap();
    assert!(next > d + 1, "aucune trame après le trou dans le PES");
    assert_eq!(
        got[next].offset, next_pusi,
        "la reprise est au PUSI du 11e PES"
    );
    for u in &got[d + 1..next] {
        assert_eq!((u.pts33, u.time_kind, u.time), (None, TimeKind::None, None));
    }
    // À partir du PES suivant : les mêmes trames que le fichier d'origine.
    let tail = got.len() - next;
    for (u, p) in got[next..].iter().zip(&want[want.len() - tail..]) {
        assert_eq!(
            u.pts33,
            p.pts.map(|t| t as u64 & MASK_33),
            "trame {}",
            u.seq
        );
        assert_eq!(u.size, p.size);
        assert!(u.time.is_some());
    }
    // Les PES qui précèdent sont intacts.
    for (u, p) in got[..d].iter().zip(&want) {
        assert_eq!(u.pts33, p.pts.map(|t| t as u64 & MASK_33));
    }
}

#[test]
fn audio_pts_wrap_matches_ffprobe() {
    let name = "ts_tracks_wrap";
    let (idx, _) = index_file(name);
    for (pid, duration) in [(0x101, 2160), (0x102, 2880), (0x103, 1920)] {
        check_frames(name, &idx, pid, duration);
        check_in_track_frame(&idx, pid);
        let got = units(&idx, pid);
        assert!(
            got.windows(2).any(|w| w[1].pts33 < w[0].pts33),
            "{pid:#x} : pas de bouclage"
        );
        assert!(
            got.windows(2).all(|w| w[1].time > w[0].time),
            "{pid:#x} : instants non croissants"
        );
    }
}

// ------------------------------------------------------------------ flux synthétiques

const PMT_PID: u16 = 0x1000;
const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];
/// En-tête MPEG-1 couche II, 32 kb/s, 48 kHz : trame de 96 octets, 1152 échantillons.
const MP2_HEADER: [u8; 4] = [0xFF, 0xFD, 0x14, 0xC4];
const MP2_BYTES: usize = 96;
const MP2_TICKS: u64 = 2160;

fn start_code(bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 1];
    v.extend_from_slice(bytes);
    v
}

/// AU MPEG-2 : I (1) avec en-tête de séquence et GOP fermé, ou P (2), image entière.
fn mpeg2_au(pct: u64) -> Vec<u8> {
    let mut v = Vec::new();
    if pct == 1 {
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
    }
    let mut w = BitWriter::new();
    w.u(10, 5);
    w.u(3, pct);
    w.u(16, 0xFFFF);
    if pct >= 2 {
        w.u(4, 7);
    }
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
    v.extend([0x55; 200]);
    v
}

/// `n` trames MP2 de 96 octets.
fn mp2_frames(n: usize) -> Vec<u8> {
    let mut f = MP2_HEADER.to_vec();
    f.resize(MP2_BYTES, 0x11);
    f.repeat(n)
}

/// Flux TS en construction (compteurs de continuité par PID).
#[derive(Default)]
struct Ts {
    packets: Vec<[u8; 188]>,
    cc: BTreeMap<u16, u8>,
}

impl Ts {
    fn next_cc(&mut self, pid: u16, n: usize) -> u8 {
        let cc = self.cc.entry(pid).or_insert(0);
        let first = *cc;
        *cc = cc.wrapping_add(n as u8) & 0x0F;
        first
    }

    fn psi(&mut self, pid: u16, section: &[u8]) {
        let cc = self.next_cc(pid, 0);
        let p = psi_packets(pid, section, cc);
        self.next_cc(pid, p.len());
        self.packets.extend(p);
    }

    fn tables(&mut self, pcr: u16, streams: &[(u8, u16, &[u8])]) {
        self.psi(0, &pat(1, 0, &[(1, PMT_PID)]));
        self.psi(PMT_PID, &pmt(1, 0, pcr, &[], streams));
    }

    /// PES complet (`stream_id`) sur `pid`.
    fn pes(&mut self, pid: u16, stream_id: u8, pts: Option<u64>, es: &[u8]) {
        let cc = self.next_cc(pid, 0);
        let p = pes_packets(
            pid,
            cc,
            &pes_bytes_with_id(stream_id, pts, None, es, 0),
            184,
        );
        self.next_cc(pid, p.len());
        self.packets.extend(p);
    }

    fn video(&mut self, pid: u16, pts: u64, pct: u64) {
        let cc = self.next_cc(pid, 0);
        let p = pes_packets(pid, cc, &pes_bytes(Some(pts), None, &mpeg2_au(pct)), 184);
        self.next_cc(pid, p.len());
        self.packets.extend(p);
    }

    fn pcr(&mut self, pid: u16, base: u64) {
        let cc = self.next_cc(pid, 0);
        let af = AfSpec {
            discontinuity: false,
            random_access: false,
            pcr: Some(Pcr { base, ext: 0 }),
        };
        self.packets.push(packet(pid, false, cc, Some(af), &[]));
    }

    fn bytes(&self) -> Vec<u8> {
        self.packets.iter().flatten().copied().collect()
    }
}

#[test]
fn unrecognized_audio_falls_back_to_pes() {
    const AC4: u16 = 0x110;
    let ac4 = descriptor(0x7F, &[0x15]);
    let mut ts = Ts::default();
    ts.tables(0x100, &[(0x02, 0x100, &[]), (0x06, AC4, &ac4)]);
    for i in 0..12u64 {
        ts.pcr(0x100, 90_000 + i * 3600);
        ts.video(0x100, 90_000 + i * 3600, if i % 6 == 0 { 1 } else { 2 });
        if i % 4 == 1 {
            ts.pes(AC4, 0xBD, Some(90_000 + i * 3600), &[0x42; 300]);
        }
    }
    let (idx, _) = index_bytes(ts.bytes(), &IndexOptions::default());
    let tracks = idx.tracks().unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(
        (tracks[0].pid, tracks[0].kind, tracks[0].unit),
        (u32::from(AC4), TrackKind::Audio(None), UnitKind::Pes)
    );
    let got = units(&idx, AC4);
    assert_eq!(got.len(), 3);
    for (u, i) in got.iter().zip([1u64, 5, 9]) {
        assert_eq!(u.kind, UnitKind::Pes);
        assert_eq!(u.time_kind, TimeKind::Pts);
        assert_eq!(u.pts33, Some(90_000 + i * 3600));
        assert_eq!(u.size, 300);
        assert_eq!(u.duration, None);
    }
}

/// Programme sans vidéo : unités horodatées dans le repère de leur piste (spec M8-0 §6.1), PTS
/// déroulé à travers le bouclage.
#[test]
fn units_of_a_program_without_video_are_timed() {
    const AUDIO: u16 = 0x101;
    let mut ts = Ts::default();
    ts.tables(AUDIO, &[(0x03, AUDIO, &[])]);
    // 10 PES de 4 trames, PTS à partir de 2^33 − 10 000 (bouclage) ; PCR sur le PID audio.
    let first = (1u64 << 33) - 10_000;
    for i in 0..10u64 {
        let pts = (first + i * 4 * MP2_TICKS) & MASK_33;
        ts.pes(AUDIO, 0xC0, Some(pts), &mp2_frames(4));
    }
    // Octets parasites puis reprise : `ts-audio-resync`.
    let mut garbage = vec![0x00; 37];
    garbage.extend(mp2_frames(4));
    ts.pes(AUDIO, 0xC0, None, &garbage);
    let (idx, sink) = index_bytes(ts.bytes(), &IndexOptions::default());
    assert_eq!(idx.reference_video(1), None);
    let got = units(&idx, AUDIO);
    assert_eq!(got.len(), 44);
    for (k, u) in got[..40].iter().enumerate() {
        let k = k as u64;
        assert_eq!(
            u.pts33,
            Some((first + k * MP2_TICKS) & MASK_33),
            "trame {k}"
        );
        let kind = if k.is_multiple_of(4) {
            TimeKind::Pts
        } else {
            TimeKind::Derived
        };
        assert_eq!(u.time_kind, kind);
        let t = (first + k * MP2_TICKS) as i64;
        assert_eq!((u.time, u.seg, u.seg_hint), (Some(t), Some(0), 0));
        assert_eq!(u.duration, Some(MP2_TICKS as u32));
    }
    let resync: Vec<_> = sink
        .messages
        .iter()
        .filter(|m| m.id == "ts-audio-resync")
        .collect();
    assert_eq!(resync.len(), 1, "{:?}", sink.messages);
    assert_eq!(resync[0].pid, Some(AUDIO));
    assert_eq!(
        resync[0].params,
        [
            ("pid", ma_core::Param::Pid(AUDIO)),
            ("skipped", ma_core::Param::UInt(37))
        ]
    );
}

/// Vidéo sans RAP (rien de publié avant la fin) : les unités n'attendent aucune vidéo, toutes
/// horodatées dans le repère de leur piste, en un seul segment.
#[test]
fn units_never_wait_for_the_video() {
    const AUDIO: u16 = 0x101;
    const FRAMES: usize = 100_000;
    const PER_PES: usize = 25;
    let mut ts = Ts::default();
    ts.tables(0x100, &[(0x02, 0x100, &[]), (0x03, AUDIO, &[])]);
    // Vidéo sans RAP (images P seules, moins de 4 096) : rien n'est publié avant la fin.
    for i in 0..100u64 {
        ts.pcr(0x100, 90_000 + i * 3600);
        ts.video(0x100, 90_000 + i * 3600, 2);
    }
    // 100 000 trames (2 400 s) à partir du début de la vidéo.
    for i in 0..(FRAMES / PER_PES) as u64 {
        let pts = 90_000 + i * PER_PES as u64 * MP2_TICKS;
        if i % 16 == 0 {
            ts.pcr(0x100, pts);
        }
        ts.pes(AUDIO, 0xC0, Some(pts & MASK_33), &mp2_frames(PER_PES));
    }
    let opts = IndexOptions {
        chunk_size: 1 << 20,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let (idx, _) = index_bytes(ts.bytes(), &opts);
    let got = units(&idx, AUDIO);
    assert_eq!(got.len(), FRAMES);
    assert!(got.iter().all(|u| u.seg == Some(0) && u.pts33.is_some()));
    assert!(got.windows(2).all(|w| w[1].time > w[0].time));
    check_in_track_frame(&idx, AUDIO);
    assert_eq!(
        idx.store().track_segments(u32::from(AUDIO)).unwrap().len(),
        1
    );
}

#[test]
fn units_are_resolved_while_indexing() {
    // Avec une vidéo à RAP : unités et horizon publiés au fil de l'indexation.
    const AUDIO: u16 = 0x101;
    let mut ts = Ts::default();
    ts.tables(0x100, &[(0x02, 0x100, &[]), (0x03, AUDIO, &[])]);
    for i in 0..2_000u64 {
        let pts = 90_000 + i * 3600;
        ts.pcr(0x100, pts);
        ts.video(0x100, pts, if i % 25 == 0 { 1 } else { 2 });
        if i % 3 == 0 {
            // 5 trames de 2160 = 3 images de 3600.
            ts.pes(AUDIO, 0xC0, Some(pts), &mp2_frames(5));
        }
    }
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let data = ts.bytes();
    let len = data.len() as u64;
    let (idx, _) = index_bytes(data, &opts);
    let got = units(&idx, AUDIO);
    assert_eq!(got.len(), 667 * 5);
    check_in_track_frame(&idx, AUDIO);
    // Indexation finie : tout le dernier segment de la piste est définitif, jusqu'à la fin du
    // fichier.
    let horizon = idx.store().unit_horizon(u32::from(AUDIO)).unwrap();
    assert_eq!(
        horizon,
        TrackHorizon {
            seg: 0,
            time: i64::MAX,
            offset: len,
        }
    );
    assert_eq!(MARGIN_TICKS, 180_000);
}

#[test]
fn catalog_is_complete() {
    let def = MESSAGES.iter().find(|d| d.id == "ts-audio-resync").unwrap();
    assert_eq!(def.params, ["pid", "skipped"]);
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
}

/// TS synthétique avec vidéo, audio MP2, sous-titres, SCTE-35, données en sections et PCR.
fn tracks_ts() -> Vec<u8> {
    let subs = descriptor(0x59, &[b'f', b'r', b'a', 0x10, 0, 1, 0, 1]);
    let mut ts = Ts::default();
    ts.tables(
        0x100,
        &[
            (0x02, 0x100, &[]),
            (0x03, 0x101, &[]),
            (0x06, 0x104, &subs),
            (0x86, 0x1F4, &[]),
            (0x05, 0x106, &[]),
            (0x06, 0x107, &[]),
        ],
    );
    for i in 0..40u64 {
        let pts = 90_000 + i * 3600;
        ts.pcr(0x100, pts);
        ts.video(0x100, pts, if i % 10 == 0 { 1 } else { 2 });
        ts.pes(0x101, 0xC0, Some(pts), &mp2_frames(2));
        if i % 7 == 0 {
            ts.pes(0x104, 0xBD, Some(pts), &[0x20, 0x00, 0x0F, 0x80]);
            ts.psi(
                0x1F4,
                &[
                    0xFC, 0x30, 0x11, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            );
            ts.psi(0x106, &ma_ts::testutil::section(0x80, 1, 0, b"MA"));
            ts.pes(0x107, 0xBD, None, &[1, 2, 3]);
        }
    }
    ts.bytes()
}

#[test]
fn synthetic_tracks_have_their_units() {
    let (idx, _) = index_bytes(tracks_ts(), &IndexOptions::default());
    let unit_of = |pid| {
        idx.tracks()
            .unwrap()
            .iter()
            .find(|t| t.pid == pid)
            .map(|t| t.unit)
    };
    assert_eq!(unit_of(0x106), Some(UnitKind::Section));
    // Données en PES (`00 00 01` au 1er PUSI).
    assert_eq!(unit_of(0x107), Some(UnitKind::Pes));
    assert_eq!(units(&idx, 0x101).len(), 80);
    assert_eq!(units(&idx, 0x104).len(), 6);
    assert_eq!(units(&idx, 0x1F4).len(), 6);
    assert_eq!(units(&idx, 0x106).len(), 6);
    assert_eq!(units(&idx, 0x107).len(), 6);
    assert!(
        units(&idx, 0x107)
            .iter()
            .all(|u| u.time_kind == TimeKind::Arrival)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn index_with_tracks_never_panics(
        flips in prop::collection::vec((any::<usize>(), any::<u8>()), 0..64),
        drops in prop::collection::vec(any::<usize>(), 0..8),
        cut in any::<usize>(),
    ) {
        let mut data = tracks_ts();
        let packets = data.len() / 188;
        for d in drops {
            let p = d % packets;
            data[p * 188..(p + 1) * 188].fill(0);
            data[p * 188] = 0x47;
            data[p * 188 + 1] = 0x1F;
            data[p * 188 + 2] = 0xFF;
            data[p * 188 + 3] = 0x10;
        }
        for (at, v) in flips {
            let at = at % data.len();
            data[at] ^= v;
        }
        data.truncate(cut % (data.len() + 1));
        let src = MemSource::new(data);
        let out = TsIndex::for_test(PacketFormat::Ts188, src.len());
        let opts = IndexOptions {
            chunk_size: 16 << 10,
            publish_every: Duration::ZERO,
            ..IndexOptions::default()
        };
        let mut sink = VecSink::default();
        let _ = index(&src, 0, &out, &opts, &mut sink, &AtomicBool::new(false));
        let _ = out.store().flush();
        for t in out.tracks().unwrap() {
            let u = out.store().units(t.pid, 0..u64::MAX).unwrap();
            prop_assert!(u.iter().enumerate().all(|(k, u)| u.seq == k as u64));
        }
    }
}

/// `ts_tracks` bout à bout (PTS et PCR qui reculent de 4 s) : chaque unité horodatée l'est dans
/// le segment de piste de sa copie, jamais dans l'autre.
#[test]
fn back_to_back_units_are_never_aligned_at_random() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let data = [one.clone(), one].concat();
    let (idx, _) = index_bytes(data, &IndexOptions::default());
    for pid in [0x101, 0x102, 0x103] {
        let got = units(&idx, pid);
        for u in &got {
            let copy = u32::from(u.offset >= cut);
            assert_eq!(
                u.seg_hint, copy,
                "{pid:#x} unité {} : mauvaise copie",
                u.seq
            );
            let Some(seg) = u.seg else {
                // Sans instant : trame abîmée au raccord seulement.
                assert!(u.offset.abs_diff(cut) < 2_000_000, "{pid:#x} {u:?}");
                continue;
            };
            assert_eq!(seg, copy, "{pid:#x} unité {} : mauvaise copie", u.seq);
        }
        for copy in [0, 1] {
            assert!(
                got.iter().any(|u| u.seg == Some(copy)),
                "{pid:#x} copie {copy}"
            );
        }
        check_in_track_frame(&idx, pid);
    }
}

/// PID des pistes de `ts_tracks`.
const TS_TRACKS_PIDS: [u16; 7] = [0x101, 0x102, 0x103, 0x104, 0x105, 0x106, 0x1F4];

#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn track_segments_of_ts_tracks() {
    let (idx, _) = index_file("ts_tracks");
    for pid in TS_TRACKS_PIDS {
        let segs = idx.store().track_segments(u32::from(pid)).unwrap();
        assert_eq!(segs.len(), 1, "{pid:#x} : {segs:?}");
        let s = segs[0];
        let got = units(&idx, pid);
        assert_eq!(
            (s.pid, s.seg, s.end_offset),
            (u32::from(pid), 0, None),
            "{pid:#x}"
        );
        assert_eq!(s.first_offset, got[0].offset, "{pid:#x}");
        let times: Vec<i64> = got.iter().filter_map(|u| u.time).collect();
        assert_eq!(s.lo, *times.iter().min().unwrap(), "{pid:#x}");
        assert_eq!(s.hi, *times.iter().max().unwrap(), "{pid:#x}");
        // 1er segment : ancré au PTS brut de sa 1re unité horodatée.
        let first = got.iter().find(|u| u.pts33.is_some()).unwrap();
        assert_eq!(
            (s.anchor_raw33, s.anchor),
            (first.pts33.unwrap(), first.pts33.unwrap() as i64),
            "{pid:#x}"
        );
        check_in_track_frame(&idx, pid);
    }
}

#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn track_segments_of_concatenated_copies() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let data = [one.clone(), one].concat();
    let (idx, _) = index_bytes(data, &IndexOptions::default());
    // La 2e copie ouvre une époque PCR au 1er PCR qu'elle porte (ses 3 premiers paquets sont
    // SDT, PAT et PMT).
    let epochs = idx.epochs(1);
    assert_eq!(epochs.len(), 2, "{epochs:?}");
    let e1 = epochs[1].first_offset;
    assert!((cut..cut + 16 * 188).contains(&e1), "{e1} contre {cut}");
    for pid in TS_TRACKS_PIDS {
        let segs = idx.store().track_segments(u32::from(pid)).unwrap();
        let got = units(&idx, pid);
        if pid == 0x106 {
            // Section privée : une seule unité dans tout le fichier (dans la 1re copie ; la
            // section identique de la 2e copie n'en donne pas d'autre) : un segment, borné par la
            // fin de son époque.
            assert_eq!(got.len(), 1);
            assert!(got[0].offset < cut);
            assert_eq!(segs.len(), 1);
            assert_eq!(segs[0].end_offset, Some(e1));
            continue;
        }
        assert_eq!(segs.len(), 2, "{pid:#x} : {segs:?}");
        let second = got.iter().find(|u| u.offset >= cut).unwrap();
        assert_eq!(segs[1].first_offset, second.offset, "{pid:#x}");
        // Fin du 1er segment : la fin de son époque (1er PCR de la 2e copie), avant la 1re
        // unité de la piste dans la 2e copie ; rien de la 1re copie au-delà.
        assert_eq!(segs[0].end_offset, Some(e1.min(second.offset)), "{pid:#x}");
        assert!(segs[0].end_offset.unwrap() >= cut, "{pid:#x}");
        assert_eq!(segs[1].end_offset, None, "{pid:#x}");
        assert!(segs[1].anchor > segs[0].hi, "{pid:#x}");
        check_in_track_frame(&idx, pid);
    }
}

/// Deux copies de `ts_tracks` bout à bout, le 1er PES de 0x101 de la 2e copie déplacé en tête
/// de celle-ci, avant son 1er PCR (audio multiplexé en avance) : la nouvelle base vue par
/// l'audio dans l'ancienne époque n'ouvre qu'un segment, reporté dans la nouvelle époque.
#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn audio_ahead_of_the_new_epoch_pcr_gives_two_segments() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let cut = one.len() as u64;
    let pid = |p: &[u8]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let packets: Vec<&[u8]> = one.chunks(188).collect();
    let first_pcr = packets
        .iter()
        .position(|p| pid(p) == 0x100 && p[3] & 0x20 != 0 && p[4] > 0 && p[5] & 0x10 != 0)
        .unwrap();
    let audio: Vec<usize> = (0..packets.len())
        .filter(|&i| pid(packets[i]) == 0x101)
        .collect();
    assert!(audio[0] > first_pcr);
    let starts: Vec<usize> = audio
        .iter()
        .copied()
        .filter(|&i| packets[i][1] & 0x40 != 0)
        .collect();
    // 1er PES de 0x101 : ses paquets, du 1er PUSI au suivant exclu.
    let moved: Vec<usize> = audio.iter().copied().filter(|&i| i < starts[1]).collect();
    let mut second: Vec<u8> = moved.iter().flat_map(|&i| packets[i].to_vec()).collect();
    for (i, p) in packets.iter().enumerate() {
        if !moved.contains(&i) {
            second.extend_from_slice(p);
        }
    }
    let data = [one.clone(), second].concat();
    let (idx, _) = index_bytes(data, &IndexOptions::default());
    let e1 = idx.epochs(1)[1].first_offset;
    let got = units(&idx, 0x101);
    let early = got.iter().find(|u| u.offset >= cut).unwrap();
    assert!(early.offset < e1, "{} contre {e1}", early.offset);
    let segs = idx.store().track_segments(0x101).unwrap();
    assert_eq!(segs.len(), 2, "{segs:?}");
    assert_eq!(segs[1].first_offset, early.offset);
    assert_eq!(segs[0].end_offset, Some(early.offset));
    assert_eq!(segs[1].end_offset, None);
    for u in &got {
        assert_eq!(u.seg_hint, u32::from(u.offset >= cut), "{u:?}");
    }
    check_in_track_frame(&idx, 0x101);
}

/// Section sur plusieurs paquets : datée par les deux derniers PCR avant son début, même si des
/// PCR (de débit différent) arrivent pendant qu'elle se termine.
#[test]
fn multi_packet_section_arrives_at_its_start() {
    const SCTE: u16 = 0x1F4;
    let mut ts = Ts::default();
    ts.tables(0x100, &[(0x02, 0x100, &[]), (0x86, SCTE, &[])]);
    ts.pcr(0x100, 100_000);
    let o0 = ts.packets.len() - 1;
    ts.video(0x100, 100_000, 1);
    ts.pcr(0x100, 101_000);
    let o1 = ts.packets.len() - 1;
    // Section courte de 500 octets : 3 paquets, avec deux PCR très rapides entre eux.
    let mut body = vec![0xFC, 0x31, 0xF1];
    body.resize(500, 0x42);
    let cc = ts.next_cc(SCTE, 0);
    let pkts = psi_packets(SCTE, &body, cc);
    ts.next_cc(SCTE, pkts.len());
    assert_eq!(pkts.len(), 3);
    let start = ts.packets.len();
    ts.packets.push(pkts[0]);
    ts.pcr(0x100, 900_000);
    ts.packets.push(pkts[1]);
    ts.pcr(0x100, 1_800_000);
    ts.packets.push(pkts[2]);
    let (idx, _) = index_bytes(ts.bytes(), &IndexOptions::default());
    let got = units(&idx, SCTE);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].offset, start as u64 * 188);
    assert_eq!(got[0].size, 500);
    let pcrs = [
        (o0 as u64 * 188, 100_000 * 300),
        (o1 as u64 * 188, 101_000 * 300),
    ];
    assert_eq!(got[0].pts33, Some(arrival(&pcrs, got[0].offset)));
}

/// PES dont un paquet manque : unité `damaged` ; le PES suivant est intact.
#[test]
fn pes_with_a_lost_packet_is_damaged() {
    const SUBS: u16 = 0x104;
    let subs = descriptor(0x59, &[b'f', b'r', b'a', 0x10, 0, 1, 0, 1]);
    let mut ts = Ts::default();
    ts.tables(0x100, &[(0x02, 0x100, &[]), (0x06, SUBS, &subs)]);
    for i in 0..3u64 {
        ts.pcr(0x100, 90_000 + i * 3600);
        ts.video(0x100, 90_000 + i * 3600, 1);
        ts.pes(SUBS, 0xBD, Some(90_000 + i * 3600), &[0x20; 600]);
    }
    // 2e paquet du 2e PES de sous-titres retiré.
    let pid = |p: &[u8; 188]| u16::from(p[1] & 0x1F) << 8 | u16::from(p[2]);
    let pusi: Vec<usize> = (0..ts.packets.len())
        .filter(|&i| pid(&ts.packets[i]) == SUBS && ts.packets[i][1] & 0x40 != 0)
        .collect();
    ts.packets.remove(pusi[1] + 1);
    let (idx, _) = index_bytes(ts.bytes(), &IndexOptions::default());
    let got = units(&idx, SUBS);
    assert_eq!(got.len(), 3);
    assert_eq!(
        got.iter().map(|u| u.damaged).collect::<Vec<_>>(),
        [false, true, false]
    );
    assert_eq!(got[0].size, 600);
    assert_eq!(got[1].size, 600 - 184);
}
