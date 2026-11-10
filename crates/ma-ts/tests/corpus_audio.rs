//! Trames audio du corpus : ES tiré du TS par `PesAssembler`, découpé par `ma_es`, comparé aux
//! paquets de `ffprobe` (un paquet par trame).

use ma_core::{AudioCodec, VecSink};
use ma_es::{AudioFrame, audio_framer, ticks_for_samples};
use ma_testkit::{corpus_file, ffprobe_stream_packets};
use ma_ts::{PacketScanner, PesAssembler, probe};

/// Trames du PID `pid` de `name`, et octets ignorés.
fn frames_of(name: &str, pid: u16, codec: AudioCodec) -> (Vec<AudioFrame>, u64) {
    let (src, format, start) = probe(&corpus_file(name)).unwrap();
    let mut sink = VecSink::default();
    let mut sc = PacketScanner::new(&src, format, start, None);
    let mut asm = PesAssembler::new(pid);
    let mut framer = audio_framer(codec);
    let mut out = Vec::new();
    while let Some(p) = sc.next(&mut sink).unwrap() {
        if let Some(c) = asm.push(&p, &mut sink) {
            if c.gap_before {
                framer.gap();
            }
            framer.push(c.data, &mut out);
        }
    }
    framer.finish(&mut out);
    assert!(sink.messages.is_empty(), "{name} : {:?}", sink.messages);
    (out, framer.take_skipped())
}

fn check(name: &str, pid: u16, codec: AudioCodec, samples: u32, min: usize) {
    let (frames, skipped) = frames_of(name, pid, codec);
    let packets = ffprobe_stream_packets(&corpus_file(name), pid);
    assert!(
        frames.len() >= min,
        "{name} {pid:#x} : {} trames",
        frames.len()
    );
    assert_eq!(
        frames.len(),
        packets.len(),
        "{name} {pid:#x} : nombre de trames"
    );
    assert_eq!(skipped, 0, "{name} {pid:#x}");
    let mut at = 0;
    for (k, (f, p)) in frames.iter().zip(&packets).enumerate() {
        assert_eq!(f.start, at, "{name} {pid:#x} trame {k} : contiguë");
        assert_eq!(
            f.end - f.start,
            u64::from(p.size),
            "{name} {pid:#x} trame {k}"
        );
        assert_eq!(
            (f.samples, f.sample_rate),
            (samples, 48_000),
            "{name} {pid:#x} trame {k}"
        );
        assert!(!f.damaged, "{name} {pid:#x} trame {k}");
        assert_eq!(
            ticks_for_samples(u64::from(f.samples), f.sample_rate).map(i64::try_from),
            p.duration.map(Ok),
            "{name} {pid:#x} trame {k} : durée"
        );
        at = f.end;
    }
}

#[test]
fn mp2_frames_match_ffprobe() {
    check("ts_tracks", 0x101, AudioCodec::MpegAudio, 1152, 160);
}

#[test]
fn ac3_frames_match_ffprobe() {
    check("ts_tracks", 0x102, AudioCodec::Ac3, 1536, 120);
}

#[test]
fn latm_frames_match_ffprobe() {
    check("ts_tracks", 0x103, AudioCodec::AacLatm, 1024, 180);
}

#[test]
fn adts_frames_match_ffprobe() {
    check("ts_ref", 0x101, AudioCodec::AacAdts, 1024, 90);
}

#[test]
fn eac3_frames_match_ffprobe() {
    check("ts_ref", 0x102, AudioCodec::Eac3, 1536, 60);
}

#[test]
fn wrapped_tracks_frame_like_the_plain_file() {
    for (pid, codec) in [
        (0x101, AudioCodec::MpegAudio),
        (0x102, AudioCodec::Ac3),
        (0x103, AudioCodec::AacLatm),
    ] {
        let (frames, skipped) = frames_of("ts_tracks_wrap", pid, codec);
        let packets = ffprobe_stream_packets(&corpus_file("ts_tracks_wrap"), pid);
        assert_eq!(frames.len(), packets.len(), "{pid:#x}");
        assert_eq!(skipped, 0, "{pid:#x}");
        assert!(
            frames
                .iter()
                .zip(&packets)
                .all(|(f, p)| f.end - f.start == u64::from(p.size)),
            "{pid:#x}"
        );
    }
}
