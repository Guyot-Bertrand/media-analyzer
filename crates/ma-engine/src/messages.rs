//! Messages de `ma-engine` (identifiants Fluent, jamais de phrase) : erreurs de l'API
//! ([`crate::api::ApiError::message`]), décodage des images, réglages ([`crate::settings`]),
//! cycle de vie (journal du moteur, `Engine::lifecycle`) et textes de l'export texte du rapport.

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
/// Octets d'une AU pas encore chargés (`syntax_bytes` sans `syntax_frame` récent).
pub(crate) const API_NOT_READY_AU_NOT_LOADED: MsgDef = MsgDef {
    id: "api-not-ready-au-not-loaded",
    params: &[],
};
/// Piste vidéo inconnue.
pub(crate) const API_UNKNOWN_VIDEO: MsgDef = MsgDef {
    id: "api-unknown-video",
    params: &["video"],
};
/// Image inconnue dans une piste vidéo ; `order` : `pres` (ordre de présentation) ou `decode`
/// (ordre de décodage).
pub(crate) const API_UNKNOWN_FRAME: MsgDef = MsgDef {
    id: "api-unknown-frame",
    params: &["video", "index", "order"],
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
/// Chemin à écrire qui est un dossier.
pub(crate) const API_IO_IS_DIRECTORY: MsgDef = MsgDef {
    id: "api-io-is-directory",
    params: &[],
};
/// Ouverture : fichier vide.
pub(crate) const API_UNSUPPORTED_EMPTY_FILE: MsgDef = MsgDef {
    id: "api-unsupported-empty-file",
    params: &[],
};
/// Ouverture : format non reconnu.
pub(crate) const API_UNSUPPORTED_UNRECOGNIZED: MsgDef = MsgDef {
    id: "api-unsupported-unrecognized",
    params: &[],
};
/// Ouverture : aucune piste vidéo.
pub(crate) const API_UNSUPPORTED_NO_VIDEO: MsgDef = MsgDef {
    id: "api-unsupported-no-video",
    params: &[],
};
/// Analyse de transport sur un fichier sans transport (ES brut).
pub(crate) const API_UNSUPPORTED_NO_TRANSPORT: MsgDef = MsgDef {
    id: "api-unsupported-no-transport",
    params: &[],
};
/// Alignement d'une vidéo qui n'est la référence d'aucun programme.
pub(crate) const API_UNSUPPORTED_NOT_REFERENCE_VIDEO: MsgDef = MsgDef {
    id: "api-unsupported-not-reference-video",
    params: &[],
};
/// Codec ou profil non pris en charge par le décodeur.
pub(crate) const API_UNSUPPORTED_CODEC: MsgDef = MsgDef {
    id: "api-unsupported-codec",
    params: &[],
};
/// Format sans arbres syntaxiques ni contrôle de syntaxe.
pub(crate) const API_UNSUPPORTED_NO_SYNTAX: MsgDef = MsgDef {
    id: "api-unsupported-no-syntax",
    params: &[],
};
/// Chemin du fichier qui n'est pas de l'UTF-8.
pub(crate) const API_UNSUPPORTED_PATH_NOT_UTF8: MsgDef = MsgDef {
    id: "api-unsupported-path-not-utf8",
    params: &[],
};
/// Image non décodable : avant le premier point d'accès aléatoire.
pub(crate) const API_NOT_DECODABLE_BEFORE_FIRST_RAP: MsgDef = MsgDef {
    id: "api-not-decodable-before-first-rap",
    params: &[],
};
/// Image non décodable : image de tête du premier point d'accès.
pub(crate) const API_NOT_DECODABLE_LEADING_OF_FIRST_RAP: MsgDef = MsgDef {
    id: "api-not-decodable-leading-of-first-rap",
    params: &[],
};
/// Image non décodable : lien rompu.
pub(crate) const API_NOT_DECODABLE_BROKEN_LINK: MsgDef = MsgDef {
    id: "api-not-decodable-broken-link",
    params: &[],
};
/// Image non décodable : numéro hors du fichier.
pub(crate) const API_NOT_DECODABLE_OUT_OF_RANGE: MsgDef = MsgDef {
    id: "api-not-decodable-out-of-range",
    params: &[],
};
/// Erreur interne du moteur (tâche qui a paniqué…).
pub(crate) const API_INTERNAL: MsgDef = MsgDef {
    id: "api-internal",
    params: &[],
};

/// Échec du décodeur.
pub(crate) const DECODE_FAILED: MsgDef = MsgDef {
    id: "decode-failed",
    params: &[],
};
/// Image non identifiable : plusieurs images envoyées au décodeur portent sa clé.
pub(crate) const DECODE_AMBIGUOUS: MsgDef = MsgDef {
    id: "decode-ambiguous",
    params: &[],
};
/// Repli du décodage matériel vers le logiciel ; `detail` : texte du décodeur, non traduit.
pub(crate) const DECODE_FALLBACK: MsgDef = MsgDef {
    id: "decode-fallback",
    params: &["detail"],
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
/// Écriture du fichier de réglages impossible (la valeur reste en mémoire) ; `kind` : genre
/// d'erreur (`IoKind`, en `snake_case`).
pub(crate) const SETTINGS_WRITE_FAILED: MsgDef = MsgDef {
    id: "settings-write-failed",
    params: &["file", "kind"],
};
/// Codes inconnus ignorés dans une liste des réglages (`count`) ; `kept` : codes connus gardés
/// (0 : valeur par défaut).
pub(crate) const SETTINGS_UNKNOWN_CODES: MsgDef = MsgDef {
    id: "settings-unknown-codes",
    params: &["key", "count", "kept"],
};

/// Fichiers du dossier de travail que le nettoyage au démarrage n'a pas pu supprimer (retentés
/// au prochain démarrage).
pub(crate) const LIFECYCLE_CLEANUP_FAILED: MsgDef = MsgDef {
    id: "lifecycle-cleanup-failed",
    params: &["count"],
};
/// Fichiers d'instances arrêtées supprimés par le nettoyage au démarrage.
pub(crate) const LIFECYCLE_CLEANUP_REMOVED: MsgDef = MsgDef {
    id: "lifecycle-cleanup-removed",
    params: &["count"],
};
/// Fichiers de la base d'un fichier fermé que la fermeture n'a pas pu supprimer.
pub(crate) const LIFECYCLE_REMOVE_FAILED: MsgDef = MsgDef {
    id: "lifecycle-remove-failed",
    params: &["count"],
};
/// Reconstruction de l'index de recherche du rapport en échec, après l'annulation de sa tâche.
pub(crate) const SEARCH_REBUILD_FAILED: MsgDef = MsgDef {
    id: "lifecycle-search-rebuild-failed",
    params: &[],
};

// Export texte du rapport (`export/text.rs`) : en-tête, titres des colonnes, gravités et
// familles rendues.
/// Export texte, 1re ligne d'en-tête : fichier analysé.
pub(crate) const EXPORT_REPORT_TITLE: MsgDef = MsgDef {
    id: "export-report-title",
    params: &["file"],
};
/// Export texte, 2e ligne : date de l'export (ISO 8601, UTC).
pub(crate) const EXPORT_REPORT_DATE: MsgDef = MsgDef {
    id: "export-report-date",
    params: &["date"],
};
/// Export texte, 3e ligne : filtre appliqué (critères rendus, séparés par
/// `export-filter-separator`).
pub(crate) const EXPORT_REPORT_FILTER: MsgDef = MsgDef {
    id: "export-report-filter",
    params: &["filter"],
};
/// Export texte, 3e ligne : aucun filtre.
pub(crate) const EXPORT_REPORT_FILTER_NONE: MsgDef = MsgDef {
    id: "export-report-filter-none",
    params: &[],
};
/// Export texte, 4e ligne : messages exportés par gravité.
pub(crate) const EXPORT_REPORT_COUNTS: MsgDef = MsgDef {
    id: "export-report-counts",
    params: &["errors", "warnings", "infos"],
};
/// Critère du filtre : gravités.
pub(crate) const EXPORT_FILTER_SEVERITIES: MsgDef = MsgDef {
    id: "export-filter-severities",
    params: &["values"],
};
/// Critère du filtre : familles.
pub(crate) const EXPORT_FILTER_FAMILIES: MsgDef = MsgDef {
    id: "export-filter-families",
    params: &["values"],
};
/// Critère du filtre : sous-familles.
pub(crate) const EXPORT_FILTER_SUB_FAMILIES: MsgDef = MsgDef {
    id: "export-filter-sub-families",
    params: &["values"],
};
/// Critère du filtre : PID.
pub(crate) const EXPORT_FILTER_PIDS: MsgDef = MsgDef {
    id: "export-filter-pids",
    params: &["values"],
};
/// Valeur du critère PID : messages sans PID.
pub(crate) const EXPORT_FILTER_NO_PID: MsgDef = MsgDef {
    id: "export-filter-no-pid",
    params: &[],
};
/// Critère du filtre : identifiants de message.
pub(crate) const EXPORT_FILTER_IDS: MsgDef = MsgDef {
    id: "export-filter-ids",
    params: &["values"],
};
/// Séparateur des critères du filtre, espaces compris.
pub(crate) const EXPORT_FILTER_SEPARATOR: MsgDef = MsgDef {
    id: "export-filter-separator",
    params: &[],
};
/// Critère du filtre : texte cherché.
pub(crate) const EXPORT_FILTER_TEXT: MsgDef = MsgDef {
    id: "export-filter-text",
    params: &["text"],
};
/// Titre de colonne : Type.
pub(crate) const EXPORT_COL_TYPE: MsgDef = MsgDef {
    id: "export-col-type",
    params: &[],
};
/// Titre de colonne : Famille.
pub(crate) const EXPORT_COL_FAMILY: MsgDef = MsgDef {
    id: "export-col-family",
    params: &[],
};
/// Titre de colonne : Sous-famille.
pub(crate) const EXPORT_COL_SUB_FAMILY: MsgDef = MsgDef {
    id: "export-col-sub-family",
    params: &[],
};
/// Titre de colonne : Image.
pub(crate) const EXPORT_COL_FRAME: MsgDef = MsgDef {
    id: "export-col-frame",
    params: &[],
};
/// Titre de colonne : Position.
pub(crate) const EXPORT_COL_OFFSET: MsgDef = MsgDef {
    id: "export-col-offset",
    params: &[],
};
/// Titre de colonne : Description.
pub(crate) const EXPORT_COL_DESCRIPTION: MsgDef = MsgDef {
    id: "export-col-description",
    params: &[],
};
/// Type : erreur.
pub(crate) const EXPORT_SEVERITY_ERROR: MsgDef = MsgDef {
    id: "export-severity-error",
    params: &[],
};
/// Type : avertissement.
pub(crate) const EXPORT_SEVERITY_WARNING: MsgDef = MsgDef {
    id: "export-severity-warning",
    params: &[],
};
/// Type : information.
pub(crate) const EXPORT_SEVERITY_INFO: MsgDef = MsgDef {
    id: "export-severity-info",
    params: &[],
};
/// Famille : fichier.
pub(crate) const EXPORT_FAMILY_FILE: MsgDef = MsgDef {
    id: "export-family-file",
    params: &[],
};
/// Famille : transport.
pub(crate) const EXPORT_FAMILY_TRANSPORT: MsgDef = MsgDef {
    id: "export-family-transport",
    params: &[],
};
/// Famille : vidéo.
pub(crate) const EXPORT_FAMILY_VIDEO: MsgDef = MsgDef {
    id: "export-family-video",
    params: &[],
};
/// Famille : décodage.
pub(crate) const EXPORT_FAMILY_DECODE: MsgDef = MsgDef {
    id: "export-family-decode",
    params: &[],
};
/// Famille : TR 101 290.
pub(crate) const EXPORT_FAMILY_TR101290: MsgDef = MsgDef {
    id: "export-family-tr101290",
    params: &[],
};
/// Famille : syntaxe.
pub(crate) const EXPORT_FAMILY_SYNTAX: MsgDef = MsgDef {
    id: "export-family-syntax",
    params: &[],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    API_NO_SESSION,
    API_SESSION_CLOSED,
    API_NOT_READY,
    API_NOT_READY_AU_NOT_LOADED,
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
    API_IO_IS_DIRECTORY,
    API_UNSUPPORTED_EMPTY_FILE,
    API_UNSUPPORTED_UNRECOGNIZED,
    API_UNSUPPORTED_NO_VIDEO,
    API_UNSUPPORTED_NO_TRANSPORT,
    API_UNSUPPORTED_NOT_REFERENCE_VIDEO,
    API_UNSUPPORTED_CODEC,
    API_UNSUPPORTED_NO_SYNTAX,
    API_UNSUPPORTED_PATH_NOT_UTF8,
    API_INTERNAL,
    API_NOT_DECODABLE_BEFORE_FIRST_RAP,
    API_NOT_DECODABLE_LEADING_OF_FIRST_RAP,
    API_NOT_DECODABLE_BROKEN_LINK,
    API_NOT_DECODABLE_OUT_OF_RANGE,
    DECODE_FAILED,
    DECODE_AMBIGUOUS,
    DECODE_FALLBACK,
    SETTINGS_INVALID,
    SETTINGS_NEWER_VERSION,
    SETTINGS_CLAMPED,
    SETTINGS_WRITE_FAILED,
    SETTINGS_UNKNOWN_CODES,
    LIFECYCLE_CLEANUP_FAILED,
    LIFECYCLE_CLEANUP_REMOVED,
    LIFECYCLE_REMOVE_FAILED,
    SEARCH_REBUILD_FAILED,
    EXPORT_REPORT_TITLE,
    EXPORT_REPORT_DATE,
    EXPORT_REPORT_FILTER,
    EXPORT_REPORT_FILTER_NONE,
    EXPORT_REPORT_COUNTS,
    EXPORT_FILTER_SEVERITIES,
    EXPORT_FILTER_FAMILIES,
    EXPORT_FILTER_SUB_FAMILIES,
    EXPORT_FILTER_PIDS,
    EXPORT_FILTER_NO_PID,
    EXPORT_FILTER_IDS,
    EXPORT_FILTER_SEPARATOR,
    EXPORT_FILTER_TEXT,
    EXPORT_COL_TYPE,
    EXPORT_COL_FAMILY,
    EXPORT_COL_SUB_FAMILY,
    EXPORT_COL_FRAME,
    EXPORT_COL_OFFSET,
    EXPORT_COL_DESCRIPTION,
    EXPORT_SEVERITY_ERROR,
    EXPORT_SEVERITY_WARNING,
    EXPORT_SEVERITY_INFO,
    EXPORT_FAMILY_FILE,
    EXPORT_FAMILY_TRANSPORT,
    EXPORT_FAMILY_VIDEO,
    EXPORT_FAMILY_DECODE,
    EXPORT_FAMILY_TR101290,
    EXPORT_FAMILY_SYNTAX,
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
