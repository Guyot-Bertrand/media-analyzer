//! Messages de la conformité vidéo (identifiants Fluent, jamais de phrase), famille
//! [`ma_core::Family::Video`]. `clause` : clause normative précise. Un paramètre texte sans objet
//! vaut `"none"`.
//!
//! `unit` : nom normatif de l'unité (table 7-1 de H.264 et de H.265 ; élément de syntaxe en
//! MPEG-2), ou `"NAL <type>"` sans nom normatif ; `rank` : son rang dans l'access unit, à partir
//! de 1.

use ma_core::MsgDef;

macro_rules! msg {
    ($(#[$doc:meta])* $name:ident, $id:literal, $params:expr) => {
        $(#[$doc])*
        pub const $name: MsgDef = MsgDef { id: $id, params: &$params };
    };
}

msg!(
    /// `reason` : `late` (`unit` la précède), `repeat` (seconde AUD), `inside` (suivie d'une
    /// slice qui n'est pas la 1re de son image) ; `rank` : celui de l'AUD.
    ORDER_AUD, "vid-order-aud", ["reason", "unit", "rank", "clause"]
);
msg!(
    /// `first_mb` : `first_mb_in_slice` de la 1re slice ; `unit` : unité qui ouvre l'access unit,
    /// `none` si c'est la slice elle-même.
    ORDER_INCOMPLETE_AU, "vid-order-incomplete-au", ["first_mb", "unit", "clause"]
);
msg!(
    /// `set` : `SPS` ou `PPS` ; `id` : son identifiant ; `unit`, `rank` : la slice.
    ORDER_PARAM_UNAVAILABLE, "vid-order-param-unavailable",
    ["set", "id", "unit", "rank", "clause"]
);
msg!(
    /// `sei` : rang de l'unité SEI dans l'access unit ; `message` : rang du message dans l'unité.
    ORDER_BUFFERING_PERIOD, "vid-order-buffering-period", ["sei", "message", "clause"]
);
msg!(
    ORDER_PREFIX_LATE,
    "vid-order-prefix-late",
    ["unit", "rank", "clause"]
);
msg!(
    ORDER_SUFFIX_EARLY,
    "vid-order-suffix-early",
    ["unit", "rank", "clause"]
);
msg!(
    /// `end` : `sequence` ou `stream`.
    ORDER_END, "vid-order-end", ["end", "unit", "rank", "clause"]
);
msg!(
    /// `missing` : `picture_coding_extension` ou `sequence_extension` ; `unit`, `rank` : unité
    /// trouvée à sa place.
    ORDER_MPEG2_EXTENSION, "vid-order-mpeg2-extension", ["missing", "unit", "rank", "clause"]
);
msg!(
    /// `reason` : `gop_first` (GOP avant l'en-tête de séquence), `after_end` (image ou GOP après
    /// `sequence_end_code` sans nouvel en-tête), `second_field` (en-tête répété entre les deux
    /// trames d'une image), `b_picture` (image B juste après un en-tête de séquence).
    ORDER_MPEG2_SEQUENCE, "vid-order-mpeg2-sequence", ["reason", "clause"]
);
msg!(
    /// `tool` : code de l'outil, choisi par le catalogue ; `value` : valeur trouvée, `limit` :
    /// borne du profil.
    PROFILE_TOOL, "vid-profile-tool", ["tool", "profile", "value", "limit", "clause"]
);
msg!(
    /// `flag` : drapeau du SPS ; `claim` : ce qu'il annonce, profil, ou `frames` (images entières
    /// seulement), `no_b` (aucune slice B) ; `tool`, `value`, `limit` : ce qui le contredit.
    /// `tool` = `flag_zero` : le drapeau doit valoir 1 pour ce profil.
    PROFILE_CONSTRAINT, "vid-profile-constraint",
    ["flag", "claim", "tool", "value", "limit", "clause"]
);
msg!(
    /// `reason` : `scope` (profil connu, non pris en charge), `unknown` (valeur réservée ou hors
    /// de la norme), `combination` (extensions de plage HEVC : drapeaux de contrainte qui ne
    /// désignent aucun profil), `space` (`general_profile_space` ≠ 0), `level` (niveau 8.5),
    /// `mpeg1`. `profile` : nom, ou élément de syntaxe et valeur.
    PROFILE_UNJUDGED, "vid-profile-unjudged", ["reason", "profile"]
);
