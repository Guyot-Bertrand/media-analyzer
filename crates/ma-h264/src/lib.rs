//! Syntaxe H.264 (Rec. UIT-T H.264 | ISO/CEI 14496-10) : en-tête de NAL, SPS (VUI, HRD,
//! listes de mise à l'échelle), PPS (groupes de tranches), en-tête de tranche complet, SEI
//! (point de reprise, données utilisateur, horodatage), AUD, fins de séquence et de flux.
//!
//! Un seul code de lecture par élément de syntaxe, générique sur l'enregistreur : `Fast` à
//! l'indexation, `TreeRecorder` pour l'arbre. Les règles violées sont relevées par champ
//! ([`rules`]) ; les noms d'éléments sont ceux de la norme.
//!
//! Arbre d'une unité : groupe racine `nal_unit`, champs de l'en-tête (`forbidden_zero_bit`,
//! `nal_ref_idc`, `nal_unit_type`), groupe de la charge au nom de la norme
//! (`seq_parameter_set_data`, `pic_parameter_set_rbsp`, `access_unit_delimiter_rbsp`…), puis
//! `rbsp_trailing_bits`. Une unité non lue ([`Unit::Other`]) a son en-tête puis un champ
//! opaque `rbsp_data`. Les offsets sont en bits depuis le début de l'unité désemballée, en-tête
//! compris.
//!
//! Un jeu de paramètres lu remplace toujours le précédent de même identifiant, même en erreur
//! (spec §3.1) ; un identifiant hors plage n'est pas rangé.

mod grid;
mod info;
mod labels;
mod nal;
mod poc;
mod pps;
pub mod rules;
mod sei;
mod slice;
mod sps;
mod vui;

#[cfg(test)]
mod tests;

use ma_bits::{End, Faults, Recorder};
use ma_core::facts::HrdRate;
use ma_core::hdr::{ContentLight, Mastering};
use ma_core::{MsgDef, PictureType, SeiTiming, Timecode};

pub use grid::slice_grid;
pub use info::{facts, nal_unit_name, seq_info};
pub use labels::sar_of;
pub use poc::{Poc, PocState};
pub use slice::{SliceRefs, SliceStart, slice_start};

use ma_bits::sat8;

/// Sous-famille des messages de syntaxe H.264 (D5).
pub const SUB_FAMILY: &str = "h264";

/// Nombre d'identifiants de SPS (§7.4.2.1.1).
pub const MAX_SPS: usize = 32;
/// Nombre d'identifiants de PPS (§7.4.2.2).
pub const MAX_PPS: usize = 256;

/// Paramètres du compteur d'ordre des images (`pic_order_cnt_type`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PocParams {
    Type0 {
        log2_max_lsb: u8,
    },
    Type1 {
        delta_always_zero: bool,
        offset_for_non_ref_pic: i32,
        offset_for_top_to_bottom_field: i32,
        offset_for_ref_frame: Vec<i32>,
    },
    Type2,
}

/// Informations de temps du VUI (§E.2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub num_units_in_tick: u32,
    pub time_scale: u32,
    pub fixed_frame_rate: bool,
}

/// Paramètres HRD utiles aux SEI et aux faits (§E.2.2) ; longueurs en bits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hrd {
    pub cpb_cnt: u8,
    pub initial_cpb_removal_delay_length: u8,
    pub cpb_removal_delay_length: u8,
    pub dpb_output_delay_length: u8,
    pub time_offset_length: u8,
    /// Une entrée par `SchedSelIdx` (32 au plus), dans l'ordre ; moins que `cpb_cnt` si la
    /// lecture a été coupée.
    pub rates: Vec<HrdRate>,
}

/// Restrictions du flux (`bitstream_restriction_flag` = 1, §E.2.1), lues en entier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Restriction {
    pub log2_max_mv_length_vertical: u32,
    pub max_num_reorder_frames: u32,
    pub max_dec_frame_buffering: u32,
}

/// VUI (§E.1.1), pour ce qui sert ailleurs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vui {
    /// Rapport d'aspect d'échantillon (table E-1, ou `sar_width:sar_height`).
    pub sar: Option<(u32, u32)>,
    /// `video_format` (table E-2), si `video_signal_type_present_flag`.
    pub video_format: Option<u8>,
    /// `video_full_range_flag`, si `video_signal_type_present_flag`.
    pub full_range: Option<bool>,
    /// `colour_primaries` (table E-3), si `colour_description_present_flag`.
    pub colour_primaries: Option<u8>,
    /// `transfer_characteristics` (table E-4), si `colour_description_present_flag`.
    pub transfer_characteristics: Option<u8>,
    /// `matrix_coefficients` (table E-5), si `colour_description_present_flag`.
    pub matrix_coefficients: Option<u8>,
    /// `chroma_sample_loc_type_top_field`, `chroma_sample_loc_type_bottom_field`, si
    /// `chroma_loc_info_present_flag`.
    pub chroma_loc: Option<(u8, u8)>,
    pub timing: Option<Timing>,
    pub nal_hrd: Option<Hrd>,
    pub vcl_hrd: Option<Hrd>,
    /// Lu jusqu'après les HRD : leur absence est sûre, et ceux qui sont là sont entiers.
    pub hrd_known: bool,
    /// `low_delay_hrd_flag`, si un HRD est présent.
    pub low_delay_hrd: Option<bool>,
    pub pic_struct_present: bool,
    pub restriction: Option<Restriction>,
}

/// SPS (§7.3.2.1.1). Les valeurs « moins N » de la syntaxe sont rendues sans le décalage.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    pub id: u8,
    pub profile_idc: u8,
    /// `constraint_set0_flag` en bit de poids fort, puis `reserved_zero_2bits`.
    pub constraint_flags: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u8,
    pub separate_colour_plane: bool,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    pub log2_max_frame_num: u8,
    pub poc: PocParams,
    pub max_num_ref_frames: u8,
    /// `gaps_in_frame_num_value_allowed_flag`.
    pub gaps_in_frame_num_allowed: bool,
    pub width_mbs: u32,
    pub height_map_units: u32,
    pub frame_mbs_only: bool,
    pub mbaff: bool,
    /// `direct_8x8_inference_flag` ; `None` : SPS coupé avant lui.
    pub direct_8x8_inference: Option<bool>,
    /// Gauche, droite, haut, bas, en unités de rognage.
    pub crop: [u32; 4],
    pub vui: Option<Vui>,
    /// `vui_parameters_present_flag` a été lu : sans `vui`, le SPS n'en a pas, ni HRD.
    pub vui_known: bool,
    /// `chroma_format_idc` et les profondeurs de bits sont connus (lus, ou implicites hors des
    /// profils qui les portent) : un PPS peut compter ses listes et borner ses QP.
    pub chroma_ok: bool,
    /// Tout ce qui précède le VUI (`vui_parameters_present_flag`) a été lu.
    pub core_ok: bool,
    /// L'unité a été lue jusqu'au bout, `rbsp_trailing_bits` compris.
    pub complete: bool,
}

impl Default for Sps {
    fn default() -> Self {
        Self {
            id: 0,
            profile_idc: 0,
            constraint_flags: 0,
            level_idc: 0,
            chroma_format_idc: 1,
            separate_colour_plane: false,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            log2_max_frame_num: 4,
            poc: PocParams::Type2,
            max_num_ref_frames: 0,
            gaps_in_frame_num_allowed: false,
            width_mbs: 0,
            height_map_units: 0,
            frame_mbs_only: true,
            mbaff: false,
            direct_8x8_inference: None,
            crop: [0; 4],
            vui: None,
            vui_known: false,
            chroma_ok: false,
            core_ok: false,
            complete: false,
        }
    }
}

/// PPS (§7.3.2.2). Les valeurs « moins 1 » de la syntaxe sont rendues sans le décalage.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pps {
    pub id: u8,
    /// Identifiant cité, borné à 255 (au-delà de 31, il ne désigne aucun SPS).
    pub sps_id: u8,
    pub cabac: bool,
    pub bottom_field_pic_order_in_frame_present: bool,
    pub slice_groups: u8,
    pub slice_group_map_type: u8,
    pub slice_group_change_rate: u32,
    pub pic_size_in_map_units: u32,
    pub num_ref_idx_default: [u8; 2],
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u8,
    /// 26 + `pic_init_qp_minus26`.
    pub pic_init_qp: i32,
    pub deblocking_filter_control_present: bool,
    pub redundant_pic_cnt_present: bool,
    /// `transform_8x8_mode_flag` ; `None` si le PPS s'arrête avant (0 implicite, §7.4.2.2).
    pub transform_8x8_mode: Option<bool>,
    /// Lu jusqu'à `bottom_field_pic_order_in_frame_present_flag` compris : de quoi lire une
    /// tranche jusqu'à l'étape `Picture` (F3).
    pub picture_ok: bool,
    /// Lu jusqu'à `redundant_pic_cnt_present_flag` compris : tout ce dont dépend l'en-tête de
    /// tranche (F3).
    pub core_ok: bool,
    /// L'unité a été lue jusqu'au bout, `rbsp_trailing_bits` compris ; faux aussi quand ses
    /// listes de mise à l'échelle n'ont pas pu être comptées faute de SPS (fin opaque, sans
    /// faute : voir `pps.rs`).
    pub complete: bool,
}

/// Étape atteinte par la lecture d'un en-tête de tranche (F3) : chacune exige plus des jeux
/// de paramètres reçus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Stage {
    /// `first_mb_in_slice`, `slice_type`, `pic_parameter_set_id` : n'exige rien.
    #[default]
    Start,
    /// Jusqu'aux champs de POC compris : exige un SPS `core_ok` et un PPS `picture_ok`.
    Picture,
    /// En-tête entier : exige en plus un PPS `core_ok`.
    Full,
}

/// En-tête de tranche (§7.3.3), pour ce qui sert ailleurs ; les champs non lus (étape non
/// atteinte, élément absent de la syntaxe) valent 0.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SliceHeader {
    pub first_mb: u32,
    pub slice_type: u8,
    pub pps_id: u32,
    pub colour_plane_id: u8,
    pub frame_num: u32,
    pub field_pic: bool,
    pub bottom_field: bool,
    /// Présent dans une tranche d'IDR (NAL 5).
    pub idr_pic_id: Option<u32>,
    pub poc_lsb: u32,
    pub delta_poc_bottom: i32,
    pub delta_poc: [i32; 2],
    pub redundant_pic_cnt: u32,
    /// `memory_management_control_operation` = 5 présent.
    pub has_mmco5: bool,
    pub slice_group_change_cycle: u32,
    pub stage: Stage,
}

/// Type d'image d'après `slice_type` (table 7-6) : 0, 3, 5, 8 ⇒ P ; 1, 6 ⇒ B ; 2, 4, 7, 9 ⇒ I.
#[must_use]
pub fn picture_type(slice_type: u8) -> Option<PictureType> {
    match slice_type {
        0 | 3 | 5 | 8 => Some(PictureType::P),
        1 | 6 => Some(PictureType::B),
        2 | 4 | 7 | 9 => Some(PictureType::I),
        _ => None,
    }
}

/// Ce que l'indexation tire d'une unité SEI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeiInfo {
    /// Messages dont l'en-tête a été lu.
    pub messages: u16,
    /// 1er message de type 6 ; `None` s'il est absent ou illisible.
    pub recovery_frame_cnt: Option<u32>,
    /// `broken_link_flag` du même message (faux si `recovery_frame_cnt` est `None`).
    pub recovery_broken_link: bool,
    /// `user_data_registered_itu_t_t35` « GA94 » avec `cc_data` utile.
    pub captions: bool,
    /// `active_format` du premier `afd_data` (« DTG1 ») qui en porte un.
    pub afd: Option<u8>,
    /// Premier horodatage d'horloge d'une `pic_timing` détaillée (D10 : avec le SPS désigné par
    /// `Context::set_sei_sps`).
    pub timecode: Option<Timecode>,
    /// `mastering_display_colour_volume` (type 137), 1er message lisible.
    pub mastering: Option<Mastering>,
    /// `content_light_level_info` (type 144), 1er message lisible.
    pub content_light: Option<ContentLight>,
    /// `preferred_transfer_characteristics` du 1er `alternative_transfer_characteristics`
    /// (type 147) lisible.
    pub alternative_transfer: Option<u8>,
    /// En-tête HDR10+ (SMPTE ST 2094-40) dans un `user_data_registered_itu_t_t35`.
    pub hdr10plus: bool,
    /// `pic_struct` de la 1re `pic_timing` lisible qui en porte un (D10 : avec le SPS désigné par
    /// `Context::set_sei_sps`).
    pub pic_struct: Option<u8>,
}

/// Contenu reconnu d'une unité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unit {
    Sps {
        id: u8,
    },
    Pps {
        id: u8,
        sps_id: u8,
    },
    Aud {
        primary_pic_type: u8,
    },
    EndOfSeq,
    EndOfStream,
    Filler,
    /// Tranche (NAL 1 et 5) : en-tête lu au moins jusqu'à `pic_parameter_set_id`.
    Slice(SliceHeader),
    /// SEI (NAL 6), même lue en partie.
    Sei(SeiInfo),
    /// NAL 28, non spécifiée par la norme : métadonnées dynamiques Dolby Vision (RPU) probables,
    /// listées sans être lues ; `rpu` toujours vrai.
    DolbyVision {
        rpu: bool,
    },
    /// Unité listée sans être lue (partitions de tranche, extensions SVC, MVC et 3D…).
    Other,
    /// En-tête illisible, ou jeu de paramètres sans identifiant lisible.
    Unreadable,
}

/// Résultat de la lecture d'une unité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub nal_unit_type: u8,
    pub nal_ref_idc: u8,
    pub unit: Unit,
    pub faults: Faults,
    pub end: End,
}

/// Jeux de paramètres reçus, à tableaux fixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    sps: [Option<Box<Sps>>; MAX_SPS],
    pps: Box<[Option<Box<Pps>>; MAX_PPS]>,
    /// SPS avec lequel lire les SEI qui en dépendent (D10).
    sei_sps: Option<u8>,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            sps: std::array::from_fn(|_| None),
            pps: Box::new(std::array::from_fn(|_| None)),
            sei_sps: None,
        }
    }
}

impl Context {
    #[must_use]
    pub fn new() -> Context {
        Self::default()
    }

    #[must_use]
    pub fn sps(&self, id: u8) -> Option<&Sps> {
        self.sps.get(usize::from(id))?.as_deref()
    }

    #[must_use]
    pub fn pps(&self, id: u8) -> Option<&Pps> {
        self.pps.get(usize::from(id))?.as_deref()
    }

    /// SPS avec lequel lire les SEI qui en dépendent (D10) ; `None` : elles sont listées sans
    /// détail.
    pub fn set_sei_sps(&mut self, id: Option<u8>) {
        self.sei_sps = id;
    }

    /// Lit une unité **désemballée**, en-tête de NAL compris ; range le SPS ou le PPS lu dans
    /// le contexte. `whole = false` : `nal` n'est que le début de l'unité (la fin des données
    /// n'est pas une faute, `End::Cut`).
    pub fn parse<R: Recorder>(&mut self, nal: &[u8], whole: bool, rec: &mut R) -> Parsed {
        nal::parse(self, nal, whole, rec)
    }

    /// Délais que porte l'unité SEI `nal` (désemballée, entière, en-tête compris), lus avec le SPS
    /// désigné par [`Context::set_sei_sps`] ; rien pour une autre unité, ou sans SPS désigné.
    #[must_use]
    pub fn sei_timing(&self, nal: &[u8]) -> SeiTiming {
        sei::timing(self, nal)
    }

    /// En-tête de la tranche `nal` (NAL 1 ou 5, désemballée, en-tête compris, fin coupée ou non) et ce
    /// qu'il fait des références ; `None` pour une autre unité, ou si `pic_parameter_set_id` manque.
    #[must_use]
    pub fn slice_refs(&self, nal: &[u8]) -> Option<SliceRefs> {
        slice::refs(self, nal)
    }
}

/// Messages de la crate : règles (vérifiées contre `locales/{fr,en}/engine.ftl`). Les
/// interprétations sont des noms normatifs ou les messages communs de `ma-bits`.
pub const MESSAGES: &[MsgDef] = &[
    rules::FORBIDDEN_ZERO_BIT.def,
    rules::SPS_RESERVED_ZERO.def,
    rules::SPS_ID.def,
    rules::SPS_CHROMA_FORMAT.def,
    rules::SPS_BIT_DEPTH.def,
    rules::SPS_FRAME_NUM_BITS.def,
    rules::SPS_POC_TYPE.def,
    rules::SPS_POC_LSB_BITS.def,
    rules::SPS_POC_CYCLE.def,
    rules::SPS_REF_FRAMES.def,
    rules::SPS_CROP.def,
    rules::VUI_ASPECT_RATIO.def,
    rules::VUI_TIMING.def,
    rules::HRD_CPB_CNT.def,
    rules::PPS_ID.def,
    rules::PPS_SPS_MISSING.def,
    rules::PPS_SLICE_GROUPS.def,
    rules::PPS_REF_IDX.def,
    rules::PPS_QP.def,
    rules::SLICE_PPS_MISSING.def,
    rules::SLICE_TYPE.def,
    rules::SLICE_FIRST_MB.def,
    rules::SLICE_IDR_PIC_ID.def,
    rules::SLICE_REF_IDX.def,
    rules::SLICE_CABAC_INIT.def,
    rules::SLICE_QP.def,
    rules::SLICE_RPLM.def,
    rules::SLICE_MMCO.def,
    rules::SLICE_WEIGHT_DENOM.def,
    rules::SLICE_DEBLOCKING.def,
    rules::SEI_SIZE.def,
    rules::SPS_REDEFINED.def,
];
