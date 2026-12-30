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
/// Variante, rendu ou Representation absent de la copie locale.
pub(crate) const OPEN_NOT_COPIED: MsgDef = MsgDef {
    id: "open-not-copied",
    params: &[],
};
/// Copie locale refusée : `fault`, défaut de sa table (`version`, `too_large`, `line`, `name`,
/// `duplicate`, `fingerprint`, `link`), et sa ligne (0 : aucune).
pub const OPEN_COPY_TABLE: MsgDef = MsgDef {
    id: "open-copy-table",
    params: &["fault", "line"],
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
/// `timeout`, `status`, `certificate`, `protocol`, `too-large`, `cancelled`, `refused`,
/// `not-copied`, `copy-altered`) ;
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

/// Copie locale (M8c, `NET.DL.02`) : le manifeste ouvert est la copie locale de `url`, que
/// dit sa table de correspondance. Information.
pub const OTT_LOCAL_COPY: MsgDef = MsgDef {
    id: "ott-local-copy",
    params: &["url"],
};

/// Copie locale d'un direct (M8c, `NET.DL.02`) : instantané des segments listés au moment du
/// téléchargement de `url`. Avertissement.
pub const OTT_LOCAL_COPY_LIVE: MsgDef = MsgDef {
    id: "ott-local-copy-live",
    params: &["url"],
};

/// Copie locale interrompue (`COPY.OPEN.01`) : ce qui n'a pas été reçu n'est pas analysé.
/// Information.
pub const OTT_LOCAL_COPY_PARTIAL: MsgDef = MsgDef {
    id: "ott-local-copy-partial",
    params: &[],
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

/// Durée totale d'une variante vidéo (`duration`, s) différente de celle de la variante de base
/// (`base`, `base_duration`) de plus d'une durée cible (`target`, s) (HLS.CHECK.04).
pub const HLS_DURATION_MISMATCH: MsgDef = MsgDef {
    id: "hls-duration-mismatch",
    params: &["duration", "base", "base_duration", "target"],
};

/// Nombre de segments (`count`) d'une variante vidéo différent de celui de la variante de base
/// (`base`, `base_count`) alors que les durées concordent (HLS.CHECK.05).
pub const HLS_SEGMENT_COUNT_MISMATCH: MsgDef = MsgDef {
    id: "hls-segment-count-mismatch",
    params: &["count", "base", "base_count"],
};

/// Playlist média d'une variante ou d'un rendu injoignable ou illisible à l'ouverture du
/// maître : `error` et `status` comme `ott-segment-lost` (HLS.CHECK.06). Contexte : `playlist`,
/// `variant`, `uri`.
pub const HLS_PLAYLIST_UNREACHABLE: MsgDef = MsgDef {
    id: "hls-playlist-unreachable",
    params: &["error", "status"],
};

/// Information (NET.DL.02) : dans une copie locale, playlist média non copiée ; ni lue sur le
/// serveur ni contrôlée ; `reason` : comme `error` de `ott-segment-lost`. Contexte : `playlist`, `variant`, `uri`.
pub const HLS_PLAYLIST_NOT_COPIED: MsgDef = MsgDef {
    id: "hls-playlist-not-copied",
    params: &["reason"],
};

/// Segment `number` (séquence) injoignable au sondage (`HEAD`, ou `GET` du début) :
/// `error` et `status` comme `ott-segment-lost` (HLS.CHECK.06). Contexte : `variant`,
/// `segment`, `uri`.
pub const HLS_SEGMENT_UNREACHABLE: MsgDef = MsgDef {
    id: "hls-segment-unreachable",
    params: &["number", "error", "status"],
};

/// Section d'initialisation (`EXT-X-MAP`) injoignable au sondage : `error` et `status` comme
/// `ott-segment-lost` ; une fois par section et par playlist (HLS.CHECK.06). Contexte :
/// `playlist`, `variant`, `uri`.
pub const HLS_INIT_UNREACHABLE: MsgDef = MsgDef {
    id: "hls-init-unreachable",
    params: &["error", "status"],
};

/// Section d'initialisation joignable, lue en entier, sans film lisible (HLS.CHECK.06).
pub const HLS_INIT_UNREADABLE: MsgDef = MsgDef {
    id: "hls-init-unreadable",
    params: &[],
};

/// Segment `number` (séquence) servi sans aucun octet (HLS.CHECK.06).
pub const HLS_SEGMENT_EMPTY: MsgDef = MsgDef {
    id: "hls-segment-empty",
    params: &["number"],
};

/// Information : les numéros de séquence de la variante sont ceux de la variante de base `base`
/// plus `shift` (avec son signe) pour les mêmes instants (HLS.CHECK.07).
pub const HLS_MEDIA_SEQUENCE_SHIFTED: MsgDef = MsgDef {
    id: "hls-media-sequence-shifted",
    params: &["shift", "base"],
};

/// Alignement des segments : le 1er PTS du segment `number` est à `offset_ms` ms de celui de la
/// variante de base `base`, au-delà de la tolérance `tolerance_ms` en vigueur au contrôle
/// (HLS.CHECK.07).
pub const HLS_SEGMENT_MISALIGNED: MsgDef = MsgDef {
    id: "hls-segment-misaligned",
    params: &["number", "offset_ms", "base", "tolerance_ms"],
};

/// `EXT-X-INDEPENDENT-SEGMENTS` : le segment `number` ne commence pas par un point d'accès
/// aléatoire (HLS.CHECK.08).
pub const HLS_SEGMENT_NOT_RAP: MsgDef = MsgDef {
    id: "hls-segment-not-rap",
    params: &["number"],
};

/// `CODECS` déclaré (`declared`) contre la tête du 1er segment : `codec` (`avc1`, `hvc1`,
/// `mp2v`), `profile` et `level` (`profile_idc`, `level_idc` ; 0 inconnu, alors non montrés) (HLS.CHECK.09).
pub const HLS_CODECS_MISMATCH: MsgDef = MsgDef {
    id: "hls-codecs-mismatch",
    params: &["declared", "codec", "profile", "level"],
};

/// `RESOLUTION` déclarée (`declared`) contre la tête du 1er segment (`measured`), `LxH`
/// (HLS.CHECK.10).
pub const HLS_RESOLUTION_MISMATCH: MsgDef = MsgDef {
    id: "hls-resolution-mismatch",
    params: &["declared", "measured"],
};

/// Débit crête mesuré (`measured`, b/s, sur un groupe de segments contigus dont le 1er est
/// `number` ; RFC 8216 §4.1) au-delà de `BANDWIDTH`
/// (`declared`) + 10 % (HLS.CHECK.11).
pub const HLS_BANDWIDTH_EXCEEDED: MsgDef = MsgDef {
    id: "hls-bandwidth-exceeded",
    params: &["measured", "declared", "number"],
};

/// Débit moyen mesuré (`measured`, b/s) à plus de 10 % de `AVERAGE-BANDWIDTH` (`declared`)
/// (HLS.CHECK.11).
pub const HLS_AVERAGE_BANDWIDTH_OFF: MsgDef = MsgDef {
    id: "hls-average-bandwidth-off",
    params: &["measured", "declared"],
};

/// Débit du rendu audio séparé `rendition` (groupe `AUDIO` de la variante) inconnu :
/// `AVERAGE-BANDWIDTH` n'est pas contrôlé (HLS.CHECK.11).
pub const HLS_AVERAGE_BANDWIDTH_UNCHECKED: MsgDef = MsgDef {
    id: "hls-average-bandwidth-unchecked",
    params: &["rendition"],
};

/// Copie locale à laquelle manquent `count` segments de la variante ou de son rendu audio :
/// `AVERAGE-BANDWIDTH`, qui les compte tous, n'est pas contrôlé (HLS.CHECK.11).
pub const HLS_AVERAGE_BANDWIDTH_PARTIAL: MsgDef = MsgDef {
    id: "hls-average-bandwidth-partial",
    params: &["count"],
};

/// Erreur (DASH.CHECK.05) : segment `segment` (numéro du modèle ou de la liste ; référence d'un
/// `sidx` : rang, à partir de 0, parmi les segments de sa Period) injoignable au sondage (`HEAD`,
/// ou `GET` du début), ou au-delà de la fin de son fichier (`protocol`). `error`, `status` :
/// comme `ott-segment-lost`. Contexte : `variant` ou `rendition`, `uri`, `path`.
pub const DASH_SEGMENT_UNREACHABLE: MsgDef = MsgDef {
    id: "dash-segment-unreachable",
    params: &["segment", "error", "status"],
};

/// Erreur (DASH.CHECK.05) : segment d'initialisation injoignable au sondage. Paramètres et
/// contexte de `dash-segment-unreachable`, sans segment.
pub const DASH_INIT_UNREACHABLE: MsgDef = MsgDef {
    id: "dash-init-unreachable",
    params: &["error", "status"],
};

/// Erreur (DASH.CHECK.05) : segment `segment` servi sans aucun octet, confirmé par une lecture.
/// Contexte : `uri`.
pub const DASH_SEGMENT_EMPTY: MsgDef = MsgDef {
    id: "dash-segment-empty",
    params: &["segment"],
};

/// Erreur (DASH.CHECK.05) : segment d'initialisation déclaré, joignable, lu, sans `moov` lisible.
/// Contexte : `uri`.
pub const DASH_INIT_UNREADABLE: MsgDef = MsgDef {
    id: "dash-init-unreadable",
    params: &[],
};

/// Copie locale d'un MPD (`NET.DL.03`) : aucun segment de la Representation n'a été copié. `online`
/// (`yes`/`no`) : ses adresses désignent encore le serveur, ou des fichiers absents de la copie.
/// Information, une par Representation, à la place d'une erreur par segment. Contexte : `variant`
/// ou `rendition`, `path`.
pub const DASH_REP_NOT_COPIED: MsgDef = MsgDef {
    id: "dash-rep-not-copied",
    params: &["online"],
};

/// Avertissement (DASH.CHECK.09, ISO/IEC 23009-1 §5.3.5.2) : livrée à `@bandwidth` (`declared`,
/// b/s) à partir d'un début de segment, la Representation ne tient pas avec `@minBufferTime`
/// (`buffer_ms`) ; `segment` : le premier qui arrive trop tard ; `needed` : le débit qu'il
/// demande au moins (b/s).
pub const DASH_BANDWIDTH_EXCEEDED: MsgDef = MsgDef {
    id: "dash-bandwidth-exceeded",
    params: &["segment", "needed", "declared", "buffer_ms"],
};

/// Information (DASH.CHECK.09) : `@bandwidth` non vérifié. `reason` : `size` (`count` segments de
/// taille inconnue, dont `segment` le premier : le calcul reprend après chacun), `undeclared`
/// (`@bandwidth`, `@minBufferTime` ou durée absents), `overflow` (valeurs hors des entiers) ; `segment` et
/// `count` : 0 hors de `size`.
pub const DASH_BANDWIDTH_UNCHECKED: MsgDef = MsgDef {
    id: "dash-bandwidth-unchecked",
    params: &["reason", "segment", "count"],
};

/// Information (DASH.CHECK.09) : débit moyen mesuré de la Representation (`measured`, b/s, segments
/// de taille connue) ; `declared` : `@bandwidth`, 0 s'il est absent.
pub const DASH_BANDWIDTH_MEASURED: MsgDef = MsgDef {
    id: "dash-bandwidth-measured",
    params: &["measured", "declared"],
};

/// Information : index `sidx` lu mais pas gardé, la session en gardant déjà près de `limit` octets
/// ([`crate::ott::MAX_SESSION_INDEX_BYTES`]) ; il sera relu à l'ouverture de la Representation.
pub const DASH_INDEX_NOT_KEPT: MsgDef = MsgDef {
    id: "dash-index-not-kept",
    params: &["limit"],
};

/// Avertissement : plus de `max` `Event` dans le MPD ([`crate::ott::MAX_MANIFEST_EVENTS`]) ; situé
/// au 1er écarté.
pub const DASH_EVENTS_CAPPED: MsgDef = MsgDef {
    id: "dash-events-capped",
    params: &["max"],
};

/// Avertissement : borne du contrôle de fond d'un MPD atteinte ; `skipped` Representations non
/// contrôlées. `what` : `reconstruct` (segments hors de la fenêtre d'un direct pas ou pas tous
/// cherchés, au-delà de `limit` sondages pour le MPD), `reconstruct_side` (information : `limit`
/// segments cherchés d'un côté de la fenêtre, d'autres peuvent exister), `reconstruct_table`
/// (information : recherche hors de la fenêtre arrêtée ou pas faite, la table de la Representation
/// n'admettant que `limit` segments en tout ; rien ne dit qu'il en reste sur le serveur), `segments` (leurs segments, au-delà de `limit` sondages en tout, ne sont
/// pas sondés), `references` (leurs références de `sidx`, au-delà de `limit` comparaisons aux
/// Period, ne sont pas examinées), `heads` (têtes des segments de leur `sidx` non lues : au-delà de
/// `limit` sondages, index non gardé, ou serveur sans `Range`), `head_bytes` (1re image non lue
/// dans les `limit` premiers octets d'un segment au moins) ou `inits` (init de plus de `limit`
/// octets).
pub const DASH_CONTROL_CAPPED: MsgDef = MsgDef {
    id: "dash-control-capped",
    params: &["what", "skipped", "limit"],
};

/// Information (DASH.RECON.01) : segments d'un MPD dynamique trouvés avant sa fenêtre (`before`) et
/// après (`after`), lignes absentes entre deux présents comprises. Contexte : `variant`, `path`.
pub const DASH_RECONSTRUCTED: MsgDef = MsgDef {
    id: "dash-reconstructed",
    params: &["before", "after"],
};

/// Information (DASH.RECON.01) : segments reconstitués coupés à l'ouverture d'une Representation,
/// ceux du MPD laissant peu de place dans la table (`segments` au plus, et `bytes` octets d'URI) :
/// `kept` gardés, les plus proches de la fenêtre, `left_out` écartés.
pub const DASH_RECONSTRUCTED_CUT: MsgDef = MsgDef {
    id: "dash-reconstructed-cut",
    params: &["kept", "left_out", "segments", "bytes"],
};

/// Information (DASH.RECON.01) : segments hors de la fenêtre pas cherchés, la Representation
/// n'étant pas en `SegmentTemplate` ; `addressing` : `SegmentList`, `SegmentBase` ou `BaseURL`.
pub const DASH_RECONSTRUCT_NOT_TEMPLATE: MsgDef = MsgDef {
    id: "dash-reconstruct-not-template",
    params: &["addressing"],
};

/// Information (DASH.RECON.01) : idem, `$Time$` d'une timeline dont la durée des segments change.
pub const DASH_RECONSTRUCT_VARIABLE_DURATION: MsgDef = MsgDef {
    id: "dash-reconstruct-variable-duration",
    params: &[],
};

/// Information (DASH.RECON.01) : idem, le modèle ne varie pas par un seul `$Number$` ou `$Time$`
/// (ou ses valeurs sortent des entiers).
pub const DASH_RECONSTRUCT_NO_PATTERN: MsgDef = MsgDef {
    id: "dash-reconstruct-no-pattern",
    params: &[],
};

/// Segments absents du serveur (404 ou 410) au bord de la fenêtre d'un direct : `before` au début
/// (retirés depuis), `after` à la fin (fenêtre calculée : pas encore publiés), et pour chacun le
/// numéro et l'URI de son premier segment absent (0 et vide si le bord n'en a aucun). Information :
/// au-delà de ce que le direct explique, chacun est un `dash-segment-unreachable`. Contexte :
/// `variant` ou `rendition`, `path`.
pub const DASH_LIVE_EDGE_MISSING: MsgDef = MsgDef {
    id: "dash-live-edge-missing",
    params: &[
        "before",
        "before_number",
        "before_uri",
        "after",
        "after_number",
        "after_uri",
    ],
};

/// DASH.CHECK.06 (erreur si `@segmentAlignment`, ou `@subsegmentAlignment` d'un `SegmentBase`, est
/// vrai, sinon avertissement) : le segment `segment` commence à `offset_ms` ms de celui de la
/// variante de base `base` de son `AdaptationSet`, et les suivants le sont aussi, `count` en tout ; `steady` : `true`
/// si c'est du même écart, sinon il dérive, jusqu'à `worst_ms`.
/// `declared` : `true` (instants du MPD ou du `sidx`), `false` (tête des segments).
pub const DASH_SEGMENT_MISALIGNED: MsgDef = MsgDef {
    id: "dash-segment-misaligned",
    params: &[
        "segment",
        "offset_ms",
        "base",
        "declared",
        "count",
        "steady",
        "worst_ms",
    ],
};

/// Erreur (DASH.CHECK.07) : le segment `segment` ne commence pas par un point d'accès du type
/// annoncé (`declared` : `@startWithSAP` ou `@subsegmentStartsWithSAP`) ou meilleur ; `measured` :
/// le type trouvé, 0 si ce n'en est pas un. `count` : segments de la Representation dans ce cas.
pub const DASH_SEGMENT_NOT_SAP: MsgDef = MsgDef {
    id: "dash-segment-not-sap",
    params: &["segment", "declared", "measured", "count"],
};

/// Avertissement (DASH.CHECK.08) : `@codecs` (`declared`) contre l'init ou la tête du 1er segment
/// (`codec`, `profile`, `level` ; 0 : inconnus).
pub const DASH_CODECS_MISMATCH: MsgDef = MsgDef {
    id: "dash-codecs-mismatch",
    params: &["declared", "codec", "profile", "level"],
};

/// Avertissement (DASH.CHECK.08) : `@width` et `@height` (« ? » : absent) contre la taille d'image
/// de l'init ou de la tête du 1er segment.
pub const DASH_RESOLUTION_MISMATCH: MsgDef = MsgDef {
    id: "dash-resolution-mismatch",
    params: &["declared", "measured"],
};

/// Avertissement (DASH.CHECK.08) : `@frameRate` contre la durée d'image mesurée en tête du 1er
/// segment (images par seconde).
pub const DASH_FRAMERATE_MISMATCH: MsgDef = MsgDef {
    id: "dash-framerate-mismatch",
    params: &["declared", "measured"],
};

/// Avertissement (DASH.CHECK.08) : `@sar` contre celui de l'init ou de la tête du 1er segment.
pub const DASH_SAR_MISMATCH: MsgDef = MsgDef {
    id: "dash-sar-mismatch",
    params: &["declared", "measured"],
};

/// Erreur (DASH.CHECK.08) : `@mimeType` contre le conteneur (`measured` : `mp4`, `mp2t`) du 1er
/// segment.
pub const DASH_MIME_MISMATCH: MsgDef = MsgDef {
    id: "dash-mime-mismatch",
    params: &["declared", "measured"],
};

/// Erreur (DASH.ENC.01) : `cenc:default_KID` du MPD différent de celui du `tenc` de l'init.
pub const DASH_KID_MISMATCH: MsgDef = MsgDef {
    id: "dash-kid-mismatch",
    params: &["declared", "measured"],
};

/// Avertissement (DASH.ENC.01) : `ContentProtection` sans piste chiffrée dans l'init (`declared` :
/// `true`), ou piste chiffrée sans `ContentProtection` (`false`).
pub const DASH_PROTECTION_MISMATCH: MsgDef = MsgDef {
    id: "dash-protection-mismatch",
    params: &["declared"],
};

/// Plus de `max` balises d'événements (`EXT-X-DATERANGE`, `EXT-X-CUE-*`) dans la playlist de
/// la variante : les suivantes ne sont pas relevées (SEG.EVENT.02).
pub const HLS_EVENTS_CAPPED: MsgDef = MsgDef {
    id: "hls-events-capped",
    params: &["max"],
};

/// Coupure déclarée (`EXT-X-CUE-OUT`, `SCTE35-OUT`) sur le segment `number` sans section
/// SCTE-35 dans ce segment ni le précédent, alors que la variante a un PID SCTE-35
/// (SEG.EVENT.03).
pub const HLS_CUE_WITHOUT_SCTE35: MsgDef = MsgDef {
    id: "hls-cue-without-scte35",
    params: &["number"],
};

/// Section SCTE-35 dans le segment `number` sans balise d'événement du manifeste dans ce
/// segment ni le précédent (SEG.EVENT.03).
pub const HLS_SCTE35_NOT_DECLARED: MsgDef = MsgDef {
    id: "hls-scte35-not-declared",
    params: &["number"],
};

/// Piste vidéo d'un fichier MP4/MOV d'un codec que l'analyseur ne lit pas (`av01`, `vp09`…) :
/// listée, sans piste vidéo à montrer (information ; `track` : `track_ID`, `format` : type de
/// l'entrée d'échantillon).
pub(crate) const MP4_CODEC_UNSUPPORTED: MsgDef = MsgDef {
    id: "mp4-codec-unsupported",
    params: &["track", "format"],
};

/// Avertissement : piste d'un fMP4 coupée là où les échantillons d'un fragment dépassent la fin
/// du fichier (fichier coupé) ; les images ou unités d'avant restent. `track` : `track_ID`,
/// `sample` : 1er échantillon absent (à partir de 1), `announced` : échantillons annoncés. Un
/// échantillon des tables du `moov` hors du fichier est constaté par `ma_bmff::check_movie`
/// (`mp4-sample-out-of-file`, erreur), pas par ce message.
pub(crate) const MP4_SAMPLES_BEYOND_FILE: MsgDef = MsgDef {
    id: "mp4-samples-beyond-file",
    params: &["track", "sample", "announced"],
};

/// Avertissement : dans une variante (HLS fMP4, DASH), les derniers échantillons d'un segment
/// dépassent sa fin (segment coupé à l'origine) ; ils sont écartés, la piste continue au segment
/// suivant. Un par piste et par segment. `track`, `count` : échantillons écartés ; contexte
/// `segment`.
pub(crate) const MP4_SAMPLES_BEYOND_SEGMENT: MsgDef = MsgDef {
    id: "mp4-samples-beyond-segment",
    params: &["track", "count"],
};

/// Avertissement : tête d'un échantillon vidéo coupée à `limit` unités avant sa 1re tranche
/// (son type d'image et son point d'accès restent inconnus). `track`, `sample` (1er échantillon
/// concerné, à partir de 1).
pub(crate) const MP4_HEAD_UNITS_LIMIT: MsgDef = MsgDef {
    id: "mp4-head-units-limit",
    params: &["track", "sample", "limit"],
};

/// Avertissement : jeux de paramètres de la piste au-delà de la limite de l'analyseur
/// (`limit` : lignes gardées) ; les suivants ne sont pas gardés.
pub(crate) const MP4_PARAM_SETS_LIMIT: MsgDef = MsgDef {
    id: "mp4-param-sets-limit",
    params: &["track", "limit"],
};

/// Avertissement : réordonnancement des images au-delà de la fenêtre de l'analyseur (`window`
/// échantillons) : à partir de l'image signalée, l'ordre de présentation n'est plus celui des
/// instants.
pub(crate) const MP4_PRESENTATION_ORDER: MsgDef = MsgDef {
    id: "mp4-presentation-order",
    params: &["track", "window"],
};

/// Avertissement : échantillon d'index d'entrée (`entry`) absent de la piste ou d'un autre codec ;
/// ses AU ne sont ni analysées ni décodées. `sample` : 1er concerné (à partir de 1).
pub(crate) const MP4_SAMPLE_ENTRY_INVALID: MsgDef = MsgDef {
    id: "mp4-sample-entry-invalid",
    params: &["track", "sample", "entry"],
};

/// Avertissement (MP4.ENC.01) : piste chiffrée (entrée `encv`, `enca`… à `sinf`), une fois par
/// piste. `scheme` : `scheme_type` de `schm` (`cenc`, `cbcs`…) ; `kid` : `default_KID` de `tenc`
/// en hexadécimal (32 chiffres, vide sans `tenc`) ; `systems` : systèmes DRM reconnus des `pssh`
/// du `moov`, chacun une fois, dans l'ordre, joints par « , » (noms normatifs, vide s'il n'y en
/// a pas) ; `unknown_systems` : nombre de `SystemID` inconnus distincts. `kid_known` (0 ou 1) et
/// `known_systems` (nombre de noms de `systems`) choisissent le texte quand `kid` ou `systems`
/// est vide (Ruling 30). `part` : `all`, piste chiffrée dès le premier init (ou dont un même `moov`
/// mêle entrées en clair et chiffrées), ni décodée ni lue en syntaxe du tout, une vidéo indexée
/// d'après ses tables seules ; `part`, vidéo en clair qu'un nouvel init chiffre, dont seule cette
/// partie n'est ni lue ni indexée.
pub(crate) const MP4_ENCRYPTED: MsgDef = MsgDef {
    id: "mp4-encrypted",
    params: &[
        "track",
        "scheme",
        "kid",
        "kid_known",
        "systems",
        "known_systems",
        "unknown_systems",
        "part",
    ],
};

/// Avertissement : 2e piste de même `track_ID` (`track`) dans le film, quelle qu'elle soit :
/// écartée (ni indexée ni lue), la 1re seule est gardée.
pub(crate) const MP4_TRACK_ID_DUPLICATE: MsgDef = MsgDef {
    id: "mp4-track-id-duplicate",
    params: &["track"],
};

/// Information : fichier MP4/MOV sans piste vidéo lue (audio seul, `.m4a`) : il s'ouvre sans
/// image, ses `tracks` autres pistes listées avec leurs unités.
pub(crate) const MP4_NO_VIDEO: MsgDef = MsgDef {
    id: "mp4-no-video",
    params: &["tracks"],
};

/// Avertissement : piste non vidéo d'un MP4/MOV dont l'échantillon `sample` (à partir de 1)
/// recule dans le temps au-delà de la fenêtre de l'analyseur (`window` échantillons) : des
/// alignements déjà rendus complets pendant l'indexation ne le comptaient pas.
pub(crate) const MP4_TRACK_ORDER: MsgDef = MsgDef {
    id: "mp4-track-order",
    params: &["track", "sample", "window"],
};

/// Avertissement : liste des fragments d'un MP4 fragmenté arrêtée à `limit` lignes (borne
/// mémoire) ; l'indexation des fragments suivants continue.
pub(crate) const MP4_TOO_MANY_FRAGMENTS: MsgDef = MsgDef {
    id: "mp4-too-many-fragments",
    params: &["limit"],
};

/// Avertissement : film à `tracks` pistes vidéo lisibles ; `limit` sont indexées image par image
/// (en clair d'abord, puis chiffrées, chacune dans l'ordre du `moov`), les autres sont listées
/// sans index d'images.
pub(crate) const MP4_VIDEO_TRACKS_LIMIT: MsgDef = MsgDef {
    id: "mp4-video-tracks-limit",
    params: &["tracks", "limit"],
};

/// Au nouvel init d'une variante fMP4 (ou à un `moov` en cours de fichier) : une vidéo y change
/// de codec (`reason` = `codec`, information : ses images suivantes sont indexées dans le nouveau).
/// Avertissement : la piste `track` n'y est plus (`absent` : ses échantillons suivants ne sont pas
/// indexés), une vidéo y passe à un codec que l'analyseur ne lit pas (`unsupported` : idem),
/// une vidéo en clair y est chiffrée (`encrypted` : les images de la partie chiffrée ne sont pas
/// indexées, celles en clair restent lisibles),
/// une autre piste y change de codec (`config` : nouvelle nature appliquée), une piste que le
/// film n'a pas y apparaît (`new` : non indexée), ou les entrées d'échantillon d'une vidéo
/// dépassent `limit` (`entries` : celles des entrées nouvelles sont refusées). Contexte `segment` : segment qui suit l'init (variante).
pub(crate) const MP4_INIT_CHANGE_TRACK: MsgDef = MsgDef {
    id: "mp4-init-change-track",
    params: &["track", "reason", "limit"],
};

/// Avertissement : `moof` de premier niveau (`fragments` : leur nombre) dans un film sans
/// `mvex` (non conforme) ; seules les tables du `moov` sont indexées, les fragments sont ignorés.
pub(crate) const MP4_FRAGMENTS_WITHOUT_MVEX: MsgDef = MsgDef {
    id: "mp4-fragments-without-mvex",
    params: &["fragments"],
};

/// Avertissement : plus de `max` événements MP4 (`emsg`, `emib`) dans le fichier ; les suivants
/// ne sont pas relevés.
pub(crate) const MP4_EVENTS_CAPPED: MsgDef = MsgDef {
    id: "mp4-events-capped",
    params: &["max"],
};

/// Avertissement : plus de `limit` événements MP4 attendent d'être situés par rapport aux images
/// (instant au-delà des images déjà lues) ; les plus anciens sont dits « non placés » sans
/// attendre la fin de l'indexation, à tort s'ils tombent sur une image lue ensuite.
pub(crate) const MP4_EVENTS_UNSETTLED: MsgDef = MsgDef {
    id: "mp4-events-unsettled",
    params: &["limit"],
};

/// Avertissement : plus de `limit` octets d'échantillons de pistes d'événements lus dans le
/// fichier ; les échantillons suivants ne sont pas lus, leurs événements pas relevés.
pub(crate) const MP4_EVENT_BYTES_CAPPED: MsgDef = MsgDef {
    id: "mp4-event-bytes-capped",
    params: &["limit"],
};

/// Avertissement : échantillon `sample` (à partir de 1) de la piste d'événements `track`
/// illisible (boîte autre que `emib`/`emeb`, coupée ou chaîne sans terminateur) ; ses
/// événements ne sont pas relevés. Une fois par piste.
pub(crate) const MP4_EVENT_SAMPLE_INVALID: MsgDef = MsgDef {
    id: "mp4-event-sample-invalid",
    params: &["track", "sample"],
};

/// Avertissement : échantillon `sample` (à partir de 1) de la piste d'événements `track` de
/// `size` octets, au-delà de la limite de lecture (`limit` octets) ; ses événements ne sont pas
/// relevés. Une fois par piste.
pub(crate) const MP4_EVENT_SAMPLE_TOO_LARGE: MsgDef = MsgDef {
    id: "mp4-event-sample-too-large",
    params: &["track", "sample", "size", "limit"],
};

/// Information : fragment fMP4 ouvert seul, sans son segment d'initialisation (MP4.FRAG.01) ;
/// boîtes, fragments et événements lus, aucune image ; `tracks` : `track_ID` de ses `tfhd`
/// (nombres séparés par « , »).
pub(crate) const MP4_FRAGMENT_NO_INIT: MsgDef = MsgDef {
    id: "mp4-fragment-no-init",
    params: &["tracks"],
};

/// Segment d'initialisation désigné refusé (`OpenError::InitIncompatible`) : `reason` vaut
/// `not-init`, `unknown-track`, `codec`, `codec-mismatch`, `unreadable` ou `fragment-too-large`
/// (`InitMismatch::reason`) ; `track` : piste du fragment en cause (`unknown-track`, `codec`,
/// `codec-mismatch`) ; `size` et `limit` : octets du fragment et limite (`fragment-too-large`).
pub const MP4_INIT_INCOMPATIBLE: MsgDef = MsgDef {
    id: "mp4-init-incompatible",
    params: &["reason", "track", "size", "limit"],
};

// Déclaré contre mesuré (M8c, `super::bmff::declared` ; famille `Mp4`, sous-famille `Declared`).
// Paramètres communs : `track`, `field` (nom normatif du champ ou de la boîte qui déclare),
// `declared`, `measured` ; contexte `box` : chemin de la boîte qui déclare. Un message par
// (période, piste, message, `field`), avec le compte et la 1re occurrence.

/// Erreur : échantillon déclaré synchrone (`declared` = `sync`) qui n'est pas un point d'accès
/// dans le flux (`measured` : type d'image `I`, `P`, `B` ; `nal_type` : type de NAL de sa 1re
/// tranche) ; `sample` : 1er (à partir de 1), `count` : tous.
pub(crate) const MP4_DECL_SYNC_NOT_RAP: MsgDef = MsgDef {
    id: "mp4-decl-sync-not-rap",
    params: &[
        "track", "field", "declared", "measured", "sample", "count", "nal_type",
    ],
};
/// Avertissement : point d'accès du flux (`measured` : `IDR`, `CRA`, `BLA` ou `I`) non déclaré
/// synchrone ; `sample` : 1er, `count` : tous.
pub(crate) const MP4_DECL_RAP_NOT_SYNC: MsgDef = MsgDef {
    id: "mp4-decl-rap-not-sync",
    params: &["track", "field", "declared", "measured", "sample", "count"],
};
/// Avertissement : champ de la configuration (`avcC`, `hvcC` : `profile`, `compatibility`,
/// `level`, `tier`, `profile_space`) différent du jeu de paramètres du flux.
pub(crate) const MP4_DECL_CONFIG_FIELD: MsgDef = MsgDef {
    id: "mp4-decl-config-field",
    params: &["track", "field", "declared", "measured"],
};
/// Erreur : jeu de paramètres `kind` (`SPS`, `PPS`, `VPS`) d'identifiant `id` de l'entrée
/// différent de celui du flux (`field` : champ en cause, ou `bytes`) ; `count` : occurrences.
pub(crate) const MP4_DECL_PARAM_SET: MsgDef = MsgDef {
    id: "mp4-decl-param-set",
    params: &[
        "track", "field", "declared", "measured", "kind", "id", "count",
    ],
};
/// Avertissement : dimensions déclarées (`width`, `height` de l'entrée ; `display_width`,
/// `display_height` du `tkhd`) différentes de celles du flux.
pub(crate) const MP4_DECL_DIMS: MsgDef = MsgDef {
    id: "mp4-decl-dims",
    params: &["track", "field", "declared", "measured"],
};
/// Avertissement : rapport d'aspect des pixels de `pasp` (« h:v ») différent de celui du flux.
pub(crate) const MP4_DECL_PASP: MsgDef = MsgDef {
    id: "mp4-decl-pasp",
    params: &["track", "field", "declared", "measured"],
};
/// Avertissement : couleurs de `colr` (`colour_primaries`, `transfer_characteristics`,
/// `matrix_coefficients`, `full_range`) différentes de celles du flux.
pub(crate) const MP4_DECL_COLR: MsgDef = MsgDef {
    id: "mp4-decl-colr",
    params: &["track", "field", "declared", "measured"],
};
/// Avertissement : durée déclarée (`field` : `mvhd`, `mdhd`, `tkhd`, `mehd` ; `declared`,
/// `measured` en ms) différente de celle des échantillons au-delà d'une image ou d'une trame ;
/// `declared_ticks`, `measured_ticks` en `timescale`.
pub(crate) const MP4_DECL_DURATION: MsgDef = MsgDef {
    id: "mp4-decl-duration",
    params: &[
        "track",
        "field",
        "declared",
        "measured",
        "declared_ticks",
        "measured_ticks",
        "timescale",
    ],
};
/// Avertissement : `media_time` (`field`, `declared`, timescale de la piste) de l'entrée `entry`
/// d'une liste d'édition vidéo qui n'est l'instant de composition d'aucun échantillon ;
/// `measured` : instant de composition de l'échantillon le plus proche.
pub(crate) const MP4_DECL_ELST_NOT_ON_SAMPLE: MsgDef = MsgDef {
    id: "mp4-decl-elst-not-on-sample",
    params: &["track", "field", "declared", "measured", "entry"],
};
/// Avertissement : débit déclaré (`field` : `avgBitrate`, `maxBitrate` ; `source` : `btrt`,
/// `esds` ; en bit/s) qui s'écarte du débit mesuré de plus de `tolerance_pct` %.
pub(crate) const MP4_DECL_BITRATE: MsgDef = MsgDef {
    id: "mp4-decl-bitrate",
    params: &[
        "track",
        "field",
        "declared",
        "measured",
        "source",
        "tolerance_pct",
    ],
};
/// Avertissement : fréquence d'images que déclare le flux (`declared` : VUI H.264/HEVC, ou en-tête
/// de séquence MPEG-2, « num/den » réduit ; `field` : `frame_rate`) différente de celle que
/// mesurent les durées d'échantillons du MP4 (`measured` : timescale ÷ durée, réduit ; vidéo aux
/// durées constantes sauf la dernière). Position : configuration (`avcC`, `hvcC`), sinon entrée.
pub(crate) const MP4_DECL_FRAME_RATE: MsgDef = MsgDef {
    id: "mp4-decl-frame-rate",
    params: &["track", "field", "declared", "measured"],
};
/// Avertissement : limite du contrôleur déclaré/mesuré atteinte pour la piste `track`, une fois
/// par piste et par sorte (`kind`) : `flags`, `limit` plages de drapeaux en attente (toutes
/// pistes), les drapeaux de ses fragments suivants ne sont plus contrôlés ; `findings`, `limit`
/// constats de valeurs ou de jeux en attente gardés (toutes pistes), ses nouveaux constats ne
/// sont plus rendus ; `edits`, `limit` entrées de sa liste d'édition vidéo comparées, les
/// suivantes ne le sont plus ; `durations`, `limit` durées d'échantillon distinctes (fMP4), sa
/// durée d'image n'est plus connue et ses durées ne sont plus jugées.
pub(crate) const MP4_DECL_LIMIT: MsgDef = MsgDef {
    id: "mp4-decl-limit",
    params: &["track", "limit", "kind"],
};

/// Contrôle vidéo : entrées illisibles (jamais lues), ou trop grandes (conformité non jugée) ; `first` : rang de décodage de la 1re.
pub(crate) const PASS_AU_SKIPPED: MsgDef = MsgDef {
    id: "vid-pass-au-skipped",
    params: &["count", "first"],
};
/// Contrôle vidéo : images d'avant le premier point d'accès qui citent des jeux de paramètres absents, non
/// jugées ; `access` : `later` (bord normal), `before_pmt` (vidéo commencée avant la PMT), `lost` (paquets perdus avant elles),
/// ou `none` si le fichier n'a aucun point d'accès.
pub(crate) const PASS_BEFORE_ACCESS: MsgDef = MsgDef {
    id: "vid-pass-before-access",
    params: &["count", "first", "access"],
};
/// Conformité : entrées de trop d'unités, dont la fin n'est pas examinée ; `limit` : unités
/// examinées par entrée.
pub(crate) const PASS_AU_CUT: MsgDef = MsgDef {
    id: "vid-pass-au-cut",
    params: &["count", "first", "limit"],
};
/// Conformité : trop de séquences ; les images à partir de `first` ne sont pas jugées.
pub(crate) const PASS_SEQUENCES_CUT: MsgDef = MsgDef {
    id: "vid-pass-sequences-cut",
    params: &["limit", "first"],
};

/// Contrôle vidéo : piste chiffrée, dont aucune image n'est lue.
pub(crate) const PASS_ENCRYPTED: MsgDef = MsgDef {
    id: "vid-pass-encrypted",
    params: &["track"],
};
/// Contrôle vidéo : images dont le segment n'est plus joignable (absent du cache, et le serveur ne le
/// donne plus) ; `number`, `error`, `status` : 1er segment perdu, sa cause, comme `ott-segment-lost` ;
/// `advice` : ce qui peut le rendre lisible (`server`, `complete`, `remake`, ou `none`).
pub(crate) const PASS_SEGMENTS_UNREACHABLE: MsgDef = MsgDef {
    id: "vid-pass-segments-unreachable",
    params: &[
        "count", "first", "segments", "number", "error", "status", "advice",
    ],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    OPEN_EMPTY,
    OPEN_ACCESS_DENIED,
    OPEN_NOT_FOUND,
    OPEN_UNRECOGNIZED,
    OPEN_NOT_COPIED,
    OPEN_COPY_TABLE,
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
    OTT_LOCAL_COPY,
    OTT_LOCAL_COPY_LIVE,
    OTT_LOCAL_COPY_PARTIAL,
    HLS_RECONSTRUCTED,
    HLS_RECONSTRUCT_NO_PATTERN,
    HLS_RECONSTRUCT_BYTERANGE,
    HLS_RECONSTRUCT_KEY_UNKNOWN,
    HLS_DURATION_MISMATCH,
    HLS_SEGMENT_COUNT_MISMATCH,
    HLS_PLAYLIST_UNREACHABLE,
    HLS_PLAYLIST_NOT_COPIED,
    HLS_SEGMENT_UNREACHABLE,
    HLS_INIT_UNREACHABLE,
    HLS_INIT_UNREADABLE,
    HLS_SEGMENT_EMPTY,
    HLS_MEDIA_SEQUENCE_SHIFTED,
    HLS_SEGMENT_MISALIGNED,
    HLS_SEGMENT_NOT_RAP,
    HLS_CODECS_MISMATCH,
    HLS_RESOLUTION_MISMATCH,
    HLS_BANDWIDTH_EXCEEDED,
    HLS_AVERAGE_BANDWIDTH_OFF,
    HLS_AVERAGE_BANDWIDTH_UNCHECKED,
    HLS_AVERAGE_BANDWIDTH_PARTIAL,
    HLS_EVENTS_CAPPED,
    HLS_CUE_WITHOUT_SCTE35,
    HLS_SCTE35_NOT_DECLARED,
    DASH_SEGMENT_UNREACHABLE,
    DASH_INIT_UNREACHABLE,
    DASH_SEGMENT_EMPTY,
    DASH_INIT_UNREADABLE,
    DASH_REP_NOT_COPIED,
    DASH_BANDWIDTH_EXCEEDED,
    DASH_BANDWIDTH_UNCHECKED,
    DASH_BANDWIDTH_MEASURED,
    DASH_INDEX_NOT_KEPT,
    DASH_EVENTS_CAPPED,
    DASH_CONTROL_CAPPED,
    DASH_RECONSTRUCTED,
    DASH_RECONSTRUCTED_CUT,
    DASH_RECONSTRUCT_NOT_TEMPLATE,
    DASH_RECONSTRUCT_VARIABLE_DURATION,
    DASH_RECONSTRUCT_NO_PATTERN,
    DASH_LIVE_EDGE_MISSING,
    DASH_SEGMENT_MISALIGNED,
    DASH_SEGMENT_NOT_SAP,
    DASH_CODECS_MISMATCH,
    DASH_RESOLUTION_MISMATCH,
    DASH_FRAMERATE_MISMATCH,
    DASH_SAR_MISMATCH,
    DASH_MIME_MISMATCH,
    DASH_KID_MISMATCH,
    DASH_PROTECTION_MISMATCH,
    MP4_CODEC_UNSUPPORTED,
    MP4_SAMPLES_BEYOND_FILE,
    MP4_SAMPLES_BEYOND_SEGMENT,
    MP4_HEAD_UNITS_LIMIT,
    MP4_PARAM_SETS_LIMIT,
    MP4_PRESENTATION_ORDER,
    MP4_SAMPLE_ENTRY_INVALID,
    MP4_ENCRYPTED,
    MP4_TRACK_ID_DUPLICATE,
    MP4_NO_VIDEO,
    MP4_TRACK_ORDER,
    MP4_TOO_MANY_FRAGMENTS,
    MP4_FRAGMENTS_WITHOUT_MVEX,
    MP4_VIDEO_TRACKS_LIMIT,
    MP4_INIT_CHANGE_TRACK,
    MP4_EVENTS_CAPPED,
    MP4_EVENTS_UNSETTLED,
    MP4_EVENT_BYTES_CAPPED,
    MP4_EVENT_SAMPLE_INVALID,
    MP4_EVENT_SAMPLE_TOO_LARGE,
    MP4_FRAGMENT_NO_INIT,
    MP4_INIT_INCOMPATIBLE,
    MP4_DECL_SYNC_NOT_RAP,
    MP4_DECL_RAP_NOT_SYNC,
    MP4_DECL_CONFIG_FIELD,
    MP4_DECL_PARAM_SET,
    MP4_DECL_DIMS,
    MP4_DECL_PASP,
    MP4_DECL_COLR,
    MP4_DECL_DURATION,
    MP4_DECL_ELST_NOT_ON_SAMPLE,
    MP4_DECL_BITRATE,
    MP4_DECL_FRAME_RATE,
    MP4_DECL_LIMIT,
    PASS_AU_SKIPPED,
    PASS_BEFORE_ACCESS,
    PASS_AU_CUT,
    PASS_SEQUENCES_CUT,
    PASS_ENCRYPTED,
    PASS_SEGMENTS_UNREACHABLE,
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
