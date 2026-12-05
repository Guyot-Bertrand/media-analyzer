//! Règles de contrôle H.264 : une statique par règle, paramètres `clause` et `value`.
//!
//! Clauses de l'édition 2021 (V14) de la Rec. UIT-T H.264.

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
    FORBIDDEN_ZERO_BIT, "syn-h264-forbidden-zero-bit", "H.264 §7.4.1", Error);
rule!(
    /// `reserved_zero_2bits` ≠ 0 (le décodeur l'ignore).
    SPS_RESERVED_ZERO, "syn-h264-sps-reserved-zero", "H.264 §7.4.2.1.1", Warning);
rule!(
    /// `seq_parameter_set_id` > 31 : arrêt.
    SPS_ID, "syn-h264-sps-id", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `chroma_format_idc` > 3 : arrêt.
    SPS_CHROMA_FORMAT, "syn-h264-sps-chroma-format", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `bit_depth_luma_minus8` ou `bit_depth_chroma_minus8` > 6.
    SPS_BIT_DEPTH, "syn-h264-sps-bit-depth", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `log2_max_frame_num_minus4` > 12 : arrêt.
    SPS_FRAME_NUM_BITS, "syn-h264-sps-frame-num-bits", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `pic_order_cnt_type` > 2 : arrêt.
    SPS_POC_TYPE, "syn-h264-sps-poc-type", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `log2_max_pic_order_cnt_lsb_minus4` > 12 : arrêt.
    SPS_POC_LSB_BITS, "syn-h264-sps-poc-lsb-bits", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `num_ref_frames_in_pic_order_cnt_cycle` > 255 : arrêt.
    SPS_POC_CYCLE, "syn-h264-sps-poc-cycle", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `max_num_ref_frames` > 16.
    SPS_REF_FRAMES, "syn-h264-sps-ref-frames", "H.264 §7.4.2.1.1, A.3.1", Error);
rule!(
    /// Rognage plus grand que l'image : `value` = somme des deux décalages fautifs.
    SPS_CROP, "syn-h264-sps-crop", "H.264 §7.4.2.1.1", Error);
rule!(
    /// `aspect_ratio_idc` réservé (17 à 254).
    VUI_ASPECT_RATIO, "syn-h264-vui-aspect-ratio", "H.264 §E.2.1, table E-1", Warning);
rule!(
    /// `num_units_in_tick` ou `time_scale` nul.
    VUI_TIMING, "syn-h264-vui-timing", "H.264 §E.2.1", Error);
rule!(
    /// `cpb_cnt_minus1` > 31 : arrêt.
    HRD_CPB_CNT, "syn-h264-hrd-cpb-cnt", "H.264 §E.2.2", Error);
rule!(
    /// `pic_parameter_set_id` > 255 : arrêt.
    PPS_ID, "syn-h264-pps-id", "H.264 §7.4.2.2", Error);
rule!(
    /// SPS cité par le PPS absent (ou d'identifiant > 31) quand une tranche active ce PPS :
    /// `value` = identifiant du SPS (borné à 255). Posée par la tranche, qui est lue jusqu'à
    /// `pic_parameter_set_id` (`Stage::Start`) ; un PPS reçu avant son SPS est conforme
    /// (§7.4.1.2.1 : la présence n'est exigée qu'à l'activation).
    PPS_SPS_MISSING, "syn-h264-pps-sps-missing", "H.264 §7.4.1.2.1", Error);
rule!(
    /// `num_slice_groups_minus1` > 7 ou `slice_group_map_type` > 6 : arrêt.
    PPS_SLICE_GROUPS, "syn-h264-pps-slice-groups", "H.264 §7.4.2.2", Error);
rule!(
    /// `num_ref_idx_l0_default_active_minus1` ou `num_ref_idx_l1_default_active_minus1` > 31.
    PPS_REF_IDX, "syn-h264-pps-ref-idx", "H.264 §7.4.2.2", Error);
rule!(
    /// `pic_init_qp_minus26`, `pic_init_qs_minus26`, `chroma_qp_index_offset` ou
    /// `second_chroma_qp_index_offset` hors plage.
    PPS_QP, "syn-h264-pps-qp", "H.264 §7.4.2.2", Error);

rule!(
    /// PPS cité par la tranche absent : `value` = `pic_parameter_set_id`. La tranche est lue
    /// jusqu'à `pic_parameter_set_id` (`Stage::Start`). Le SPS de ce PPS absent :
    /// `PPS_SPS_MISSING`.
    SLICE_PPS_MISSING, "syn-h264-slice-pps-missing", "H.264 §7.4.3", Error);
rule!(
    /// `slice_type` > 9 : arrêt.
    SLICE_TYPE, "syn-h264-slice-type", "H.264 §7.4.3, table 7-6", Error);
rule!(
    /// Adresse du premier macrobloc (`first_mb_in_slice` × (1 + `MbaffFrameFlag`)) hors de
    /// l'image : `value` = `first_mb_in_slice`.
    SLICE_FIRST_MB, "syn-h264-slice-first-mb", "H.264 §7.4.3", Error);
rule!(
    /// `idr_pic_id` > 65 535.
    SLICE_IDR_PIC_ID, "syn-h264-slice-idr-pic-id", "H.264 §7.4.3", Error);
rule!(
    /// `num_ref_idx_l0_active_minus1` ou `num_ref_idx_l1_active_minus1` > 31 : arrêt.
    SLICE_REF_IDX, "syn-h264-slice-ref-idx", "H.264 §7.4.3", Error);
rule!(
    /// `cabac_init_idc` > 2.
    SLICE_CABAC_INIT, "syn-h264-slice-cabac-init", "H.264 §7.4.3", Error);
rule!(
    /// `SliceQPY` = 26 + `pic_init_qp_minus26` + `slice_qp_delta` hors de −`QpBdOffsetY`..51 :
    /// `value` = `SliceQPY`.
    SLICE_QP, "syn-h264-slice-qp", "H.264 §7.4.3", Error);
rule!(
    /// `modification_of_pic_nums_idc` > 3 : arrêt.
    SLICE_RPLM, "syn-h264-slice-rplm", "H.264 §7.4.3.1", Error);
rule!(
    /// `memory_management_control_operation` > 6 : arrêt.
    SLICE_MMCO, "syn-h264-slice-mmco", "H.264 §7.4.3.3", Error);
rule!(
    /// `luma_log2_weight_denom` ou `chroma_log2_weight_denom` > 7.
    SLICE_WEIGHT_DENOM, "syn-h264-slice-weight-denom", "H.264 §7.4.3.2", Error);
rule!(
    /// `disable_deblocking_filter_idc` > 2, ou `slice_alpha_c0_offset_div2` ou
    /// `slice_beta_offset_div2` hors de −6..6.
    SLICE_DEBLOCKING, "syn-h264-slice-deblocking", "H.264 §7.4.3", Error);
rule!(
    /// `payloadSize` dépasse la fin de l'unité : arrêt. Seulement sur l'unité entière (F12) ;
    /// en lecture partielle, la lecture est coupée sans faute.
    SEI_SIZE, "syn-h264-sei-size", "H.264 §7.4.2.3.1", Error);
rule!(
    /// SPS de contenu différent du précédent de même identifiant, dans une image qui n'est pas
    /// IDR (le SPS en vigueur ne change qu'au début d'une séquence codée) : `value` =
    /// `seq_parameter_set_id`. Posée par le découpeur (`ma-es`) à la 1re tranche de l'image.
    SPS_REDEFINED, "syn-h264-sps-redefined", "H.264 §7.4.1.2.1", Error);

/// Toutes les règles de la crate.
pub const ALL: &[&Rule] = &[
    &FORBIDDEN_ZERO_BIT,
    &SPS_RESERVED_ZERO,
    &SPS_ID,
    &SPS_CHROMA_FORMAT,
    &SPS_BIT_DEPTH,
    &SPS_FRAME_NUM_BITS,
    &SPS_POC_TYPE,
    &SPS_POC_LSB_BITS,
    &SPS_POC_CYCLE,
    &SPS_REF_FRAMES,
    &SPS_CROP,
    &VUI_ASPECT_RATIO,
    &VUI_TIMING,
    &HRD_CPB_CNT,
    &PPS_ID,
    &PPS_SPS_MISSING,
    &PPS_SLICE_GROUPS,
    &PPS_REF_IDX,
    &PPS_QP,
    &SLICE_PPS_MISSING,
    &SLICE_TYPE,
    &SLICE_FIRST_MB,
    &SLICE_IDR_PIC_ID,
    &SLICE_REF_IDX,
    &SLICE_CABAC_INIT,
    &SLICE_QP,
    &SLICE_RPLM,
    &SLICE_MMCO,
    &SLICE_WEIGHT_DENOM,
    &SLICE_DEBLOCKING,
    &SEI_SIZE,
    &SPS_REDEFINED,
];
