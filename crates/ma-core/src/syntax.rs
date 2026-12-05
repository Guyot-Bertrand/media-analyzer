//! Interprétation d'un champ de syntaxe : nom normatif ou message traduisible ; données de
//! séquence et d'image tirées de la syntaxe.

use crate::{Codec, PictureType};

/// Identifiant Fluent et au plus deux paramètres entiers, dans l'ordre de `MsgDef::params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub id: &'static str,
    pub args: [i64; 2],
}

/// Interprétation d'une valeur lue (« High », « 4.0 », « réservé »…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interp {
    /// Nom normatif, non traduit (D7).
    Name(&'static str),
    Msg(Label),
}

/// Code temporel d'une image (horodatage d'horloge d'une SEI `pic_timing` H.264, ou
/// `time_code` HEVC et MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u16,
    /// Images sautées pour compenser une cadence NTSC (« drop frame »).
    pub drop_frame: bool,
}

/// Genre d'un jeu de paramètres vidéo (D3) ; MPEG-2 : bloc de séquence (en-tête et extensions
/// qui le suivent) et en-tête de GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind {
    Vps,
    Sps,
    Pps,
    Mpeg2Sequence,
    Mpeg2Gop,
}

impl ParamKind {
    /// Code stable (0 à 4), pour la base de travail.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            ParamKind::Vps => 0,
            ParamKind::Sps => 1,
            ParamKind::Pps => 2,
            ParamKind::Mpeg2Sequence => 3,
            ParamKind::Mpeg2Gop => 4,
        }
    }

    /// Inverse de [`ParamKind::code`] ; `None` pour un code inconnu.
    #[must_use]
    pub fn from_code(c: u8) -> Option<ParamKind> {
        Some(match c {
            0 => ParamKind::Vps,
            1 => ParamKind::Sps,
            2 => ParamKind::Pps,
            3 => ParamKind::Mpeg2Sequence,
            4 => ParamKind::Mpeg2Gop,
            _ => return None,
        })
    }
}

/// Rapport `num:den` (rapport d'aspect, fréquence d'images).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    pub num: u32,
    pub den: u32,
}

impl Ratio {
    /// `num:den` réduit ; `None` si un terme est nul ou si le résultat dépasse `u32`.
    #[must_use]
    pub fn reduced(num: u64, den: u64) -> Option<Ratio> {
        if num == 0 || den == 0 {
            return None;
        }
        let (mut a, mut b) = (num, den);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Some(Ratio {
            num: u32::try_from(num / a).ok()?,
            den: u32::try_from(den / a).ok()?,
        })
    }
}

impl Ratio {
    /// Rapport d'affichage d'une image `width` × `height` d'échantillons de rapport `sar` :
    /// SAR × largeur / hauteur, réduit.
    #[must_use]
    pub fn display(sar: Ratio, width: u32, height: u32) -> Option<Ratio> {
        Ratio::reduced(
            u64::from(sar.num) * u64::from(width),
            u64::from(sar.den) * u64::from(height),
        )
    }
}

/// Balayage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    Progressive,
    Interlaced,
    Unknown,
}

/// Format de chrominance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chroma {
    Monochrome,
    C420,
    C422,
    C444,
}

impl Chroma {
    /// `chroma_format_idc` de H.264 et HEVC (table 6-1) ; 4:2:0 au-delà de 3 (valeur fautive,
    /// signalée à la lecture du SPS).
    #[must_use]
    pub fn from_format_idc(idc: u8) -> Chroma {
        match idc {
            0 => Chroma::Monochrome,
            2 => Chroma::C422,
            3 => Chroma::C444,
            _ => Chroma::C420,
        }
    }
}

/// Données de séquence (DATA.SEQ.01), tirées des jeux de paramètres actifs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqInfo {
    pub codec: Codec,
    pub profile: Interp,
    /// `None` en MPEG-1.
    pub level: Option<Interp>,
    /// HEVC.
    pub tier: Option<Interp>,
    /// Rognage appliqué.
    pub width: u32,
    pub height: u32,
    /// Taille codée (macroblocs ou échantillons de luminance), avant rognage.
    pub coded_width: u32,
    pub coded_height: u32,
    /// Images par seconde.
    pub frame_rate: Option<Ratio>,
    pub scan: Scan,
    pub sar: Option<Ratio>,
    pub dar: Option<Ratio>,
    pub chroma: Chroma,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    /// HEVC : taille d'un CTB en échantillons de luminance.
    pub ctb_size: Option<u16>,
}

/// Structure d'une entrée d'index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicStructure {
    Frame,
    TopField,
    BottomField,
    /// Entrée faite de deux champs (deux AU).
    FieldPair,
    /// Image H.264 à trames et champs adaptatifs par macrobloc.
    Mbaff,
}

/// Données de l'image (DATA.PIC.01), tirées de la syntaxe de l'entrée d'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PicInfo {
    /// Type de la 1re tranche (P si inconnu ; HEVC : I pour une IRAP dont la tranche n'est pas
    /// lue), comme l'index.
    pub picture: PictureType,
    /// H.264 et HEVC : type de NAL de la 1re tranche.
    pub nal_unit_type: Option<u8>,
    pub nal_unit_name: Option<&'static str>,
    /// MPEG-2.
    pub temporal_reference: Option<u16>,
    pub structure: PicStructure,
    pub scan: Scan,
    /// Unités de tranche (H.264 : NAL 1 et 5 ; HEVC : segments de tranche ; MPEG-2 : tranches),
    /// des deux champs d'une paire.
    pub slices: u32,
    /// HEVC ; 1 sans tiles.
    pub tiles: Option<u32>,
    /// Jeux de paramètres présents dans l'entrée, dans l'ordre de [`ParamKind::code`].
    pub params: Vec<ParamKind>,
    pub timecode: Option<Timecode>,
    /// `active_format` (AFD) de la 1re donnée utilisateur « DTG1 » qui en porte un.
    pub afd: Option<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_kind_codes_roundtrip() {
        let all = [
            ParamKind::Vps,
            ParamKind::Sps,
            ParamKind::Pps,
            ParamKind::Mpeg2Sequence,
            ParamKind::Mpeg2Gop,
        ];
        for (i, k) in all.into_iter().enumerate() {
            assert_eq!(usize::from(k.code()), i);
            assert_eq!(ParamKind::from_code(k.code()), Some(k));
        }
        assert_eq!(ParamKind::from_code(5), None);
    }

    #[test]
    fn ratio_is_reduced() {
        assert_eq!(Ratio::reduced(1920, 1080), Some(Ratio { num: 16, den: 9 }));
        assert_eq!(Ratio::reduced(50, 1), Some(Ratio { num: 50, den: 1 }));
        assert_eq!(Ratio::reduced(0, 1), None);
        assert_eq!(Ratio::reduced(1, 0), None);
        assert_eq!(Ratio::reduced(u64::MAX, 1), None);
        let square = Ratio { num: 1, den: 1 };
        assert_eq!(
            Ratio::display(square, 720, 576),
            Some(Ratio { num: 5, den: 4 })
        );
        assert_eq!(Ratio::display(square, 0, 576), None);
    }

    #[test]
    fn chroma_of_format_idc() {
        let all = [0, 1, 2, 3, 7].map(Chroma::from_format_idc);
        assert_eq!(
            all,
            [
                Chroma::Monochrome,
                Chroma::C420,
                Chroma::C422,
                Chroma::C444,
                Chroma::C420
            ]
        );
    }
}
