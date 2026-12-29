//! Syntaxe HEVC (Rec. UIT-T H.265 | ISO/CEI 23008-2) : en-tête de NAL, VPS, SPS (VUI, HRD,
//! ensembles de références à court terme, listes de mise à l'échelle, extension de plage), PPS
//! (tiles, extension de plage), en-tête de segment de tranche complet (points d'entrée
//! compris), SEI (point de reprise, données utilisateur, AFD, `time_code`), AUD, fins de
//! séquence et de flux, bourrage.
//!
//! Un seul code de lecture par élément de syntaxe, générique sur l'enregistreur : `Fast` à
//! l'indexation, `TreeRecorder` pour l'arbre. Les règles violées sont relevées par champ
//! ([`rules`]) ; les noms d'éléments sont ceux de la norme.
//!
//! Arbre d'une unité : groupe racine `nal_unit`, groupe `nal_unit_header` (`forbidden_zero_bit`,
//! `nal_unit_type`, `nuh_layer_id`, `nuh_temporal_id_plus1`), groupe de la charge au nom de la
//! norme (`video_parameter_set_rbsp`, `seq_parameter_set_rbsp`, `pic_parameter_set_rbsp`…), puis
//! `rbsp_trailing_bits`. Un segment de tranche a le groupe `slice_segment_layer_rbsp`
//! (`slice_segment_header`, `byte_alignment` compris, puis le champ opaque
//! `slice_segment_data`) ; une SEI le groupe `sei_rbsp`, un groupe `sei_message` par message.
//! Une unité non lue ([`Unit::Other`], dont toute unité de
//! `nuh_layer_id` > 0) a son en-tête puis un champ opaque `rbsp_data`. Les offsets sont en bits
//! depuis le début de l'unité désemballée, en-tête de 2 octets compris.
//!
//! Un jeu de paramètres lu remplace toujours le précédent de même identifiant, même en erreur
//! (spec §3.1) ; un identifiant hors plage n'est pas rangé. Les drapeaux `start_ok`, `core_ok`
//! et `complete` disent jusqu'où il a été lu (F3).

mod grid;
mod info;
mod labels;
mod nal;
mod poc;
mod pps;
mod ptl;
pub mod rules;
mod sei;
mod slice;
mod sps;
mod vps;
mod vui;

#[cfg(test)]
mod tests;

use ma_bits::{End, Faults, Recorder};
use ma_core::facts::HrdRate;
use ma_core::hdr::{ContentLight, Mastering};
use ma_core::{MsgDef, PictureType, SeiTiming, Timecode};

pub use grid::{slice_grid, tile_grid};
pub use info::{facts, facts_shown, frame_field_info, nal_unit_name, scan, seq_info};
pub use poc::PocState;
pub use slice::{LongRef, RefSet, SliceRefs};

use ma_bits::{sat8, sat16, sat32};

/// Sous-famille des messages de syntaxe HEVC (D5).
pub const SUB_FAMILY: &str = "hevc";

/// Nombre d'identifiants de VPS (§7.4.3.1).
pub const MAX_VPS: usize = 16;
/// Nombre d'identifiants de SPS (§7.4.3.2.1).
pub const MAX_SPS: usize = 16;
/// Nombre d'identifiants de PPS (§7.4.3.3.1).
pub const MAX_PPS: usize = 64;

/// Profil, palier et niveau généraux (`profile_tier_level`, §7.3.3).
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ptl {
    pub profile_space: u8,
    /// `general_tier_flag` : vrai pour le palier « High ».
    pub tier: bool,
    pub profile_idc: u8,
    /// `general_profile_compatibility_flag[j]` au bit `31 − j` (ordre du flux).
    pub compatibility: u32,
    pub progressive_source: bool,
    pub interlaced_source: bool,
    pub frame_only: bool,
    /// Les 9 bits qui suivent `general_frame_only_constraint_flag` : drapeaux de contrainte
    /// des profils d'extension de plage (`max_12bit` … `one_picture_only`) en bits 8 à 1, puis
    /// `lower_bit_rate` en bit 0 ; lus quel que soit le profil (nom du profil seulement).
    pub constraint_flags: u16,
    pub level_idc: u8,
}

/// Informations de temps (VPS ou VUI, §E.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub num_units_in_tick: u32,
    pub time_scale: u32,
}

/// VPS (§7.3.2.1), pour ce qui sert ailleurs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Vps {
    pub id: u8,
    /// `vps_base_layer_internal_flag`.
    pub base_layer_internal: bool,
    /// `vps_max_layers_minus1`.
    pub max_layers_minus1: u8,
    /// `vps_max_sub_layers_minus1` + 1.
    pub max_sub_layers: u8,
    pub timing: Option<Timing>,
    /// 1er HRD de l'ensemble de couches 0 (la couche de base seule, `hrd_layer_set_idx` = 0).
    pub hrd: Option<Hrd>,
    /// L'unité a été lue jusqu'au bout, `rbsp_trailing_bits` compris.
    pub complete: bool,
}

/// Ensemble de références à court terme (`st_ref_pic_set`, §7.3.7), après la dérivation de
/// §7.4.8 (équations 7-61 à 7-66) : `delta_poc[..num_negative]` = `DeltaPocS0`,
/// `delta_poc[num_negative..num_negative + num_positive]` = `DeltaPocS1` ; le bit `k` de `used`
/// est `UsedByCurrPicS0/S1` de `delta_poc[k]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StRps {
    pub num_negative: u8,
    pub num_positive: u8,
    pub delta_poc: [i32; 16],
    pub used: u16,
}

impl StRps {
    /// `NumDeltaPocs`.
    #[must_use]
    pub fn num_delta_pocs(&self) -> usize {
        usize::from(self.num_negative) + usize::from(self.num_positive)
    }
}

/// Paramètres HRD utiles aux SEI et aux faits (§E.2.2) ; longueurs en bits (valeurs « moins 1 »
/// rendues sans le décalage).
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hrd {
    /// `nal_hrd_parameters_present_flag`.
    pub nal: bool,
    /// `vcl_hrd_parameters_present_flag`.
    pub vcl: bool,
    /// `sub_pic_hrd_params_present_flag`.
    pub sub_pic_params: bool,
    pub sub_pic_cpb_params_in_pic_timing_sei: bool,
    /// `tick_divisor_minus2` + 2 : sous-ticks par tick d'horloge (§C.1, C-2) ; 0 sans paramètres de
    /// sous-image.
    pub tick_divisor: u16,
    pub du_cpb_removal_delay_increment_length: u8,
    pub dpb_output_delay_du_length: u8,
    pub initial_cpb_removal_delay_length: u8,
    pub au_cpb_removal_delay_length: u8,
    pub dpb_output_delay_length: u8,
    /// `cpb_cnt_minus1[ i ]` + 1 de la dernière sous-couche lue (`HighestTid`).
    pub cpb_cnt: u8,
    pub bit_rate_scale: u8,
    pub cpb_size_scale: u8,
    /// HRD NAL de la dernière sous-couche lue (`HighestTid`) : une entrée par `SchedSelIdx`
    /// (32 au plus), dans l'ordre ; moins que `cpb_cnt` si la lecture a été coupée.
    pub nal_rates: Vec<HrdRate>,
    /// De même pour le HRD VCL.
    pub vcl_rates: Vec<HrdRate>,
    /// Durée d'une image (d'une trame si `field_seq_flag` = 1) en tics d'horloge :
    /// `elemental_duration_in_tc_minus1` + 1 de la dernière sous-couche lue. `None` : cadence non
    /// fixe (`fixed_pic_rate_within_cvs_flag` = 0), ou valeur hors de la norme (plus de 2 048).
    pub picture_ticks: Option<u16>,
    /// `fixed_pic_rate_general_flag` de la dernière sous-couche lue : la cadence fixe vaut aussi d'une
    /// séquence à la suivante.
    pub fixed_across: bool,
    /// `low_delay_hrd_flag` de la dernière sous-couche lue.
    pub low_delay: bool,
    /// Lu en entier : les débits sont ceux de la dernière sous-couche.
    pub complete: bool,
}

/// VUI (§E.2.1), pour ce qui sert ailleurs.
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
    pub field_seq: bool,
    pub frame_field_info_present: bool,
    pub timing: Option<Timing>,
    pub hrd: Option<Hrd>,
    /// Lu jusqu'après le HRD : son absence est sûre.
    pub hrd_known: bool,
}

/// SPS (§7.3.2.2.1). Les valeurs « moins N » de la syntaxe sont rendues sans le décalage.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sps {
    pub id: u8,
    pub vps_id: u8,
    pub max_sub_layers: u8,
    pub ptl: Ptl,
    pub chroma_format_idc: u8,
    pub separate_colour_plane: bool,
    /// `pic_width_in_luma_samples`.
    pub width: u32,
    /// `pic_height_in_luma_samples`.
    pub height: u32,
    /// Gauche, droite, haut, bas, en unités de rognage (`SubWidthC`, `SubHeightC`).
    pub conf_win: [u32; 4],
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    /// `log2_max_pic_order_cnt_lsb_minus4` + 4.
    pub log2_max_poc_lsb: u8,
    /// `MinCbLog2SizeY`.
    pub log2_min_cb: u8,
    /// `CtbLog2SizeY`.
    pub log2_ctb: u8,
    pub sao: bool,
    pub st_rps: Vec<StRps>,
    /// `sps_max_dec_pic_buffering_minus1[ HighestTid ]` + 1 (dernière sous-couche), telle quelle :
    /// peut dépasser 16, le plus grand DPB de la norme.
    pub max_dec_pic_buffering: u32,
    /// `sps_max_num_reorder_pics[ HighestTid ]` (borné à 255).
    pub max_num_reorder: u8,
    /// `sps_max_latency_increase_plus1[ HighestTid ]` ; 0 : aucune limite.
    pub max_latency_increase_plus1: u32,
    pub long_term_ref_pics_present: bool,
    pub num_long_term_ref_pics_sps: u8,
    /// `used_by_curr_pic_lt_sps_flag[ i ]` au bit `i`.
    pub used_by_curr_pic_lt_sps: u32,
    /// `lt_ref_pic_poc_lsb_sps[ i ]`.
    pub lt_ref_pic_poc_lsb_sps: Vec<u32>,
    pub temporal_mvp: bool,
    pub vui: Option<Vui>,
    /// `vui_parameters_present_flag` a été lu : sans `vui`, le SPS n'en a pas, ni HRD.
    pub vui_known: bool,
    /// Tout ce qui précède `vui_parameters_present_flag` a été lu : tout ce dont dépend
    /// l'en-tête de tranche (F3). Faux avec `sps_scc_extension_flag` = 1 : l'en-tête de tranche
    /// dépend alors de champs SCC non lus (`motion_vector_resolution_control_idc`).
    pub core_ok: bool,
    /// L'unité a été lue jusqu'au bout, `rbsp_trailing_bits` compris.
    pub complete: bool,
}

impl Default for Sps {
    fn default() -> Self {
        Self {
            id: 0,
            vps_id: 0,
            max_sub_layers: 1,
            ptl: Ptl::default(),
            chroma_format_idc: 1,
            separate_colour_plane: false,
            width: 0,
            height: 0,
            conf_win: [0; 4],
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            log2_max_poc_lsb: 4,
            log2_min_cb: 3,
            log2_ctb: 4,
            sao: false,
            st_rps: Vec::new(),
            max_dec_pic_buffering: 1,
            max_num_reorder: 0,
            max_latency_increase_plus1: 0,
            long_term_ref_pics_present: false,
            num_long_term_ref_pics_sps: 0,
            used_by_curr_pic_lt_sps: 0,
            lt_ref_pic_poc_lsb_sps: Vec::new(),
            temporal_mvp: false,
            vui: None,
            vui_known: false,
            core_ok: false,
            complete: false,
        }
    }
}

impl Sps {
    /// `PicWidthInCtbsY` et `PicHeightInCtbsY` (§7.4.3.2.1, équations 7-15 et 7-17) ; `None`
    /// si `CtbLog2SizeY` est hors plage.
    #[must_use]
    pub fn pic_size_in_ctbs(&self) -> Option<(u32, u32)> {
        if !(4..=6).contains(&self.log2_ctb) {
            return None;
        }
        let ctb = 1u32 << self.log2_ctb;
        Some((self.width.div_ceil(ctb), self.height.div_ceil(ctb)))
    }
}

/// Découpage en tiles du PPS (§7.3.2.3.1). Les valeurs « moins 1 » de la syntaxe sont rendues
/// sans le décalage, sauf les largeurs et hauteurs explicites, gardées telles quelles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tiles {
    pub uniform: bool,
    pub columns: u16,
    pub rows: u16,
    /// `column_width_minus1[ i ]` (vide si `uniform`).
    pub column_width_minus1: Vec<u16>,
    /// `row_height_minus1[ i ]` (vide si `uniform`).
    pub row_height_minus1: Vec<u16>,
}

/// PPS (§7.3.2.3.1). Les valeurs « moins 1 » de la syntaxe sont rendues sans le décalage.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pps {
    pub id: u8,
    /// Identifiant cité, borné à 255 (au-delà de 15, il ne désigne aucun SPS).
    pub sps_id: u8,
    pub dependent_slice_segments_enabled: bool,
    pub output_flag_present: bool,
    pub num_extra_slice_header_bits: u8,
    pub cabac_init_present: bool,
    pub num_ref_idx_default: [u8; 2],
    /// 26 + `init_qp_minus26`.
    pub init_qp: i32,
    pub weighted_pred: bool,
    pub weighted_bipred: bool,
    pub tiles: Option<Tiles>,
    pub entropy_coding_sync: bool,
    pub slice_chroma_qp_offsets_present: bool,
    pub deblocking_filter_override_enabled: bool,
    pub deblocking_filter_disabled: bool,
    pub loop_filter_across_slices: bool,
    pub lists_modification_present: bool,
    pub slice_segment_header_extension_present: bool,
    pub chroma_qp_offset_list_enabled: bool,
    /// Lu jusqu'à `num_extra_slice_header_bits` compris : de quoi lire un premier segment de
    /// tranche jusqu'à `slice_type` (F3).
    pub start_ok: bool,
    /// Lu jusqu'à `pps_extension_present_flag` et l'extension de plage compris : tout ce dont
    /// dépend l'en-tête de tranche (F3). Faux avec `pps_scc_extension_flag` = 1 : l'en-tête de
    /// tranche dépend alors de champs SCC non lus (`pps_slice_act_qp_offsets_present_flag`,
    /// `pps_curr_pic_ref_enabled_flag`) ; `start_ok` n'en dépend pas.
    pub core_ok: bool,
    /// L'unité a été lue jusqu'au bout, `rbsp_trailing_bits` compris.
    pub complete: bool,
}

/// Étape atteinte par la lecture d'un en-tête de segment de tranche (F3) : chacune exige plus
/// des jeux de paramètres reçus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Stage {
    /// Jusqu'à `slice_pic_parameter_set_id` ; pour un segment indépendant dont le PPS est lu
    /// jusqu'à `num_extra_slice_header_bits` (`start_ok`), jusqu'à `slice_type` compris. Le SPS
    /// n'est pas nécessaire, sauf pour `slice_segment_address` (segment qui n'est pas le
    /// premier de l'image).
    #[default]
    Start,
    /// Jusqu'à `slice_pic_order_cnt_lsb` compris (là où il serait pour une IDR ou un segment
    /// dépendant) : exige un SPS et un PPS `core_ok`.
    Picture,
    /// En-tête entier.
    Full,
}

/// En-tête de segment de tranche (§7.3.6.1), pour ce qui sert ailleurs ; les champs non lus
/// (étape non atteinte, élément absent de la syntaxe) gardent leur valeur par défaut.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceHeader {
    pub first_slice_segment_in_pic: bool,
    pub pps_id: u32,
    /// `dependent_slice_segment_flag`.
    pub dependent: bool,
    /// `slice_segment_address` (balayage raster des CTB) ; 0 pour le premier segment.
    pub segment_address: u32,
    /// 0 B, 1 P, 2 I ; `None` pour un segment dépendant (ou non lu).
    pub slice_type: Option<u8>,
    /// `pic_output_flag`, inféré à 1 quand il est absent.
    pub pic_output: bool,
    pub poc_lsb: u32,
    pub num_entry_points: u32,
    pub stage: Stage,
}

impl Default for SliceHeader {
    fn default() -> Self {
        Self {
            first_slice_segment_in_pic: false,
            pps_id: 0,
            dependent: false,
            segment_address: 0,
            slice_type: None,
            pic_output: true,
            poc_lsb: 0,
            num_entry_points: 0,
            stage: Stage::Start,
        }
    }
}

/// Type d'image d'après `slice_type` (table 7-7) : 0 ⇒ B, 1 ⇒ P, 2 ⇒ I.
#[must_use]
pub fn picture_type(slice_type: u8) -> Option<PictureType> {
    match slice_type {
        0 => Some(PictureType::B),
        1 => Some(PictureType::P),
        2 => Some(PictureType::I),
        _ => None,
    }
}

/// Image IRAP : `nal_unit_type` de `BLA_W_LP` (16) à `RSV_IRAP_VCL23` (23) (§3.73, table 7-1).
#[must_use]
pub fn is_irap(nal_unit_type: u8) -> bool {
    (16..=23).contains(&nal_unit_type)
}

/// Ce que l'indexation tire d'une unité SEI (NAL 39 ou 40).
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeiInfo {
    /// Messages dont l'en-tête a été lu.
    pub messages: u16,
    /// `recovery_poc_cnt` du 1er message `recovery_point` ; `None` s'il est absent ou
    /// illisible.
    pub recovery_poc_cnt: Option<i32>,
    /// `broken_link_flag` de ce message.
    pub recovery_broken_link: bool,
    /// `exact_match_flag` de ce message.
    pub recovery_exact_match: bool,
    /// `user_data_registered_itu_t_t35` « GA94 » avec `cc_data` utile.
    pub captions: bool,
    /// `active_format` du premier `afd_data` (« DTG1 ») qui en porte un.
    pub afd: Option<u8>,
    /// Première horloge présente du premier `time_code` (type 136) qui en porte une.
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
    Vps {
        id: u8,
    },
    Sps {
        id: u8,
    },
    Pps {
        id: u8,
        sps_id: u8,
    },
    Aud {
        pic_type: u8,
    },
    EndOfSeq,
    EndOfBitstream,
    Filler,
    /// Segment de tranche (types 0 à 9, 16 à 21) : en-tête lu au moins jusqu'à
    /// `slice_pic_parameter_set_id`.
    Slice(SliceHeader),
    /// SEI préfixe ou suffixe (types 39, 40), même lue en partie.
    Sei(SeiInfo),
    /// NAL 62 et 63, non spécifiées par la norme : Dolby Vision probable, listées sans être lues ;
    /// `rpu` : métadonnées dynamiques (62), sinon couche d'amélioration (63).
    DolbyVision {
        rpu: bool,
    },
    /// Unité listée sans être lue (types réservés, couches `nuh_layer_id` > 0).
    Other,
    /// En-tête illisible, ou jeu de paramètres sans identifiant lisible.
    Unreadable,
}

/// Résultat de la lecture d'une unité.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub nal_unit_type: u8,
    pub layer_id: u8,
    /// `nuh_temporal_id_plus1` − 1 (0 si le champ vaut 0, faute signalée).
    pub temporal_id: u8,
    pub unit: Unit,
    pub faults: Faults,
    pub end: End,
}

/// Jeux de paramètres reçus, à tableaux fixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    vps: [Option<Box<Vps>>; MAX_VPS],
    sps: [Option<Box<Sps>>; MAX_SPS],
    pps: Box<[Option<Box<Pps>>; MAX_PPS]>,
    /// SPS avec lequel lire les SEI qui en dépendent (D10).
    sei_sps: Option<u8>,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            vps: std::array::from_fn(|_| None),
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
    pub fn vps(&self, id: u8) -> Option<&Vps> {
        self.vps.get(usize::from(id))?.as_deref()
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

    /// SPS désigné par [`Context::set_sei_sps`].
    #[must_use]
    pub fn sei_sps(&self) -> Option<u8> {
        self.sei_sps
    }

    /// Lit une unité **désemballée**, en-tête de NAL compris ; range le VPS, le SPS ou le PPS
    /// lu dans le contexte. `whole = false` : `nal` n'est que le début de l'unité (la fin des
    /// données n'est pas une faute, `End::Cut`).
    pub fn parse<R: Recorder>(&mut self, nal: &[u8], whole: bool, rec: &mut R) -> Parsed {
        nal::parse(self, nal, whole, rec)
    }

    /// Délais que porte l'unité SEI préfixe `nal` de la couche de base (désemballée, entière,
    /// en-tête compris), lus avec le SPS désigné par [`Context::set_sei_sps`] et, s'il n'a pas de
    /// HRD, celui de son VPS ; rien pour une autre unité, ou sans SPS désigné.
    #[must_use]
    pub fn sei_timing(&self, nal: &[u8]) -> SeiTiming {
        sei::timing(self, nal)
    }

    /// En-tête du segment de tranche `nal` (couche de base, désemballé, en-tête compris, fin coupée ou
    /// non) et son ensemble de références ; `None` pour une autre unité, ou si
    /// `slice_pic_parameter_set_id` manque.
    #[must_use]
    pub fn slice_refs(&self, nal: &[u8]) -> Option<SliceRefs> {
        slice::refs(self, nal)
    }
}

/// Messages de la crate : règles (vérifiées contre `locales/{fr,en}/engine.ftl`). Les
/// interprétations sont des noms normatifs ou les messages communs de `ma-bits`.
pub const MESSAGES: &[MsgDef] = &[
    rules::FORBIDDEN_ZERO_BIT.def,
    rules::TEMPORAL_ID.def,
    rules::VPS_RESERVED.def,
    rules::VPS_LAYER_SETS.def,
    rules::VPS_HRD_COUNT.def,
    rules::MAX_SUB_LAYERS.def,
    rules::SPS_ID.def,
    rules::SPS_VPS_MISSING.def,
    rules::SPS_CHROMA_FORMAT.def,
    rules::SPS_SIZE.def,
    rules::SPS_CONF_WIN.def,
    rules::SPS_BIT_DEPTH.def,
    rules::SPS_POC_LSB_BITS.def,
    rules::SPS_CTB_SIZE.def,
    rules::SPS_ST_RPS_COUNT.def,
    rules::ST_RPS.def,
    rules::SPS_LT_COUNT.def,
    rules::VUI_TIMING.def,
    rules::HRD_CPB_CNT.def,
    rules::PPS_ID.def,
    rules::PPS_SPS_MISSING.def,
    rules::PPS_REF_IDX.def,
    rules::PPS_QP.def,
    rules::PPS_TILES.def,
    rules::PPS_PARALLEL_MERGE.def,
    rules::PPS_CHROMA_QP_LIST.def,
    rules::SLICE_PPS_MISSING.def,
    rules::SLICE_ADDRESS.def,
    rules::SLICE_TYPE.def,
    rules::SLICE_IRAP_TYPE.def,
    rules::SLICE_REF_IDX.def,
    rules::SLICE_LT_COUNT.def,
    rules::SLICE_WEIGHT_DENOM.def,
    rules::SLICE_MERGE_CAND.def,
    rules::SLICE_QP.def,
    rules::SLICE_ENTRY_POINTS.def,
    rules::SEI_SIZE.def,
    rules::VPS_REDEFINED.def,
    rules::SPS_REDEFINED.def,
];
