//! Messages de `ma-engine` (identifiants Fluent, jamais de phrase) : erreurs de l'API
//! ([`crate::api::ApiError::message`]), décodage des images, réglages ([`crate::settings`]),
//! cycle de vie (journal du moteur, `Engine::lifecycle`) et textes des exports texte (rapport,
//! contenu d'une vue).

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
/// Fichier à écrire qui est le contenu ouvert.
pub(crate) const API_IO_OPENED_MEDIA: MsgDef = MsgDef {
    id: "api-io-opened-media",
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
/// Alignement d'une vidéo indexée qu'aucun programme ne déclare (plus) : `NotReferenceVideo`,
/// identifiant gardé pour le contrat.
pub(crate) const API_UNSUPPORTED_NOT_REFERENCE_VIDEO: MsgDef = MsgDef {
    id: "api-unsupported-not-reference-video",
    params: &[],
};
/// Image d'une vidéo secondaire sans image de même PTS dans la vidéo de référence du programme
/// (M7 ; plus rendue depuis M8-0, message gardé pour le contrat).
pub(crate) const API_UNSUPPORTED_NO_REFERENCE_FRAME: MsgDef = MsgDef {
    id: "api-unsupported-no-reference-frame",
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
/// Requête OTT sur un contenu qui n'est pas un manifeste (M8a).
pub(crate) const API_UNSUPPORTED_NOT_OTT: MsgDef = MsgDef {
    id: "api-unsupported-not-ott",
    params: &[],
};
/// Image demandée sur une variante chiffrée (M8a).
pub(crate) const API_UNSUPPORTED_ENCRYPTED: MsgDef = MsgDef {
    id: "api-unsupported-encrypted",
    params: &[],
};
/// Requête MP4 sur un contenu qui n'est pas ISO BMFF (M8b).
pub(crate) const API_UNSUPPORTED_NOT_MP4: MsgDef = MsgDef {
    id: "api-unsupported-not-mp4",
    params: &[],
};
/// Segment d'initialisation désigné pour un contenu qui n'est pas un fragment seul (M8b).
pub(crate) const API_UNSUPPORTED_NOT_FRAGMENT: MsgDef = MsgDef {
    id: "api-unsupported-not-fragment",
    params: &[],
};
/// Variante, rendu ou Representation absent de la copie locale ouverte (M8d).
pub(crate) const API_UNSUPPORTED_NOT_COPIED: MsgDef = MsgDef {
    id: "api-unsupported-not-copied",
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
/// Image non décodable : son début n'a pas été lu.
pub(crate) const API_NOT_DECODABLE_START_LOST: MsgDef = MsgDef {
    id: "api-not-decodable-start-lost",
    params: &[],
};
/// Image que le décodeur ne rend pas, et qui peut dépendre de l'image `missing` (ordre de présentation), perdue ou abîmée ;
/// `unknown` : numéro absent.
pub(crate) const API_NOT_DECODABLE_MISSING_REFERENCE: MsgDef = MsgDef {
    id: "api-not-decodable-missing-reference",
    params: &["missing"],
};
/// Image que le décodeur ne rend pas, et qui peut dépendre d'images d'un segment absent.
pub(crate) const API_NOT_DECODABLE_ABSENT_SEGMENT: MsgDef = MsgDef {
    id: "api-not-decodable-absent-segment",
    params: &[],
};
/// Écriture conditionnelle des réglages refusée : ils ont changé depuis leur lecture.
pub(crate) const API_SETTINGS_CHANGED: MsgDef = MsgDef {
    id: "api-settings-changed",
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

/// Autre dossier de travail (principal ou repli) `dir` refusé par les vérifications de sûreté
/// (`CleanupReport::unsafe_dirs`) : jamais nettoyé tant que ses droits ne sont pas corrigés.
pub(crate) const LIFECYCLE_CLEANUP_UNSAFE: MsgDef = MsgDef {
    id: "lifecycle-cleanup-unsafe",
    params: &["dir"],
};
/// Dossiers ou fichiers de travail que le nettoyage n'a pas pu lire, accès refusé
/// (`CleanupReport::refused`, retentés au prochain nettoyage).
pub(crate) const LIFECYCLE_CLEANUP_REFUSED: MsgDef = MsgDef {
    id: "lifecycle-cleanup-refused",
    params: &["count"],
};
/// Dossiers ou entrées de travail illisibles pour une autre cause (`CleanupReport::unreadable`,
/// retentés au prochain nettoyage).
pub(crate) const LIFECYCLE_CLEANUP_UNREADABLE: MsgDef = MsgDef {
    id: "lifecycle-cleanup-unreadable",
    params: &["count"],
};
/// Fichiers du dossier de travail que le nettoyage n'a pas pu supprimer
/// (`CleanupReport::failed`, retentés au prochain nettoyage).
pub(crate) const LIFECYCLE_CLEANUP_FAILED: MsgDef = MsgDef {
    id: "lifecycle-cleanup-failed",
    params: &["count"],
};
/// Fichiers d'instances arrêtées supprimés par le nettoyage (démarrage, ou dossier ouvert par
/// `logs.work_dir`).
pub(crate) const LIFECYCLE_CLEANUP_REMOVED: MsgDef = MsgDef {
    id: "lifecycle-cleanup-removed",
    params: &["count"],
};
/// Fichiers de la base d'un fichier fermé que la fermeture n'a pas pu supprimer.
pub(crate) const LIFECYCLE_REMOVE_FAILED: MsgDef = MsgDef {
    id: "lifecycle-remove-failed",
    params: &["count"],
};
/// Fils de l'ordonnanceur qui ne se sont pas arrêtés à l'arrêt du moteur (laissés détachés) :
/// leur nombre et leurs noms (`ma-bg-0, ma-int-1`), identifiants et non du texte.
pub(crate) const LIFECYCLE_THREADS_STUCK: MsgDef = MsgDef {
    id: "lifecycle-threads-stuck",
    params: &["count", "threads"],
};
/// Place des unités d'un jeu de paramètres illisible pendant `syntax_frame` (AU qui le porte ou
/// base des jeux) : l'image est rendue, unités non situées ; `cause` : identifiant du message
/// de l'échec.
pub(crate) const LIFECYCLE_PARAM_UNITS_UNKNOWN: MsgDef = MsgDef {
    id: "lifecycle-param-units-unknown",
    params: &["video", "carrier", "cause"],
};
/// Reconstruction de l'index de recherche du rapport en échec, après l'annulation de sa tâche ;
/// `cause` (texte, rendu par un sélecteur) : `io` (entrée-sortie), `store` (base), `cancelled`
/// (écrivain arrêté sous elle), `internal` (autre).
pub(crate) const SEARCH_REBUILD_FAILED: MsgDef = MsgDef {
    id: "lifecycle-search-rebuild-failed",
    params: &["cause"],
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
/// Export texte, 5e ligne d'un TS : origine de l'heure d'arrivée (`arrival` : `estimated`).
pub(crate) const EXPORT_REPORT_ARRIVAL: MsgDef = MsgDef {
    id: "export-report-arrival",
    params: &["arrival"],
};
/// Export texte, une ligne par vidéo dont le contrôle de conformité n'est pas fini : sans elle, « 0
/// erreur » se lirait comme un verdict. `scope` : `pid`, `track`, ou `only` (une seule vidéo, `video`
/// vide) ; `state` : nom de `PassState`, ou raison de `AnalysisWait` s'il n'y a pas de contrôle.
pub(crate) const EXPORT_REPORT_CHECK: MsgDef = MsgDef {
    id: "export-report-check",
    params: &["scope", "video", "state", "percent"],
};
/// Export texte, image d'un message d'un MP4 à plusieurs vidéos.
pub(crate) const EXPORT_FRAME_TRACK: MsgDef = MsgDef {
    id: "export-frame-track",
    params: &["frame", "track"],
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
/// Critère du filtre : ligne d'une playlist de manifeste (`line` : numéro déjà groupé par
/// milliers ; `playlist` : nom court de la playlist, celui de l'interface).
pub(crate) const EXPORT_FILTER_MANIFEST: MsgDef = MsgDef {
    id: "export-filter-manifest",
    params: &["line", "playlist"],
};
/// Nom de la playlist maître.
pub(crate) const EXPORT_PLAYLIST_MASTER: MsgDef = MsgDef {
    id: "export-playlist-master",
    params: &[],
};
/// Nom d'une variante dont le manifeste ne dit ni hauteur ni débit (rang `number`).
pub(crate) const EXPORT_PLAYLIST_VARIANT: MsgDef = MsgDef {
    id: "export-playlist-variant",
    params: &["number"],
};
/// Nom d'un rendu inconnu du manifeste (rang `number`).
pub(crate) const EXPORT_PLAYLIST_RENDITION: MsgDef = MsgDef {
    id: "export-playlist-rendition",
    params: &["number"],
};
/// Nature d'un rendu : audio.
pub(crate) const EXPORT_RENDITION_AUDIO: MsgDef = MsgDef {
    id: "export-rendition-audio",
    params: &[],
};
/// Nature d'un rendu : vidéo.
pub(crate) const EXPORT_RENDITION_VIDEO: MsgDef = MsgDef {
    id: "export-rendition-video",
    params: &[],
};
/// Nature d'un rendu : sous-titres.
pub(crate) const EXPORT_RENDITION_SUBTITLES: MsgDef = MsgDef {
    id: "export-rendition-subtitles",
    params: &[],
};
/// Nature d'un rendu : sous-titres codés.
pub(crate) const EXPORT_RENDITION_CLOSED_CAPTIONS: MsgDef = MsgDef {
    id: "export-rendition-closed-captions",
    params: &[],
};
/// Nom d'un rendu : nature et langue.
pub(crate) const EXPORT_RENDITION_LANG: MsgDef = MsgDef {
    id: "export-rendition-lang",
    params: &["kind", "language"],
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
/// Mention ajoutée à la description d'un message dont le contrôle dépend de l'heure d'arrivée,
/// estimée d'après les PCR (RPT.ARRIVAL.01).
pub(crate) const EXPORT_ARRIVAL_ESTIMATED: MsgDef = MsgDef {
    id: "export-arrival-estimated",
    params: &[],
};
/// Titre du texte de l'onglet Timing ; `video` : [`EXPORT_TIMING_VIDEO`] rendu, ou vide.
pub(crate) const EXPORT_VIEW_TITLE_TIMING: MsgDef = MsgDef {
    id: "export-view-title-timing",
    params: &["file", "video"],
};
/// Vidéo entre parenthèses, espace d'avant compris ; `scope` : `pid` ou `track`.
pub(crate) const EXPORT_TIMING_VIDEO: MsgDef = MsgDef {
    id: "export-timing-video",
    params: &["scope", "video"],
};
/// Nombre de défauts.
pub(crate) const EXPORT_TIMING_COUNT: MsgDef = MsgDef {
    id: "export-timing-count",
    params: &["count"],
};
/// Contrôle pas fini ; `pass` : `timing` ou `buffers` ; `state` : comme [`EXPORT_REPORT_CHECK`].
pub(crate) const EXPORT_TIMING_PASS: MsgDef = MsgDef {
    id: "export-timing-pass",
    params: &["pass", "video", "state", "percent"],
};
/// Le fichier a été réécrit.
pub(crate) const EXPORT_TIMING_STALE: MsgDef = MsgDef {
    id: "export-timing-stale",
    params: &["video"],
};
/// Règles coupées, ou qui ne sont plus celles des réglages.
pub(crate) const EXPORT_TIMING_RULES: MsgDef = MsgDef {
    id: "export-timing-rules",
    params: &["part", "video"],
};
/// Courbes absentes pour une même raison.
pub(crate) const EXPORT_TIMING_MISSING: MsgDef = MsgDef {
    id: "export-timing-missing",
    params: &["video", "curves", "why"],
};
/// Nom d'une courbe ; `curve` : `CurveName`.
pub(crate) const EXPORT_TIMING_CURVE: MsgDef = MsgDef {
    id: "export-timing-curve",
    params: &["curve"],
};
/// Règles qui n'ont pas jugé pour une même raison ; `part` : `none` (rien) ou `some`.
pub(crate) const EXPORT_TIMING_UNJUDGED: MsgDef = MsgDef {
    id: "export-timing-unjudged",
    params: &["part", "video", "rules", "count", "why"],
};
/// Nom d'une règle de timing ou de buffer, sans verdict ; `rule` : son identifiant.
pub(crate) const EXPORT_TIMING_RULE: MsgDef = MsgDef {
    id: "export-timing-rule",
    params: &["rule"],
};
/// Défaut dont le rapport n'a pas gardé le message.
pub(crate) const EXPORT_TIMING_MUTED: MsgDef = MsgDef {
    id: "export-timing-muted",
    params: &["rule"],
};
/// Raison ; `reason` : `TimingReason`.
pub(crate) const EXPORT_TIMING_WHY: MsgDef = MsgDef {
    id: "export-timing-why",
    params: &["reason"],
};
/// Piste de solution, à la suite d'un message (RPT.HINT.01).
pub(crate) const EXPORT_HINT: MsgDef = MsgDef {
    id: "export-hint",
    params: &["hint"],
};
/// Titre de colonne : Début.
pub(crate) const EXPORT_COL_START: MsgDef = MsgDef {
    id: "export-col-start",
    params: &[],
};
/// Titre de colonne : Durée.
pub(crate) const EXPORT_COL_DURATION: MsgDef = MsgDef {
    id: "export-col-duration",
    params: &[],
};
/// Titre de colonne : première image du défaut.
pub(crate) const EXPORT_COL_DECODE_INDEX: MsgDef = MsgDef {
    id: "export-col-decode-index",
    params: &[],
};
/// Titre de colonne : nombre d'images.
pub(crate) const EXPORT_COL_PICTURES: MsgDef = MsgDef {
    id: "export-col-pictures",
    params: &[],
};
/// Titre de colonne : Piste possible.
pub(crate) const EXPORT_COL_HINT: MsgDef = MsgDef {
    id: "export-col-hint",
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
/// Famille : HLS.
pub(crate) const EXPORT_FAMILY_HLS: MsgDef = MsgDef {
    id: "export-family-hls",
    params: &[],
};
/// Famille : MP4.
pub(crate) const EXPORT_FAMILY_MP4: MsgDef = MsgDef {
    id: "export-family-mp4",
    params: &[],
};
/// Famille : DASH.
pub(crate) const EXPORT_FAMILY_DASH: MsgDef = MsgDef {
    id: "export-family-dash",
    params: &[],
};

// Export du contenu d'une vue (`export/views.rs`) : titres, séparateurs, titres des colonnes,
// libellés des données Séquence et Image, valeurs d'énumération rendues.
/// Export d'une vue : `export-view-title-structure`.
pub(crate) const EXPORT_VIEW_TITLE_STRUCTURE: MsgDef = MsgDef {
    id: "export-view-title-structure",
    params: &["file"],
};
/// Export d'une vue : `export-view-title-syntax-tree`.
pub(crate) const EXPORT_VIEW_TITLE_SYNTAX_TREE: MsgDef = MsgDef {
    id: "export-view-title-syntax-tree",
    params: &["file", "video", "decode_idx"],
};
/// Export d'une vue : `export-view-title-frame-data`.
pub(crate) const EXPORT_VIEW_TITLE_FRAME_DATA: MsgDef = MsgDef {
    id: "export-view-title-frame-data",
    params: &["file", "video", "decode_idx"],
};
/// Export d'une vue : `export-view-title-tr-summary`.
pub(crate) const EXPORT_VIEW_TITLE_TR_SUMMARY: MsgDef = MsgDef {
    id: "export-view-title-tr-summary",
    params: &["file"],
};
/// Export d'une vue : `export-view-title-tr-summary-pids`.
pub(crate) const EXPORT_VIEW_TITLE_TR_SUMMARY_PIDS: MsgDef = MsgDef {
    id: "export-view-title-tr-summary-pids",
    params: &["file", "pids"],
};
/// Export d'une vue : `export-view-title-bitrates`.
pub(crate) const EXPORT_VIEW_TITLE_BITRATES: MsgDef = MsgDef {
    id: "export-view-title-bitrates",
    params: &["file", "window_ms"],
};
/// Export d'une vue : `export-view-decimal-separator`.
pub(crate) const EXPORT_VIEW_DECIMAL_SEPARATOR: MsgDef = MsgDef {
    id: "export-view-decimal-separator",
    params: &[],
};
/// Export d'une vue : `export-view-list-separator`.
pub(crate) const EXPORT_VIEW_LIST_SEPARATOR: MsgDef = MsgDef {
    id: "export-view-list-separator",
    params: &[],
};
/// Export d'une vue : `export-view-col-id`.
pub(crate) const EXPORT_VIEW_COL_ID: MsgDef = MsgDef {
    id: "export-view-col-id",
    params: &[],
};
/// Export d'une vue : `export-view-col-kind`.
pub(crate) const EXPORT_VIEW_COL_KIND: MsgDef = MsgDef {
    id: "export-view-col-kind",
    params: &[],
};
/// Export d'une vue : `export-view-col-pid`.
pub(crate) const EXPORT_VIEW_COL_PID: MsgDef = MsgDef {
    id: "export-view-col-pid",
    params: &[],
};
/// Export d'une vue : `export-view-col-program`.
pub(crate) const EXPORT_VIEW_COL_PROGRAM: MsgDef = MsgDef {
    id: "export-view-col-program",
    params: &[],
};
/// Export d'une vue : `export-view-col-stream-type`.
pub(crate) const EXPORT_VIEW_COL_STREAM_TYPE: MsgDef = MsgDef {
    id: "export-view-col-stream-type",
    params: &[],
};
/// Export d'une vue : `export-view-col-codec`.
pub(crate) const EXPORT_VIEW_COL_CODEC: MsgDef = MsgDef {
    id: "export-view-col-codec",
    params: &[],
};
/// Export d'une vue : `export-view-col-state`.
pub(crate) const EXPORT_VIEW_COL_STATE: MsgDef = MsgDef {
    id: "export-view-col-state",
    params: &[],
};
/// Export d'une vue : `export-view-col-errors`.
pub(crate) const EXPORT_VIEW_COL_ERRORS: MsgDef = MsgDef {
    id: "export-view-col-errors",
    params: &[],
};
/// Export d'une vue : `export-view-col-warnings`.
pub(crate) const EXPORT_VIEW_COL_WARNINGS: MsgDef = MsgDef {
    id: "export-view-col-warnings",
    params: &[],
};
/// Export d'une vue : `export-view-col-tree`.
pub(crate) const EXPORT_VIEW_COL_TREE: MsgDef = MsgDef {
    id: "export-view-col-tree",
    params: &[],
};
/// Export d'une vue : `export-view-col-unit`.
pub(crate) const EXPORT_VIEW_COL_UNIT: MsgDef = MsgDef {
    id: "export-view-col-unit",
    params: &[],
};
/// Export d'une vue : `export-view-col-name`.
pub(crate) const EXPORT_VIEW_COL_NAME: MsgDef = MsgDef {
    id: "export-view-col-name",
    params: &[],
};
/// Export d'une vue : `export-view-col-idx`.
pub(crate) const EXPORT_VIEW_COL_IDX: MsgDef = MsgDef {
    id: "export-view-col-idx",
    params: &[],
};
/// Export d'une vue : `export-view-col-bit-offset`.
pub(crate) const EXPORT_VIEW_COL_BIT_OFFSET: MsgDef = MsgDef {
    id: "export-view-col-bit-offset",
    params: &[],
};
/// Export d'une vue : `export-view-col-bit-len`.
pub(crate) const EXPORT_VIEW_COL_BIT_LEN: MsgDef = MsgDef {
    id: "export-view-col-bit-len",
    params: &[],
};
/// Export d'une vue : `export-view-col-value`.
pub(crate) const EXPORT_VIEW_COL_VALUE: MsgDef = MsgDef {
    id: "export-view-col-value",
    params: &[],
};
/// Export d'une vue : `export-view-col-interp`.
pub(crate) const EXPORT_VIEW_COL_INTERP: MsgDef = MsgDef {
    id: "export-view-col-interp",
    params: &[],
};
/// Export d'une vue : `export-view-col-fault-id`.
pub(crate) const EXPORT_VIEW_COL_FAULT_ID: MsgDef = MsgDef {
    id: "export-view-col-fault-id",
    params: &[],
};
/// Export d'une vue : `export-view-col-fault-clause`.
pub(crate) const EXPORT_VIEW_COL_FAULT_CLAUSE: MsgDef = MsgDef {
    id: "export-view-col-fault-clause",
    params: &[],
};
/// Export d'une vue : `export-view-col-scope`.
pub(crate) const EXPORT_VIEW_COL_SCOPE: MsgDef = MsgDef {
    id: "export-view-col-scope",
    params: &[],
};
/// Export d'une vue : `export-view-col-key`.
pub(crate) const EXPORT_VIEW_COL_KEY: MsgDef = MsgDef {
    id: "export-view-col-key",
    params: &[],
};
/// Export d'une vue : `export-view-col-indicator`.
pub(crate) const EXPORT_VIEW_COL_INDICATOR: MsgDef = MsgDef {
    id: "export-view-col-indicator",
    params: &[],
};
/// Export d'une vue : `export-view-col-checks`.
pub(crate) const EXPORT_VIEW_COL_CHECKS: MsgDef = MsgDef {
    id: "export-view-col-checks",
    params: &[],
};
/// Export d'une vue : `export-view-col-total`.
pub(crate) const EXPORT_VIEW_COL_TOTAL: MsgDef = MsgDef {
    id: "export-view-col-total",
    params: &[],
};
/// Export d'une vue : `export-view-col-first-packet`.
pub(crate) const EXPORT_VIEW_COL_FIRST_PACKET: MsgDef = MsgDef {
    id: "export-view-col-first-packet",
    params: &[],
};
/// Export d'une vue : `export-view-col-first-offset`.
pub(crate) const EXPORT_VIEW_COL_FIRST_OFFSET: MsgDef = MsgDef {
    id: "export-view-col-first-offset",
    params: &[],
};
/// Export d'une vue : `export-view-col-last-packet`.
pub(crate) const EXPORT_VIEW_COL_LAST_PACKET: MsgDef = MsgDef {
    id: "export-view-col-last-packet",
    params: &[],
};
/// Export d'une vue : `export-view-col-last-offset`.
pub(crate) const EXPORT_VIEW_COL_LAST_OFFSET: MsgDef = MsgDef {
    id: "export-view-col-last-offset",
    params: &[],
};
/// Export d'une vue : `export-view-col-packets`.
pub(crate) const EXPORT_VIEW_COL_PACKETS: MsgDef = MsgDef {
    id: "export-view-col-packets",
    params: &[],
};
/// Export d'une vue : `export-view-col-share`.
pub(crate) const EXPORT_VIEW_COL_SHARE: MsgDef = MsgDef {
    id: "export-view-col-share",
    params: &[],
};
/// Export d'une vue : `export-view-col-mean-bps`.
pub(crate) const EXPORT_VIEW_COL_MEAN_BPS: MsgDef = MsgDef {
    id: "export-view-col-mean-bps",
    params: &[],
};
/// Export d'une vue : `export-view-col-min-bps`.
pub(crate) const EXPORT_VIEW_COL_MIN_BPS: MsgDef = MsgDef {
    id: "export-view-col-min-bps",
    params: &[],
};
/// Export d'une vue : `export-view-col-max-bps`.
pub(crate) const EXPORT_VIEW_COL_MAX_BPS: MsgDef = MsgDef {
    id: "export-view-col-max-bps",
    params: &[],
};
/// Export d'une vue : `export-view-key-video`.
pub(crate) const EXPORT_VIEW_KEY_VIDEO: MsgDef = MsgDef {
    id: "export-view-key-video",
    params: &[],
};
/// Export d'une vue : `export-view-key-decode-idx`.
pub(crate) const EXPORT_VIEW_KEY_DECODE_IDX: MsgDef = MsgDef {
    id: "export-view-key-decode-idx",
    params: &[],
};
/// Export d'une vue : `export-view-key-pres-idx`.
pub(crate) const EXPORT_VIEW_KEY_PRES_IDX: MsgDef = MsgDef {
    id: "export-view-key-pres-idx",
    params: &[],
};
/// Export d'une vue : `export-view-key-time`.
pub(crate) const EXPORT_VIEW_KEY_TIME: MsgDef = MsgDef {
    id: "export-view-key-time",
    params: &[],
};
/// Export d'une vue : `export-view-key-entry-picture`.
pub(crate) const EXPORT_VIEW_KEY_ENTRY_PICTURE: MsgDef = MsgDef {
    id: "export-view-key-entry-picture",
    params: &[],
};
/// Export d'une vue : `export-view-key-rap`.
pub(crate) const EXPORT_VIEW_KEY_RAP: MsgDef = MsgDef {
    id: "export-view-key-rap",
    params: &[],
};
/// Export d'une vue : `export-view-key-leading`.
pub(crate) const EXPORT_VIEW_KEY_LEADING: MsgDef = MsgDef {
    id: "export-view-key-leading",
    params: &[],
};
/// Export d'une vue : `export-view-key-size`.
pub(crate) const EXPORT_VIEW_KEY_SIZE: MsgDef = MsgDef {
    id: "export-view-key-size",
    params: &[],
};
/// Export d'une vue : `export-view-key-pic-picture`.
pub(crate) const EXPORT_VIEW_KEY_PIC_PICTURE: MsgDef = MsgDef {
    id: "export-view-key-pic-picture",
    params: &[],
};
/// Export d'une vue : `export-view-key-nal-unit-name`.
pub(crate) const EXPORT_VIEW_KEY_NAL_UNIT_NAME: MsgDef = MsgDef {
    id: "export-view-key-nal-unit-name",
    params: &[],
};
/// Export d'une vue : `export-view-key-structure`.
pub(crate) const EXPORT_VIEW_KEY_STRUCTURE: MsgDef = MsgDef {
    id: "export-view-key-structure",
    params: &[],
};
/// Export d'une vue : `export-view-key-scan`.
pub(crate) const EXPORT_VIEW_KEY_SCAN: MsgDef = MsgDef {
    id: "export-view-key-scan",
    params: &[],
};
/// Export d'une vue : `export-view-key-slices`.
pub(crate) const EXPORT_VIEW_KEY_SLICES: MsgDef = MsgDef {
    id: "export-view-key-slices",
    params: &[],
};
/// Export d'une vue : `export-view-key-tiles`.
pub(crate) const EXPORT_VIEW_KEY_TILES: MsgDef = MsgDef {
    id: "export-view-key-tiles",
    params: &[],
};
/// Export d'une vue : `export-view-key-param-sets`.
pub(crate) const EXPORT_VIEW_KEY_PARAM_SETS: MsgDef = MsgDef {
    id: "export-view-key-param-sets",
    params: &[],
};
/// Export d'une vue : `export-view-key-timecode`.
pub(crate) const EXPORT_VIEW_KEY_TIMECODE: MsgDef = MsgDef {
    id: "export-view-key-timecode",
    params: &[],
};
/// Export d'une vue : `export-view-key-profile`.
pub(crate) const EXPORT_VIEW_KEY_PROFILE: MsgDef = MsgDef {
    id: "export-view-key-profile",
    params: &[],
};
/// Export d'une vue : `export-view-key-level`.
pub(crate) const EXPORT_VIEW_KEY_LEVEL: MsgDef = MsgDef {
    id: "export-view-key-level",
    params: &[],
};
/// Export d'une vue : `export-view-key-tier`.
pub(crate) const EXPORT_VIEW_KEY_TIER: MsgDef = MsgDef {
    id: "export-view-key-tier",
    params: &[],
};
/// Export d'une vue : `export-view-key-width`.
pub(crate) const EXPORT_VIEW_KEY_WIDTH: MsgDef = MsgDef {
    id: "export-view-key-width",
    params: &[],
};
/// Export d'une vue : `export-view-key-height`.
pub(crate) const EXPORT_VIEW_KEY_HEIGHT: MsgDef = MsgDef {
    id: "export-view-key-height",
    params: &[],
};
/// Export d'une vue : `export-view-key-coded-width`.
pub(crate) const EXPORT_VIEW_KEY_CODED_WIDTH: MsgDef = MsgDef {
    id: "export-view-key-coded-width",
    params: &[],
};
/// Export d'une vue : `export-view-key-coded-height`.
pub(crate) const EXPORT_VIEW_KEY_CODED_HEIGHT: MsgDef = MsgDef {
    id: "export-view-key-coded-height",
    params: &[],
};
/// Export d'une vue : `export-view-key-frame-rate`.
pub(crate) const EXPORT_VIEW_KEY_FRAME_RATE: MsgDef = MsgDef {
    id: "export-view-key-frame-rate",
    params: &[],
};
/// Export d'une vue : `export-view-key-sar`.
pub(crate) const EXPORT_VIEW_KEY_SAR: MsgDef = MsgDef {
    id: "export-view-key-sar",
    params: &[],
};
/// Export d'une vue : `export-view-key-dar`.
pub(crate) const EXPORT_VIEW_KEY_DAR: MsgDef = MsgDef {
    id: "export-view-key-dar",
    params: &[],
};
/// Export d'une vue : `export-view-key-chroma`.
pub(crate) const EXPORT_VIEW_KEY_CHROMA: MsgDef = MsgDef {
    id: "export-view-key-chroma",
    params: &[],
};
/// Export d'une vue : `export-view-key-bit-depth-luma`.
pub(crate) const EXPORT_VIEW_KEY_BIT_DEPTH_LUMA: MsgDef = MsgDef {
    id: "export-view-key-bit-depth-luma",
    params: &[],
};
/// Export d'une vue : `export-view-key-bit-depth-chroma`.
pub(crate) const EXPORT_VIEW_KEY_BIT_DEPTH_CHROMA: MsgDef = MsgDef {
    id: "export-view-key-bit-depth-chroma",
    params: &[],
};
/// Export d'une vue : `export-view-key-ctb-size`.
pub(crate) const EXPORT_VIEW_KEY_CTB_SIZE: MsgDef = MsgDef {
    id: "export-view-key-ctb-size",
    params: &[],
};
/// Export d'une vue : `export-view-kind-transport-stream`.
pub(crate) const EXPORT_VIEW_KIND_TRANSPORT_STREAM: MsgDef = MsgDef {
    id: "export-view-kind-transport-stream",
    params: &[],
};
/// Export d'une vue : `export-view-kind-program`.
pub(crate) const EXPORT_VIEW_KIND_PROGRAM: MsgDef = MsgDef {
    id: "export-view-kind-program",
    params: &[],
};
/// Export d'une vue : `export-view-kind-raw-es`.
pub(crate) const EXPORT_VIEW_KIND_RAW_ES: MsgDef = MsgDef {
    id: "export-view-kind-raw-es",
    params: &[],
};
/// Export d'une vue : `export-view-kind-other`.
pub(crate) const EXPORT_VIEW_KIND_OTHER: MsgDef = MsgDef {
    id: "export-view-kind-other",
    params: &[],
};
/// Export d'une vue : `export-view-kind-manifest` (M8a).
pub(crate) const EXPORT_VIEW_KIND_MANIFEST: MsgDef = MsgDef {
    id: "export-view-kind-manifest",
    params: &[],
};
/// Export d'une vue : `export-view-kind-variant` (M8a).
pub(crate) const EXPORT_VIEW_KIND_VARIANT: MsgDef = MsgDef {
    id: "export-view-kind-variant",
    params: &[],
};
/// Export d'une vue : `export-view-kind-rendition` (M8a).
pub(crate) const EXPORT_VIEW_KIND_RENDITION: MsgDef = MsgDef {
    id: "export-view-kind-rendition",
    params: &[],
};
/// Export d'une vue : `export-view-kind-video`.
pub(crate) const EXPORT_VIEW_KIND_VIDEO: MsgDef = MsgDef {
    id: "export-view-kind-video",
    params: &[],
};
/// Export d'une vue : `export-view-kind-audio`.
pub(crate) const EXPORT_VIEW_KIND_AUDIO: MsgDef = MsgDef {
    id: "export-view-kind-audio",
    params: &[],
};
/// Export d'une vue : `export-view-kind-subtitles`.
pub(crate) const EXPORT_VIEW_KIND_SUBTITLES: MsgDef = MsgDef {
    id: "export-view-kind-subtitles",
    params: &[],
};
/// Export d'une vue : `export-view-kind-teletext`.
pub(crate) const EXPORT_VIEW_KIND_TELETEXT: MsgDef = MsgDef {
    id: "export-view-kind-teletext",
    params: &[],
};
/// Export d'une vue : `export-view-kind-data`.
pub(crate) const EXPORT_VIEW_KIND_DATA: MsgDef = MsgDef {
    id: "export-view-kind-data",
    params: &[],
};
/// Export d'une vue : `export-view-node-error`.
pub(crate) const EXPORT_VIEW_NODE_ERROR: MsgDef = MsgDef {
    id: "export-view-node-error",
    params: &[],
};
/// Export d'une vue : `export-view-node-warning`.
pub(crate) const EXPORT_VIEW_NODE_WARNING: MsgDef = MsgDef {
    id: "export-view-node-warning",
    params: &[],
};
/// Export d'une vue : `export-view-node-ok`.
pub(crate) const EXPORT_VIEW_NODE_OK: MsgDef = MsgDef {
    id: "export-view-node-ok",
    params: &[],
};
/// Export d'une vue : `export-view-node-pending`.
pub(crate) const EXPORT_VIEW_NODE_PENDING: MsgDef = MsgDef {
    id: "export-view-node-pending",
    params: &[],
};
/// Export d'une vue : `export-view-node-partial`.
pub(crate) const EXPORT_VIEW_NODE_PARTIAL: MsgDef = MsgDef {
    id: "export-view-node-partial",
    params: &[],
};
/// Export d'une vue : `export-view-tree-active`.
pub(crate) const EXPORT_VIEW_TREE_ACTIVE: MsgDef = MsgDef {
    id: "export-view-tree-active",
    params: &[],
};
/// Export d'une vue : `export-view-tree-picture`.
pub(crate) const EXPORT_VIEW_TREE_PICTURE: MsgDef = MsgDef {
    id: "export-view-tree-picture",
    params: &[],
};
/// Export d'une vue : `export-view-scope-sequence`.
pub(crate) const EXPORT_VIEW_SCOPE_SEQUENCE: MsgDef = MsgDef {
    id: "export-view-scope-sequence",
    params: &[],
};
/// Export d'une vue : `export-view-scope-picture`.
pub(crate) const EXPORT_VIEW_SCOPE_PICTURE: MsgDef = MsgDef {
    id: "export-view-scope-picture",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-pending`.
pub(crate) const EXPORT_VIEW_INDICATOR_PENDING: MsgDef = MsgDef {
    id: "export-view-indicator-pending",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-correct`.
pub(crate) const EXPORT_VIEW_INDICATOR_CORRECT: MsgDef = MsgDef {
    id: "export-view-indicator-correct",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-not-evaluable`.
pub(crate) const EXPORT_VIEW_INDICATOR_NOT_EVALUABLE: MsgDef = MsgDef {
    id: "export-view-indicator-not-evaluable",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-warning`.
pub(crate) const EXPORT_VIEW_INDICATOR_WARNING: MsgDef = MsgDef {
    id: "export-view-indicator-warning",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-error`.
pub(crate) const EXPORT_VIEW_INDICATOR_ERROR: MsgDef = MsgDef {
    id: "export-view-indicator-error",
    params: &[],
};
/// Export d'une vue : `export-view-indicator-disabled`.
pub(crate) const EXPORT_VIEW_INDICATOR_DISABLED: MsgDef = MsgDef {
    id: "export-view-indicator-disabled",
    params: &[],
};
/// Export d'une vue : `export-view-opaque`.
pub(crate) const EXPORT_VIEW_OPAQUE: MsgDef = MsgDef {
    id: "export-view-opaque",
    params: &[],
};
/// Export d'une vue : `export-view-multiplex`.
pub(crate) const EXPORT_VIEW_MULTIPLEX: MsgDef = MsgDef {
    id: "export-view-multiplex",
    params: &[],
};
/// Export d'une vue : `export-view-rap-none`.
pub(crate) const EXPORT_VIEW_RAP_NONE: MsgDef = MsgDef {
    id: "export-view-rap-none",
    params: &[],
};
/// Export d'une vue : `export-view-rap-recovery`.
pub(crate) const EXPORT_VIEW_RAP_RECOVERY: MsgDef = MsgDef {
    id: "export-view-rap-recovery",
    params: &[],
};
/// Export d'une vue : `export-view-rap-intra`.
pub(crate) const EXPORT_VIEW_RAP_INTRA: MsgDef = MsgDef {
    id: "export-view-rap-intra",
    params: &[],
};
/// Export d'une vue : `export-view-leading-none`.
pub(crate) const EXPORT_VIEW_LEADING_NONE: MsgDef = MsgDef {
    id: "export-view-leading-none",
    params: &[],
};
/// Export d'une vue : `export-view-leading-skippable`.
pub(crate) const EXPORT_VIEW_LEADING_SKIPPABLE: MsgDef = MsgDef {
    id: "export-view-leading-skippable",
    params: &[],
};
/// Export d'une vue : `export-view-leading-decodable`.
pub(crate) const EXPORT_VIEW_LEADING_DECODABLE: MsgDef = MsgDef {
    id: "export-view-leading-decodable",
    params: &[],
};
/// Export d'une vue : `export-view-structure-frame`.
pub(crate) const EXPORT_VIEW_STRUCTURE_FRAME: MsgDef = MsgDef {
    id: "export-view-structure-frame",
    params: &[],
};
/// Export d'une vue : `export-view-structure-top-field`.
pub(crate) const EXPORT_VIEW_STRUCTURE_TOP_FIELD: MsgDef = MsgDef {
    id: "export-view-structure-top-field",
    params: &[],
};
/// Export d'une vue : `export-view-structure-bottom-field`.
pub(crate) const EXPORT_VIEW_STRUCTURE_BOTTOM_FIELD: MsgDef = MsgDef {
    id: "export-view-structure-bottom-field",
    params: &[],
};
/// Export d'une vue : `export-view-structure-field-pair`.
pub(crate) const EXPORT_VIEW_STRUCTURE_FIELD_PAIR: MsgDef = MsgDef {
    id: "export-view-structure-field-pair",
    params: &[],
};
/// Export d'une vue : `export-view-scan-progressive`.
pub(crate) const EXPORT_VIEW_SCAN_PROGRESSIVE: MsgDef = MsgDef {
    id: "export-view-scan-progressive",
    params: &[],
};
/// Export d'une vue : `export-view-scan-interlaced`.
pub(crate) const EXPORT_VIEW_SCAN_INTERLACED: MsgDef = MsgDef {
    id: "export-view-scan-interlaced",
    params: &[],
};
/// Export d'une vue : `export-view-scan-unknown`.
pub(crate) const EXPORT_VIEW_SCAN_UNKNOWN: MsgDef = MsgDef {
    id: "export-view-scan-unknown",
    params: &[],
};
/// Export d'une vue : `export-view-chroma-monochrome`.
pub(crate) const EXPORT_VIEW_CHROMA_MONOCHROME: MsgDef = MsgDef {
    id: "export-view-chroma-monochrome",
    params: &[],
};

/// Téléchargement refusé ou arrêté faute de place (`ApiError::Workspace`) : octets nécessaires
/// (au moins, sans `Content-Length`) et disponibles dans la destination.
pub(crate) const DOWNLOAD_NO_SPACE: MsgDef = MsgDef {
    id: "download-no-space",
    params: &["needed", "free"],
};
/// Dossier Téléchargements introuvable (`ApiError::Workspace`) : `dir`, déterminé, n'existe pas.
pub(crate) const DOWNLOAD_NO_DIR: MsgDef = MsgDef {
    id: "download-no-dir",
    params: &["dir"],
};
/// Dossier Téléchargements indéterminé (`ApiError::Workspace`) : ni `user-dirs.dirs`, ni
/// `~/Téléchargements`, ni `~/Downloads` ; aucun nom technique montré.
pub(crate) const DOWNLOAD_DIR_UNKNOWN: MsgDef = MsgDef {
    id: "download-dir-unknown",
    params: &[],
};
/// Corps reçu plus court que `Content-Length`, reprises épuisées (`ApiError::Download`).
pub(crate) const DOWNLOAD_LENGTH_MISMATCH: MsgDef = MsgDef {
    id: "download-length-mismatch",
    params: &["received", "expected"],
};
/// Arrêt du flux plus long que le délai de lecture (`ApiError::Download`).
pub(crate) const DOWNLOAD_STALLED: MsgDef = MsgDef {
    id: "download-stalled",
    params: &["ms"],
};
/// Ressource seule dont le contenu est un manifeste (HLS, DASH) : refusée, jamais ouverte comme
/// manifeste local (ses URI désigneraient des fichiers locaux) ; l'URL s'ouvre directement, ou
/// par la copie HLS ou DASH. `kind` : `hls` ou `dash`, tiré du contenu lu.
pub(crate) const DOWNLOAD_IS_PLAYLIST: MsgDef = MsgDef {
    id: "download-is-playlist",
    params: &["kind"],
};
/// Copie impossible (`NET.DL.02`, `NET.DL.03`) : `path`, sous-dossier de la destination, est un lien
/// symbolique, que la copie ne suit pas ; `outside` (`yes`/`no`) : il mène hors de la destination.
pub(crate) const DOWNLOAD_LINK: MsgDef = MsgDef {
    id: "download-link",
    params: &["path", "outside"],
};
/// Copie impossible (`NET.DL.02`, `NET.DL.03`) : `path` tient la place d'un fichier de la copie, qui
/// ne l'a pas écrit : peut-être à l'utilisateur ; `folder` (`yes`/`no`) : c'est un dossier.
pub(crate) const DOWNLOAD_OCCUPIED: MsgDef = MsgDef {
    id: "download-occupied",
    params: &["path", "folder"],
};
/// Copie impossible (`COPY.SAFE.01`) : une autre copie, de cette application ou d'une autre instance,
/// écrit déjà dans `path`.
pub(crate) const DOWNLOAD_COPY_BUSY: MsgDef = MsgDef {
    id: "download-copy-busy",
    params: &["path"],
};
/// Copie impossible (`COPY.SAFE.01`) : `path`, dans la copie, est un point de montage.
pub(crate) const DOWNLOAD_MOUNT: MsgDef = MsgDef {
    id: "download-mount",
    params: &["path"],
};
/// Copie impossible (`COPY.RESUME.01`) : la copie déjà dans `path` a besoin de la playlist `url`, que le
/// serveur ne rend plus ; `cause` : `status` (`status` : le statut HTTP, 0 sinon), `unreachable`,
/// `timeout`, `certificate`, `page` (autre chose à sa place), `other`.
pub(crate) const DOWNLOAD_LOST_PLAYLIST: MsgDef = MsgDef {
    id: "download-lost-playlist",
    params: &["path", "url", "cause", "status"],
};
/// Copie HLS (`NET.DL.02`) dont les playlists choisies dépassent le budget de lecture d'un
/// manifeste (`ApiError::Download`) : `playlists` playlists, `text` octets de texte, `segments`
/// segments au plus ; `cause` : borne atteinte (`playlists`, `text`, `segments`, `rewrite`,
/// `uris`, `uris_element`, `plan`, `dirs`, `representations` : `reps` au plus) ; `fewer` (`yes`/`no`) : choisir moins de variantes peut
/// aider ; `kind` : `hls`, ou `dash` (`NET.DL.03`).
pub(crate) const DOWNLOAD_MANIFEST_BUDGET: MsgDef = MsgDef {
    id: "download-manifest-budget",
    params: &[
        "playlists",
        "text",
        "segments",
        "reps",
        "cause",
        "fewer",
        "kind",
    ],
};
/// Copie refusée (`COPY.PATH.01`) : des lecteurs liraient le chemin du dossier choisi autrement que le
/// disque. `cause` : `cut` (coupé à `character`, « # » ou « ? »), `ampersand` (« &…; »), `character`
/// (`character` : lequel), `identifier` (identifiant de modèle DASH) ou `dots` (« . » ou « .. » encodé).
pub(crate) const DOWNLOAD_LOCATION_REFUSED: MsgDef = MsgDef {
    id: "download-location-refused",
    params: &["cause", "character"],
};
/// Téléchargement fini (message du cycle de vie) : fichier local et taille.
pub(crate) const DOWNLOAD_DONE: MsgDef = MsgDef {
    id: "download-done",
    params: &["path", "bytes"],
};

/// Export de diagnostic. En-tête : ce qu'est le fichier.
pub(crate) const EXPORT_DIAG_TITLE: MsgDef = MsgDef {
    id: "export-diag-title",
    params: &[],
};
/// Export de diagnostic. En-tête : ce que le fichier contient, pour un TS ouvert.
pub(crate) const EXPORT_DIAG_CONTENT: MsgDef = MsgDef {
    id: "export-diag-content",
    params: &[],
};
/// Le même, pour un média ouvert qui n'est pas un TS : aucun paquet.
pub(crate) const EXPORT_DIAG_CONTENT_INDEX: MsgDef = MsgDef {
    id: "export-diag-content-index",
    params: &[],
};
/// Le même, sans média ouvert : ni structure, ni index, ni messages.
pub(crate) const EXPORT_DIAG_CONTENT_UNOPENED: MsgDef = MsgDef {
    id: "export-diag-content-unopened",
    params: &[],
};
/// Export de diagnostic. En-tête : ce qui n'y est pas.
pub(crate) const EXPORT_DIAG_ABSENT: MsgDef = MsgDef {
    id: "export-diag-absent",
    params: &[],
};
/// Export de diagnostic. En-tête : les noms sont fabriqués.
pub(crate) const EXPORT_DIAG_NAMES: MsgDef = MsgDef {
    id: "export-diag-names",
    params: &[],
};
/// Export de diagnostic. En-tête : à relire.
pub(crate) const EXPORT_DIAG_REVIEW: MsgDef = MsgDef {
    id: "export-diag-review",
    params: &[],
};
/// Export de diagnostic. Titre : versions.
pub(crate) const EXPORT_DIAG_VERSIONS: MsgDef = MsgDef {
    id: "export-diag-versions",
    params: &[],
};
/// Export de diagnostic. Titre : session et décodeur.
pub(crate) const EXPORT_DIAG_SESSION: MsgDef = MsgDef {
    id: "export-diag-session",
    params: &[],
};
/// Export de diagnostic. Titre : conteneur, programmes, pistes.
pub(crate) const EXPORT_DIAG_CONTAINER: MsgDef = MsgDef {
    id: "export-diag-container",
    params: &[],
};
/// Export de diagnostic. Titre : paquets.
pub(crate) const EXPORT_DIAG_PACKETS: MsgDef = MsgDef {
    id: "export-diag-packets",
    params: &[],
};
/// Export de diagnostic. Titre : entrées de l'index.
pub(crate) const EXPORT_DIAG_ENTRIES: MsgDef = MsgDef {
    id: "export-diag-entries",
    params: &[],
};
/// Export de diagnostic. Titre : messages du rapport.
pub(crate) const EXPORT_DIAG_MESSAGES: MsgDef = MsgDef {
    id: "export-diag-messages",
    params: &[],
};
/// Export de diagnostic. Titre : journal du moteur.
pub(crate) const EXPORT_DIAG_JOURNAL: MsgDef = MsgDef {
    id: "export-diag-journal",
    params: &[],
};
/// Export de diagnostic. Titre : décodage.
pub(crate) const EXPORT_DIAG_DECODING: MsgDef = MsgDef {
    id: "export-diag-decoding",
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
    API_IO_OPENED_MEDIA,
    API_UNSUPPORTED_EMPTY_FILE,
    API_UNSUPPORTED_UNRECOGNIZED,
    API_UNSUPPORTED_NO_VIDEO,
    API_UNSUPPORTED_NO_TRANSPORT,
    API_UNSUPPORTED_NOT_REFERENCE_VIDEO,
    API_UNSUPPORTED_NO_REFERENCE_FRAME,
    API_UNSUPPORTED_CODEC,
    API_UNSUPPORTED_NO_SYNTAX,
    API_UNSUPPORTED_PATH_NOT_UTF8,
    API_UNSUPPORTED_NOT_OTT,
    API_UNSUPPORTED_ENCRYPTED,
    API_UNSUPPORTED_NOT_MP4,
    API_UNSUPPORTED_NOT_FRAGMENT,
    API_UNSUPPORTED_NOT_COPIED,
    API_SETTINGS_CHANGED,
    API_INTERNAL,
    API_NOT_DECODABLE_BEFORE_FIRST_RAP,
    API_NOT_DECODABLE_LEADING_OF_FIRST_RAP,
    API_NOT_DECODABLE_BROKEN_LINK,
    API_NOT_DECODABLE_OUT_OF_RANGE,
    API_NOT_DECODABLE_START_LOST,
    API_NOT_DECODABLE_MISSING_REFERENCE,
    API_NOT_DECODABLE_ABSENT_SEGMENT,
    DECODE_FAILED,
    DECODE_AMBIGUOUS,
    DECODE_FALLBACK,
    SETTINGS_INVALID,
    SETTINGS_NEWER_VERSION,
    SETTINGS_CLAMPED,
    SETTINGS_WRITE_FAILED,
    SETTINGS_UNKNOWN_CODES,
    LIFECYCLE_CLEANUP_UNSAFE,
    LIFECYCLE_CLEANUP_REFUSED,
    LIFECYCLE_CLEANUP_UNREADABLE,
    LIFECYCLE_CLEANUP_FAILED,
    LIFECYCLE_CLEANUP_REMOVED,
    LIFECYCLE_REMOVE_FAILED,
    LIFECYCLE_THREADS_STUCK,
    LIFECYCLE_PARAM_UNITS_UNKNOWN,
    SEARCH_REBUILD_FAILED,
    EXPORT_DIAG_TITLE,
    EXPORT_DIAG_CONTENT,
    EXPORT_DIAG_CONTENT_INDEX,
    EXPORT_DIAG_CONTENT_UNOPENED,
    EXPORT_DIAG_ABSENT,
    EXPORT_DIAG_NAMES,
    EXPORT_DIAG_REVIEW,
    EXPORT_DIAG_VERSIONS,
    EXPORT_DIAG_SESSION,
    EXPORT_DIAG_CONTAINER,
    EXPORT_DIAG_PACKETS,
    EXPORT_DIAG_ENTRIES,
    EXPORT_DIAG_MESSAGES,
    EXPORT_DIAG_JOURNAL,
    EXPORT_DIAG_DECODING,
    EXPORT_REPORT_TITLE,
    EXPORT_REPORT_DATE,
    EXPORT_REPORT_FILTER,
    EXPORT_REPORT_FILTER_NONE,
    EXPORT_REPORT_COUNTS,
    EXPORT_REPORT_ARRIVAL,
    EXPORT_REPORT_CHECK,
    EXPORT_FRAME_TRACK,
    EXPORT_VIEW_TITLE_TIMING,
    EXPORT_TIMING_VIDEO,
    EXPORT_TIMING_COUNT,
    EXPORT_TIMING_PASS,
    EXPORT_TIMING_STALE,
    EXPORT_TIMING_RULES,
    EXPORT_TIMING_MISSING,
    EXPORT_TIMING_CURVE,
    EXPORT_TIMING_UNJUDGED,
    EXPORT_TIMING_RULE,
    EXPORT_TIMING_MUTED,
    EXPORT_TIMING_WHY,
    EXPORT_HINT,
    EXPORT_COL_START,
    EXPORT_COL_DURATION,
    EXPORT_COL_DECODE_INDEX,
    EXPORT_COL_PICTURES,
    EXPORT_COL_HINT,
    EXPORT_FILTER_SEVERITIES,
    EXPORT_FILTER_FAMILIES,
    EXPORT_FILTER_SUB_FAMILIES,
    EXPORT_FILTER_PIDS,
    EXPORT_FILTER_NO_PID,
    EXPORT_FILTER_IDS,
    EXPORT_FILTER_SEPARATOR,
    EXPORT_FILTER_TEXT,
    EXPORT_FILTER_MANIFEST,
    EXPORT_PLAYLIST_MASTER,
    EXPORT_PLAYLIST_VARIANT,
    EXPORT_PLAYLIST_RENDITION,
    EXPORT_RENDITION_AUDIO,
    EXPORT_RENDITION_VIDEO,
    EXPORT_RENDITION_SUBTITLES,
    EXPORT_RENDITION_CLOSED_CAPTIONS,
    EXPORT_RENDITION_LANG,
    EXPORT_COL_TYPE,
    EXPORT_COL_FAMILY,
    EXPORT_COL_SUB_FAMILY,
    EXPORT_COL_FRAME,
    EXPORT_COL_OFFSET,
    EXPORT_COL_DESCRIPTION,
    EXPORT_ARRIVAL_ESTIMATED,
    EXPORT_SEVERITY_ERROR,
    EXPORT_SEVERITY_WARNING,
    EXPORT_SEVERITY_INFO,
    EXPORT_FAMILY_FILE,
    EXPORT_FAMILY_TRANSPORT,
    EXPORT_FAMILY_VIDEO,
    EXPORT_FAMILY_DECODE,
    EXPORT_FAMILY_TR101290,
    EXPORT_FAMILY_SYNTAX,
    EXPORT_FAMILY_HLS,
    EXPORT_FAMILY_MP4,
    EXPORT_FAMILY_DASH,
    EXPORT_VIEW_TITLE_STRUCTURE,
    EXPORT_VIEW_TITLE_SYNTAX_TREE,
    EXPORT_VIEW_TITLE_FRAME_DATA,
    EXPORT_VIEW_TITLE_TR_SUMMARY,
    EXPORT_VIEW_TITLE_TR_SUMMARY_PIDS,
    EXPORT_VIEW_TITLE_BITRATES,
    EXPORT_VIEW_DECIMAL_SEPARATOR,
    EXPORT_VIEW_LIST_SEPARATOR,
    EXPORT_VIEW_COL_ID,
    EXPORT_VIEW_COL_KIND,
    EXPORT_VIEW_COL_PID,
    EXPORT_VIEW_COL_PROGRAM,
    EXPORT_VIEW_COL_STREAM_TYPE,
    EXPORT_VIEW_COL_CODEC,
    EXPORT_VIEW_COL_STATE,
    EXPORT_VIEW_COL_ERRORS,
    EXPORT_VIEW_COL_WARNINGS,
    EXPORT_VIEW_COL_TREE,
    EXPORT_VIEW_COL_UNIT,
    EXPORT_VIEW_COL_NAME,
    EXPORT_VIEW_COL_IDX,
    EXPORT_VIEW_COL_BIT_OFFSET,
    EXPORT_VIEW_COL_BIT_LEN,
    EXPORT_VIEW_COL_VALUE,
    EXPORT_VIEW_COL_INTERP,
    EXPORT_VIEW_COL_FAULT_ID,
    EXPORT_VIEW_COL_FAULT_CLAUSE,
    EXPORT_VIEW_COL_SCOPE,
    EXPORT_VIEW_COL_KEY,
    EXPORT_VIEW_COL_INDICATOR,
    EXPORT_VIEW_COL_CHECKS,
    EXPORT_VIEW_COL_TOTAL,
    EXPORT_VIEW_COL_FIRST_PACKET,
    EXPORT_VIEW_COL_FIRST_OFFSET,
    EXPORT_VIEW_COL_LAST_PACKET,
    EXPORT_VIEW_COL_LAST_OFFSET,
    EXPORT_VIEW_COL_PACKETS,
    EXPORT_VIEW_COL_SHARE,
    EXPORT_VIEW_COL_MEAN_BPS,
    EXPORT_VIEW_COL_MIN_BPS,
    EXPORT_VIEW_COL_MAX_BPS,
    EXPORT_VIEW_KEY_VIDEO,
    EXPORT_VIEW_KEY_DECODE_IDX,
    EXPORT_VIEW_KEY_PRES_IDX,
    EXPORT_VIEW_KEY_TIME,
    EXPORT_VIEW_KEY_ENTRY_PICTURE,
    EXPORT_VIEW_KEY_RAP,
    EXPORT_VIEW_KEY_LEADING,
    EXPORT_VIEW_KEY_SIZE,
    EXPORT_VIEW_KEY_PIC_PICTURE,
    EXPORT_VIEW_KEY_NAL_UNIT_NAME,
    EXPORT_VIEW_KEY_STRUCTURE,
    EXPORT_VIEW_KEY_SCAN,
    EXPORT_VIEW_KEY_SLICES,
    EXPORT_VIEW_KEY_TILES,
    EXPORT_VIEW_KEY_PARAM_SETS,
    EXPORT_VIEW_KEY_TIMECODE,
    EXPORT_VIEW_KEY_PROFILE,
    EXPORT_VIEW_KEY_LEVEL,
    EXPORT_VIEW_KEY_TIER,
    EXPORT_VIEW_KEY_WIDTH,
    EXPORT_VIEW_KEY_HEIGHT,
    EXPORT_VIEW_KEY_CODED_WIDTH,
    EXPORT_VIEW_KEY_CODED_HEIGHT,
    EXPORT_VIEW_KEY_FRAME_RATE,
    EXPORT_VIEW_KEY_SAR,
    EXPORT_VIEW_KEY_DAR,
    EXPORT_VIEW_KEY_CHROMA,
    EXPORT_VIEW_KEY_BIT_DEPTH_LUMA,
    EXPORT_VIEW_KEY_BIT_DEPTH_CHROMA,
    EXPORT_VIEW_KEY_CTB_SIZE,
    EXPORT_VIEW_KIND_TRANSPORT_STREAM,
    EXPORT_VIEW_KIND_PROGRAM,
    EXPORT_VIEW_KIND_RAW_ES,
    EXPORT_VIEW_KIND_OTHER,
    EXPORT_VIEW_KIND_MANIFEST,
    EXPORT_VIEW_KIND_VARIANT,
    EXPORT_VIEW_KIND_RENDITION,
    EXPORT_VIEW_KIND_VIDEO,
    EXPORT_VIEW_KIND_AUDIO,
    EXPORT_VIEW_KIND_SUBTITLES,
    EXPORT_VIEW_KIND_TELETEXT,
    EXPORT_VIEW_KIND_DATA,
    EXPORT_VIEW_NODE_ERROR,
    EXPORT_VIEW_NODE_WARNING,
    EXPORT_VIEW_NODE_OK,
    EXPORT_VIEW_NODE_PENDING,
    EXPORT_VIEW_NODE_PARTIAL,
    EXPORT_VIEW_TREE_ACTIVE,
    EXPORT_VIEW_TREE_PICTURE,
    EXPORT_VIEW_SCOPE_SEQUENCE,
    EXPORT_VIEW_SCOPE_PICTURE,
    EXPORT_VIEW_INDICATOR_PENDING,
    EXPORT_VIEW_INDICATOR_CORRECT,
    EXPORT_VIEW_INDICATOR_NOT_EVALUABLE,
    EXPORT_VIEW_INDICATOR_WARNING,
    EXPORT_VIEW_INDICATOR_ERROR,
    EXPORT_VIEW_INDICATOR_DISABLED,
    EXPORT_VIEW_OPAQUE,
    EXPORT_VIEW_MULTIPLEX,
    EXPORT_VIEW_RAP_NONE,
    EXPORT_VIEW_RAP_RECOVERY,
    EXPORT_VIEW_RAP_INTRA,
    EXPORT_VIEW_LEADING_NONE,
    EXPORT_VIEW_LEADING_SKIPPABLE,
    EXPORT_VIEW_LEADING_DECODABLE,
    EXPORT_VIEW_STRUCTURE_FRAME,
    EXPORT_VIEW_STRUCTURE_TOP_FIELD,
    EXPORT_VIEW_STRUCTURE_BOTTOM_FIELD,
    EXPORT_VIEW_STRUCTURE_FIELD_PAIR,
    EXPORT_VIEW_SCAN_PROGRESSIVE,
    EXPORT_VIEW_SCAN_INTERLACED,
    EXPORT_VIEW_SCAN_UNKNOWN,
    EXPORT_VIEW_CHROMA_MONOCHROME,
    DOWNLOAD_NO_SPACE,
    DOWNLOAD_NO_DIR,
    DOWNLOAD_DIR_UNKNOWN,
    DOWNLOAD_LENGTH_MISMATCH,
    DOWNLOAD_STALLED,
    DOWNLOAD_IS_PLAYLIST,
    DOWNLOAD_LINK,
    DOWNLOAD_OCCUPIED,
    DOWNLOAD_MANIFEST_BUDGET,
    DOWNLOAD_LOCATION_REFUSED,
    DOWNLOAD_DONE,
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
