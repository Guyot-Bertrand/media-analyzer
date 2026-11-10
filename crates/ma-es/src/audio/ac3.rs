//! AC-3 (ATSC A/52 §5.3.1, `syncinfo` et début de `bsi`) et E-AC-3 (A/52 annexe E §E.1.2.2).
//!
//! Synchro 0x0B77, puis `bsid` (5 bits à l'octet 5) :
//!
//! - `bsid` ≤ 10 : AC-3 ; `fscod` (3 refusé), `frmsizecod` (< 38) ⇒ taille par le tableau
//!   5.18 ; 1536 échantillons ; `bsid` 9 et 10 : fréquence divisée par 2 et 4 ;
//! - `bsid` 11 à 16 : E-AC-3 ; `strmtyp` (3 refusé), `substreamid`, taille (`frmsiz` + 1) × 2 ;
//!   `fscod` 3 ⇒ `fscod2` (3 refusé) et 6 blocs, sinon `numblkscod` ⇒ 1, 2, 3 ou 6 blocs ;
//!   256 × blocs échantillons. Une sous-trame dépendante (`strmtyp` 1) ou de `substreamid` ≠ 0
//!   est fusionnée dans la trame courante (même instant).
//!
//! Un seul type pour les deux syntaxes : un cœur AC-3 suivi de sous-trames E-AC-3 reste verrouillé.

use super::{Header, Syntax};

/// Taille en mots de 16 bits par `frmsizecod` (paires), à 48 kHz, 44,1 kHz (paire impaire : +1)
/// et 32 kHz (A/52 tableau 5.18).
const FRAME_WORDS: [[u16; 3]; 19] = [
    [64, 69, 96],
    [80, 87, 120],
    [96, 104, 144],
    [112, 121, 168],
    [128, 139, 192],
    [160, 174, 240],
    [192, 208, 288],
    [224, 243, 336],
    [256, 278, 384],
    [320, 348, 480],
    [384, 417, 576],
    [448, 487, 672],
    [512, 557, 768],
    [640, 696, 960],
    [768, 835, 1152],
    [896, 975, 1344],
    [1024, 1114, 1536],
    [1152, 1253, 1728],
    [1280, 1393, 1920],
];

const SAMPLE_RATES: [u32; 3] = [48_000, 44_100, 32_000];
const HALF_RATES: [u32; 3] = [24_000, 22_050, 16_000];
const BLOCKS: [u32; 4] = [1, 2, 3, 6];

pub(crate) struct Ac3;

fn ac3(b: [u8; 6], bsid: u8) -> Option<Header> {
    let fscod = usize::from(b[4] >> 6);
    let code = usize::from(b[4] & 0x3F);
    let words = FRAME_WORDS.get(code / 2)?[*[0, 1, 2].get(fscod)?];
    let odd = u16::from(fscod == 1 && code % 2 == 1);
    let shift = bsid.saturating_sub(8);
    Some(Header {
        len: usize::from(words + odd) * 2,
        samples: 1536,
        sample_rate: SAMPLE_RATES[fscod] >> shift,
        key: 0,
        dependent: false,
    })
}

fn eac3(b: [u8; 6]) -> Option<Header> {
    let strmtyp = b[2] >> 6;
    let substream = (b[2] >> 3) & 7;
    if strmtyp == 3 {
        return None;
    }
    let frmsiz = (usize::from(b[2] & 7) << 8) | usize::from(b[3]);
    let fscod = usize::from(b[4] >> 6);
    let code = usize::from((b[4] >> 4) & 3);
    let (sample_rate, blocks) = if fscod == 3 {
        (*HALF_RATES.get(code)?, 6)
    } else {
        (SAMPLE_RATES[fscod], BLOCKS[code])
    };
    Some(Header {
        len: (frmsiz + 1) * 2,
        samples: 256 * blocks,
        sample_rate,
        key: 0,
        dependent: strmtyp == 1 || substream != 0,
    })
}

impl Syntax for Ac3 {
    const HEADER_BYTES: usize = 6;
    const MERGES: bool = true;

    fn sync_start(b: u8) -> bool {
        b == 0x0B
    }

    fn header(b: &[u8]) -> Option<Header> {
        let b: &[u8; 6] = b.get(..6)?.try_into().ok()?;
        if b[..2] != [0x0B, 0x77] {
            return None;
        }
        match b[5] >> 3 {
            bsid @ 0..=10 => ac3(*b, bsid),
            11..=16 => eac3(*b),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_values_are_refused() {
        // bsid 17 ; E-AC-3 strmtyp 3 ; fscod 3 + fscod2 3 ; AC-3 fscod 3.
        assert_eq!(Ac3::header(&[0x0B, 0x77, 0, 0, 0, 17 << 3]), None);
        assert_eq!(Ac3::header(&[0x0B, 0x77, 0xC0, 0, 0, 16 << 3]), None);
        assert_eq!(Ac3::header(&[0x0B, 0x77, 0, 0, 0xF0, 16 << 3]), None);
        assert_eq!(Ac3::header(&[0x0B, 0x77, 0, 0, 0xC0, 8 << 3]), None);
        assert_eq!(Ac3::header(&[0x0B, 0x76, 0, 0, 0, 8 << 3]), None);
        // bsid 10 : quart de fréquence.
        let h = Ac3::header(&[0x0B, 0x77, 0, 0, 20, 10 << 3]).unwrap();
        assert_eq!((h.len, h.sample_rate), (768, 12_000));
    }
}
