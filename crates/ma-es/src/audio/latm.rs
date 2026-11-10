//! LOAS/LATM (ISO/CEI 14496-3 §1.7.2 et §1.7.3) : `AudioSyncStream` et `StreamMuxConfig`.
//!
//! Synchro 0x2B7 (11 bits), longueur = 3 + `audioMuxLengthBytes` (≥ 1). `useSameStreamMux == 0`
//! ⇒ `StreamMuxConfig` lue (seulement `audioMuxVersion == 0`) : `numSubFrames`, puis la 1re
//! `AudioSpecificConfig` (`audioObjectType` avec échappement 31 ; `samplingFrequencyIndex`, 0xF ⇒
//! 24 bits explicites ; SBR/PS : fréquence d'extension et type de cœur ; `frameLengthFlag` du
//! `GASpecificConfig` ⇒ 960 au lieu de 1024, ou 480 au lieu de 512 pour ER AAC-LD, AOT 23).
//! Échantillons = (1024, 960, 512 ou 480) × (`numSubFrames` + 1) à la fréquence du cœur (HE-AAC :
//! la durée ne change pas). Configuration absente, illisible, hors `GASpecificConfig` ou de
//! version 1 ⇒ `samples = 0`, `sample_rate = 0`.

use ma_bits::{BitError, BitReader};

use super::adts::SAMPLE_RATES;
use super::{Header, Syntax};

/// Échantillons et fréquence d'une configuration lue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Config {
    samples: u32,
    sample_rate: u32,
}

#[derive(Default)]
pub(crate) struct Latm {
    /// Dernière configuration lue ; `None` : inconnue.
    config: Option<Config>,
}

fn object_type(r: &mut BitReader<'_>) -> Result<u64, BitError> {
    let t = r.u(5)?;
    Ok(if t == 31 { 32 + r.u(6)? } else { t })
}

fn frequency(r: &mut BitReader<'_>) -> Result<Option<u32>, BitError> {
    let index = r.u(4)?;
    if index == 0xF {
        return Ok(u32::try_from(r.u(24)?).ok());
    }
    Ok(usize::try_from(index)
        .ok()
        .and_then(|i| SAMPLE_RATES.get(i).copied()))
}

/// Types d'objet dont la configuration est un `GASpecificConfig` (14496-3 tableau 1.15).
fn is_ga(aot: u64) -> bool {
    matches!(aot, 1..=4 | 6 | 7 | 17 | 19..=23)
}

/// `StreamMuxConfig` ; `Ok(None)` : configuration non prise en charge.
fn stream_mux_config(r: &mut BitReader<'_>) -> Result<Option<Config>, BitError> {
    if r.flag()? {
        // audioMuxVersion 1 : non lue.
        return Ok(None);
    }
    r.skip(1)?; // allStreamsSameTimeFraming
    let sub_frames = u32::try_from(r.u(6)?).unwrap_or(0) + 1;
    r.skip(4 + 3)?; // numProgram, numLayer : seule la 1re couche du 1er programme est lue
    let mut aot = object_type(r)?;
    let Some(sample_rate) = frequency(r)? else {
        return Ok(None);
    };
    r.skip(4)?; // channelConfiguration
    if aot == 5 || aot == 29 {
        frequency(r)?; // extensionSamplingFrequencyIndex
        aot = object_type(r)?;
        if aot == 22 {
            r.skip(4)?; // extensionChannelConfiguration
        }
    }
    if !is_ga(aot) || sample_rate == 0 {
        return Ok(None);
    }
    // ER AAC-LD (23) : 512 ou 480 échantillons ; autres : 1024 ou 960 (`frameLengthFlag`).
    let short = r.flag()?;
    let per_frame = match (aot, short) {
        (23, false) => 512,
        (23, true) => 480,
        (_, false) => 1024,
        (_, true) => 960,
    };
    Ok(Some(Config {
        samples: per_frame * sub_frames,
        sample_rate,
    }))
}

impl Syntax for Latm {
    const HEADER_BYTES: usize = 3;

    fn sync_start(b: u8) -> bool {
        b == 0x56
    }

    fn header(b: &[u8]) -> Option<Header> {
        let b: &[u8; 3] = b.get(..3)?.try_into().ok()?;
        if b[0] != 0x56 || b[1] & 0xE0 != 0xE0 {
            return None;
        }
        let length = (usize::from(b[1] & 0x1F) << 8) | usize::from(b[2]);
        (length >= 1).then_some(Header {
            len: 3 + length,
            samples: 0,
            sample_rate: 0,
            key: 0,
            dependent: false,
        })
    }

    fn timing(&mut self, _h: &Header, frame: Option<&[u8]>) -> (u32, u32) {
        if let Some(frame) = frame {
            let mut r = BitReader::new(frame.get(3..).unwrap_or_default());
            // useSameStreamMux = 0 : nouvelle configuration (illisible ⇒ inconnue).
            if r.flag() == Ok(false) {
                self.config = stream_mux_config(&mut r).ok().flatten();
            }
        }
        self.config.map_or((0, 0), |c| (c.samples, c.sample_rate))
    }
}
