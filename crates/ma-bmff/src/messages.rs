//! Messages de la lecture ISO BMFF (identifiants Fluent, jamais de phrase), sous-famille
//! [`crate::SubFamily::Structure`]. Le chemin de la boîte en cause est le paramètre de contexte
//! `box` (`ma_core::CONTEXT_PARAMS`), non déclaré ici.

use ma_core::MsgDef;

/// Erreur : la boîte dépasse la fin du fichier (ou de la plage lue). `size` : taille annoncée,
/// `available` : octets présents.
pub const MP4_BOX_TRUNCATED: MsgDef = MsgDef {
    id: "mp4-box-truncated",
    params: &["size", "available"],
};
/// Erreur : la boîte dépasse de son parent (`parent` : chemin du parent).
pub const MP4_BOX_OVERFLOW: MsgDef = MsgDef {
    id: "mp4-box-overflow",
    params: &["parent"],
};
/// Erreur : taille annoncée (`size`) inférieure à l'en-tête ; la boîte, étendue jusqu'à la fin
/// du parent, est [`crate::BoxState::Invalid`] et la lecture du parent s'arrête là.
pub const MP4_BOX_SIZE_INVALID: MsgDef = MsgDef {
    id: "mp4-box-size-invalid",
    params: &["size"],
};
/// Erreur : l'en-tête d'une boîte est coupé par la fin du fichier (`needed` : longueur d'en-tête
/// attendue, 8, 16 ou plus ; `available` : octets présents). Le reste forme une boîte
/// [`crate::BoxState::Invalid`].
pub const MP4_BOX_HEADER_TRUNCATED: MsgDef = MsgDef {
    id: "mp4-box-header-truncated",
    params: &["needed", "available"],
};
/// Erreur : moins de 8 octets restent avant la fin du parent, trop peu pour une boîte (`size` :
/// octets restants). Ils forment une boîte [`crate::BoxState::Invalid`].
pub const MP4_BOX_REMNANT: MsgDef = MsgDef {
    id: "mp4-box-remnant",
    params: &["size"],
};
/// Erreur : limite de lecture atteinte (`kind` : `depth` ou `boxes`, `limit` : sa valeur) ; la
/// branche (ou, pour `boxes`, le reste du fichier) n'est pas lue.
pub const MP4_BOX_LIMIT: MsgDef = MsgDef {
    id: "mp4-box-limit",
    params: &["kind", "limit"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    MP4_BOX_TRUNCATED,
    MP4_BOX_OVERFLOW,
    MP4_BOX_SIZE_INVALID,
    MP4_BOX_HEADER_TRUNCATED,
    MP4_BOX_REMNANT,
    MP4_BOX_LIMIT,
];
