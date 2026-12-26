//! Messages de la lecture des playlists (identifiants Fluent, jamais de phrase). Famille
//! [`ma_core::Family::Hls`], sous-famille [`crate::SUB_FAMILY`].
//!
//! Paramètres texte absents : la valeur `"none"` (les catalogues la choisissent par sélecteur).

use ma_core::MsgDef;

/// Texte qui n'est pas une playlist HLS (`#EXTM3U` absent en tête) : [`crate::HlsError::NotHls`].
pub const HLS_NOT_A_PLAYLIST: MsgDef = MsgDef {
    id: "hls-not-a-playlist",
    params: &[],
};
/// Information : balise inconnue (ni RFC 8216 ni sa révision), ignorée.
pub const HLS_UNKNOWN_TAG: MsgDef = MsgDef {
    id: "hls-unknown-tag",
    params: &["tag"],
};
/// Erreur : attribut (ou valeur d'une balise) mal formé.
pub const HLS_MALFORMED_ATTRIBUTE: MsgDef = MsgDef {
    id: "hls-malformed-attribute",
    params: &["tag", "attribute", "value"],
};
/// Erreur : attribut ou balise obligatoire absent. `tag` vaut `EXTM3U` pour une balise de
/// playlist absente (`EXT-X-TARGETDURATION`), nommée par `attribute`.
pub const HLS_MISSING_ATTRIBUTE: MsgDef = MsgDef {
    id: "hls-missing-attribute",
    params: &["tag", "attribute"],
};
/// Erreur : fonction utilisée avec un `EXT-X-VERSION` trop bas (RFC 8216 §7).
pub const HLS_VERSION_TOO_LOW: MsgDef = MsgDef {
    id: "hls-version-too-low",
    params: &["feature", "required", "version"],
};
/// Erreur : `EXTINF` arrondie au-delà de `EXT-X-TARGETDURATION`. `duration` : la valeur telle
/// qu'écrite.
pub const HLS_EXTINF_OVER_TARGET: MsgDef = MsgDef {
    id: "hls-extinf-over-target",
    params: &["duration", "target"],
};
/// Avertissement : playlist en direct (sans `EXT-X-ENDLIST`, ou de type `EVENT`).
pub const HLS_LIVE_PLAYLIST: MsgDef = MsgDef {
    id: "hls-live-playlist",
    params: &[],
};
/// Avertissement : contenu chiffré ou protégé (`EXT-X-KEY`, `EXT-X-SESSION-KEY`) ; `drm` : nom
/// du DRM reconnu d'après `KEYFORMAT`, ou `"none"`. `key_uri` (pas `uri`, paramètre de contexte
/// réservé, `ma_core::CONTEXT_PARAMS`) : URI de la clé.
pub const HLS_ENCRYPTED: MsgDef = MsgDef {
    id: "hls-encrypted",
    params: &["method", "key_uri", "keyformat", "drm"],
};
/// Erreur : `EXT-X-DATERANGE` invalide ; `reason` : `missing-id`, `missing-start-date`,
/// `end-before-start`, `negative-duration` ou `negative-planned-duration`.
pub const HLS_DATERANGE_INVALID: MsgDef = MsgDef {
    id: "hls-daterange-invalid",
    params: &["id", "reason"],
};
/// Information : segments déclarés absents par `EXT-X-GAP` (`count`), ni lus ni contrôlés ; un
/// constat par playlist, à la ligne du premier.
pub const HLS_GAP_SEGMENTS: MsgDef = MsgDef {
    id: "hls-gap-segments",
    params: &["count"],
};
/// Avertissement : coupure sans retour ; `kind` : `cue` (`EXT-X-CUE-OUT` sans `EXT-X-CUE-IN`,
/// `id` = `"none"`) ou `scte35` (`SCTE35-OUT` sans `SCTE35-IN` de même `ID`).
pub const HLS_CUE_UNMATCHED: MsgDef = MsgDef {
    id: "hls-cue-unmatched",
    params: &["kind", "id"],
};
/// Erreur : groupe de rendus cité par une variante et défini par aucun `EXT-X-MEDIA` du bon type.
pub const HLS_GROUP_MISSING: MsgDef = MsgDef {
    id: "hls-group-missing",
    params: &["attribute", "group"],
};
/// Erreur : URI qui ne se résout pas contre l'emplacement de la playlist, ou de plus de
/// [`crate::MAX_URI_BYTES`] octets (élément ignoré ; `value` : l'URI telle qu'écrite, tronquée).
pub const HLS_INVALID_URI: MsgDef = MsgDef {
    id: "hls-invalid-uri",
    params: &["value"],
};
/// Erreur : balises de playlist maître et de playlist média mêlées ; lue comme une maître.
pub const HLS_MIXED_PLAYLIST: MsgDef = MsgDef {
    id: "hls-mixed-playlist",
    params: &[],
};
/// Information : plus de [`crate::MAX_FINDINGS_PER_MESSAGE`] constats d'un même message ; les
/// suivants (`omitted`) ne sont pas gardés.
pub const HLS_FINDINGS_CAPPED: MsgDef = MsgDef {
    id: "hls-findings-capped",
    params: &["message", "omitted"],
};

/// Avertissement : plus d'éléments qu'une playlist n'en garde (segments, DATERANGE et balises
/// `EXT-X-CUE-*` : [`crate::MAX_SEGMENTS_PER_PLAYLIST`] ; variantes, variantes I-frame, rendus et
/// clés de session : [`crate::MAX_VARIANTS_PER_PLAYLIST`]). `kind` : `segments`, `dateranges`,
/// `cues`, `variants`,
/// `iframe-variants`, `renditions` ou `session-keys` ; `omitted` : éléments écartés ; ligne du
/// premier écarté. Les éléments gardés restent analysés.
pub const HLS_TOO_MANY_ENTRIES: MsgDef = MsgDef {
    id: "hls-too-many-entries",
    params: &["kind", "limit", "omitted"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    HLS_NOT_A_PLAYLIST,
    HLS_UNKNOWN_TAG,
    HLS_MALFORMED_ATTRIBUTE,
    HLS_MISSING_ATTRIBUTE,
    HLS_VERSION_TOO_LOW,
    HLS_EXTINF_OVER_TARGET,
    HLS_LIVE_PLAYLIST,
    HLS_ENCRYPTED,
    HLS_DATERANGE_INVALID,
    HLS_GAP_SEGMENTS,
    HLS_CUE_UNMATCHED,
    HLS_GROUP_MISSING,
    HLS_INVALID_URI,
    HLS_MIXED_PLAYLIST,
    HLS_FINDINGS_CAPPED,
    HLS_TOO_MANY_ENTRIES,
];
