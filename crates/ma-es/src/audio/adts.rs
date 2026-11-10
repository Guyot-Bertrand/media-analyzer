//! ADTS (ISO/CEI 13818-7 §6.2, 14496-3 §1.A.2.2) : `adts_fixed_header` et
//! `adts_variable_header`.
//!
//! Synchro 0xFFF, `layer` 0, `sampling_frequency_index` < 13, `frame_length` (13 bits, en-tête
//! compris, au moins 7 octets, 9 avec CRC) ; 1024 × (`number_of_raw_data_blocks_in_frame` + 1)
//! échantillons. Type : `ID`, `profile` et fréquence.

use super::{Header, Syntax};

/// Fréquences par `sampling_frequency_index` (14496-3 tableau 1.18).
pub(crate) const SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

pub(crate) struct Adts;

impl Syntax for Adts {
    const HEADER_BYTES: usize = 7;

    fn sync_start(b: u8) -> bool {
        b == 0xFF
    }

    fn header(b: &[u8]) -> Option<Header> {
        let b: &[u8; 7] = b.get(..7)?.try_into().ok()?;
        if b[0] != 0xFF || b[1] & 0xF6 != 0xF0 {
            return None;
        }
        let id = (b[1] >> 3) & 1;
        let protection_absent = b[1] & 1 == 1;
        let profile = b[2] >> 6;
        let sfi = (b[2] >> 2) & 0xF;
        let sample_rate = *SAMPLE_RATES.get(usize::from(sfi))?;
        let len = (usize::from(b[3] & 3) << 11) | (usize::from(b[4]) << 3) | usize::from(b[5] >> 5);
        let header_len = if protection_absent { 7 } else { 9 };
        if len < header_len {
            return None;
        }
        let blocks = u32::from(b[6] & 3) + 1;
        Some(Header {
            len,
            samples: 1024 * blocks,
            sample_rate,
            key: (u32::from(id) << 8) | (u32::from(profile) << 4) | u32::from(sfi),
            dependent: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_header_needs_nine_bytes() {
        // protection_absent = 0, frame_length = 8.
        assert_eq!(
            Adts::header(&[0xFF, 0xF0, 0x4C, 0x80, 0x01, 0x1F, 0xFC]),
            None
        );
        // frame_length = 9 : valide.
        let h = Adts::header(&[0xFF, 0xF0, 0x4C, 0x80, 0x01, 0x3F, 0xFC]).unwrap();
        assert_eq!(h.len, 9);
        assert_eq!(Adts::header(&[0xFF, 0xF0]), None);
    }
}
