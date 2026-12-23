//! Découpage des trames audio sur des flux synthétiques : ADTS, LOAS/LATM, AC-3, E-AC-3, MPEG
//! audio. Seuls les en-têtes comptent : les charges utiles sont des zéros.

// Tailles de tests : bornées par construction.
#![allow(clippy::cast_possible_truncation)]

use ma_core::AudioCodec;
use ma_es::{AudioFrame, audio_framer, ticks_for_samples};
use proptest::prelude::*;

/// Champs de bits (largeur, valeur), MSB d'abord, complétés par des zéros jusqu'à l'octet.
fn pack(fields: &[(u32, u64)]) -> Vec<u8> {
    let mut v = Vec::new();
    let mut n = 0u64;
    for &(w, x) in fields {
        for i in (0..w).rev() {
            if n.is_multiple_of(8) {
                v.push(0);
            }
            if (x >> i) & 1 == 1 {
                let last = v.len() - 1;
                v[last] |= 0x80 >> (n % 8);
            }
            n += 1;
        }
    }
    v
}

fn padded(mut v: Vec<u8>, len: usize) -> Vec<u8> {
    assert!(v.len() <= len, "en-tête plus long que la trame");
    v.resize(len, 0);
    v
}

/// Trame ADTS sans CRC : `len` octets, en-tête compris.
fn adts(len: usize, sfi: u64, blocks: u64) -> Vec<u8> {
    padded(
        pack(&[
            (12, 0xFFF),
            (1, 0),
            (2, 0),
            (1, 1),
            (2, 1),
            (4, sfi),
            (1, 0),
            (3, 2),
            (4, 0),
            (13, len as u64),
            (11, 0x7FF),
            (2, blocks),
        ]),
        len,
    )
}

/// Configuration d'une trame LOAS : `None` ⇒ `useSameStreamMux = 1`.
#[derive(Clone, Copy)]
struct Latm {
    version: u64,
    sub_frames: u64,
    aot: u64,
    sfi: u64,
    explicit_rate: u64,
    frame_length_flag: bool,
    /// SBR (AOT 5) : `extensionSamplingFrequencyIndex`.
    sbr_ext_sfi: Option<u64>,
}

const LC_48K: Latm = Latm {
    version: 0,
    sub_frames: 0,
    aot: 2,
    sfi: 3,
    explicit_rate: 0,
    frame_length_flag: false,
    sbr_ext_sfi: None,
};

/// Trame LOAS de `len` octets (synchro et longueur comprises).
fn loas(len: usize, cfg: Option<Latm>) -> Vec<u8> {
    let mut f = vec![(11, 0x2B7), (13, (len - 3) as u64)];
    match cfg {
        None => f.push((1, 1)),
        Some(c) => {
            f.extend([(1, 0), (1, c.version)]);
            if c.version == 1 {
                f.push((1, 0));
            }
            f.extend([(1, 1), (6, c.sub_frames), (4, 0), (3, 0)]);
            if c.aot >= 31 {
                f.extend([(5, 31), (6, c.aot - 32)]);
            } else {
                f.push((5, c.aot));
            }
            f.push((4, c.sfi));
            if c.sfi == 0xF {
                f.push((24, c.explicit_rate));
            }
            f.push((4, 2));
            if let Some(ext) = c.sbr_ext_sfi {
                f.extend([(4, ext), (5, 2)]);
            }
            f.extend([(1, u64::from(c.frame_length_flag)), (1, 0), (1, 0)]);
            f.extend([(3, 0), (8, 0xFF), (1, 0), (1, 0)]);
        }
    }
    padded(pack(&f), len)
}

/// Trame AC-3 (`bsid` 8).
fn ac3(fscod: u64, frmsizecod: u64, len: usize) -> Vec<u8> {
    padded(
        pack(&[
            (16, 0x0B77),
            (16, 0),
            (2, fscod),
            (6, frmsizecod),
            (5, 8),
            (3, 0),
        ]),
        len,
    )
}

/// Trame E-AC-3 (`bsid` 16) de `(frmsiz + 1) × 2` octets.
fn eac3(strmtyp: u64, substream: u64, frmsiz: u64, fscod: u64, numblkscod: u64) -> Vec<u8> {
    padded(
        pack(&[
            (16, 0x0B77),
            (2, strmtyp),
            (3, substream),
            (11, frmsiz),
            (2, fscod),
            (2, numblkscod),
            (3, 2),
            (1, 0),
            (5, 16),
            (5, 31),
        ]),
        ((frmsiz + 1) * 2) as usize,
    )
}

/// Trame MPEG audio : `version` 3 (MPEG-1), 2 (MPEG-2) ou 0 (MPEG-2.5) ; `layer` 3 (I), 2 (II)
/// ou 1 (III).
fn mpa(version: u64, layer: u64, br: u64, sr: u64, pad: u64, len: usize) -> Vec<u8> {
    padded(
        pack(&[
            (11, 0x7FF),
            (2, version),
            (2, layer),
            (1, 1),
            (4, br),
            (2, sr),
            (1, pad),
            (1, 0),
            (2, 0),
            (2, 0),
            (4, 0),
        ]),
        len,
    )
}

/// MP2 128 kb/s, 48 kHz : 384 octets.
fn mp2() -> Vec<u8> {
    mpa(3, 2, 8, 1, 0, 384)
}

fn frame(start: usize, end: usize, samples: u32, sample_rate: u32) -> AudioFrame {
    AudioFrame {
        start: start as u64,
        end: end as u64,
        samples,
        sample_rate,
        damaged: false,
    }
}

/// Trames de `codec` sur `data` poussé en un bloc, et octets ignorés.
fn run(codec: AudioCodec, data: &[u8]) -> (Vec<AudioFrame>, u64) {
    let mut f = audio_framer(codec);
    let mut out = Vec::new();
    f.push(data, &mut out);
    f.finish(&mut out);
    (out, f.take_skipped())
}

/// Trames attendues d'une suite de trames contiguës.
fn expected(frames: &[Vec<u8>], samples: u32, rate: u32) -> Vec<AudioFrame> {
    let mut at = 0;
    frames
        .iter()
        .map(|f| {
            at += f.len();
            frame(at - f.len(), at, samples, rate)
        })
        .collect()
}

#[test]
fn adts_frames_follow_the_headers() {
    let frames = vec![
        adts(300, 3, 0),
        adts(7, 3, 0),
        adts(512, 3, 1),
        adts(100, 3, 0),
    ];
    let (out, skipped) = run(AudioCodec::AacAdts, &frames.concat());
    let mut want = expected(&frames, 1024, 48_000);
    want[2].samples = 2048;
    assert_eq!(out, want);
    assert_eq!(skipped, 0);
    // 44,1 kHz (indice 4) ; indice 13 refusé.
    let (out, _) = run(
        AudioCodec::AacAdts,
        &[adts(200, 4, 0), adts(200, 4, 0)].concat(),
    );
    assert_eq!(
        out,
        expected(&[adts(200, 4, 0), adts(200, 4, 0)], 1024, 44_100)
    );
    let bad = [adts(200, 13, 0), adts(200, 13, 0)].concat();
    assert_eq!(run(AudioCodec::AacAdts, &bad), (vec![], 400));
}

#[test]
fn ac3_frame_sizes_follow_the_table() {
    // 48 kHz 192 kb/s (768 o) ; 44,1 kHz 32 kb/s impair (70 mots) ; 32 kHz 640 kb/s (1920 mots).
    for (fscod, code, len, rate) in [
        (0, 20, 768, 48_000),
        (1, 1, 140, 44_100),
        (1, 36, 2786, 44_100),
        (2, 37, 3840, 32_000),
    ] {
        let frames = vec![ac3(fscod, code, len), ac3(fscod, code, len)];
        let (out, skipped) = run(AudioCodec::Ac3, &frames.concat());
        assert_eq!(
            out,
            expected(&frames, 1536, rate),
            "fscod {fscod} code {code}"
        );
        assert_eq!(skipped, 0);
    }
    // fscod 3 et frmsizecod 38 refusés.
    for (fscod, code) in [(3, 20), (0, 38)] {
        let data = [ac3(fscod, code, 768), ac3(fscod, code, 768)].concat();
        assert_eq!(run(AudioCodec::Ac3, &data), (vec![], 1536));
    }
}

#[test]
fn eac3_blocks_and_rates() {
    // numblkscod 0..3 ⇒ 1, 2, 3, 6 blocs ; fscod 3 ⇒ fscod2 (24 kHz) et 6 blocs.
    for (fscod, n, samples, rate) in [
        (0, 0, 256, 48_000),
        (0, 1, 512, 48_000),
        (1, 2, 768, 44_100),
        (2, 3, 1536, 32_000),
        (3, 0, 1536, 24_000),
        (3, 1, 1536, 22_050),
    ] {
        let frames = vec![eac3(0, 0, 191, fscod, n), eac3(0, 0, 99, fscod, n)];
        let (out, _) = run(AudioCodec::Eac3, &frames.concat());
        assert_eq!(out, expected(&frames, samples, rate), "fscod {fscod} n {n}");
    }
}

#[test]
fn mpeg_audio_frame_sizes() {
    // (version, couche, débit, fréquence, bourrage, taille, échantillons, Hz)
    for (v, l, br, sr, pad, len, samples, rate) in [
        (3, 2, 8, 1, 0, 384, 1152, 48_000), // MPEG-1 L2 128 kb/s 48 kHz
        (3, 2, 8, 0, 1, 418, 1152, 44_100), // 144 × 128 000 / 44 100 = 417 + 1
        (3, 1, 9, 0, 0, 417, 1152, 44_100), // L3 128 kb/s
        (3, 3, 4, 1, 1, 132, 384, 48_000),  // L1 128 kb/s : (12 × 128 000 / 48 000 + 1) × 4
        (2, 1, 8, 1, 0, 192, 576, 24_000),  // MPEG-2 L3 64 kb/s 24 kHz : 72 × 64 000 / 24 000
        (0, 1, 8, 2, 0, 576, 576, 8_000),   // MPEG-2.5 L3 64 kb/s 8 kHz
        (2, 2, 8, 1, 0, 384, 1152, 24_000), // MPEG-2 L2 64 kb/s 24 kHz
        (2, 3, 4, 1, 0, 128, 384, 24_000),  // MPEG-2 L1 64 kb/s 24 kHz : 12 × 64 000 / 24 000 × 4
    ] {
        let frames = vec![mpa(v, l, br, sr, pad, len), mpa(v, l, br, sr, pad, len)];
        let (out, skipped) = run(AudioCodec::MpegAudio, &frames.concat());
        assert_eq!(out, expected(&frames, samples, rate), "v {v} l {l}");
        assert_eq!(skipped, 0, "v {v} l {l}");
    }
    // Débit libre (0), débit 15, fréquence 3, version 1 et couche 0 refusés.
    for (v, l, br, sr) in [
        (3, 2, 0, 1),
        (3, 2, 15, 1),
        (3, 2, 8, 3),
        (1, 2, 8, 1),
        (3, 0, 8, 1),
    ] {
        let data = [mpa(v, l, br, sr, 0, 384), mpa(v, l, br, sr, 0, 384)].concat();
        assert_eq!(
            run(AudioCodec::MpegAudio, &data),
            (vec![], 768),
            "v {v} l {l}"
        );
    }
}

#[test]
fn a_header_needs_its_successor_except_at_finish() {
    // Une seule trame : acceptée à `finish` seulement.
    let mut f = audio_framer(AudioCodec::MpegAudio);
    let mut out = Vec::new();
    f.push(&mp2(), &mut out);
    assert_eq!(out, vec![]);
    f.finish(&mut out);
    assert_eq!(out, vec![frame(0, 384, 1152, 48_000)]);
    // Successeur d'un autre type (fréquence différente) : la 1re est refusée.
    let data = [mp2(), mpa(3, 2, 8, 0, 0, 417), mpa(3, 2, 8, 0, 0, 417)].concat();
    let (out, skipped) = run(AudioCodec::MpegAudio, &data);
    assert_eq!(
        out,
        vec![
            frame(384, 801, 1152, 44_100),
            frame(801, 1218, 1152, 44_100)
        ]
    );
    assert_eq!(skipped, 384);
}

#[test]
fn truncated_last_frame_is_damaged() {
    let data = [mp2(), mp2(), mp2()[..100].to_vec()].concat();
    let (out, skipped) = run(AudioCodec::MpegAudio, &data);
    let mut last = frame(768, 868, 1152, 48_000);
    last.damaged = true;
    assert_eq!(
        out,
        vec![
            frame(0, 384, 1152, 48_000),
            frame(384, 768, 1152, 48_000),
            last
        ]
    );
    assert_eq!(skipped, 0);
}

#[test]
fn gap_resyncs_on_next_frame() {
    let f = mp2();
    let damaged = |start, end| AudioFrame {
        damaged: true,
        ..frame(start, end, 1152, 48_000)
    };
    // Paquet perdu au milieu de la 3e trame : elle est gardée, `damaged`, et va jusqu'à la
    // trame suivante ; la fin de la 3e trame reçue lui appartient (aucun octet ignoré).
    let mut a = audio_framer(AudioCodec::MpegAudio);
    let mut out = Vec::new();
    a.push(
        &[f.clone(), f.clone(), f[..100].to_vec()].concat(),
        &mut out,
    );
    a.gap();
    a.push(
        &[f[300..].to_vec(), f.clone(), f.clone()].concat(),
        &mut out,
    );
    a.finish(&mut out);
    assert_eq!(
        out,
        vec![
            frame(0, 384, 1152, 48_000),
            frame(384, 768, 1152, 48_000),
            damaged(768, 952),
            frame(952, 1336, 1152, 48_000),
            frame(1336, 1720, 1152, 48_000),
        ]
    );
    assert_eq!(a.take_skipped(), 0);

    // Plus d'une trame perdue : la trame touchée s'arrête à sa fin nominale, le reste jusqu'à la
    // trame suivante est ignoré et compté.
    let mut a = audio_framer(AudioCodec::MpegAudio);
    let mut out = Vec::new();
    a.push(&[f.clone(), f[..100].to_vec()].concat(), &mut out);
    a.gap();
    a.push(&[vec![0x11; 340], f.clone(), f.clone()].concat(), &mut out);
    a.finish(&mut out);
    assert_eq!(
        out,
        vec![
            frame(0, 384, 1152, 48_000),
            damaged(384, 768),
            frame(824, 1208, 1152, 48_000),
            frame(1208, 1592, 1152, 48_000),
        ]
    );
    assert_eq!(a.take_skipped(), 56);

    // Trou à une frontière de trame : rien d'abîmé, le verrou est repris sur la trame suivante.
    let mut a = audio_framer(AudioCodec::MpegAudio);
    let mut out = Vec::new();
    a.push(&[f.clone(), f.clone()].concat(), &mut out);
    a.gap();
    a.push(&[f.clone(), f.clone()].concat(), &mut out);
    a.finish(&mut out);
    assert_eq!(
        out,
        expected(&[f.clone(), f.clone(), f.clone(), f.clone()], 1152, 48_000)
    );
    assert_eq!(a.take_skipped(), 0);

    // Trou au milieu d'un en-tête : la longueur est inconnue, les octets sont ignorés.
    let mut a = audio_framer(AudioCodec::MpegAudio);
    let mut out = Vec::new();
    a.push(&[f.clone(), f.clone(), f[..2].to_vec()].concat(), &mut out);
    a.gap();
    a.push(&[f.clone(), f.clone()].concat(), &mut out);
    a.finish(&mut out);
    assert_eq!(
        out,
        vec![
            frame(0, 384, 1152, 48_000),
            frame(384, 768, 1152, 48_000),
            frame(770, 1154, 1152, 48_000),
            frame(1154, 1538, 1152, 48_000),
        ]
    );
    assert_eq!(a.take_skipped(), 2);
}

/// Deux trames valides de chaque codec, de tailles différentes, et leurs échantillons.
fn samples_of(codec: AudioCodec) -> (Vec<Vec<u8>>, u32, u32) {
    match codec {
        // AAC brut (MP4) : jamais découpé dans un flux, hors de `CODECS`.
        AudioCodec::AacAdts | AudioCodec::Aac => {
            (vec![adts(300, 3, 0), adts(211, 3, 0)], 1024, 48_000)
        }
        AudioCodec::AacLatm => (vec![loas(240, Some(LC_48K)), loas(199, None)], 1024, 48_000),
        AudioCodec::Ac3 => (vec![ac3(0, 20, 768), ac3(0, 8, 256)], 1536, 48_000),
        AudioCodec::Eac3 => (
            vec![eac3(0, 0, 383, 0, 3), eac3(0, 0, 191, 0, 3)],
            1536,
            48_000,
        ),
        AudioCodec::MpegAudio => (vec![mp2(), mpa(3, 2, 5, 1, 0, 240)], 1152, 48_000),
    }
}

const CODECS: [AudioCodec; 5] = [
    AudioCodec::AacAdts,
    AudioCodec::AacLatm,
    AudioCodec::Ac3,
    AudioCodec::Eac3,
    AudioCodec::MpegAudio,
];

#[test]
fn garbage_between_frames_is_skipped_and_counted() {
    for codec in CODECS {
        let (two, samples, rate) = samples_of(codec);
        let frames = vec![
            two[0].clone(),
            two[1].clone(),
            two[1].clone(),
            two[0].clone(),
        ];
        let mut data = [frames[0].clone(), frames[1].clone()].concat();
        let cut = data.len();
        data.extend([0x11; 37]);
        data.extend([frames[2].clone(), frames[3].clone()].concat());
        let mut want = expected(&frames, samples, rate);
        for w in &mut want[2..] {
            w.start += 37;
            w.end += 37;
        }
        let mut f = audio_framer(codec);
        let mut out = Vec::new();
        f.push(&data[..cut + 10], &mut out);
        f.push(&data[cut + 10..], &mut out);
        f.finish(&mut out);
        assert_eq!(out, want, "{codec:?}");
        assert_eq!(f.take_skipped(), 37, "{codec:?}");
        assert_eq!(f.take_skipped(), 0, "{codec:?}");
    }
}

#[test]
fn latm_rate_is_unknown_until_config() {
    let unknown = |s, e| frame(s, e, 0, 0);
    let data = [
        loas(100, None),
        loas(100, None),
        loas(150, Some(LC_48K)),
        loas(100, None),
    ]
    .concat();
    let (out, skipped) = run(AudioCodec::AacLatm, &data);
    assert_eq!(
        out,
        vec![
            unknown(0, 100),
            unknown(100, 200),
            frame(200, 350, 1024, 48_000),
            frame(350, 450, 1024, 48_000),
        ]
    );
    assert_eq!(skipped, 0);

    // (configuration, échantillons, fréquence)
    let cases = [
        (
            Latm {
                frame_length_flag: true,
                ..LC_48K
            },
            960,
            48_000,
        ),
        (
            Latm {
                sub_frames: 1,
                ..LC_48K
            },
            2048,
            48_000,
        ),
        (
            Latm {
                sfi: 0xF,
                explicit_rate: 37_800,
                ..LC_48K
            },
            1024,
            37_800,
        ),
        // HE-AAC : cœur à 24 kHz, la durée ne change pas.
        (
            Latm {
                aot: 5,
                sfi: 6,
                sbr_ext_sfi: Some(3),
                ..LC_48K
            },
            1024,
            24_000,
        ),
        // ER AAC-LD (AOT 23) : 512 échantillons, 480 avec frameLengthFlag.
        (Latm { aot: 23, ..LC_48K }, 512, 48_000),
        (
            Latm {
                aot: 23,
                frame_length_flag: true,
                ..LC_48K
            },
            480,
            48_000,
        ),
        // AOT 36 (échappement) : hors GASpecificConfig ⇒ inconnue.
        (Latm { aot: 36, ..LC_48K }, 0, 0),
        // audioMuxVersion 1 ⇒ inconnue.
        (
            Latm {
                version: 1,
                ..LC_48K
            },
            0,
            0,
        ),
    ];
    for (k, (cfg, samples, rate)) in cases.into_iter().enumerate() {
        let data = [loas(120, Some(cfg)), loas(80, None)].concat();
        let (out, _) = run(AudioCodec::AacLatm, &data);
        assert_eq!(
            out,
            vec![frame(0, 120, samples, rate), frame(120, 200, samples, rate)],
            "cas {k}"
        );
    }
    // Configuration tronquée (longueur 3 + 1 octet) : inconnue, sans paniquer.
    let mut short = loas(120, Some(LC_48K));
    short.truncate(4);
    short[1] &= 0xE0;
    short[2] = 1;
    let data = [short, loas(4, None)].concat();
    let (out, _) = run(AudioCodec::AacLatm, &data);
    assert_eq!(out, vec![unknown(0, 4), unknown(4, 8)]);
}

#[test]
fn eac3_dependent_substream_is_merged() {
    let data = [
        eac3(0, 0, 191, 0, 3), // indépendante 0 : 384 o
        eac3(1, 0, 99, 0, 3),  // dépendante : 200 o
        eac3(0, 1, 49, 0, 3),  // indépendante, substreamid 1 : 100 o
        eac3(0, 0, 191, 0, 3), // trame suivante
        eac3(1, 0, 99, 0, 3),
    ]
    .concat();
    let (out, skipped) = run(AudioCodec::Eac3, &data);
    assert_eq!(
        out,
        vec![frame(0, 684, 1536, 48_000), frame(684, 1268, 1536, 48_000)]
    );
    assert_eq!(skipped, 0);
    // Un flux AC-3 dans une piste E-AC-3 (et l'inverse) est découpé aussi.
    let ac = [ac3(0, 20, 768), ac3(0, 20, 768)].concat();
    assert_eq!(run(AudioCodec::Eac3, &ac).0.len(), 2);
    let e = [eac3(0, 0, 191, 0, 3), eac3(0, 0, 191, 0, 3)].concat();
    assert_eq!(run(AudioCodec::Ac3, &e).0.len(), 2);
}

/// Groupe E-AC-3 : indépendante de 384 octets (1536 échantillons) et dépendante de 200 octets.
fn eac3_group() -> (Vec<u8>, Vec<u8>) {
    (eac3(0, 0, 191, 0, 3), eac3(1, 0, 99, 0, 3))
}

fn eac3_run(parts: &[&[u8]]) -> (Vec<AudioFrame>, u64) {
    let mut a = audio_framer(AudioCodec::Eac3);
    let mut out = Vec::new();
    for (k, p) in parts.iter().enumerate() {
        if k > 0 {
            a.gap();
        }
        a.push(p, &mut out);
    }
    a.finish(&mut out);
    (out, a.take_skipped())
}

fn total_samples(frames: &[AudioFrame]) -> u32 {
    frames.iter().map(|f| f.samples).sum()
}

#[test]
fn eac3_gaps_keep_the_duration() {
    let (i, d) = eac3_group();
    let g = [i.clone(), d.clone()].concat();
    let bad = |start, end, samples| AudioFrame {
        damaged: true,
        ..frame(start, end, samples, 48_000)
    };
    // Indépendante touchée : la dépendante qui suit est fusionnée dans la trame abîmée.
    let (out, skipped) = eac3_run(&[
        &[g.clone(), i[..100].to_vec()].concat(),
        &[i[300..].to_vec(), d.clone(), g.clone(), g.clone()].concat(),
    ]);
    assert_eq!(
        out,
        vec![
            frame(0, 584, 1536, 48_000),
            bad(584, 968, 1536),
            frame(968, 1552, 1536, 48_000),
            frame(1552, 2136, 1536, 48_000),
        ]
    );
    assert_eq!((total_samples(&out), skipped), (4 * 1536, 0));
    // Dépendante touchée : la trame fusionnée est abîmée.
    let (out, skipped) = eac3_run(&[
        &[g.clone(), i.clone(), d[..50].to_vec()].concat(),
        &[d[150..].to_vec(), g.clone(), g.clone()].concat(),
    ]);
    assert_eq!(
        out,
        vec![
            frame(0, 584, 1536, 48_000),
            bad(584, 1068, 1536),
            frame(1068, 1652, 1536, 48_000),
            frame(1652, 2236, 1536, 48_000),
        ]
    );
    assert_eq!((total_samples(&out), skipped), (4 * 1536, 0));
    // Flux sans dépendante : un trou entre deux trames n'abîme rien (comme en MPEG audio).
    let (out, skipped) = eac3_run(&[
        &[i.clone(), i.clone()].concat(),
        &[i.clone(), i.clone()].concat(),
    ]);
    assert_eq!(
        out,
        expected(&[i.clone(), i.clone(), i.clone(), i.clone()], 1536, 48_000)
    );
    assert_eq!(skipped, 0);
    // Dépendante perdue entière (flux qui en porte), trou juste après l'indépendante : la trame
    // est abîmée.
    let (out, _) = eac3_run(&[
        &[g.clone(), i.clone()].concat(),
        &[g.clone(), g.clone()].concat(),
    ]);
    assert_eq!(
        out,
        vec![
            frame(0, 584, 1536, 48_000),
            bad(584, 968, 1536),
            frame(968, 1552, 1536, 48_000),
            frame(1552, 2136, 1536, 48_000),
        ]
    );
    // Flux qui commence par une dépendante : orpheline, ce n'est pas une trame ; ses octets sont
    // ignorés et comptés, rien n'est abîmé.
    let (out, skipped) = eac3_run(&[&[d.clone(), g.clone(), g.clone()].concat()]);
    assert_eq!(
        out,
        vec![
            frame(200, 784, 1536, 48_000),
            frame(784, 1368, 1536, 48_000)
        ]
    );
    assert_eq!((total_samples(&out), skipped), (2 * 1536, 200));
    // Trou, puis une dépendante orpheline touchée par un 2e trou : ignorée, sans trame abîmée.
    let (out, skipped) = eac3_run(&[
        &[g.clone(), i.clone()].concat(),
        &[0x11; 10],
        &d[..50],
        &[g.clone(), g.clone()].concat(),
    ]);
    assert_eq!(out.len(), 4);
    assert_eq!(out[1], bad(584, 968, 1536));
    assert!(out[2..].iter().all(|f| !f.damaged));
    assert_eq!(skipped, 60);
    // Trou au milieu d'une indépendante, puis deux dépendantes : une seule trame abîmée.
    let (out, _) = eac3_run(&[
        &[g.clone(), i[..100].to_vec()].concat(),
        &[
            i[300..].to_vec(),
            d.clone(),
            d.clone(),
            g.clone(),
            g.clone(),
        ]
        .concat(),
    ]);
    assert_eq!(out.len(), 4);
    assert_eq!(out[1], bad(584, 1168, 1536));
    assert_eq!(total_samples(&out), 4 * 1536);
}

/// Cas trouvé par proptest (`audio.proptest-regressions`) : 68 octets parasites qui commencent
/// par un en-tête de dépendante E-AC-3 annonçant 3 740 octets, dont le « successeur » tombe sur
/// une vraie trame. L'en-tête parasite était accepté comme dépendante orpheline `damaged` et
/// avalait les cinq vraies trames qu'il recouvrait.
#[test]
fn false_dependent_header_does_not_swallow_frames() {
    let (i, d) = (eac3(0, 0, 383, 0, 3), eac3(1, 0, 99, 0, 3));
    let data = [
        fake_dependent(),
        i.clone(),
        d.clone(),
        i.clone(),
        d.clone(),
        i.clone(),
        i.clone(),
        d.clone(),
        i.clone(),
    ]
    .concat();
    // L'en-tête parasite annonce bien 3 740 octets et tombe sur la dernière indépendante.
    assert_eq!(data.len(), 3740 + 768);
    let (out, skipped) = run(AudioCodec::Eac3, &data);
    assert_eq!(
        out,
        vec![
            frame(68, 1036, 1536, 48_000),
            frame(1036, 2004, 1536, 48_000),
            frame(2004, 2772, 1536, 48_000),
            frame(2772, 3740, 1536, 48_000),
            frame(3740, 4508, 1536, 48_000),
        ]
    );
    assert_eq!(skipped, 68);
}

/// En-tête parasite de 68 octets : dépendante E-AC-3 (`strmtyp` 1, `bsid` 11) qui annonce
/// 3 740 octets, suivie de zéros.
fn fake_dependent() -> Vec<u8> {
    let mut fake = vec![0x0B, 0x77, 71, 77, 0, 88];
    fake.resize(68, 0);
    fake
}

/// Sonde du tour 4 : faux en-tête de dépendante contigu à une trame verrouillée. Sous verrou, il
/// se fusionnait sans vérification de son suivant et avalait les vraies trames qu'il recouvrait
/// (trame `0..4324` non abîmée, 416 octets ignorés, 7 trames au lieu de 14).
#[test]
fn locked_false_dependent_header_needs_its_successor() {
    let (i, d) = eac3_group();
    let g = [i.clone(), d.clone()].concat();
    let fake = fake_dependent();
    // 14 groupes I+D, le faux en-tête après le 1er.
    let mut data = g.clone();
    data.extend(&fake);
    for _ in 1..14 {
        data.extend(&g);
    }
    let (out, skipped) = run(AudioCodec::Eac3, &data);
    let mut want = vec![frame(0, 584, 1536, 48_000)];
    want.extend((0..13).map(|k| frame(652 + 584 * k, 652 + 584 * (k + 1), 1536, 48_000)));
    assert_eq!(out, want);
    assert_eq!(total_samples(&out), 21_504);
    assert!(out.iter().all(|f| !f.damaged));
    assert_eq!(skipped, 68);
    // Une vraie dépendante en fin de flux reste acceptée sans suivant (`finish`).
    let (out, skipped) = run(AudioCodec::Eac3, &[g.clone(), g].concat());
    assert_eq!(
        out,
        vec![frame(0, 584, 1536, 48_000), frame(584, 1168, 1536, 48_000)]
    );
    assert_eq!(skipped, 0);
}

/// Même sonde sur un flux sans dépendantes : 14 indépendantes, le faux en-tête après la 1re
/// (trame `0..4124` avant correction).
#[test]
fn locked_false_dependent_header_needs_its_successor_without_dependents() {
    let (i, _) = eac3_group();
    let fake = fake_dependent();
    let mut data = i.clone();
    data.extend(&fake);
    for _ in 1..14 {
        data.extend(&i);
    }
    let (out, skipped) = run(AudioCodec::Eac3, &data);
    let mut want = vec![frame(0, 384, 1536, 48_000)];
    want.extend((0..13).map(|k| frame(452 + 384 * k, 452 + 384 * (k + 1), 1536, 48_000)));
    assert_eq!(out, want);
    assert_eq!(total_samples(&out), 21_504);
    assert!(out.iter().all(|f| !f.damaged));
    assert_eq!(skipped, 68);
}

#[test]
fn successor_must_have_a_valid_length() {
    // Successeur E-AC-3 de 2 octets (frmsiz 0, plus court que son en-tête) : refusé ; la 1re
    // trame n'est donc pas verrouillée sur lui.
    let (i, _) = eac3_group();
    let data = [i.clone(), eac3_short()].concat();
    let (out, skipped) = run(AudioCodec::Eac3, &data);
    assert_eq!(out, vec![]);
    assert_eq!(skipped, data.len() as u64);
    // MPEG audio : emphasis 2 (réservée) refusée.
    let mut f = mp2();
    f[3] |= 2;
    let data = [f.clone(), f].concat();
    assert_eq!(run(AudioCodec::MpegAudio, &data), (vec![], 768));
}

/// En-tête E-AC-3 annonçant 2 octets, suivi de zéros.
fn eac3_short() -> Vec<u8> {
    let mut v = eac3(0, 0, 191, 0, 3);
    v[2] &= 0xF8;
    v[3] = 0;
    v
}

#[test]
fn ticks_for_samples_values() {
    assert_eq!(ticks_for_samples(1152, 48_000), Some(2160));
    assert_eq!(ticks_for_samples(1536, 48_000), Some(2880));
    assert_eq!(ticks_for_samples(1024, 48_000), Some(1920));
    assert_eq!(ticks_for_samples(3456, 44_100), Some(7053));
    assert_eq!(ticks_for_samples(1024, 0), None);
    assert_eq!(ticks_for_samples(u64::MAX, 1), None);
}

// ---------------------------------------------------------------- propriétés

fn codec() -> impl Strategy<Value = AudioCodec> {
    proptest::sample::select(&CODECS[..])
}

/// Flux : suite de trames valides du codec et de blocs parasites quelconques.
fn stream() -> impl Strategy<Value = (AudioCodec, Vec<u8>)> {
    (
        codec(),
        proptest::collection::vec(
            prop_oneof![
                4 => (0usize..2).prop_map(Ok),
                1 => proptest::collection::vec(any::<u8>(), 1..40).prop_map(Err),
            ],
            0..30,
        ),
    )
        .prop_map(|(c, parts)| {
            let (two, _, _) = samples_of(c);
            let data = parts
                .into_iter()
                .flat_map(|p| match p {
                    // E-AC-3 : une fois sur deux, une sous-trame dépendante suit l'indépendante.
                    Ok(1) if c == AudioCodec::Eac3 => {
                        [two[0].clone(), eac3(1, 0, 99, 0, 3)].concat()
                    }
                    Ok(k) => two[k].clone(),
                    Err(g) => g,
                })
                .collect();
            (c, data)
        })
}

/// Octets favorisant les synchros et les en-têtes des cinq codecs.
const ALPHABET: [u8; 14] = [
    0xFF, 0xFF, 0xF1, 0xFD, 0xFC, 0x56, 0xE0, 0x0B, 0x77, 0x00, 0x00, 0x40, 0x10, 0x84,
];

fn byte() -> impl Strategy<Value = u8> {
    prop_oneof![3 => proptest::sample::select(&ALPHABET[..]), 1 => any::<u8>()]
}

fn chunked(
    codec: AudioCodec,
    data: &[u8],
    sizes: &[usize],
    gaps: &[usize],
) -> (Vec<AudioFrame>, u64) {
    let mut f = audio_framer(codec);
    let mut out = Vec::new();
    let mut pos = 0;
    let mut skipped = 0;
    for (k, &n) in sizes.iter().cycle().enumerate() {
        if pos >= data.len() {
            break;
        }
        let end = (pos + n).min(data.len());
        f.push(&data[pos..end], &mut out);
        if gaps.contains(&k) {
            f.gap();
        }
        skipped += f.take_skipped();
        pos = end;
    }
    f.finish(&mut out);
    (out, skipped + f.take_skipped())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn framing_is_independent_of_chunking(
        (codec, data) in stream(),
        sizes in proptest::collection::vec(1usize..300, 1..20),
    ) {
        let whole = run(codec, &data);
        let parts = chunked(codec, &data, &sizes, &[]);
        prop_assert_eq!(&parts, &whole);
        // Sans trou, trames et octets ignorés couvrent le flux exactement.
        let covered: u64 = whole.0.iter().map(|f| f.end - f.start).sum();
        prop_assert_eq!(covered + whole.1, data.len() as u64);
        prop_assert!(whole.0.iter().all(|f| !f.damaged || f.end == data.len() as u64));
    }

    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn audio_framers_never_panic(
        codec in codec(),
        data in proptest::collection::vec(byte(), 0..3000),
        sizes in proptest::collection::vec(1usize..200, 1..40),
        gaps in proptest::collection::vec(0usize..40, 0..4),
    ) {
        let (out, skipped) = chunked(codec, &data, &sizes, &gaps);
        for w in out.windows(2) {
            prop_assert!(w[0].end <= w[1].start);
        }
        for f in &out {
            prop_assert!(f.start < f.end && f.end <= data.len() as u64);
            prop_assert!(f.end - f.start <= 64 << 10);
        }
        let covered: u64 = out.iter().map(|f| f.end - f.start).sum();
        prop_assert!(covered + skipped <= data.len() as u64);
        if gaps.is_empty() {
            prop_assert_eq!(covered + skipped, data.len() as u64);
        }
    }
}

/// AAC brut (MP4) : aucun découpage dans un flux, même sur des octets qui ressemblent à de
/// l'ADTS ; tout est compté ignoré.
#[test]
fn raw_aac_is_never_framed() {
    let mut f = audio_framer(AudioCodec::Aac);
    let mut out = Vec::new();
    let data: Vec<u8> = [adts(300, 3, 0), adts(211, 3, 0), adts(250, 3, 0)].concat();
    f.push(&data, &mut out);
    f.finish(&mut out);
    assert_eq!(out, Vec::new());
    assert_eq!(f.take_skipped(), data.len() as u64);
}
