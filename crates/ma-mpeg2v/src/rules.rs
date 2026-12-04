//! Règles de contrôle MPEG-2 vidéo : une statique par règle, paramètres `clause` et `value`.
//!
//! Clauses de l'ISO/CEI 13818-2:2013 (Rec. UIT-T H.262).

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
    /// `marker_bit` = 0 dans `sequence_header`. Même message (`syn-mpeg2-marker-bit`) pour les
    /// autres emplacements, qui n'ont que leur clause en propre : [`MARKER_BIT_SEQ_EXT`],
    /// [`MARKER_BIT_DISPLAY`], [`MARKER_BIT_TIME_CODE`]. Seule celle-ci est dans [`ALL`] (une
    /// entrée par message).
    MARKER_BIT, "syn-mpeg2-marker-bit", "ISO/IEC 13818-2 §6.2.2.1", Error);
rule!(
    /// `marker_bit` = 0 dans `sequence_extension`.
    MARKER_BIT_SEQ_EXT, "syn-mpeg2-marker-bit", "ISO/IEC 13818-2 §6.2.2.3", Error);
rule!(
    /// `marker_bit` = 0 dans `sequence_display_extension`.
    MARKER_BIT_DISPLAY, "syn-mpeg2-marker-bit", "ISO/IEC 13818-2 §6.2.2.4", Error);
rule!(
    /// `marker_bit` = 0 dans le `time_code` de `group_of_pictures_header`.
    MARKER_BIT_TIME_CODE, "syn-mpeg2-marker-bit", "ISO/IEC 13818-2 §6.2.2.6", Error);
rule!(
    /// `horizontal_size_value` ou `vertical_size_value` nul : `value` = 0.
    SEQ_SIZE, "syn-mpeg2-seq-size", "ISO/IEC 13818-2 §6.3.3", Error);
rule!(
    /// `aspect_ratio_information` = 0 (interdit) ou 5 à 15 (réservé). En MPEG-1 (séquence en
    /// vigueur sans `sequence_extension`), 1 à 14 sont admis (`pel_aspect_ratio`).
    ASPECT_RATIO, "syn-mpeg2-aspect-ratio", "ISO/IEC 13818-2 §6.3.3, table 6-3", Error);
rule!(
    /// `frame_rate_code` = 0 (interdit) ou 9 à 15 (réservé).
    FRAME_RATE, "syn-mpeg2-frame-rate", "ISO/IEC 13818-2 §6.3.3, table 6-4", Error);
rule!(
    /// `profile_and_level_indication` : profil ou niveau réservé.
    PROFILE_LEVEL, "syn-mpeg2-profile-level", "ISO/IEC 13818-2 §8, tables 8-2 et 8-3", Warning);
rule!(
    /// `chroma_format` = 0 (réservé).
    CHROMA_FORMAT, "syn-mpeg2-chroma-format", "ISO/IEC 13818-2 §6.3.5, table 6-5", Error);
rule!(
    /// `extension_start_code_identifier` réservé (0, 6, 13 à 15).
    EXTENSION_ID, "syn-mpeg2-extension-id", "ISO/IEC 13818-2 §6.3.1, table 6-2", Warning);
rule!(
    /// Extension reçue à une place où la norme ne l'admet pas : `value` =
    /// `extension_start_code_identifier`.
    EXTENSION_PLACE, "syn-mpeg2-extension-place", "ISO/IEC 13818-2 §6.2.2.2", Warning);
rule!(
    /// `picture_coding_type` = 0 (interdit), 5 à 7 (réservé), ou 4 (images D, MPEG-1
    /// seulement) dans une séquence MPEG-2.
    PICTURE_TYPE, "syn-mpeg2-picture-type", "ISO/IEC 13818-2 §6.3.9, table 6-12", Error);
rule!(
    /// `f_code[s][t]` = 0 (interdit) ou 10 à 14 (réservé).
    F_CODE, "syn-mpeg2-f-code", "ISO/IEC 13818-2 §6.3.10", Error);
rule!(
    /// `picture_structure` = 0 (réservé).
    PICTURE_STRUCTURE, "syn-mpeg2-picture-structure", "ISO/IEC 13818-2 §6.3.10, table 6-14", Error);
rule!(
    /// `quantiser_scale_code` = 0 (interdit).
    QUANTISER_SCALE, "syn-mpeg2-quantiser-scale", "ISO/IEC 13818-2 §6.3.16", Error);
rule!(
    /// Ligne de la tranche au-delà de la hauteur de l'image en macroblocs : `value` = position
    /// verticale lue (`slice_vertical_position`, extension comprise).
    SLICE_POSITION, "syn-mpeg2-slice-position", "ISO/IEC 13818-2 §6.3.16", Error);
rule!(
    /// `time_code` : heures > 23, minutes ou secondes > 59 : `value` = la valeur fautive.
    TIME_CODE, "syn-mpeg2-time-code", "ISO/IEC 13818-2 §6.3.8", Warning);
rule!(
    /// `sequence_header` de contenu différent du précédent (matrices de quantification mises à
    /// part) sans `sequence_end_code` entre les deux : marqué sur le premier champ qui diffère,
    /// `value` = sa nouvelle valeur.
    SEQ_CHANGED, "syn-mpeg2-seq-changed", "ISO/IEC 13818-2 §6.1.1.6", Error);

/// Une règle par message de la crate, dans l'ordre de [`crate::MESSAGES`] (les variantes de
/// clause de `marker_bit` partagent l'entrée de [`MARKER_BIT`]).
pub const ALL: &[&Rule] = &[
    &MARKER_BIT,
    &SEQ_SIZE,
    &ASPECT_RATIO,
    &FRAME_RATE,
    &PROFILE_LEVEL,
    &CHROMA_FORMAT,
    &EXTENSION_ID,
    &EXTENSION_PLACE,
    &PICTURE_TYPE,
    &F_CODE,
    &PICTURE_STRUCTURE,
    &QUANTISER_SCALE,
    &SLICE_POSITION,
    &TIME_CODE,
    &SEQ_CHANGED,
];
