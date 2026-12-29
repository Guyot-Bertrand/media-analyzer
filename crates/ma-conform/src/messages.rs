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
    /// `tool` = `flag_zero` : le drapeau doit valoir 1 pour ce profil ; `flag_one` : il doit
    /// valoir 0 au niveau `claim`.
    PROFILE_CONSTRAINT, "vid-profile-constraint",
    ["flag", "claim", "tool", "value", "limit", "clause"]
);
msg!(
    /// `reason` : `scope` (profil connu, non pris en charge), `unknown` (valeur réservée ou hors
    /// de la norme), `combination` (extensions de plage HEVC : drapeaux de contrainte qui ne
    /// désignent aucun profil), `space` (`general_profile_space` ≠ 0), `level` (niveau 8.5),
    /// `level_unknown` (niveau que la norme ne définit pas pour ce profil),
    /// `mpeg1`, `dvb` (`profile` : `HFR`, `SVC` ou `MVC`, format DVB non décrit ici).
    /// `profile` : nom, ou élément de syntaxe et valeur.
    PROFILE_UNJUDGED, "vid-profile-unjudged", ["reason", "profile"]
);
msg!(
    /// `what` : `macroblocks` ou `samples` (surface), `width`, `height`, `height_not_25` (lignes
    /// admises à 25 images par seconde seulement) ; `width`, `height` : taille codée (MPEG-2 :
    /// déclarée) ; `value`, `limit` : dans l'unité de `what`. `level` : « 4.0 », « MP@ML ».
    LEVEL_SIZE, "vid-level-size", ["what", "size", "width", "height", "value", "limit", "level", "clause"]
);
msg!(
    /// `what` : `macroblocks` ou `samples` par seconde, ou `frame_rate` ; `source` : `declared`, ou
    /// `measured` (temps de décodage) si la cadence déclarée n'est qu'un pas d'horloge plus court ;
    /// `rate` : images par seconde, « 50 » ou « 60000/1001 ».
    LEVEL_RATE, "vid-level-rate", ["what", "source", "rate", "frac", "value", "limit", "level", "clause"]
);
msg!(
    /// `field` : champ fautif ; `value`, `limit` : images.
    LEVEL_DPB, "vid-level-dpb", ["field", "value", "limit", "level", "clause"]
);
msg!(
    /// `hrd` : `NAL`, `VCL`, ou `VBV` (MPEG-2) ; bits par seconde ; `tier` : `none` hors de HEVC.
    LEVEL_HRD_RATE, "vid-level-hrd-rate",
    ["hrd", "value", "limit", "profile", "tier", "level", "clause"]
);
msg!(
    /// Comme `vid-level-hrd-rate`, en bits.
    LEVEL_HRD_CPB, "vid-level-hrd-cpb",
    ["hrd", "value", "limit", "profile", "tier", "level", "clause"]
);
msg!(
    /// En échantillons de luminance.
    LEVEL_MV, "vid-level-mv", ["value", "limit", "level", "clause"]
);
msg!(
    /// `field` : `frame_mbs_only_flag` ou `direct_8x8_inference_flag`, à 0 alors que le niveau exige 1.
    LEVEL_CODING, "vid-level-coding", ["field", "level", "clause"]
);
msg!(
    /// `what` : `columns` ou `rows`.
    LEVEL_TILES, "vid-level-tiles", ["what", "value", "limit", "level", "clause"]
);
msg!(
    LEVEL_SLICES,
    "vid-level-slices",
    ["value", "limit", "level", "clause"]
);
msg!(LEVEL_CTB, "vid-level-ctb", ["value", "level", "clause"]);
msg!(
    /// `value` : bits par seconde, toutes les unités comptées ; `limit` : celle de `hrd` (`NAL` ou
    /// `VBV`) ; `ms` : instant de la fin de la seconde mesurée, un DTS si `clock` = `dts`, le temps
    /// écoulé depuis le début de la séquence si `rate` (flux sans temps, cadence déclarée).
    LEVEL_MEASURED_RATE, "vid-level-measured-rate",
    ["value", "limit", "hrd", "ms", "clock", "profile", "tier", "level", "clause"]
);
msg!(
    /// `poc` : celui de l'IDR.
    OUTPUT_IDR_POC, "vid-output-idr-poc", ["poc", "clause"]
);
msg!(
    /// `other` : l'autre image, en rang de décodage (à partir de 0, comme `Finding::decode_idx`).
    OUTPUT_DUPLICATE_POC, "vid-output-duplicate-poc", ["poc", "other", "clause"]
);
msg!(
    /// `value` : images décodées avant celle-ci et affichées après elle ; `field` : champ qui les
    /// limite.
    OUTPUT_REORDER, "vid-output-reorder", ["value", "limit", "field", "clause"]
);
msg!(
    /// `poc`, `pts` : l'image du constat ; `other`, `other_poc`, `other_pts` : celle avec laquelle son
    /// ordre est inversé. PTS en 90 kHz.
    OUTPUT_PTS_ORDER, "vid-output-pts-order",
    ["poc", "pts", "other", "other_poc", "other_pts", "clause"]
);
msg!(
    /// `after` : `picture` (l'image affichée avant est dans le même GOP), ou `gop` (un en-tête de
    /// GOP les sépare) ; `other` : cette image, en rang de décodage.
    OUTPUT_MPEG2_TEMPORAL_REFERENCE, "vid-output-mpeg2-temporal-reference",
    ["value", "expected", "after", "other", "clause"]
);
msg!(
    /// En cd/m².
    HDR_FALL_OVER_CLL, "vid-hdr-fall-over-cll", ["fall", "cll", "clause"]
);
msg!(
    /// `transfer` : `PQ` ou `HLG` ; `primaries` : `colour_primaries`, `none` si non déclaré.
    HDR_PRIMARIES, "vid-hdr-primaries", ["transfer", "primaries", "clause"]
);
msg!(
    /// `transfer` : `transfer_characteristics`, `none` si non déclaré.
    HDR_10PLUS_WITHOUT_PQ, "vid-hdr-10plus-without-pq", ["transfer", "clause"]
);
msg!(
    /// `reason` : `unsignalled` (unité présente, rien dans le conteneur) ou `no_rpu` (métadonnées
    /// déclarées, aucune dans la séquence) ; `nal` : type de l'unité trouvée ou attendue ;
    /// `container` : `ts`, `mp4` ou `none` ; `profile` : `dv_profile` déclaré, ou `none`.
    HDR_DOVI_SIGNALLING, "vid-hdr-dovi-signalling", ["reason", "nal", "container", "profile"]
);
msg!(
    /// `cll`, `luminance` : en cd/m².
    HDR_CLL_OVER_MASTERING, "vid-hdr-cll-over-mastering", ["cll", "luminance", "clause"]
);
msg!(
    /// `reason` : `absent` (aucune SEI), ou `zero` (valeurs toutes « non indiquées »).
    HDR_PQ_WITHOUT_METADATA, "vid-hdr-pq-without-metadata", ["reason", "clause"]
);
msg!(SYS_AUD, "vid-sys-aud", ["clause"]);
msg!(
    /// `field` : élément du descripteur, ou `source_scan` (les deux drapeaux de balayage) ;
    /// `declared` : descripteur ; `found` : SPS.
    SYS_DESCRIPTOR, "vid-sys-descriptor", ["field", "declared", "found", "clause"]
);
msg!(
    /// `reason` : `between` deux points d'accès, `start` (du début de la mesure au 1er point),
    /// `end` (du dernier point à la fin de la mesure) ou `none` (aucun point) ; `other` : image du
    /// début de l'intervalle, en rang de décodage. La mesure commence et finit avec le flux, une
    /// perte ou un saut des horodatages.
    DVB_RAP_INTERVAL, "vid-dvb-rap-interval",
    ["reason", "ms", "limit", "other", "edition", "clause"]
);
msg!(
    DVB_RAP_MEAN,
    "vid-dvb-rap-mean",
    ["ms", "limit", "intervals", "edition", "clause"]
);
msg!(
    /// Comme `vid-dvb-rap-interval`.
    DVB_MPEG2_RAP, "vid-dvb-mpeg2-rap", ["reason", "ms", "limit", "other", "edition", "clause"]
);
msg!(
    /// `codec` : `mpeg2` ou `other`.
    DVB_RAP_INDICATOR, "vid-dvb-rap-indicator", ["codec", "edition", "clause"]
);
msg!(
    /// `missing` : `VPS`, `SPS` ou `PPS`, le premier absent.
    DVB_RAP_PARAMS, "vid-dvb-rap-params", ["missing", "edition", "clause"]
);
msg!(
    /// `field` : `profile`, `constraints`, `level`, `tier`, `bit_depth`, `size`, `size_max`,
    /// `frame_rate`,
    /// `fixed_frame_rate_flag`, `aspect`, `scan` ; `found` : `none` si non déclaré ; `nearest` : nom
    /// normatif de l'ensemble le plus proche.
    DVB_FORMAT, "vid-dvb-format",
    ["field", "found", "expected", "nearest", "edition", "clause"]
);
msg!(
    /// `reason` : `absent` (aucune description de couleur ; `field`, `found`, `expected` valent
    /// `none`) ou `value`.
    DVB_COLOUR, "vid-dvb-colour",
    ["reason", "field", "found", "expected", "nearest", "edition", "clause"]
);
msg!(DVB_RANGE, "vid-dvb-range", ["edition", "clause"]);
msg!(DVB_HLG_SEI, "vid-dvb-hlg-sei", ["edition", "clause"]);
msg!(
    /// `reason` : `absent` ou `type` ; `codec` : `hevc` ou `h264` ; `top`, `bottom` : types des
    /// trames du haut et du bas, 0 si absents ; `advised` : type conseillé, ou
    /// `none`.
    DVB_CHROMA_LOC, "vid-dvb-chroma-loc",
    ["reason", "codec", "top", "bottom", "advised", "edition", "clause"]
);
