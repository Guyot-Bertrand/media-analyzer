//! Messages de `ma-engine` (identifiants Fluent, jamais de phrase) : erreurs de l'API
//! ([`crate::api::ApiError::message`]) et réglages ([`crate::settings`]).

use ma_core::MsgDef;

/// Aucune session ouverte.
pub(crate) const API_NO_SESSION: MsgDef = MsgDef {
    id: "api-no-session",
    params: &[],
};
/// Identifiant de session qui n'est pas celui de la session courante.
pub(crate) const API_SESSION_CLOSED: MsgDef = MsgDef {
    id: "api-session-closed",
    params: &[],
};
/// Donnée pas encore disponible (ouverture, indexation, analyse, tâche en cours).
pub(crate) const API_NOT_READY: MsgDef = MsgDef {
    id: "api-not-ready",
    params: &[],
};
/// Piste vidéo inconnue.
pub(crate) const API_UNKNOWN_VIDEO: MsgDef = MsgDef {
    id: "api-unknown-video",
    params: &["video"],
};
/// Image inconnue dans une piste vidéo.
pub(crate) const API_UNKNOWN_FRAME: MsgDef = MsgDef {
    id: "api-unknown-frame",
    params: &["video", "index"],
};
/// Tâche inconnue.
pub(crate) const API_UNKNOWN_JOB: MsgDef = MsgDef {
    id: "api-unknown-job",
    params: &[],
};
/// Requête invalide (champ cité).
pub(crate) const API_INVALID_REQUEST: MsgDef = MsgDef {
    id: "api-invalid-request",
    params: &["field"],
};
/// Tâche annulée.
pub(crate) const API_CANCELLED: MsgDef = MsgDef {
    id: "api-cancelled",
    params: &[],
};
/// Fichier tronqué pendant la lecture.
pub(crate) const API_IO_TRUNCATED: MsgDef = MsgDef {
    id: "api-io-truncated",
    params: &[],
};
/// Fichier modifié pendant la lecture.
pub(crate) const API_IO_MODIFIED: MsgDef = MsgDef {
    id: "api-io-modified",
    params: &[],
};
/// Base de travail supprimée (fichier fermé).
pub(crate) const API_IO_DISCARDED: MsgDef = MsgDef {
    id: "api-io-discarded",
    params: &[],
};
/// Ressource absente.
pub(crate) const API_IO_NOT_FOUND: MsgDef = MsgDef {
    id: "api-io-not-found",
    params: &[],
};
/// Lecture refusée par le système (droits).
pub(crate) const API_IO_ACCESS_DENIED: MsgDef = MsgDef {
    id: "api-io-access-denied",
    params: &[],
};
/// Autre erreur d'entrée/sortie.
pub(crate) const API_IO_OTHER: MsgDef = MsgDef {
    id: "api-io-other",
    params: &[],
};
/// Opération non prise en charge pour ce fichier.
pub(crate) const API_UNSUPPORTED: MsgDef = MsgDef {
    id: "api-unsupported",
    params: &[],
};
/// Erreur interne du moteur (tâche qui a paniqué…).
pub(crate) const API_INTERNAL: MsgDef = MsgDef {
    id: "api-internal",
    params: &[],
};

/// Fichier de réglages illisible ou de type faux, mis de côté ; valeurs par défaut.
pub(crate) const SETTINGS_INVALID: MsgDef = MsgDef {
    id: "settings-invalid",
    params: &["file", "kept_as"],
};
/// Fichier de réglages d'une version plus récente, mis de côté ; valeurs par défaut.
pub(crate) const SETTINGS_NEWER_VERSION: MsgDef = MsgDef {
    id: "settings-newer-version",
    params: &["version", "kept_as"],
};
/// Réglage hors bornes ramené à la borne.
pub(crate) const SETTINGS_CLAMPED: MsgDef = MsgDef {
    id: "settings-clamped",
    params: &["key", "value"],
};
/// Écriture du fichier de réglages impossible (la valeur reste en mémoire).
pub(crate) const SETTINGS_WRITE_FAILED: MsgDef = MsgDef {
    id: "settings-write-failed",
    params: &["file"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    API_NO_SESSION,
    API_SESSION_CLOSED,
    API_NOT_READY,
    API_UNKNOWN_VIDEO,
    API_UNKNOWN_FRAME,
    API_UNKNOWN_JOB,
    API_INVALID_REQUEST,
    API_CANCELLED,
    API_IO_TRUNCATED,
    API_IO_MODIFIED,
    API_IO_DISCARDED,
    API_IO_NOT_FOUND,
    API_IO_ACCESS_DENIED,
    API_IO_OTHER,
    API_UNSUPPORTED,
    API_INTERNAL,
    SETTINGS_INVALID,
    SETTINGS_NEWER_VERSION,
    SETTINGS_CLAMPED,
    SETTINGS_WRITE_FAILED,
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
