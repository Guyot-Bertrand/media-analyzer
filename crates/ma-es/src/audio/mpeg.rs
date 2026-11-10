//! MPEG audio couches I, II et III (ISO/CEI 11172-3 §2.4.2.3, 13818-3 §2.4.2.3, MPEG-2.5).
//!
//! Synchro 11 bits ; `ID`/version 3 (MPEG-1), 2 (MPEG-2), 0 (MPEG-2.5), 1 réservée ; couche 1
//! (III), 2 (II), 3 (I), 0 réservée ; débit 0 (« libre ») et 15 refusés ; fréquence 3 et
//! `emphasis` 2 refusées.
//! Taille : couche I (12 × débit / fréquence + bourrage) × 4 ; II 144 × débit / fréquence +
//! bourrage ; III 144 (MPEG-1) ou 72 (MPEG-2, 2.5) × débit / fréquence + bourrage. Échantillons :
//! 384 (I), 1152 (II), 1152 (III MPEG-1) ou 576 (III MPEG-2, 2.5). Type : version, couche,
//! fréquence.

use super::{Header, Syntax};

/// Débits en kb/s, indices 1 à 14 : MPEG-1 couches I, II, III ; MPEG-2/2.5 couche I ; couches II
/// et III.
const BITRATES: [[u32; 14]; 5] = [
    [
        32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
    ],
    [
        32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ],
    [
        32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
    ],
    [
        32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
    ],
    [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

const SAMPLE_RATES: [u32; 3] = [44_100, 48_000, 32_000];

pub(crate) struct Mpeg;

impl Syntax for Mpeg {
    const HEADER_BYTES: usize = 4;

    fn sync_start(b: u8) -> bool {
        b == 0xFF
    }

    fn header(b: &[u8]) -> Option<Header> {
        let b: &[u8; 4] = b.get(..4)?.try_into().ok()?;
        // `emphasis` 2 : réservée.
        if b[0] != 0xFF || b[1] & 0xE0 != 0xE0 || b[3] & 3 == 2 {
            return None;
        }
        let version = (b[1] >> 3) & 3;
        let layer = (b[1] >> 1) & 3;
        let br_index = usize::from(b[2] >> 4);
        let sr_index = (b[2] >> 2) & 3;
        let padding = u32::from((b[2] >> 1) & 1);
        let shift = match version {
            3 => 0,
            2 => 1,
            0 => 2,
            _ => return None,
        };
        let mpeg1 = version == 3;
        // Couche I, II ou III.
        let l = match layer {
            3 => 1,
            2 => 2,
            1 => 3,
            _ => return None,
        };
        if !(1..=14).contains(&br_index) {
            return None;
        }
        let table = match (mpeg1, l) {
            (true, l) => l - 1,
            (false, 1) => 3,
            (false, _) => 4,
        };
        let bitrate = BITRATES[table][br_index - 1] * 1000;
        let sample_rate = *SAMPLE_RATES.get(usize::from(sr_index))? >> shift;
        let (len, samples) = match l {
            1 => ((12 * bitrate / sample_rate + padding) * 4, 384),
            2 => (144 * bitrate / sample_rate + padding, 1152),
            _ if mpeg1 => (144 * bitrate / sample_rate + padding, 1152),
            _ => (72 * bitrate / sample_rate + padding, 576),
        };
        Some(Header {
            len: usize::try_from(len).ok()?,
            samples,
            sample_rate,
            key: (u32::from(version) << 4) | (u32::from(layer) << 2) | u32::from(sr_index),
            dependent: false,
        })
    }
}
