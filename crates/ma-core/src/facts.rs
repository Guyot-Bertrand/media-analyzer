//! Faits typés tirés des paramètres d'une vidéo, communs aux codecs.
//!
//! [`VideoFacts`] décrit une **séquence** ([`Sequence`]) : chaque codec remplit ce que déclarent
//! ses jeux de paramètres (`ma_h264::facts`, `ma_h265::facts`, `ma_mpeg2v::facts`), `ma-es` y
//! ajoute ce que disent les SEI et l'image de la 1re access unit. Un champ absent du flux donne
//! `None`, jamais une valeur supposée ; une valeur « non spécifiée » (2 en H.273) est déclarée,
//! et gardée telle quelle. [`VideoFacts::source`] dit l'unité et le champ d'un fait.

use crate::hdr::{ContentLight, DoviConfig, Mastering};
use crate::{Codec, Ratio, SeqInfo};

/// Fait d'une vidéo : une ligne de la fiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FactId {
    Size,
    Scan,
    Aspect,
    Crop,
    FrameRate,
    PicStruct,
    OutputOrder,
    Profile,
    Level,
    Chroma,
    BitDepth,
    Entropy,
    References,
    Tiles,
    Primaries,
    Transfer,
    Matrix,
    Range,
    ChromaLoc,
    HdrNature,
    Mastering,
    ContentLight,
    DynamicHdr,
    RapInterval,
    RandomAccess,
    Delimiters,
    Bitrate,
}

impl FactId {
    /// Tous les faits, dans l'ordre de leur déclaration.
    pub const ALL: [FactId; 27] = [
        FactId::Size,
        FactId::Scan,
        FactId::Aspect,
        FactId::Crop,
        FactId::FrameRate,
        FactId::PicStruct,
        FactId::OutputOrder,
        FactId::Profile,
        FactId::Level,
        FactId::Chroma,
        FactId::BitDepth,
        FactId::Entropy,
        FactId::References,
        FactId::Tiles,
        FactId::Primaries,
        FactId::Transfer,
        FactId::Matrix,
        FactId::Range,
        FactId::ChromaLoc,
        FactId::HdrNature,
        FactId::Mastering,
        FactId::ContentLight,
        FactId::DynamicHdr,
        FactId::RapInterval,
        FactId::RandomAccess,
        FactId::Delimiters,
        FactId::Bitrate,
    ];

    /// Rang dans [`FactId::ALL`] : code écrit dans la base de travail.
    #[must_use]
    pub fn code(self) -> u8 {
        self as u8
    }

    /// Fait de code `code` ([`FactId::code`]).
    #[must_use]
    pub fn from_code(code: u8) -> Option<FactId> {
        FactId::ALL.get(usize::from(code)).copied()
    }
}

/// Unité d'où vient un fait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FactUnit {
    Vps,
    Sps,
    Pps,
    SequenceHeader,
    SequenceExtension,
    SequenceDisplayExtension,
    /// MPEG-2 : `picture_coding_extension`.
    PictureExtension,
    /// Message SEI, par son `payloadType`.
    Sei(u32),
    /// Déclaration du conteneur (boîte, descripteur), hors du flux élémentaire.
    Container,
}

/// Origine d'un fait : unité, et nom normatif du champ (celui des arbres de syntaxe ; pour
/// [`FactUnit::Container`], celui de la déclaration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FactSource {
    pub unit: FactUnit,
    pub field: &'static str,
}

/// Origine de chaque fait ; `None` : fait non déclaré, mesuré ou sans champ propre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactSources([Option<FactSource>; FactId::ALL.len()]);

impl Default for FactSources {
    fn default() -> Self {
        Self([None; FactId::ALL.len()])
    }
}

impl FactSources {
    #[must_use]
    pub fn get(&self, f: FactId) -> Option<FactSource> {
        self.0[f as usize]
    }

    /// Le fait `f` vient du champ `field` de `unit` (remplace l'origine précédente).
    pub fn set(&mut self, f: FactId, unit: FactUnit, field: &'static str) {
        self.0[f as usize] = Some(FactSource { unit, field });
    }

    /// [`Self::set`] si `declared` : un champ absent du flux n'a pas d'origine.
    pub fn set_if(&mut self, declared: bool, f: FactId, unit: FactUnit, field: &'static str) {
        if declared {
            self.set(f, unit, field);
        }
    }
}

/// Nature du signal, déduite du transfert et des métadonnées HDR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrNature {
    /// Transfert déclaré, ni PQ ni HLG.
    Sdr,
    /// PQ sans métadonnée statique ni HDR10+.
    Pq,
    /// PQ avec volume de couleur de l'écran de mastering, ou un niveau de lumière indiqué (0 : non
    /// indiqué, voir [`ContentLight::is_indicated`]).
    Hdr10,
    /// PQ avec métadonnées dynamiques SMPTE ST 2094-40.
    Hdr10Plus,
    Hlg,
    /// `profile` : `None` quand seule l'unité Dolby Vision est vue, sans configuration du
    /// conteneur.
    DolbyVision {
        profile: Option<u8>,
    },
}

/// Profil déclaré, valeurs codées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProfileFact {
    /// H.264 `profile_idc` ; HEVC `general_profile_idc` ; MPEG-2 `profile_and_level_indication`
    /// entier.
    pub idc: u8,
    /// H.264 : octet des `constraint_set*_flag` (`constraint_set0_flag` en bit 7) ; HEVC :
    /// `general_profile_compatibility_flag[j]` au bit `31 − j` ; MPEG-2 : 0.
    pub compat: u32,
    /// HEVC : `max_12bit` … `one_picture_only` en bits 8 à 1, `lower_bit_rate` en bit 0 ; 0
    /// ailleurs.
    pub constraints: u16,
    /// HEVC : `general_profile_space`.
    pub space: Option<u8>,
}

/// Niveau déclaré, valeurs codées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LevelFact {
    /// H.264 `level_idc` ; HEVC `general_level_idc` ; MPEG-2 `profile_and_level_indication`
    /// entier.
    pub idc: u8,
    /// HEVC : `general_tier_flag`.
    pub high_tier: Option<bool>,
}

/// Façon dont la séquence code ses images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureCoding {
    /// Images entières seulement (HEVC : `field_seq_flag` = 0, entrelacé compris).
    Frames,
    /// Images entières ou paires de trames, au choix de chaque image (H.264 PAFF, MPEG-2).
    FramesOrFields,
    /// H.264 : comme `FramesOrFields`, les images entières étant MBAFF.
    Mbaff,
    /// HEVC `field_seq_flag` = 1 : une trame par image codée.
    Fields,
}

/// Ordre de sortie et réordonnancement déclarés.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OutputOrderFact {
    /// H.264 : `pic_order_cnt_type`.
    pub poc_type: Option<u8>,
    /// H.264 `max_num_reorder_frames` (si `bitstream_restriction_flag`) ; HEVC
    /// `sps_max_num_reorder_pics[ HighestTid ]`.
    pub max_reorder: Option<u32>,
    /// HEVC : `sps_max_latency_increase_plus1[ HighestTid ]` (0 : aucune limite).
    pub max_latency_plus1: Option<u32>,
    /// MPEG-2 : `low_delay`.
    pub low_delay: Option<bool>,
}

/// Codage entropique.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entropy {
    Cavlc,
    Cabac,
    /// MPEG-2 : codes à longueur variable.
    Vlc,
}

/// Images de référence et tampon d'images décodées.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReferencesFact {
    /// H.264 : `max_num_ref_frames`.
    pub max_ref_frames: Option<u8>,
    /// Taille déclarée du DPB, en images : H.264 `max_dec_frame_buffering` (si
    /// `bitstream_restriction_flag`) ; HEVC `sps_max_dec_pic_buffering_minus1[ HighestTid ]` + 1,
    /// telle quelle.
    pub dpb: Option<u32>,
}

/// Découpage HEVC, du PPS actif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TilesFact {
    pub columns: u16,
    pub rows: u16,
    /// `entropy_coding_sync_enabled_flag` (WPP).
    pub wavefront: bool,
}

/// HDR dynamique vu dans la 1re access unit ou déclaré par le conteneur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DynamicHdrFact {
    /// En-tête SMPTE ST 2094-40 (T.35).
    pub hdr10plus: bool,
    /// Unité Dolby Vision (métadonnées ou couche d'amélioration).
    pub dolby_vision: bool,
    /// Configuration Dolby Vision du conteneur.
    pub dovi: Option<DoviConfig>,
}

/// Débit et tampon **déclarés**. Ceux d'un HRD dont la lecture a été coupée n'y sont pas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeclaredRate {
    /// HRD H.264 (SPS) ou HEVC (SPS, sinon VPS) : une entrée par `SchedSelIdx` ; l'un des deux
    /// peut être vide.
    Hrd {
        nal: Vec<HrdRate>,
        vcl: Vec<HrdRate>,
    },
    /// MPEG-2 : `bit_rate` en bits/s et `vbv_buffer_size` en bits.
    Vbv { bit_rate: u64, buffer: u64 },
}

/// Faits **mesurés** sur le flux, jamais déclarés : ils n'ont pas de champ source. Remplis par la
/// passe de contrôle ; tous `None` à la lecture des paramètres.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Measured {
    /// Plus grand débit sur une seconde glissante, en bits/s ([`FactId::Bitrate`]).
    pub max_bps: Option<u64>,
    /// Plus grand intervalle entre deux points d'accès, en 90 kHz ([`FactId::RapInterval`]).
    pub rap_max: Option<i64>,
    /// Intervalle moyen, en 90 kHz.
    pub rap_mean: Option<i64>,
}

/// Faits d'une séquence vidéo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFacts {
    /// Données de séquence du panneau Données : taille, SAR, DAR, balayage, cadence **affichée**,
    /// noms du profil et du niveau, chrominance, profondeurs.
    pub seq: SeqInfo,
    /// Rognage en échantillons de luminance : gauche, droite, haut, bas.
    pub crop: [u32; 4],
    /// MPEG-2 : `display_horizontal_size`, `display_vertical_size`.
    pub display_size: Option<(u16, u16)>,
    /// Cadence des **images codées** (une entrée de l'index) : celle de `seq`, sauf en HEVC avec
    /// `field_seq_flag` = 1, où elle est celle des trames (le double).
    pub picture_rate: Option<Ratio>,
    /// H.264 : `fixed_frame_rate_flag`.
    pub fixed_rate: Option<bool>,
    pub coding: PictureCoding,
    /// H.264 et HEVC : `pic_struct` de la 1re `pic_timing` ; MPEG-2 : `picture_structure`.
    pub pic_struct: Option<u8>,
    pub output: OutputOrderFact,
    /// `None` : MPEG-1.
    pub profile: Option<ProfileFact>,
    pub level: Option<LevelFact>,
    /// H.264 : du PPS actif, `None` sans lui.
    pub entropy: Option<Entropy>,
    /// H.264 : `transform_8x8_mode_flag` du PPS actif.
    pub transform_8x8: Option<bool>,
    pub references: ReferencesFact,
    /// H.264 : `log2_max_mv_length_vertical`, si `bitstream_restriction_flag`.
    pub log2_max_mv_vertical: Option<u32>,
    /// H.264 : `direct_8x8_inference_flag`.
    pub direct_8x8_inference: Option<bool>,
    /// HEVC : du PPS actif (1 × 1 sans tuiles).
    pub tiles: Option<TilesFact>,
    pub video_format: Option<u8>,
    pub primaries: Option<u8>,
    /// Transfert déclaré par la séquence ; celui de la SEI est dans `alternative_transfer`.
    pub transfer: Option<u8>,
    /// `preferred_transfer_characteristics` de la SEI 147.
    pub alternative_transfer: Option<u8>,
    pub matrix: Option<u8>,
    /// Vrai : plage complète. MPEG-2 ne la déclare jamais.
    pub full_range: Option<bool>,
    /// `chroma_sample_loc_type` des trames du haut et du bas.
    pub chroma_loc: Option<(u8, u8)>,
    /// `None` : transfert absent, non spécifié ou réservé, sans Dolby Vision.
    pub hdr: Option<HdrNature>,
    pub mastering: Option<Mastering>,
    pub content_light: Option<ContentLight>,
    pub dynamic_hdr: DynamicHdrFact,
    /// Indicateur d'accès aléatoire du TS sur la 1re image ; `None` hors d'un TS.
    pub random_access: Option<bool>,
    /// H.264 et HEVC : délimiteur d'access unit (AUD) dans la 1re access unit.
    pub delimiters: Option<bool>,
    pub bit_rate: Option<DeclaredRate>,
    /// `low_delay_hrd_flag` du HRD (H.264 : SPS ; HEVC : celui de `bit_rate`). `None` sans HRD, et en
    /// MPEG-2, dont le `low_delay` est dans [`OutputOrderFact`]. À prendre avec les débits et les
    /// tailles de ce HRD ; `TimingDecl::low_delay` de `ma-es`, plus large, dit s'il faut exempter.
    pub low_delay_hrd: Option<bool>,
    pub measured: Measured,
    pub sources: FactSources,
}

impl VideoFacts {
    /// Faits d'une séquence dont seules les données `seq` sont connues : rien d'autre n'est
    /// déclaré.
    #[must_use]
    pub fn new(seq: SeqInfo) -> VideoFacts {
        VideoFacts {
            crop: [0; 4],
            display_size: None,
            picture_rate: seq.frame_rate,
            seq,
            fixed_rate: None,
            coding: PictureCoding::Frames,
            pic_struct: None,
            output: OutputOrderFact::default(),
            profile: None,
            level: None,
            entropy: None,
            transform_8x8: None,
            references: ReferencesFact::default(),
            log2_max_mv_vertical: None,
            direct_8x8_inference: None,
            tiles: None,
            video_format: None,
            primaries: None,
            transfer: None,
            alternative_transfer: None,
            matrix: None,
            full_range: None,
            chroma_loc: None,
            hdr: None,
            mastering: None,
            content_light: None,
            dynamic_hdr: DynamicHdrFact::default(),
            random_access: None,
            delimiters: None,
            bit_rate: None,
            low_delay_hrd: None,
            measured: Measured::default(),
            sources: FactSources::default(),
        }
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.seq.codec
    }

    /// Unité et champ d'où vient le fait `f` ; `None` s'il n'est pas déclaré, s'il est mesuré, ou
    /// s'il découle de la présence d'une unité plutôt que d'un champ. Débit : le champ du débit
    /// **déclaré** (le débit de [`Measured`] n'en a pas).
    #[must_use]
    pub fn source(&self, f: FactId) -> Option<FactSource> {
        self.sources.get(f)
    }

    /// Déduit la nature du signal ([`VideoFacts::hdr`]) des autres faits, et son origine.
    /// HLG : transfert 18, ou 14 avec la SEI 147 = 18 (ETSI TS 101 154 §5.14.4.4.2.1).
    pub fn deduce_hdr(&mut self) {
        const TRANSFER_SEI: FactSource = FactSource {
            unit: FactUnit::Sei(147),
            field: "preferred_transfer_characteristics",
        };
        let transfer = self.source(FactId::Transfer);
        let dynamic = self.dynamic_hdr;
        let (hdr, source) = if dynamic.dolby_vision || dynamic.dovi.is_some() {
            let profile = dynamic.dovi.map(|d| d.profile);
            let source = dynamic.dovi.map(|_| FactSource {
                unit: FactUnit::Container,
                field: "dv_profile",
            });
            (Some(HdrNature::DolbyVision { profile }), source)
        } else {
            match self.transfer {
                // Absent, non spécifié (2) ou réservé (H.273 table 3) : rien de supposé.
                None | Some(0 | 2 | 3 | 19..) => (None, None),
                Some(16) if dynamic.hdr10plus => (Some(HdrNature::Hdr10Plus), transfer),
                Some(16)
                    if self.mastering.is_some_and(Mastering::is_indicated)
                        || self.content_light.is_some_and(ContentLight::is_indicated) =>
                {
                    (Some(HdrNature::Hdr10), transfer)
                }
                Some(16) => (Some(HdrNature::Pq), transfer),
                Some(18) => (Some(HdrNature::Hlg), transfer),
                Some(14) if self.alternative_transfer == Some(18) => {
                    (Some(HdrNature::Hlg), Some(TRANSFER_SEI))
                }
                Some(_) => (Some(HdrNature::Sdr), transfer),
            }
        };
        self.hdr = hdr;
        self.sources.0[FactId::HdrNature as usize] = source;
    }
}

/// Suite d'images codées sous les mêmes paramètres de séquence, par rangs de décodage ; `last`
/// inclus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    pub index: u32,
    pub first: u32,
    pub last: u32,
}

/// Séquences d'une piste, au plus [`MAX_SEQUENCES`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sequences {
    pub list: Vec<Sequence>,
    /// La piste en compte davantage : la dernière de `list` va jusqu'à la dernière image et
    /// absorbe les suivantes.
    pub truncated: bool,
}

/// Séquences gardées au plus par piste.
pub const MAX_SEQUENCES: usize = 4_096;

/// Débit et taille de CPB déclarés par une entrée `SchedSelIdx` d'un HRD (H.264 §E.2.2,
/// H.265 §E.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HrdRate {
    /// `BitRate`, en bits/s.
    pub bit_rate: u64,
    /// `CpbSize`, en bits.
    pub cpb_size: u64,
    /// `cbr_flag`.
    pub cbr: bool,
}

impl HrdRate {
    /// Valeurs de la syntaxe, mêmes équations en H.264 et en HEVC :
    /// `(bit_rate_value_minus1 + 1) × 2^(6 + bit_rate_scale)` et
    /// `(cpb_size_value_minus1 + 1) × 2^(4 + cpb_size_scale)`. Les échelles tiennent sur 4 bits
    /// (bornées à 15) : le résultat tient toujours sur 53 bits.
    #[must_use]
    pub fn from_syntax(
        (bit_rate_value_minus1, bit_rate_scale): (u32, u8),
        (cpb_size_value_minus1, cpb_size_scale): (u32, u8),
        cbr: bool,
    ) -> Self {
        Self {
            bit_rate: (u64::from(bit_rate_value_minus1) + 1) << (6 + bit_rate_scale.min(15)),
            cpb_size: (u64::from(cpb_size_value_minus1) + 1) << (4 + cpb_size_scale.min(15)),
            cbr,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_facts_index_their_source() {
        let mut s = FactSources::default();
        for (i, f) in FactId::ALL.into_iter().enumerate() {
            assert_eq!(f as usize, i, "{f:?}");
            assert_eq!(s.get(f), None);
            s.set(f, FactUnit::Sei(u32::try_from(i).unwrap()), "x");
        }
        for (i, f) in FactId::ALL.into_iter().enumerate() {
            assert_eq!(
                s.get(f).unwrap().unit,
                FactUnit::Sei(u32::try_from(i).unwrap())
            );
            assert_eq!(FactId::from_code(f.code()), Some(f));
        }
    }
}
