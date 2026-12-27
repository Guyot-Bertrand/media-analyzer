//! Enregistrements de configuration des entrées d'échantillon : `avcC` (ISO/IEC 14496-15 §5.3.3),
//! `hvcC` (§8.3.3), `esds` (14496-1 §7.2.6 et 14496-3 §1.6.2.1), `dac3` et `dec3` (ETSI TS 102 366
//! annexe F), `dvcC` et `dvvC` (Dolby Vision). Lecture tolérante : un enregistrement coupé rend ce
//! qui en a été lu.

use ma_core::hdr::{ContentLight, DoviConfig, Mastering};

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
    /// `general_profile_compatibility_flags` : le bit `31 − j` est le drapeau `j`.
    pub compat: u32,
    /// `general_constraint_indicator_flags` (48 bits, poids fort d'abord).
    pub constraint: u64,
    pub level: u8,
    pub length_size: u8,
    /// Tableaux d'unités NAL : type (32 VPS, 33 SPS, 34 PPS, 39/40 SEI…) et unités.
    pub arrays: Vec<(u8, Vec<Vec<u8>>)>,
}

/// Plafond d'unités gardées dans un enregistrement : `hit` quand une unité a été ignorée.
struct Cap {
    left: u32,
    hit: bool,
}

/// `n` unités précédées de leur longueur sur 16 bits ; s'arrête à la première coupée. Les unités
/// vides sont ignorées, celles au-delà du plafond aussi (lues, non gardées).
fn nal_list(c: &mut Cur<'_>, n: usize, out: &mut Vec<Vec<u8>>, cap: &mut Cap) -> Option<()> {
    for _ in 0..n {
        let len = c.u16()?;
        let nal = c.take(usize::from(len))?;
        if nal.is_empty() {
            continue;
        }
        if cap.left == 0 {
            cap.hit = true;
            continue;
        }
        cap.left -= 1;
        out.push(nal.to_vec());
    }
    Some(())
}

/// `avcC` (charge de la boîte) ; `None` si les quatre premiers champs manquent. Au plus
/// `max_sets` unités gardées (SPS, PPS, SPS d'extension ensemble) ; le booléen dit qu'il y en
/// avait d'autres.
#[must_use]
pub fn parse_avcc(b: &[u8], max_sets: u32) -> Option<(AvcConfig, bool)> {
    let mut c = Cur::new(b);
    c.u8()?;
    let mut cfg = AvcConfig {
        profile: c.u8()?,
        compat: c.u8()?,
        level: c.u8()?,
        length_size: (c.u8()? & 3) + 1,
        ..AvcConfig::default()
    };
    let mut cap = Cap {
        left: max_sets,
        hit: false,
    };
    let _ = (|| {
        let n = usize::from(c.u8()? & 0x1F);
        nal_list(&mut c, n, &mut cfg.sps, &mut cap)?;
        let n = usize::from(c.u8()?);
        nal_list(&mut c, n, &mut cfg.pps, &mut cap)?;
        if matches!(cfg.profile, 100 | 110 | 122 | 144) && c.remaining() >= 4 {
            c.skip(3)?;
            let n = usize::from(c.u8()?);
            nal_list(&mut c, n, &mut cfg.sps_ext, &mut cap)?;
        }
        Some(())
    })();
    Some((cfg, cap.hit))
}

/// `hvcC` (charge de la boîte) ; `None` si l'en-tête fixe (23 octets) manque. Au plus
/// `max_sets` unités gardées (tous tableaux confondus) ; le booléen dit qu'il y en avait d'autres.
#[must_use]
pub fn parse_hvcc(b: &[u8], max_sets: u32) -> Option<(HevcConfig, bool)> {
    let mut c = Cur::new(b);
    c.u8()?;
    let p = c.u8()?;
    let compat = c.u32()?;
    let constraint = c
        .take(6)?
        .iter()
        .fold(0u64, |v, &b| (v << 8) | u64::from(b));
    let level = c.u8()?;
    c.skip(2 + 1 + 1 + 1 + 1 + 2)?;
    let length_size = (c.u8()? & 3) + 1;
    let mut cfg = HevcConfig {
        profile_space: p >> 6,
        tier: p & 0x20 != 0,
        profile: p & 0x1F,
        compat,
        constraint,
        level,
        length_size,
        arrays: Vec::new(),
    };
    let mut cap = Cap {
        left: max_sets,
        hit: false,
    };
    let _ = (|| {
        let n = c.u8()?;
        for _ in 0..n {
            let kind = c.u8()? & 0x3F;
            let count = usize::from(c.u16()?);
            let mut nals = Vec::new();
            let done = nal_list(&mut c, count, &mut nals, &mut cap);
            if !nals.is_empty() {
                cfg.arrays.push((kind, nals));
            }
            done?;
        }
        Some(())
    })();
    Some((cfg, cap.hit))
}

/// `DOVIDecoderConfigurationRecord` (charge d'une boîte `dvcC` ou `dvvC`) ; `None` si les drapeaux
/// manquent. Octet de compatibilité absent : 0, comme `FFmpeg`.
#[must_use]
pub fn parse_dovi_config(b: &[u8]) -> Option<DoviConfig> {
    let mut c = Cur::new(b);
    // dv_version_major, dv_version_minor.
    c.skip(2)?;
    Some(DoviConfig::from_syntax(c.u16()?, c.u8()))
}

/// `MasteringDisplayColourVolumeBox` (`mdcv`), même syntaxe que le SEI 137 ; `None` si elle est
/// coupée.
#[must_use]
pub fn parse_mdcv(b: &[u8]) -> Option<Mastering> {
    let mut c = Cur::new(b);
    let mut point = || Some((c.u16()?, c.u16()?));
    let primaries = [point()?, point()?, point()?];
    let white = point()?;
    Some(Mastering {
        primaries,
        white,
        max_luminance: c.u32()?,
        min_luminance: c.u32()?,
    })
}

/// `ContentLightLevelBox` (`clli`), même syntaxe que le SEI 144 ; `None` si elle est coupée.
#[must_use]
pub fn parse_clli(b: &[u8]) -> Option<ContentLight> {
    let mut c = Cur::new(b);
    Some(ContentLight {
        max_cll: c.u16()?,
        max_fall: c.u16()?,
    })
}

/// Contenu d'un `esds` utile au choix du codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct EsInfo {
    pub oti: u8,
    /// `AudioSpecificConfig` : `(audioObjectType, fréquence, voies)`, 0 quand inconnu.
    pub asc: Option<(u8, u32, u8)>,
    /// `(maxBitrate, avgBitrate)` du `DecoderConfigDescriptor` ; `None` s'il est coupé avant.
    pub rates: Option<(u32, u32)>,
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
            rates: None,
        };
        // streamType et bufferSizeDB (4 octets), puis maxBitrate et avgBitrate.
        if dcd.skip(4).is_some()
            && let (Some(max), Some(avg)) = (dcd.u32(), dcd.u32())
        {
            info.rates = Some((max, avg));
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

impl Bits<'_> {
    fn left(&self) -> usize {
        (self.b.len() * 8).saturating_sub(self.pos)
    }

    fn object_type(&mut self) -> Option<u32> {
        let aot = self.read(5)?;
        if aot == 31 {
            Some(32 + self.read(6)?)
        } else {
            Some(aot)
        }
    }

    /// `samplingFrequencyIndex` (et fréquence explicite) ; 0 pour un index réservé.
    fn rate(&mut self) -> Option<u32> {
        let idx = self.read(4)?;
        if idx == 15 {
            self.read(24)
        } else {
            Some(AAC_RATES.get(idx as usize).copied().unwrap_or(0))
        }
    }

    /// `GASpecificConfig` (14496-3 §4.4.1) hors `program_config_element` ; `None` si
    /// illisible ou si la configuration des voies est 0 (PCE : la suite n'est pas lue).
    fn ga_specific(&mut self, aot: u32, channels: u32) -> Option<()> {
        self.read(1)?;
        if self.read(1)? == 1 {
            self.read(14)?;
        }
        let extension = self.read(1)?;
        if channels == 0 {
            return None;
        }
        if aot == 6 || aot == 20 {
            self.read(3)?;
        }
        if extension == 1 {
            if aot == 22 {
                self.read(16)?;
            }
            if matches!(aot, 17 | 19 | 20 | 23) {
                self.read(3)?;
            }
            self.read(1)?;
        }
        Some(())
    }
}

/// `(audioObjectType, fréquence de sortie, voies)` de l'`AudioSpecificConfig` (14496-3
/// §1.6.2.1). HE-AAC : objet 5 (29 avec PS) et fréquence de sortie de la SBR, signalée
/// explicitement (objet 5/29 en tête) ou par l'extension de synchronisation 0x2B7 en fin de
/// configuration ; sans signalisation, la fréquence du cœur. Fréquence 0 : index réservé.
fn audio_specific_config(b: &[u8]) -> Option<(u8, u32, u8)> {
    let mut r = Bits { b, pos: 0 };
    let mut aot = r.object_type()?;
    let mut rate = r.rate()?;
    let channels = r.read(4)?;
    let mut reported = aot;
    let explicit = aot == 5 || aot == 29;
    if explicit {
        if let Some(ext) = r.rate() {
            rate = ext;
        }
        aot = r.object_type().unwrap_or(2);
    }
    let ga = matches!(aot, 1..=4 | 6 | 7 | 17 | 19..=23);
    if !explicit
        && ga
        && r.ga_specific(aot, channels).is_some()
        && r.left() >= 16
        && r.read(11) == Some(0x2B7)
        && r.object_type() == Some(5)
        && r.read(1) == Some(1)
        && let Some(ext) = r.rate()
    {
        rate = ext;
        reported = 5;
        if r.left() >= 12 && r.read(11) == Some(0x548) && r.read(1) == Some(1) {
            reported = 29;
        }
    }
    // HE-AAC v2 : le cœur est mono, la stéréo paramétrique (PS, 14496-3) en sort 2 voies,
    // comme le rapportent FFmpeg et les décodeurs.
    let channels = if reported == 29 && channels == 1 {
        2
    } else {
        channels
    };
    Some((
        u8::try_from(reported).unwrap_or(u8::MAX),
        rate,
        u8::try_from(channels).unwrap_or(0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avcc_cut_keeps_header() {
        let (c, _) = parse_avcc(&[1, 66, 0xC0, 30, 0xFF, 0xE1, 0, 9], 16).unwrap();
        assert_eq!((c.profile, c.level, c.length_size), (66, 30, 4));
        assert_eq!(c.sps.len(), 0);
        assert!(parse_avcc(&[1, 66], 16).is_none());
    }

    #[test]
    fn he_aac_output_rate() {
        // Explicite : AOT 5, 24 kHz, 2 voies, extension 48 kHz, cœur AOT 2.
        assert_eq!(
            audio_specific_config(&[0x2B, 0x11, 0x88, 0x00]),
            Some((5, 48_000, 2))
        );
        // Implicite : AOT 2 à 24 kHz, extension 0x2B7, AOT 5, SBR, 48 kHz.
        assert_eq!(
            audio_specific_config(&[0x13, 0x10, 0x56, 0xE5, 0x98]),
            Some((5, 48_000, 2))
        );
        // Sans signalisation : la fréquence du cœur.
        assert_eq!(audio_specific_config(&[0x13, 0x10]), Some((2, 24_000, 2)));
        // HE-AAC v2 explicite : AOT 29, 24 kHz, cœur mono, extension 48 kHz : 2 voies en
        // sortie (PS).
        assert_eq!(
            audio_specific_config(&[0xEB, 0x09, 0x88]),
            Some((29, 48_000, 2))
        );
        // AAC-LC mono sans PS : 1 voie.
        assert_eq!(audio_specific_config(&[0x13, 0x08]), Some((2, 24_000, 1)));
    }

    #[test]
    fn zero_length_and_capped_parameter_sets() {
        // 3 SPS dont un vide, 2 PPS, plafond 2 : SPS gardés, PPS ignorés.
        let b = [
            1, 66, 0, 30, 0xFF, 0xE3, 0, 1, 0x67, 0, 0, 0, 1, 0x67, 2, 0, 1, 0x68, 0, 1, 0x68,
        ];
        let (c, capped) = parse_avcc(&b, 2).unwrap();
        assert_eq!((c.sps.len(), c.pps.len(), capped), (2, 0, true));
        let (c, capped) = parse_avcc(&b, 16).unwrap();
        assert_eq!((c.sps.len(), c.pps.len(), capped), (2, 2, false));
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
