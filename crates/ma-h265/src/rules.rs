//! Règles de contrôle HEVC : une statique par règle, paramètres `clause` et `value`.
//!
//! Clauses de l'édition 2021 (V8) de la Rec. UIT-T H.265.

use ma_bits::Rule;
use ma_core::{MsgDef, Severity};

const CV: &[&str] = &["clause", "value"];

macro_rules! rule {
    ($(#[$doc:meta])* $name:ident, $id:literal, $clause:literal, $sev:ident) => {
        $(#[$doc])*
        pub static $name: Rule = Rule {
            def: MsgDef { id: $id, params: CV },
            clause: $clause,
            severity: Severity::$sev,
        };
    };
}

rule!(
    /// `forbidden_zero_bit` = 1.
    FORBIDDEN_ZERO_BIT, "syn-hevc-forbidden-zero-bit", "H.265 §7.4.2.2", Error);
rule!(
    /// `nuh_temporal_id_plus1` = 0, ou ≠ 1 pour une IRAP (types 16 à 23), un VPS, un SPS, une
    /// fin de séquence ou de flux : `value` = `nuh_temporal_id_plus1`.
    TEMPORAL_ID, "syn-hevc-temporal-id", "H.265 §7.4.2.2", Error);
rule!(
    /// `vps_reserved_0xffff_16bits` ≠ 0xFFFF (le décodeur l'ignore).
    VPS_RESERVED, "syn-hevc-vps-reserved", "H.265 §7.4.3.1", Warning);
rule!(
    /// `vps_max_sub_layers_minus1` ou `sps_max_sub_layers_minus1` > 6 : arrêt.
    MAX_SUB_LAYERS, "syn-hevc-max-sub-layers", "H.265 §7.4.3.1, §7.4.3.2.1", Error);
rule!(
    /// `sps_seq_parameter_set_id` > 15 : arrêt.
    SPS_ID, "syn-hevc-sps-id", "H.265 §7.4.3.2.1", Error);
rule!(
    /// VPS cité par le SPS absent : `value` = `sps_video_parameter_set_id`.
    SPS_VPS_MISSING, "syn-hevc-sps-vps-missing", "H.265 §7.4.3.2.1", Warning);
rule!(
    /// `chroma_format_idc` > 3 : arrêt.
    SPS_CHROMA_FORMAT, "syn-hevc-sps-chroma-format", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `pic_width_in_luma_samples` ou `pic_height_in_luma_samples` nul, ou non multiple de
    /// `MinCbSizeY` : `value` = la dimension fautive.
    SPS_SIZE, "syn-hevc-sps-size", "H.265 §7.4.3.2.1", Error);
rule!(
    /// Fenêtre de conformité plus grande que l'image : `value` = somme des deux décalages
    /// fautifs.
    SPS_CONF_WIN, "syn-hevc-sps-conf-win", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `bit_depth_luma_minus8` ou `bit_depth_chroma_minus8` > 8.
    SPS_BIT_DEPTH, "syn-hevc-sps-bit-depth", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `log2_max_pic_order_cnt_lsb_minus4` > 12 : arrêt.
    SPS_POC_LSB_BITS, "syn-hevc-sps-poc-lsb-bits", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `CtbLog2SizeY` hors de 4..6 (`MinCbLog2SizeY` ≤ `CtbLog2SizeY` par construction) :
    /// `value` = `CtbLog2SizeY`.
    SPS_CTB_SIZE, "syn-hevc-sps-ctb-size", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `num_short_term_ref_pic_sets` > 64 : arrêt.
    SPS_ST_RPS_COUNT, "syn-hevc-sps-st-rps-count", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `num_negative_pics` > 16, `num_positive_pics` au-delà de 16 − `num_negative_pics`, jeu
    /// prédit de plus de 16 images, ou `delta_idx_minus1` hors plage : arrêt.
    ST_RPS, "syn-hevc-st-rps", "H.265 §7.4.8", Error);
rule!(
    /// `num_long_term_ref_pics_sps` > 32 : arrêt.
    SPS_LT_COUNT, "syn-hevc-sps-lt-count", "H.265 §7.4.3.2.1", Error);
rule!(
    /// `vui_num_units_in_tick` ou `vui_time_scale` nul.
    VUI_TIMING, "syn-hevc-vui-timing", "H.265 §E.3.1", Error);
rule!(
    /// `cpb_cnt_minus1[ i ]` > 31 : arrêt.
    HRD_CPB_CNT, "syn-hevc-hrd-cpb-cnt", "H.265 §E.3.2", Error);
rule!(
    /// `pps_pic_parameter_set_id` > 63 : arrêt.
    PPS_ID, "syn-hevc-pps-id", "H.265 §7.4.3.3.1", Error);
rule!(
    /// SPS cité par le PPS absent, ou d'identifiant > 15 : `value` = identifiant. La syntaxe du
    /// PPS n'en dépend pas : la lecture continue, sans les contrôles qui ont besoin du SPS.
    PPS_SPS_MISSING, "syn-hevc-pps-sps-missing", "H.265 §7.4.3.3.1", Error);
rule!(
    /// `num_ref_idx_l0_default_active_minus1` ou `num_ref_idx_l1_default_active_minus1` > 14.
    PPS_REF_IDX, "syn-hevc-pps-ref-idx", "H.265 §7.4.3.3.1", Error);
rule!(
    /// `init_qp_minus26` hors de −(26 + `QpBdOffsetY`)..25 (borne basse seulement avec le SPS),
    /// ou `pps_cb_qp_offset`, `pps_cr_qp_offset` hors de −12..12.
    PPS_QP, "syn-hevc-pps-qp", "H.265 §7.4.3.3.1", Error);
rule!(
    /// `num_tile_columns_minus1` ≥ `PicWidthInCtbsY`, `num_tile_rows_minus1` ≥
    /// `PicHeightInCtbsY`, ou largeurs (hauteurs) explicites qui dépassent l'image : arrêt.
    /// Avec le SPS cité seulement.
    PPS_TILES, "syn-hevc-pps-tiles", "H.265 §7.4.3.3.1", Error);
rule!(
    /// `log2_parallel_merge_level_minus2` > `CtbLog2SizeY` − 2. Avec le SPS cité seulement.
    PPS_PARALLEL_MERGE, "syn-hevc-pps-parallel-merge", "H.265 §7.4.3.3.1", Error);

/// Toutes les règles de la crate.
pub const ALL: &[&Rule] = &[
    &FORBIDDEN_ZERO_BIT,
    &TEMPORAL_ID,
    &VPS_RESERVED,
    &MAX_SUB_LAYERS,
    &SPS_ID,
    &SPS_VPS_MISSING,
    &SPS_CHROMA_FORMAT,
    &SPS_SIZE,
    &SPS_CONF_WIN,
    &SPS_BIT_DEPTH,
    &SPS_POC_LSB_BITS,
    &SPS_CTB_SIZE,
    &SPS_ST_RPS_COUNT,
    &ST_RPS,
    &SPS_LT_COUNT,
    &VUI_TIMING,
    &HRD_CPB_CNT,
    &PPS_ID,
    &PPS_SPS_MISSING,
    &PPS_REF_IDX,
    &PPS_QP,
    &PPS_TILES,
    &PPS_PARALLEL_MERGE,
];
