//! Messages de `ma-open` (identifiants Fluent, jamais de phrase) : erreurs d'ouverture
//! ([`crate::OpenError::message_id`], STRUCT.OPEN.04) et index des ES bruts. `syn-events-lost`,
//! émis aussi pour un ES brut, est déclaré par le découpeur (`ma_es::MESSAGES`).

use ma_core::MsgDef;

/// Ressource de taille nulle.
pub(crate) const OPEN_EMPTY: MsgDef = MsgDef {
    id: "open-empty",
    params: &[],
};
/// Lecture refusée par le système (droits).
pub(crate) const OPEN_ACCESS_DENIED: MsgDef = MsgDef {
    id: "open-access-denied",
    params: &[],
};
/// Ressource absente.
pub(crate) const OPEN_NOT_FOUND: MsgDef = MsgDef {
    id: "open-not-found",
    params: &[],
};
/// Aucun lecteur du registre ne reconnaît le contenu.
pub(crate) const OPEN_UNRECOGNIZED: MsgDef = MsgDef {
    id: "open-unrecognized",
    params: &[],
};
/// Format reconnu, mais aucune image vidéo.
pub(crate) const OPEN_NO_VIDEO: MsgDef = MsgDef {
    id: "open-no-video",
    params: &[],
};
/// Erreur d'entrée/sortie (fichier illisible, tronqué ou modifié).
pub(crate) const OPEN_IO: MsgDef = MsgDef {
    id: "open-io",
    params: &[],
};
/// Base de travail indisponible (dossier de travail, création de la base).
pub(crate) const OPEN_WORKSPACE: MsgDef = MsgDef {
    id: "open-workspace",
    params: &[],
};
/// Ouverture abandonnée (fichier fermé, base supprimée).
pub(crate) const OPEN_ABANDONED: MsgDef = MsgDef {
    id: "open-abandoned",
    params: &[],
};

/// Réglages de l'analyse de transport refusés (durée nulle, fenêtre trop longue).
pub(crate) const OPEN_ANALYSIS_SETTINGS: MsgDef = MsgDef {
    id: "open-analysis-settings",
    params: &[],
};

/// ES brut : point de reprise (`Recovery`) sans image de reprise avant le plafond de l'attente ;
/// l'intervalle de reprise est borné à `frames` images (m2 de la Tâche 10).
pub(crate) const RECOVERY_UNRESOLVED: MsgDef = MsgDef {
    id: "es-recovery-unresolved",
    params: &["frames"],
};

/// Playlist de plus de `max` segments (`ma_open::ott::MAX_SEGMENTS`) : variante refusée
/// (`count` : segments listés). Identifiant aussi porté par `IoError::InvalidData`.
pub const OTT_TOO_MANY_SEGMENTS: MsgDef = MsgDef {
    id: "ott-too-many-segments",
    params: &["count", "max"],
};

/// Playlist dont une plage d'octets (`EXT-X-BYTERANGE`) ou la taille cumulée des segments
/// dépasse les entiers sur 64 bits : variante refusée. Identifiant aussi porté par
/// `IoError::InvalidData`.
pub const OTT_PLAN_OVERFLOW: MsgDef = MsgDef {
    id: "ott-plan-overflow",
    params: &[],
};

/// Segment d'une variante absent (`segment` : rang, `uri` : son URI, paramètres de contexte) :
/// injoignable au dimensionnement ou perdu pendant la lecture ; l'indexation a repris après lui
/// (SEG.MISSING.01). `number` : rang du segment ; `error` : genre d'échec (`unreachable`,
/// `timeout`, `status`, `certificate`, `protocol`, `too-large`, `cancelled`, `refused`) ;
/// `status` : statut HTTP (0 hors `status`).
pub const OTT_SEGMENT_LOST: MsgDef = MsgDef {
    id: "ott-segment-lost",
    params: &["number", "error", "status"],
};

/// Variante chiffrée en AES-128 (ou par une méthode inconnue) : table des segments seule, pas
/// d'indexation (décision 10, HLS.ENC.01). `method` : `METHOD` de la clé.
pub const OTT_ENCRYPTED_NOT_INDEXED: MsgDef = MsgDef {
    id: "ott-encrypted-not-indexed",
    params: &["method"],
};

/// Variante en SAMPLE-AES : conteneur indexé, décodage et syntaxe vidéo refusés (les tranches
/// sont chiffrées). `method` : `METHOD` de la clé.
pub const OTT_ENCRYPTED_NO_DECODE: MsgDef = MsgDef {
    id: "ott-encrypted-no-decode",
    params: &["method"],
};

/// Rendu audio séparé (`EXT-X-MEDIA`) : table des segments et événements seulement, l'analyse
/// audio vient avec M9 (décision 6). `name` : `NAME` du rendu.
pub const OTT_AUDIO_RENDITION_M9: MsgDef = MsgDef {
    id: "ott-audio-rendition-m9",
    params: &["name"],
};

/// Manifeste au-delà du budget de lecture de ses playlists médias (au plus `max` playlists,
/// 64 Mio de texte et 1 000 000 de segments en tout) : `skipped` variantes ou rendus non lus,
/// marqués injoignables.
pub const OTT_MANIFEST_BUDGET: MsgDef = MsgDef {
    id: "ott-manifest-budget",
    params: &["skipped", "max"],
};

/// Segments non listés reconstitués (HLS.RECON.02, HLS.RECON.03) : `before` avant la fenêtre
/// listée, `after` après (lignes absentes comprises), trouvés par `mode` (`listing` : dossier ou
/// page d'index ; `probe` : sondage). Contexte : `variant` (ou `rendition`, rang dans
/// `playlist`).
pub const HLS_RECONSTRUCTED: MsgDef = MsgDef {
    id: "hls-reconstructed",
    params: &["before", "after", "mode"],
};

/// Aucun motif de nommage commun aux segments listés (noms horodatés, empreintes, décalage non
/// constant) : pas de reconstitution (HLS.RECON.01).
pub const HLS_RECONSTRUCT_NO_PATTERN: MsgDef = MsgDef {
    id: "hls-reconstruct-no-pattern",
    params: &[],
};

/// Variante en `EXT-X-BYTERANGE` (un seul fichier) : pas de reconstitution (HLS.RECON.04).
pub const HLS_RECONSTRUCT_BYTERANGE: MsgDef = MsgDef {
    id: "hls-reconstruct-byterange",
    params: &[],
};

/// Les segments listés n'ont pas tous la même clé : celle des segments reconstitués est
/// inconnue (HLS.RECON.05).
pub const HLS_RECONSTRUCT_KEY_UNKNOWN: MsgDef = MsgDef {
    id: "hls-reconstruct-key-unknown",
    params: &[],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    OPEN_EMPTY,
    OPEN_ACCESS_DENIED,
    OPEN_NOT_FOUND,
    OPEN_UNRECOGNIZED,
    OPEN_NO_VIDEO,
    OPEN_IO,
    OPEN_WORKSPACE,
    OPEN_ABANDONED,
    OPEN_ANALYSIS_SETTINGS,
    RECOVERY_UNRESOLVED,
    OTT_TOO_MANY_SEGMENTS,
    OTT_PLAN_OVERFLOW,
    OTT_SEGMENT_LOST,
    OTT_ENCRYPTED_NOT_INDEXED,
    OTT_ENCRYPTED_NO_DECODE,
    OTT_AUDIO_RENDITION_M9,
    OTT_MANIFEST_BUDGET,
    HLS_RECONSTRUCTED,
    HLS_RECONSTRUCT_NO_PATTERN,
    HLS_RECONSTRUCT_BYTERANGE,
    HLS_RECONSTRUCT_KEY_UNKNOWN,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let issues = ma_testkit::check_catalog(MESSAGES, &locales);
        assert!(issues.is_empty(), "{issues:?}");
    }
}
