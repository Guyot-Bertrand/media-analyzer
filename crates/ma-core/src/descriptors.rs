//! Descripteurs vidéo d'un PMT (ISO/IEC 13818-1 §2.6.64 et §2.6.95, Dolby Vision) : valeurs telles
//! que déclarées, sans jugement. Descripteurs de timing (§2.6.2, §2.6.32, §2.6.66, §2.6.97) à part
//! ([`TimingDescriptors`]).

use crate::hdr::DoviConfig;

/// `AVC_video_descriptor` (étiquette 0x28).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvcDescriptor {
    pub profile_idc: u8,
    /// `constraint_set0_flag` (bit 7) à `constraint_set5_flag` (bit 2), puis
    /// `AVC_compatible_flags` : l'octet du SPS entre `profile_idc` et `level_idc`.
    pub constraints: u8,
    pub level_idc: u8,
    pub still_present: bool,
    pub picture_24_hour: bool,
    pub frame_packing_sei_not_present: bool,
}

/// `HEVC_video_descriptor` (étiquette 0x38).
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe, un par élément
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HevcDescriptor {
    pub profile_space: u8,
    /// `tier_flag` : vrai pour le palier « High ».
    pub tier: bool,
    pub profile_idc: u8,
    /// `profile_compatibility_indication` : le bit `31 − j` est le drapeau `j`.
    pub compatibility: u32,
    pub progressive_source: bool,
    pub interlaced_source: bool,
    pub non_packed: bool,
    pub frame_only: bool,
    /// `copied_44bits` : les 44 bits du SPS entre `general_frame_only_constraint_flag` et
    /// `general_level_idc`.
    pub copied_44_bits: u64,
    pub level_idc: u8,
    pub still_present: bool,
    pub picture_24_hour: bool,
    pub sub_pic_hrd_params_not_present: bool,
    /// `HDR_WCG_idc` : 0 SDR, 1 WCG seul, 2 HDR et WCG, 3 non indiqué.
    pub hdr_wcg_idc: u8,
    /// `(temporal_id_min, temporal_id_max)` si `temporal_layer_subset_flag` vaut 1.
    pub temporal_ids: Option<(u8, u8)>,
}

/// Descripteurs vidéo d'un flux élémentaire ; `None` : absent ou coupé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoDescriptors {
    pub avc: Option<AvcDescriptor>,
    pub hevc: Option<HevcDescriptor>,
    /// Étiquette privée 0xB0, prise seulement si son contexte la confirme.
    pub dovi: Option<DoviConfig>,
}

/// `AVC_timing_and_HRD_descriptor` (étiquette 0x2A) ou `HEVC_timing_and_HRD_descriptor` (étiquette
/// 0x3F, extension 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingDescriptor {
    /// `hrd_management_valid_flag` : les octets passent de MB à EB selon le HRD NAL, et non par fuite.
    pub hrd_management_valid: bool,
    /// HEVC : `target_schedule_idx` ; `None` s'il est annoncé absent (0 est alors sous-entendu,
    /// mais seulement si `hrd_management_valid_flag` = 1, §2.6.98), et en AVC, où l'indice est `cpb_cnt_minus1` (§2.6.67).
    pub target_schedule_idx: Option<u8>,
}

/// `STD_descriptor` (étiquette 0x11, MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StdDescriptor {
    /// `leak_valid_flag` : les octets passent de MB à EB par fuite, et non selon `vbv_delay`.
    pub leak_valid: bool,
}

/// `video_stream_descriptor` (étiquette 0x02, MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStreamDescriptor {
    /// `still_picture_flag` : que des images fixes. À 0, il peut encore y en avoir (§2.6.3).
    pub still_picture: bool,
}

/// Descripteurs de timing d'un flux élémentaire ; `None` : absent ou coupé.
///
/// Hors de [`VideoDescriptors`] à dessein : la conformité compare ceux-là, et y verrait une PMT
/// changée quand seul un descripteur de timing change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TimingDescriptors {
    pub avc: Option<TimingDescriptor>,
    pub hevc: Option<TimingDescriptor>,
    pub std: Option<StdDescriptor>,
    pub stream: Option<VideoStreamDescriptor>,
}
