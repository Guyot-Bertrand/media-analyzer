//! Enregistrements de configuration des entrées d'échantillon : `avcC` (ISO/IEC 14496-15 §5.3.3),
//! `hvcC` (§8.3.3), `esds` (14496-1 §7.2.6 et 14496-3 §1.6.2.1), `dac3` et `dec3` (ETSI TS 102 366
//! annexe F). Lecture tolérante : un enregistrement coupé rend ce qui en a été lu.

use crate::cursor::Cur;

/// Configuration du décodeur d'une entrée d'échantillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecConfig {
    Avc(AvcConfig),
    Hevc(HevcConfig),
    Mpeg2Video,
    /// AAC : `object_type` (`audioObjectType` de l'`AudioSpecificConfig`, ou profil MPEG-2 AAC
    /// 1 à 3), fréquence et voies (de l'entrée quand l'`AudioSpecificConfig` ne les donne pas).
    Aac {
        object_type: u8,
        rate: u32,
        channels: u8,
    },
    Ac3,
    Eac3,
    MpegAudio,
    /// Entrée `evte` (échantillons d'événements).
    Event,
    /// Format non lu, ou enregistrement absent ou illisible.
    Other,
}

/// `AVCDecoderConfigurationRecord`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AvcConfig {
    pub profile: u8,
    pub compat: u8,
    pub level: u8,
    /// Longueur du préfixe de taille des unités NAL (1, 2 ou 4 ; 3 si le fichier le dit).
    pub length_size: u8,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    /// SPS d'extension (profils 100, 110, 122 et 144).
    pub sps_ext: Vec<Vec<u8>>,
}

/// `HEVCDecoderConfigurationRecord`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HevcConfig {
    pub profile_space: u8,
    pub tier: bool,
    pub profile: u8,
    pub level: u8,
    pub length_size: u8,
    /// Tableaux d'unités NAL : type (32 VPS, 33 SPS, 34 PPS, 39/40 SEI…) et unités.
    pub arrays: Vec<(u8, Vec<Vec<u8>>)>,
}

/// `n` unités précédées de leur longueur sur 16 bits ; s'arrête à la première coupée.
fn nal_list(c: &mut Cur<'_>, n: usize, out: &mut Vec<Vec<u8>>) -> Option<()> {
    for _ in 0..n {
        let len = c.u16()?;
        out.push(c.take(usize::from(len))?.to_vec());
    }
    Some(())
}

/// `avcC` (charge de la boîte) ; `None` si les quatre premiers champs manquent.
#[must_use]
pub fn parse_avcc(b: &[u8]) -> Option<AvcConfig> {
    let mut c = Cur::new(b);
    c.u8()?;
    let mut cfg = AvcConfig {
        profile: c.u8()?,
        compat: c.u8()?,
        level: c.u8()?,
        length_size: (c.u8()? & 3) + 1,
        ..AvcConfig::default()
    };
    let _ = (|| {
        let n = usize::from(c.u8()? & 0x1F);
        nal_list(&mut c, n, &mut cfg.sps)?;
        let n = usize::from(c.u8()?);
        nal_list(&mut c, n, &mut cfg.pps)?;
        if matches!(cfg.profile, 100 | 110 | 122 | 144) && c.remaining() >= 4 {
            c.skip(3)?;
            let n = usize::from(c.u8()?);
            nal_list(&mut c, n, &mut cfg.sps_ext)?;
        }
        Some(())
    })();
    Some(cfg)
}

/// `hvcC` (charge de la boîte) ; `None` si l'en-tête fixe (23 octets) manque.
#[must_use]
pub fn parse_hvcc(b: &[u8]) -> Option<HevcConfig> {
    let mut c = Cur::new(b);
    c.u8()?;
    let p = c.u8()?;
    c.skip(4 + 6)?;
    let level = c.u8()?;
    c.skip(2 + 1 + 1 + 1 + 1 + 2)?;
    let length_size = (c.u8()? & 3) + 1;
    let mut cfg = HevcConfig {
        profile_space: p >> 6,
        tier: p & 0x20 != 0,
        profile: p & 0x1F,
        level,
        length_size,
        arrays: Vec::new(),
    };
    let _ = (|| {
        let n = c.u8()?;
        for _ in 0..n {
            let kind = c.u8()? & 0x3F;
            let count = usize::from(c.u16()?);
            let mut nals = Vec::new();
            let done = nal_list(&mut c, count, &mut nals);
            cfg.arrays.push((kind, nals));
            done?;
        }
        Some(())
    })();
    Some(cfg)
}

/// Contenu d'un `esds` utile au choix du codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct EsInfo {
    pub oti: u8,
    /// `AudioSpecificConfig` : `(audioObjectType, fréquence, voies)`, 0 quand inconnu.
    pub asc: Option<(u8, u32, u8)>,
}

/// Descripteur suivant : étiquette et corps (longueur sur 1 à 4 octets de 7 bits).
fn descriptor<'a>(c: &mut Cur<'a>) -> Option<(u8, Cur<'a>)> {
    let tag = c.u8()?;
    let mut len = 0usize;
    for _ in 0..4 {
        let b = c.u8()?;
        len = (len << 7) | usize::from(b & 0x7F);
        if b & 0x80 == 0 {
            break;
        }
    }
    let n = len.min(c.remaining());
    Some((tag, Cur::new(c.take(n)?)))
}

/// `esds` (charge de la boîte, version et drapeaux compris).
pub(crate) fn parse_esds(b: &[u8]) -> Option<EsInfo> {
    let mut c = Cur::new(b);
    c.full()?;
    let (tag, mut es) = descriptor(&mut c)?;
    if tag != 3 {
        return None;
    }
    es.u16()?;
    let flags = es.u8()?;
    if flags & 0x80 != 0 {
        es.u16()?;
    }
    if flags & 0x40 != 0 {
        let n = es.u8()?;
        es.skip(usize::from(n))?;
    }
    if flags & 0x20 != 0 {
        es.u16()?;
    }
    loop {
        let (tag, mut dcd) = descriptor(&mut es)?;
        if tag != 4 {
            continue;
        }
        let mut info = EsInfo {
            oti: dcd.u8()?,
            asc: None,
        };
        if dcd.skip(12).is_some() {
            while let Some((tag, mut dsi)) = descriptor(&mut dcd) {
                if tag == 5 {
                    info.asc = audio_specific_config(dsi.rest());
                    break;
                }
            }
        }
        return Some(info);
    }
}

/// Fréquences des `samplingFrequencyIndex` 0 à 12.
const AAC_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// Lecteur de bits (poids fort d'abord) sur l'`AudioSpecificConfig`.
struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.b.get(self.pos / 8)?;
            v = (v << 1) | u32::from((byte >> (7 - self.pos % 8)) & 1);
            self.pos += 1;
        }
        Some(v)
    }
}

/// `(audioObjectType, fréquence, voies)` ; fréquence 0 pour un index réservé.
fn audio_specific_config(b: &[u8]) -> Option<(u8, u32, u8)> {
    let mut r = Bits { b, pos: 0 };
    let mut aot = r.read(5)?;
    if aot == 31 {
        aot = 32 + r.read(6)?;
    }
    let idx = r.read(4)?;
    let rate = if idx == 15 {
        r.read(24)?
    } else {
        AAC_RATES.get(idx as usize).copied().unwrap_or(0)
    };
    let channels = r.read(4)?;
    Some((
        u8::try_from(aot).unwrap_or(u8::MAX),
        rate,
        u8::try_from(channels).unwrap_or(0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avcc_cut_keeps_header() {
        let c = parse_avcc(&[1, 66, 0xC0, 30, 0xFF, 0xE1, 0, 9]).unwrap();
        assert_eq!((c.profile, c.level, c.length_size), (66, 30, 4));
        assert_eq!(c.sps.len(), 0);
        assert!(parse_avcc(&[1, 66]).is_none());
    }

    #[test]
    fn asc_explicit_rate_and_escape_object_type() {
        // AOT 2, index 15, fréquence 0x00_BB80 explicite, 2 voies.
        let b = [0x17, 0x80, 0x5D, 0xC0, 0x10];
        assert_eq!(audio_specific_config(&b), Some((2, 48_000, 2)));
        // AOT 31 → 32 + 6 bits.
        assert_eq!(
            audio_specific_config(&[0xF8, 0x26, 0x20]).map(|a| a.0),
            Some(33)
        );
    }
}
