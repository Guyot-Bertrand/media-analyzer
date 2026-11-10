//! Découpage en trames des cinq découpeurs audio (ADTS, LATM, AC-3, E-AC-3, MPEG audio), en blocs
//! de tailles variées, avec des trous.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ma_core::AudioCodec;
use ma_es::audio_framer;

const CODECS: [AudioCodec; 5] = [
    AudioCodec::AacAdts,
    AudioCodec::AacLatm,
    AudioCodec::Ac3,
    AudioCodec::Eac3,
    AudioCodec::MpegAudio,
];

fuzz_target!(|data: &[u8]| {
    // Le 1er octet choisit la taille des blocs et la fréquence des trous : les frontières de bloc
    // et les trous tombent partout.
    let Some((&sel, rest)) = data.split_first() else {
        return;
    };
    let chunk = usize::from(sel) % 251 + 1;
    let gap_every = usize::from(sel >> 5) * 3 + 2;
    for codec in CODECS {
        let mut f = audio_framer(codec);
        let mut out = Vec::new();
        let mut covered = 0u64;
        let mut skipped = 0u64;
        let mut gaps = false;
        for (k, part) in rest.chunks(chunk).enumerate() {
            f.push(part, &mut out);
            if sel & 1 == 1 && k % gap_every == gap_every - 1 {
                f.gap();
                gaps = true;
            }
            skipped += f.take_skipped();
            covered += out.iter().map(|a| a.end - a.start).sum::<u64>();
            out.clear();
        }
        f.finish(&mut out);
        covered += out.iter().map(|a| a.end - a.start).sum::<u64>();
        skipped += f.take_skipped();
        // Trames et octets ignorés ne se recouvrent pas ; sans trou, ils couvrent tout.
        assert!(covered + skipped <= rest.len() as u64);
        assert!(gaps || covered + skipped == rest.len() as u64);
    }
});
