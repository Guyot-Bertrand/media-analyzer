// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.
//
// Nombres : tout `number` est un double IEEE 754 (JSON lu par JavaScript). Un entier Rust de
// 64 bits (`seq`, `row`, compteurs d'octets et de paquets, horodatages) y est exact au-dessous
// de 2^53 (`Number.MAX_SAFE_INTEGER`), arrondi au-delà ; les autres entiers (32 bits au plus)
// sont toujours exacts.
//
// Suffixes : `…View` : projection, pour l'interface, d'un type interne du moteur (champs
// choisis, noms du contrat) ; `…Name` : énumération en chaînes (`snake_case`) des valeurs d'une
// énumération interne. Les autres types sont propres au contrat.
//
// Évolution : voir contract/README.md (ajouts seulement ; champ de requête ajouté facultatif).

export const API_VERSION = 1;

/**
 * Version du schéma des réglages (`Settings.version`).
 */
export const SETTINGS_VERSION = 1;

/**
 * `limit` maximal de `report_page` et `report_of_frame`.
 */
export const MAX_PAGE = 500;

/**
 * `count` maximal de `computed_segments`.
 */
export const MAX_COMPUTED_PAGE = 100;

/**
 * Groupes rendus au plus par `report_groups` (`truncated` au-delà).
 */
export const MAX_GROUPS = 1000;

/**
 * Messages lus par page par `export_report` (mémoire de l'export bornée, annulation consultée à chaque page).
 */
export const EXPORT_PAGE = 4096;

/**
 * Premiers paquets du fichier décrits par `export_diagnostic`.
 */
export const DIAG_FIRST_PACKETS = 500;

/**
 * Paquets décrits par `export_diagnostic` avant l'image choisie, et autant après.
 */
export const DIAG_AROUND_PACKETS = 200;

/**
 * Taille maximale du fichier de `export_diagnostic`.
 */
export const DIAG_MAX_BYTES = 4194304;

/**
 * `count` maximal de `frames_window`.
 */
export const MAX_WINDOW = 512;

/**
 * Longueur maximale de `pres_idx` dans `request_thumbnails`.
 */
export const MAX_THUMBNAILS = 512;

/**
 * Unités détaillées au plus par image dans `syntax_frame` et `frame_data` (les premières).
 */
export const MAX_DETAILED_UNITS = 8192;

/**
 * `points` maximal de `tr_histogram`.
 */
export const HIST_BUCKETS = 1024;

/**
 * `points` maximal de `pcr_info`.
 */
export const MAX_PCR_POINTS = 4096;

/**
 * `points` maximal de `bitrate_series`.
 */
export const MAX_SERIES_POINTS = 4096;

/**
 * Messages gardés au plus par le journal du cycle de vie (`lifecycle`, les derniers).
 */
export const LIFECYCLE_CAP = 256;

/**
 * Budget d'une réponse bornée (ms) : au-delà, `Reply` différée ; plafond du `timeout_ms` de
 * `wait_frame`.
 */
export const QUERY_BUDGET_MS = 80;

/**
 * Valeur minimale de `video.jump_gops` (ramenée à la borne).
 */
export const JUMP_GOPS_MIN = 1;

/**
 * Valeur maximale de `video.jump_gops` (ramenée à la borne).
 */
export const JUMP_GOPS_MAX = 4;

/**
 * Valeur minimale de `tr101290.mean_rate_window_s` (ramenée à la borne).
 */
export const MEAN_RATE_WINDOW_S_MIN = 1;

/**
 * Valeur maximale de `tr101290.mean_rate_window_s` (ramenée à la borne).
 */
export const MEAN_RATE_WINDOW_S_MAX = 600;

/**
 * Valeur minimale de `network.connect_timeout_ms` (ramenée à la borne).
 */
export const CONNECT_TIMEOUT_MS_MIN = 100;

/**
 * Valeur maximale de `network.connect_timeout_ms` (ramenée à la borne).
 */
export const CONNECT_TIMEOUT_MS_MAX = 60000;

/**
 * Valeur de `network.connect_timeout_ms` quand la section `network` est absente.
 */
export const CONNECT_TIMEOUT_MS_DEFAULT = 3000;

/**
 * Valeur minimale de `network.read_timeout_ms` (ramenée à la borne).
 */
export const READ_TIMEOUT_MS_MIN = 500;

/**
 * Valeur maximale de `network.read_timeout_ms` (ramenée à la borne).
 */
export const READ_TIMEOUT_MS_MAX = 120000;

/**
 * Valeur de `network.read_timeout_ms` quand la section `network` est absente.
 */
export const READ_TIMEOUT_MS_DEFAULT = 10000;

/**
 * Valeur maximale de `network.retries` (ramenée à la borne ; minimum 0).
 */
export const RETRIES_MAX = 5;

/**
 * Valeur de `network.retries` quand la section `network` est absente.
 */
export const RETRIES_DEFAULT = 2;

/**
 * Valeur minimale de `workspace.max_size_mib` (ramenée à la borne).
 */
export const MAX_SIZE_MIB_MIN = 1024;

/**
 * Valeur maximale de `workspace.max_size_mib` (ramenée à la borne).
 */
export const MAX_SIZE_MIB_MAX = 1048576;

/**
 * Valeur de `workspace.max_size_mib` quand la section `workspace` est absente.
 */
export const MAX_SIZE_MIB_DEFAULT = 20480;

/**
 * Valeur maximale de `ott.align_tolerance_ms` (ramenée à la borne ; 0 : automatique).
 */
export const ALIGN_TOLERANCE_MS_MAX = 1000;

/**
 * Valeur minimale de `mp4.bitrate_tolerance_pct` (ramenée à la borne).
 */
export const BITRATE_TOLERANCE_PCT_MIN = 1;

/**
 * Valeur maximale de `mp4.bitrate_tolerance_pct` (ramenée à la borne).
 */
export const BITRATE_TOLERANCE_PCT_MAX = 100;

/**
 * Valeur de `mp4.bitrate_tolerance_pct` quand la section `mp4` est absente.
 */
export const BITRATE_TOLERANCE_PCT_DEFAULT = 10;

/**
 * Valeur maximale de `timing.drift_threshold_ms` (ramenée à la borne ; 0 : règles de seuil coupées).
 */
export const DRIFT_THRESHOLD_MS_MAX = 1000;

/**
 * Valeur de `timing.drift_threshold_ms` quand la section `timing` est absente.
 */
export const DRIFT_THRESHOLD_MS_DEFAULT = 40;

/**
 * `points` maximal de `timing_series`.
 */
export const MAX_CURVE_POINTS = 4096;

/**
 * Défauts listés au plus par `timing_view` ; `episodes_total` et `groups` les comptent tous.
 */
export const MAX_LISTED_EPISODES = 2000;

/**
 * Boîtes rendues au plus par `boxes` (`truncated` au-delà).
 */
export const MAX_BOX_PAGE = 2000;

/**
 * `count` maximal de `box_detail` (entrées d'une table).
 */
export const MAX_BOX_ENTRIES = 1000;

/**
 * `len` maximal de `box_bytes` (octets d'une page).
 */
export const MAX_BOX_BYTES_PAGE = 4096;

/**
 * Durée d'une tranche d'`interleave`, en secondes.
 */
export const INTERLEAVE_SLICE_S = 30;

/**
 * Tranches rendues au plus par `interleave` (`truncated` au-delà).
 */
export const MAX_INTERLEAVE_SLICES = 2000;

/**
 * Blocs rendus au plus par `fragment_timeline` (agrégats au-delà).
 */
export const MAX_TIMELINE_BLOCKS = 2000;

/**
 * Fragments d'un groupe `count` de `box_groups`, et seuil de groupement.
 */
export const BOX_GROUP_COUNT = 1000;

/**
 * Occurrences comptées au plus par `box_search` (`capped` au-delà).
 */
export const MAX_SEARCH_HITS = 10000;

/**
 * Chemins rendus par page de `box_search`.
 */
export const SEARCH_PAGE = 200;

/**
 * Session du moteur : compteur du processus à partir de 1, jamais réutilisé.
 */
export type SessionId = number;

/**
 * Tâche de l'ordonnanceur ; ordonnée par ordre de soumission.
 */
export type JobId = number;

/**
 * Valeur d'un paramètre de message.
 *
 * Étiquette et contenu séparés (`{"type":"int","value":3}`) : serde refuse une variante tuple
 * d'entier ou de chaîne sous une étiquette interne. `Int` et `UInt` portent 64 bits côté Rust
 * mais sont des `number` en TypeScript (règle du module) : exacts sous 2^53, ce que respectent
 * les valeurs du moteur (offsets, compteurs, numéros) ; une valeur lue d'un flux hostile au-delà
 * (champ de syntaxe de 64 bits, rendu `UInt`) y perd sa précision, comme `NodeValue::U`.
 */
export type ParamValue = { "type": "int", "value": number } | { "type": "uint", "value": number } | { "type": "pid", "value": number } | { "type": "text", "value": string };

/**
 * Message à traduire par l'appelant : identifiant Fluent et paramètres nommés.
 */
export type MsgRef = { id: string, params: Array<[string, ParamValue]>, };

/**
 * Gravité d'un message.
 */
export type Severity = "error" | "warning" | "info";

/**
 * Genre d'erreur d'entrée/sortie.
 */
export type IoKind = "truncated" | "modified" | "discarded" | "not_found" | "access_denied" | "other" | "is_directory" | "opened_media";

/**
 * Raison pour laquelle une donnée n'est pas encore disponible.
 */
export type NotReadyReason = "opening" | "not_published" | "not_committed" | "index_incomplete" | "job_running" | "au_not_loaded";

/**
 * Raison d'un `ApiError::Unsupported` : ce que le fichier n'a pas pour l'opération demandée.
 */
export type UnsupportedReason = "empty_file" | "unrecognized" | "no_video" | "no_transport" | "not_reference_video" | "no_reference_frame" | "codec" | "no_syntax" | "path_not_utf8" | "not_ott" | "encrypted" | "not_mp4" | "not_fragment" | "not_copied";

/**
 * Raison d'un `ApiError::NotDecodable`.
 */
export type NotDecodableReason = "before_first_rap" | "leading_of_first_rap" | "broken_link" | "out_of_range" | "start_lost" | "missing_reference" | "absent_segment";

/**
 * Paramètre refusé d'un `ApiError::InvalidRequest` (ensemble fermé : union de chaînes en
 * TypeScript).
 */
export type RequestField = "count" | "kinds" | "limit" | "pres_idx" | "region" | "ticket" | "tr101290" | "out_width" | "out_height" | "path" | "url" | "variant" | "rendition" | "segment" | "buckets" | "playlist" | "len" | "download" | "dash" | "sequence" | "audio" | "curves" | "points" | "to" | "date" | "folder";

/**
 * Numéro d'une image dans sa piste, dans l'ordre de présentation ou de décodage.
 */
export type FrameIndex = { "order": "pres", pres_idx: number, } | { "order": "decode", decode_idx: number, };

/**
 * Erreur d'une méthode du moteur.
 */
export type ApiError = { "type": "no_session" } | { "type": "session_closed", session: SessionId, } | { "type": "not_ready", reason: NotReadyReason, } | { "type": "unknown_video", video: number, } | { "type": "unknown_frame", video: number, frame: FrameIndex, } | { "type": "unknown_job", job: JobId, } | { "type": "invalid_request", field: RequestField, } | { "type": "cancelled" } | { "type": "io", kind: IoKind,
/**
 * Ajout v1 (M8a) : échec réseau (ouverture ou lecture d'une ressource HTTP(S), d'une
 * playlist ou d'un segment) ; `kind` vaut alors `other`. Absent pour une erreur locale.
 */
net?: NetFailure, } | { "type": "not_decodable", reason: NotDecodableReason,
/**
 * `MissingReference` : `pres_idx` de l'image perdue ou abîmée.
 */
missing?: number, } | { "type": "decode", message: MsgRef, } | { "type": "unsupported", reason: UnsupportedReason, } | { "type": "workspace", message: MsgRef, } | { "type": "settings_changed" } | { "type": "internal", message: MsgRef, } | { "type": "init_incompatible", message: MsgRef, } | { "type": "download", message: MsgRef, } | { "type": "manifest", message: MsgRef, };

/**
 * Réponse d'une requête bornée ou différée ; cite toujours la session qui l'a produite.
 */
export type Reply<T> = { "type": "ready", session: SessionId, value: T, } | { "type": "deferred", session: SessionId, job: JobId, };

/**
 * Réponse d'une méthode qui rend sa donnée directement (sans différé) ; cite la session.
 */
export type Answer<T> = { session: SessionId, value: T, };

/**
 * État de la session.
 */
export type SessionState = "idle" | "opening" | "needs_format" | "ready" | "failed" | "closed";

/**
 * Priorité d'une tâche.
 */
export type Priority = "interactive" | "near" | "background";

/**
 * Genre de tâche.
 */
export type JobKind = "index" | "transport" | "syntax_check" | "export" | "search_rebuild" | "query" | "timing" | "buffers";

/**
 * État d'une tâche.
 */
export type JobState = "pending" | "running" | "done" | "cancelled" | "failed";

/**
 * Étape d'une tâche en cours.
 */
export type JobStep = "waiting_for_index" | "waiting_for_slot" | "reading" | "writing" | "finishing";

/**
 * Genre d'analyse enregistrée.
 */
export type AnalysisKind = "tr101290" | "bitrate" | "syntax" | "manifest" | "timing" | "buffers";

/**
 * Analyse enregistrée produite par une tâche.
 */
export type RunRef = { kind: AnalysisKind, run: number, };

/**
 * Description d'une tâche.
 */
export type JobInfo = { job: JobId, session: SessionId, kind: JobKind, priority: Priority, state: JobState,
/**
 * De 0 à 1 ; `None` si le genre de tâche n'a pas de mesure d'avancement (requête,
 * reconstruction de la recherche) ; présent dès la soumission sinon (0 en attente, 1 à la
 * fin réussie ; une tâche annulée ou en échec garde sa dernière valeur).
 */
progress: number | null, step: JobStep | null, runs: Array<RunRef>, error: ApiError | null, };

/**
 * Tâches de la session (`Engine::jobs`).
 */
export type Jobs = { jobs: Array<JobInfo>, };

/**
 * Résultat d'une tâche finie, pris par `Engine::job_result`. Chaque requête différable y ajoute
 * sa variante (portant `value`), nommée comme sa méthode (`frames_window` ⇒ `FramesWindow`).
 */
export type JobResult = { "type": "unit" } | { "type": "structure", value: Structure, } | { "type": "frames_window", value: FramesWindow, } | { "type": "syntax_frame", value: SyntaxFrame, } | { "type": "frame_data", value: FrameData, } | { "type": "alignment", value: Alignment, } | { "type": "seq_stats", value: SeqStats, } | { "type": "video_sequences", value: VideoSequences, } | { "type": "video_sheet", value: VideoSheet, } | { "type": "tr_dashboard", value: TrDashboard, } | { "type": "tr_histogram", value: TrHistogram, } | { "type": "pcr_info", value: PcrInfo, } | { "type": "bitrate_stats", value: BitrateStats, } | { "type": "bitrate_series", value: BitrateSeries, } | { "type": "report_page", value: ReportPage, } | { "type": "report_counts", value: ReportCounts, } | { "type": "report_groups", value: ReportGroups, } | { "type": "report_of_frame", value: ReportOfFrame, } | { "type": "report_target", value: FrameRef | null, } | { "type": "segments", value: SegmentPage, } | { "type": "segment_detail", value: SegmentDetail, } | { "type": "events", value: EventPage, } | { "type": "ott_marks", value: OttMarks, } | { "type": "manifest_text", value: ManifestText, } | { "type": "variants", value: VariantsSummary, } | { "type": "segment_alignment", value: AlignmentPage, } | { "type": "computed_segments", value: ComputedPage, } | { "type": "manifest_counts", value: ManifestCounts, } | { "type": "boxes", value: BoxPage, } | { "type": "box_detail", value: BoxDetail, } | { "type": "box_bytes", value: BoxBytes, } | { "type": "mp4_summary", value: Mp4Summary, } | { "type": "box_map", value: BoxMap, } | { "type": "interleave", value: Interleave, } | { "type": "fragment_timeline", value: FragmentTimeline, } | { "type": "box_groups", value: BoxGroups, } | { "type": "box_goto", value: BoxLocation | null, } | { "type": "box_search", value: BoxSearchPage, } | { "type": "timing_view", value: TimingView, } | { "type": "timing_series", value: TimingSeries, } | { "type": "timing_picture", value: PictureTiming, };

/**
 * Message du cycle de vie (ouverture, réglages…), numéroté.
 */
export type LifecycleMessage = { seq: number, severity: Severity, message: MsgRef, };

/**
 * Journal du cycle de vie (`Engine::lifecycle`).
 */
export type Lifecycle = {
/**
 * Les `LIFECYCLE_CAP` derniers messages, par numéro croissant.
 */
messages: Array<LifecycleMessage>, };

/**
 * Images publiées d'une piste vidéo.
 */
export type VideoFrames = { video: number, published: number, };

/**
 * Ticket d'une demande d'image (vue ou vignette) : compteur du moteur, jamais réutilisé.
 */
export type FrameTicket = number;

/**
 * Tickets des vignettes demandées (`Engine::request_thumbnails`), un par entrée de `pres_idx`, dans
 * l'ordre de la demande.
 */
export type Thumbnails = { tickets: Array<FrameTicket>, };

/**
 * Rectangle en pixels de l'image d'affichage, origine en haut à gauche.
 */
export type ViewRect = { x: number, y: number, width: number, height: number, };

/**
 * Demande d'une image de la vue.
 */
export type FrameRequest = { video: number, pres_idx: number,
/**
 * Partie de l'image à rendre. `None` : toute l'image.
 */
region: ViewRect | null,
/**
 * Taille de sortie en pixels.
 */
out_width: number, out_height: number, };

/**
 * Disposition des plans d'une image rendue.
 */
export type PixelLayoutName = "planar8" | "planar10" | "semi_planar8" | "semi_planar10";

/**
 * Matrice `Y'CbCr` → `R'G'B'` à appliquer à une image rendue : déclarée par le flux, sinon BT.601
 * jusqu'à 576 lignes et BT.709 au-delà (matrice non précisée, ou autre).
 */
export type ColorMatrixName = "bt601" | "bt709" | "bt2020_ncl";

/**
 * Mode de décodage effectif.
 */
export type DecodeModeName = "unknown" | "hardware" | "software" | "unavailable";

/**
 * Plan d'une image rendue, dans la suite des plans mis bout à bout.
 */
export type PlaneDesc = {
/**
 * Largeur en échantillons ; plan Cb/Cr entrelacé (NV12, P010) : en couples Cb/Cr.
 */
width: number, height: number,
/**
 * Octets par ligne (au moins `2 × width` en 16 bits, `4 × width` pour un couple 16 bits).
 */
stride: number,
/**
 * Position du plan dans la suite des plans mis bout à bout.
 */
offset: number, len: number, };

/**
 * Description d'une image rendue (ses octets : `Engine::frame_pixels`).
 */
export type FrameDescriptor = { ticket: FrameTicket, video: number, pres_idx: number, decode_idx: number,
/**
 * Taille d'affichage de l'image décodée.
 */
full_width: number, full_height: number,
/**
 * Région réellement rendue (bornée à l'image, alignée sur le pair).
 */
region: ViewRect, out_width: number, out_height: number, layout: PixelLayoutName, planes: Array<PlaneDesc>,
/**
 * Somme des `len` des plans.
 */
byte_len: number,
/**
 * Image décodée malgré une erreur du flux (AU corrompue, référence absente).
 */
corrupt: boolean,
/**
 * Mode du décodeur qui l'a rendue.
 */
mode: DecodeModeName,
/**
 * Matrice de couleur de l'image (lue sur chaque image : suit un changement de séquence).
 */
matrix: ColorMatrixName,
/**
 * Plage pleine ; sinon limitée (plage non précisée : limitée).
 */
full_range: boolean, };

/**
 * Issue d'une demande d'image.
 */
export type FrameOutcome = { "type": "ready", descriptor: FrameDescriptor, } | { "type": "failed", error: ApiError, };

/**
 * Événement notable du décodage.
 */
export type DecodeNotice = { "type": "fell_back_to_software", pres_idx: number | null, reason: MsgRef, } | { "type": "corrupt_frames", count: number, first_decode_idx: number | null, };

/**
 * Événement du canal unique du moteur.
 */
export type Event = { "type": "session", session: SessionId | null, state: SessionState, error: ApiError | null, } | { "type": "index_progress", session: SessionId, index: IndexInfo, frames: Array<VideoFrames>, } | { "type": "job", job: JobInfo, } | { "type": "lifecycle", message: LifecycleMessage, } | { "type": "structure_changed", session: SessionId, generation: number, } | { "type": "frame", session: SessionId, ticket: FrameTicket, outcome: FrameOutcome, } | { "type": "decode_mode", session: SessionId, video: number, mode: DecodeModeName, } | { "type": "decode", session: SessionId, video: number, notice: DecodeNotice, } | { "type": "analysis_available", session: SessionId, kinds: Array<AnalysisKind>, } | { "type": "report_counts", session: SessionId, counts: ReportCounts, } | { "type": "tls_insecure", session: SessionId, host: string, } | { "type": "download", info: DownloadInfo, } | { "type": "resync" };

/**
 * Langue de l'interface.
 */
export type Language = "system" | "fr" | "en";

/**
 * Thème de l'interface.
 */
export type Theme = "dark" | "light";

/**
 * Décodage matériel des images.
 */
export type HwDecode = "auto" | "off";

/**
 * Quand lancer les analyses à la fin de l'indexation (décision prise une fois par session, à la
 * fin de l'indexation, voir `Event::AnalysisAvailable`).
 */
export type LaunchPolicy = "auto" | "on_demand" | "always";

/**
 * Format imposé à une extension (distinct de `ma_open::ForcedFormat`, type interne).
 */
export type FormatChoice = "ts" | "h264" | "hevc" | "mpeg2";

/**
 * Réglages de l'interface.
 */
export type UiSettings = { language: Language, theme: Theme,
/**
 * Hexadécimal en majuscules.
 */
hex_uppercase: boolean, };

/**
 * Réglages de la vidéo (SET.VIDEO.01).
 */
export type VideoSettings = { hw_decode: HwDecode,
/**
 * Nombre de GOP décodés lors d'un saut, de 1 à 4 (décision D14).
 */
jump_gops: number, };

/**
 * Réglages du lancement des analyses.
 */
export type AnalysisSettings = { launch: LaunchPolicy, };

/**
 * Réglages du rapport de messages.
 */
export type ReportSettings = {
/**
 * Nombre de messages par code au-delà duquel les suivants sont mis en sourdine ; 0 : pas de
 * sourdine. Appliqué aussitôt, y compris à la session ouverte.
 */
mute_after: number, };

/**
 * Réglages de l'analyse TR 101 290.
 */
export type TrSettings = {
/**
 * Indicateurs actifs. Dans `settings.toml`, un code inconnu (fichier d'une autre version)
 * est ignoré à la lecture, il n'invalide pas les réglages (`settings-unknown-codes`) ; une
 * liste non vide sans aucun code connu donne la valeur par défaut.
 */
enabled: Array<TrIndicatorCode>, pat_interval_ms: number, pmt_interval_ms: number, pid_missing_ms: number, pid_missing_all_streams: boolean, pcr_interval_ms: number, pcr_discontinuity_ms: number, pcr_accuracy_ns: number, pts_interval_ms: number, ignore_tei: boolean,
/**
 * Fenêtre du débit moyen, de 1 à 600 s.
 */
mean_rate_window_s: number, };

/**
 * Formats imposés par extension.
 */
export type FormatSettings = {
/**
 * Extension en minuscules, sans point → format.
 */
extensions: { [key in string]: FormatChoice }, };

/**
 * Réglages des journaux (SET.LOG.01).
 */
export type LogSettings = {
/**
 * Dossier de travail (bases des fichiers ouverts) ; `None` (ou vide) : dossier par défaut
 * (`MA_WORK_DIR`, sinon `$XDG_CACHE_HOME/media-analyzer/work`…). Pris en compte à la
 * **prochaine** ouverture : la base du fichier ouvert reste où elle est ; l'ancien dossier
 * ne reçoit plus rien. Dossier inutilisable : cette ouverture échoue
 * (`ApiError::Workspace`).
 */
work_dir: string | null,
/**
 * Format proposé par défaut à l'export du rapport.
 */
export_format: ExportFormat, };

/**
 * Tous les réglages.
 */
export type Settings = { version: number, ui: UiSettings, video: VideoSettings, analysis: AnalysisSettings, report: ReportSettings, tr101290: TrSettings, formats: FormatSettings,
/**
 * Réglages des journaux ; `None` : valeurs par défaut (section `[logs]` absente du fichier).
 */
logs?: LogSettings | null,
/**
 * Ajout v1 (M8a) : réseau ; `None` : valeurs par défaut.
 */
network?: NetworkSettings | null,
/**
 * Ajout v1 (M8a) : espace de travail ; `None` : valeurs par défaut.
 */
workspace?: WorkspaceSettings | null,
/**
 * Ajout v1 (M8a) : sources OTT ; `None` : valeurs par défaut.
 */
ott?: OttSettings | null,
/**
 * Ajout v1 (M8c) : contrôles MP4 ; `None` : valeurs par défaut.
 */
mp4?: Mp4Settings | null,
/**
 * Ajout v1 (M8e) : contrôles de conformité vidéo ; `None` : valeurs par défaut.
 */
conformance?: ConformanceSettings | null,
/**
 * Ajout v1 (M8f) : analyse de timing ; `None` : valeurs par défaut.
 */
timing?: TimingSettings | null, };

/**
 * Codec d'une piste vidéo.
 */
export type CodecName = "h264" | "hevc" | "mpeg2";

/**
 * Origine de l'heure d'arrivée des paquets (RPT.ARRIVAL.01). Une seule valeur aujourd'hui :
 * l'outil ne lit l'heure d'arrivée dans aucun fichier (l'horodatage d'un TS de 192 octets
 * n'est pas lu), il l'estime toujours d'après les PCR. Prête pour « lue dans le fichier ».
 */
export type ArrivalSource = "estimated";

/**
 * Nature de la racine de l'arbre du fichier (le libellé est rendu par l'interface).
 */
export type RootInfo = { "type": "transport_stream", packet_size: number, arrival: ArrivalSource, } | { "type": "raw_es", codec: CodecName, } | { "type": "other", name: string, } | { "type": "bmff", kind: BmffKindName, };

/**
 * Avancement de l'indexation du fichier.
 */
export type IndexInfo = { bytes_done: number, bytes_total: number,
/**
 * Indexation allée jusqu'à la fin du fichier.
 */
complete: boolean,
/**
 * Indexation arrêtée par l'annulation de sa tâche : l'index publié reste lisible, il ne
 * sera jamais complet.
 */
cancelled: boolean, };

/**
 * Piste vidéo du fichier.
 */
export type VideoInfo = {
/**
 * Piste vidéo (identifiant des requêtes d'images) : PID d'un TS ; identifiant interne de la
 * piste pour un ES brut.
 */
video: number, codec: CodecName,
/**
 * Programme (TS) ; `None` hors programme ou sans programme.
 */
program: number | null,
/**
 * Images publiées à cet instant (le nombre grandit pendant l'indexation).
 */
published: number, };

/**
 * Fichier ouvert par la session.
 */
export type FileInfo = { path: string,
/**
 * Nom du fichier, sans dossier.
 */
name: string,
/**
 * Taille en octets.
 */
size: number, root: RootInfo, index: IndexInfo, videos: Array<VideoInfo>,
/**
 * Piste montrée.
 */
video: number | null, };

/**
 * Réponse de `session()` : session courante, ou la dernière (fermée ou en échec, avec son
 * erreur) jusqu'à l'ouverture suivante.
 */
export type Session = {
/**
 * `None` : aucune session n'a encore été ouverte (`Idle`).
 */
session: SessionId | null, state: SessionState,
/**
 * Présent une fois le fichier `Ready`.
 */
file: FileInfo | null,
/**
 * Erreur d'une session `Failed`.
 */
error: ApiError | null,
/**
 * `NeedsFormat` : format reconnu dans le contenu, s'il y en a un.
 */
suggested: FormatChoice | null, };

/**
 * État agrégé d'un nœud (« Choix de conception ») : `Error` si un message d'erreur ou un
 * indicateur en erreur concerne le nœud ou un descendant ; sinon `Warning` de même ; sinon
 * `Pending` tant que l'indexation n'est pas finie ; sinon `Ok`.
 *
 * Une indexation annulée n'est jamais complète : les nœuds sans erreur ni avertissement restent
 * alors `Pending` (le fichier n'a pas été parcouru en entier).
 */
export type NodeState = "error" | "warning" | "ok" | "pending" | "partial";

/**
 * Nature d'un flux élémentaire (le libellé est rendu par l'interface) ; l'audio a la forme de
 * `TrackKindName::Audio`.
 */
export type StreamKindName = { "type": "video" } | { "type": "audio", codec: AudioCodecName | null, } | { "type": "subtitles" } | { "type": "teletext" } | { "type": "scte35" } | { "type": "data" };

/**
 * Ce que le moteur analyse d'un flux élémentaire (STRUCT.TREE.04).
 *
 * - `Indexed` : piste vidéo indexée (images, syntaxe, données d'image, navigation).
 * - `Frames` : flux audio découpé en trames (unités audio rattachées aux images, DATA.ALIGN.01).
 * - `Transport` : flux reconnu dont seul le transport est analysé (paquets, PES ou sections,
 *   indicateurs TR 101 290) ; l'analyse détaillée de son contenu n'est pas prise en charge.
 *
 * Même règle que le découpage réel des pistes (`ma_ts::stream_unit`) et que l'index des pistes
 * vidéo ; ajouté à la v1 (le contrat ne fait que grandir).
 */
export type StreamAnalysisName = "indexed" | "frames" | "transport";

/**
 * Nature d'un nœud de l'arbre.
 */
export type NodeKind = { "type": "transport_stream", ts_id: number | null, packet_size: number, } | { "type": "pat" } | { "type": "cat" } | { "type": "sdt" } | { "type": "program",
/**
 * `program_number` de la PAT.
 */
program: number, pmt_pid: number, pcr_pid: number | null, service_name: string | null, provider: string | null, } | { "type": "stream", pid: number, stream_type: number, kind: StreamKindName, codec: CodecName | null, carries_pcr: boolean,
/**
 * Flux analysé : piste vidéo de l'index (`video` présent). Voir `analysis` pour ce qui
 * est analysé du flux.
 */
analyzed: boolean, video: number | null,
/**
 * Ce que le moteur analyse du flux ([`StreamAnalysisName`]).
 */
analysis: StreamAnalysisName, } | { "type": "raw_es", codec: CodecName, video: number, } | { "type": "other", name: string, } | { "type": "manifest", format: OttFormatName,
/**
 * Une playlist média au moins est en direct.
 */
live: boolean,
/**
 * Une clé d'une méthode autre que `NONE`.
 */
encrypted: boolean,
/**
 * Ajout v1 (M8d, DASH) : nombre de Period.
 */
periods?: number | null, } | { "type": "period", period: number, id: string | null, start_s: number, duration_s: number | null, } | { "type": "adaptation_set", period: number, aset: number, content: DashContentName, codecs: string | null, addressing: AddressingName | null, lang: string | null, protected: boolean, } | { "type": "dash_representation", period: number, aset: number, rep_id: string, bandwidth: number | null, codecs: string | null, } | { "type": "event_stream", period: number, stream: number, scheme: string | null, events: number, } | { "type": "variant", variant: number, bandwidth: number | null, resolution: [number, number] | null, codecs: string | null,
/**
 * Variante de la session ouverte.
 */
analyzed: boolean, encrypted: boolean,
/**
 * Playlist injoignable (comme `SegmentView.error`).
 */
error: string | null,
/**
 * Durée listée (somme des `EXTINF`, s). DASH : durée des segments de `dash.segments`,
 * `None` tant qu'ils ne sont pas connus (index à lire ou illisible).
 */
listed_s: number | null,
/**
 * Segments reconstitués connus.
 */
reconstructed: number | null,
/**
 * Durée **mesurée** des segments reconstitués (s) ; `None` tant qu'elle n'est pas
 * mesurée (jamais une estimation ; M8a ne la mesure pas encore).
 */
reconstructed_s: number | null,
/**
 * Ajout v1 (M8d) : sa Representation (DASH).
 */
dash?: DashRepInfo | null, } | { "type": "rendition", rendition: number, kind: RenditionKindName, language: string | null, name: string, analyzed: boolean,
/**
 * Ajout v1 (M8d) : sa Representation (DASH).
 */
dash?: DashRepInfo | null,
/**
 * Ajout v1 (M8d) : playlist injoignable ou illisible (HLS), comme `VariantSummaryRow.error` ;
 * absent sinon, et pour un rendu absent d'une copie locale.
 */
error?: string | null, } | { "type": "bmff", kind: BmffKindName, major_brand: string | null, compatible: Array<string>, cmaf: boolean, fragments: number | null, init_missing: boolean, suggested_init: string | null, } | { "type": "movie", timescale: number, duration_s: number | null, } | { "type": "init_segment", index: number, uri: string, } | { "type": "track", track_id: number, handler: string, codec: string | null, language: string | null, kind: StreamKindName, video: number | null, encrypted: boolean, samples: number, duration_s: number | null, };

/**
 * Nœud de l'arbre : identifiant stable (`ts`, `pat`, `cat`, `sdt`, `prog:1`, `pid:256`,
 * `video:0`, `file` ; M8a : `manifest`, `variant:1`, `rendition:0` ; M8d : `period:0`,
 * `aset:0:1`, `rep:0:1:0`, `events:0:0`), nature, état agrégé et
 * compteurs des messages enregistrés des analyses courantes qui le concernent, lui ou un
 * descendant.
 */
export type StructureNode = { id: string, kind: NodeKind, state: NodeState, errors: number, warnings: number, children: Array<StructureNode>, };

/**
 * Arbre de structure du fichier ; `generation` avance à chaque changement de la structure
 * (`Event::StructureChanged`).
 */
export type Structure = {
/**
 * Se compare en égalité seulement (changée ou non) : elle boucle modulo 2^32, une
 * génération plus petite n'est pas plus ancienne.
 */
generation: number, root: StructureNode, };

/**
 * Images que montrent les vignettes et que parcourent « précédente » et « suivante ».
 */
export type NavMode = "all" | "rap" | "intra";

/**
 * Bouton de navigation.
 */
export type NavAction = "first" | "prev_intra" | "prev" | "next" | "next_intra" | "last";

/**
 * Cible d'un bouton, ou d'« aller à l'image N ».
 */
export type NavTarget = { "type": "frame", pres_idx: number, } | { "type": "none" } | { "type": "unknown" };

/**
 * Cibles des six boutons depuis l'image `pres_idx` (ordre de présentation) de la piste `video`,
 * dans le mode `mode`.
 */
export type NavTargets = { video: number, pres_idx: number, mode: NavMode,
/**
 * Première image décodable.
 */
first: NavTarget,
/**
 * Image I précédente, quel que soit le mode.
 */
prev_intra: NavTarget,
/**
 * Image précédente du mode.
 */
prev: NavTarget,
/**
 * Image suivante du mode.
 */
next: NavTarget,
/**
 * Image I suivante, quel que soit le mode.
 */
next_intra: NavTarget,
/**
 * Dernière image décodable de la partie publiée.
 */
last: NavTarget, };

/**
 * Cible d'« aller à l'image `pres_idx` » (ordre de présentation) de la piste `video`.
 */
export type GotoFrame = { video: number, pres_idx: number, target: NavTarget, };

/**
 * Type d'image ; écrit en capitales (`"I"`), exception à la règle des énumérations.
 */
export type PictureKind = "I" | "P" | "B" | "UNKNOWN";

/**
 * Point d'accès aléatoire d'une image.
 */
export type RapName = { "type": "none" } | { "type": "idr" } | { "type": "cra" } | { "type": "bla" } | { "type": "recovery" } | { "type": "intra", closed_gop: boolean, };

/**
 * Image de tête : elle précède son RAP en présentation.
 */
export type LeadingName = "none" | "skippable" | "decodable";

/**
 * Unité de paramètres ou d'en-tête portée par une image.
 */
export type ParamSetName = "vps" | "sps" | "pps" | "sei" | "aud" | "seq_header" | "seq_ext" | "gop_header";

/**
 * Pourquoi le nombre d'images perdues ne se déduit pas.
 */
export type CountDoubtName = "clock_break" | "variable_rate" | "unequal_durations" | "several_losses";

/**
 * Nombre d'images perdues que représente une entrée.
 */
export type LostCountView = { "type": "one" } | { "type": "about", pictures: number, } | { "type": "unknown", why: CountDoubtName, };

/**
 * Ce qu'on sait d'une image dont le début est perdu. Ses octets reçus et leur position sont ceux de
 * [`FrameItem`] (`size`, `offset`, `packet`).
 */
export type LostPicture = { why: LostWhyName,
/**
 * Images que l'entrée représente.
 */
count: LostCountView,
/**
 * Paquets perdus, au moins (le compteur de continuité revient à 0 tous les 16) ; absent : inconnu.
 */
packets_min?: number, };

/**
 * Première image perdue ou abîmée depuis le point d'accès : une autre peut en dépendre, sans que ce soit démontré.
 */
export type DegradedBy = { pres_idx: number, decode_idx: number,
/**
 * Son début est perdu ; faux : elle est abîmée.
 */
lost: boolean, };

/**
 * Image d'une fenêtre (vignette).
 */
export type FrameItem = { pres_idx: number, decode_idx: number, picture: PictureKind, rap: RapName, leading: LeadingName, param_sets: Array<ParamSetName>,
/**
 * Octet du fichier (TS : paquet du début du PES ; ES brut : début de l'entrée).
 */
offset: number,
/**
 * Numéro du paquet à `offset` (TS) ; `None` sans paquets (ES brut).
 */
packet: number | null,
/**
 * PTS du flux, 90 kHz ; `None` sans horodatage, ou inconnu (`pts_unknown`).
 */
pts: number | null,
/**
 * DTS du flux ; `None` pour un PTS estimé ou sans horodatage.
 */
dts: number | null,
/**
 * Le PTS n'est pas lu dans le flux. Vrai aussi quand il est inconnu : lire `pts_unknown` d'abord.
 */
pts_estimated: boolean,
/**
 * Octets d'ES de l'image.
 */
size: number,
/**
 * Des octets de l'image ont été perdus (TS).
 */
damaged: boolean,
/**
 * 1, ou 2 pour une paire de champs.
 */
fields: number,
/**
 * L'image peut être décodée (elle suit le premier RAP et n'en dépend pas d'un absent).
 */
decodable: boolean,
/**
 * Le début de l'image est perdu : ce qu'on en sait.
 */
lost?: LostPicture,
/**
 * Le PTS de l'image perdue n'a pas pu être déduit : `pts` est `None`, et `pts_estimated` est vrai aussi ; absent : faux.
 */
pts_unknown?: boolean,
/**
 * DTS déduit (90 kHz) d'une image perdue ; `dts` est alors `None`.
 */
dts_estimated?: number,
/**
 * Image perdue ou abîmée dont celle-ci peut dépendre.
 */
degraded_by?: DegradedBy,
/**
 * L'image peut dépendre d'images d'un segment absent (HLS, DASH), qui n'ont pas de numéro ; absent : faux.
 * `degraded_by` est alors absent.
 */
absent_segment?: boolean, };

/**
 * Images du mode `mode` de la piste `video`, en ordre de présentation croissant.
 */
export type FramesWindow = { video: number, mode: NavMode,
/**
 * Images publiées de la piste.
 */
published: number, items: Array<FrameItem>, };

/**
 * Interprétation d'une valeur lue : nom normatif non traduit (« High »), ou message.
 */
export type InterpView = { "type": "name", name: string, } | { "type": "msg", message: MsgRef, };

/**
 * Valeur d'un champ. `U` est un `number` en TypeScript : une valeur au-delà de 2^53 (champ
 * de 64 bits lu d'un flux hostile) y perd sa précision.
 */
export type NodeValue = { "type": "u", value: number, } | { "type": "s", value: number, } | { "type": "flag", value: boolean, } | { "type": "opaque" };

/**
 * Nœud d'un arbre aplati (ordre de lecture, parent avant enfants). Offsets en bits depuis le
 * début de l'unité désemballée (sans ses octets d'émulation).
 */
export type SyntaxNodeView = {
/**
 * Nom de l'élément de syntaxe de la norme.
 */
name: string,
/**
 * Indices du champ ou du groupe (`offset_for_ref_frame[i]`), au plus 3.
 */
idx: Array<number>, bit_offset: number, bit_len: number,
/**
 * `None` pour un groupe.
 */
value: NodeValue | null, interp: InterpView | null,
/**
 * Règle violée : message à paramètres `clause`, `value`. `value` est la valeur fautive d'un
 * champ (`Int`, ou `UInt` pour un champ non signé au-delà de `i64::MAX`) ; sur un groupe
 * (`value` du nœud absente), il ne veut rien dire (0 quand aucune faute de la règle ne porte
 * de valeur pour lui, par exemple un groupe traversé par un arrêt de lecture, dont la faute
 * est celle de la règle qui a arrêté).
 */
fault: MsgRef | null,
/**
 * Autres règles violées par le nœud que celle de `fault` (un nœud ne garde que la dernière
 * règle posée), une par règle, dans l'ordre où elles ont été relevées, mêmes paramètres que
 * `fault`. Champ : fautes relevées à son bit de début, sauf celles posées sur un groupe qui
 * commence au même bit (avant son premier champ). Groupe : toutes les règles posées sur lui
 * avant son premier champ. Vide pour un nœud sans `fault`.
 */
more_faults: Array<MsgRef>,
/**
 * Gravité la plus haute des règles du nœud (`fault` et `more_faults`) ; `None` sans faute.
 */
severity: Severity | null,
/**
 * Rangs des enfants dans `nodes` : `[first, end)` (tout le sous-arbre, contigu ; vide pour
 * une feuille).
 */
children: [number, number],
/**
 * `Some(true)` : nœud d'un jeu de paramètres **inséré** par la conversion d'un échantillon
 * MP4/MOV en Annex B (jeu de l'entrée d'échantillon, `avcC`/`hvcC`, pas lu dans le flux à
 * cette place) ; `None` partout ailleurs (TS, ES brut, unités lues dans l'échantillon),
 * alors omis (un champ par nœud : les réponses des autres formats restent inchangées).
 */
inserted?: boolean | null, };

/**
 * Fin de la lecture d'une unité.
 */
export type TreeEnd = "complete" | "cut" | "truncated" | "unreadable";

/**
 * Arbre d'une unité.
 */
export type UnitTreeView = { nodes: Array<SyntaxNodeView>, end: TreeEnd,
/**
 * Octets de l'unité dans le flux, octets d'émulation compris.
 */
stream_len: number,
/**
 * Arbre borné : suite en feuilles opaques.
 */
capped: boolean,
/**
 * Positions des octets d'émulation (`0x03` de `00 00 03`, H.264 et HEVC) retirés avant la
 * lecture, croissantes : en octets depuis le 1er octet de l'unité dans le flux (après le
 * code de début, en-tête de NAL compris), octets d'émulation comptés. Avec l'`offset` de
 * l'unité dans son AU, `syntax_bytes[offset + p] == 0x03` pour chaque `p`. Les offsets en
 * bits des nœuds comptent dans l'unité désemballée : un octet du flux d'indice `i` porte
 * l'octet désemballé `i − (positions < i)`. Vide pour MPEG-2, qui n'en a pas.
 */
emulation: Array<number>, };

/**
 * Unité d'un jeu de paramètres en vigueur.
 */
export type ParamUnitView = {
/**
 * 1er octet de l'unité (après le code de début) dans l'AU de l'image qui porte le jeu
 * (`ActiveParamView::decode_idx`, octets rendus par `syntax_bytes`), comme
 * `AuUnitView::offset` ; `None` si le jeu n'est pas dans les octets de cette AU (jeu porté
 * par un PES que l'entrée ne contient pas).
 */
offset: number | null, tree: UnitTreeView, };

/**
 * Jeu de paramètres en vigueur à la fin de l'entrée (arbre de gauche).
 */
export type ActiveParamView = {
/**
 * `SeqHeader` : bloc de séquence MPEG-2 (en-tête et extensions qui le suivent) ;
 * `GopHeader` : en-tête de GOP.
 */
kind: ParamSetName, id: number,
/**
 * Image qui porte le jeu.
 */
decode_idx: number,
/**
 * Octet du fichier (TS : octet 0x47 du paquet) de l'AU qui porte le jeu, toujours connu ;
 * MP4/MOV : celui de la boîte `avcC`/`hvcC` pour un jeu inséré (nœuds `inserted`).
 */
offset: number,
/**
 * Faux : les unités du jeu n'ont pas pu être situées dans l'AU qui le porte (lecture de
 * cette AU ou de la base des jeux en échec, noté au journal du cycle de vie) ; toutes ses
 * `ParamUnitView::offset` sont alors `None`, les arbres restent rendus. Vrai : la lecture a
 * réussi (une unité peut encore être `None` si le jeu n'est pas trouvé dans l'AU).
 */
offset_known: boolean,
/**
 * Un arbre par unité, avec sa place dans l'AU qui porte le jeu : un, sauf `SeqHeader`
 * (en-tête et extensions).
 */
trees: Array<ParamUnitView>, };

/**
 * Unité de l'image (arbre de droite).
 */
export type AuUnitView = {
/**
 * 1er octet de l'unité dans l'AU (après le code de début).
 */
offset: number,
/**
 * Type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2).
 */
unit_type: number, tree: UnitTreeView, };

/**
 * Syntaxe d'une image (`Engine::syntax_frame`) ; ses octets se lisent par
 * `Engine::syntax_bytes`.
 */
export type SyntaxFrame = { video: number, decode_idx: number, pres_idx: number,
/**
 * Des octets de l'entrée ont été perdus (TS : rupture de continuité, TEI, brouillage).
 */
damaged: boolean,
/**
 * Faux si le jeu de paramètres de la 1re tranche manque ou n'est pas lisible.
 */
interpretable: boolean,
/**
 * Jeux en vigueur à la fin de l'entrée.
 */
active: Array<ActiveParamView>,
/**
 * Unités de l'image, dans l'ordre du flux (les premières, au plus `MAX_DETAILED_UNITS`).
 */
units: Array<AuUnitView>,
/**
 * Unités qui suivent, ni lues ni listées.
 */
omitted: number,
/**
 * Octets de l'entrée.
 */
size: number, };

/**
 * Entrée d'index d'une image.
 */
export type FrameEntryView = { decode_idx: number, pres_idx: number,
/**
 * Instant de l'index (90 kHz, PTS), clé de l'image ; ES brut : clé interne, jamais un
 * horodatage (`PtsOrderName::Decode`). 0, sans objet, si `pts_unknown`.
 */
time: number,
/**
 * Image perdue dont le PTS n'a pas pu être déduit ; absent : faux.
 */
pts_unknown?: boolean, picture: PictureKind, rap: RapName, leading: LeadingName, };

/**
 * Rapport `num:den` (rapport d'aspect, fréquence d'images).
 */
export type RatioView = { num: number, den: number, };

/**
 * Balayage.
 */
export type ScanName = "progressive" | "interlaced" | "unknown";

/**
 * Format de chrominance.
 */
export type ChromaName = "monochrome" | "c420" | "c422" | "c444";

/**
 * Structure d'une entrée d'index.
 */
export type PicStructureName = "frame" | "top_field" | "bottom_field" | "field_pair" | "mbaff";

/**
 * Code temporel d'une image.
 */
export type TimecodeView = { hours: number, minutes: number, seconds: number, frames: number,
/**
 * Images sautées pour compenser une cadence NTSC.
 */
drop_frame: boolean, };

/**
 * Données de séquence (DATA.SEQ.01), tirées des jeux de paramètres actifs.
 */
export type SeqInfoView = { codec: CodecName, profile: InterpView,
/**
 * `None` en MPEG-1.
 */
level: InterpView | null,
/**
 * HEVC.
 */
tier: InterpView | null,
/**
 * Rognage appliqué.
 */
width: number, height: number,
/**
 * Taille codée, avant rognage.
 */
coded_width: number, coded_height: number,
/**
 * Images par seconde.
 */
frame_rate: RatioView | null, scan: ScanName, sar: RatioView | null, dar: RatioView | null, chroma: ChromaName, bit_depth_luma: number, bit_depth_chroma: number,
/**
 * HEVC : taille d'un CTB en échantillons de luminance.
 */
ctb_size: number | null, };

/**
 * Données de l'image (DATA.PIC.01).
 */
export type PicInfoView = {
/**
 * Type de la 1re tranche.
 */
picture: PictureKind,
/**
 * H.264 et HEVC : type de NAL de la 1re tranche.
 */
nal_unit_type: number | null,
/**
 * Nom normatif du type de NAL, non traduit.
 */
nal_unit_name: string | null,
/**
 * MPEG-2.
 */
temporal_reference: number | null, structure: PicStructureName, scan: ScanName,
/**
 * Unités de tranche, des deux champs d'une paire.
 */
slices: number,
/**
 * HEVC ; 1 sans tiles.
 */
tiles: number | null,
/**
 * Jeux de paramètres présents dans l'entrée (`SeqHeader`, `GopHeader` en MPEG-2) ; le SEI y figure
 * quand l'image en porte (H.264 type 6, HEVC 39 et 40).
 */
param_sets: Array<ParamSetName>, timecode: TimecodeView | null,
/**
 * `active_format` (AFD).
 */
afd: number | null, };

/**
 * Suite de blocs d'une même ligne : colonnes `x0..x1` de la ligne `y`.
 */
export type BlockRunView = { y: number, x0: number, x1: number, };

/**
 * Forme des tranches d'une grille.
 */
export type SliceShapeName = "runs" | "fmo" | "rows";

/**
 * Tranche d'une image.
 */
export type SliceAreaView = {
/**
 * Rang dans l'ordre des adresses : S0, S1…
 */
index: number,
/**
 * Adresse du 1er bloc, telle que lue.
 */
first_block: number, picture: PictureKind,
/**
 * HEVC : nombre de segments dépendants rattachés.
 */
dependent_segments: number,
/**
 * H.264 FMO : groupe de la tranche, s'il est calculé.
 */
slice_group: number | null, runs: Array<BlockRunView>, };

/**
 * Grille des tranches d'une image codée (image ou champ).
 */
export type SliceGridView = {
/**
 * 16, ou la taille du CTB.
 */
block: number, width_blocks: number, height_blocks: number,
/**
 * Champ : les lignes de blocs sont celles de ce champ.
 */
structure: PicStructureName, shape: SliceShapeName, slices: Array<SliceAreaView>, };

/**
 * Découpage d'une image HEVC en tiles.
 */
export type TileGridView = {
/**
 * Taille d'un CTB en échantillons de luminance.
 */
ctb_size: number,
/**
 * Bornes en CTB, de 0 à la largeur : `colonnes + 1` valeurs.
 */
col_bd: Array<number>, row_bd: Array<number>,
/**
 * Taille de l'image décodée, avant rognage.
 */
width: number, height: number, };

/**
 * Données d'une image (`Engine::frame_data`, DATA.PIC.01) et de sa séquence.
 */
export type FrameData = { video: number, entry: FrameEntryView,
/**
 * Octets de l'entrée.
 */
size: number,
/**
 * `PicOrderCntVal` ; `None` en MPEG-2, pour une image non interprétable, ou trop loin du
 * point de reprise.
 */
poc: number | null, pic: PicInfoView,
/**
 * Séquence active de l'image (`seq` est réservé aux numéros d'ordre : messages, journal).
 */
sequence: SeqInfoView | null,
/**
 * Une grille par image codée de l'entrée (deux pour une paire de champs).
 */
grids: Array<SliceGridView>,
/**
 * HEVC : tiles de l'image.
 */
tiles: TileGridView | null,
/**
 * Ajout v1 (M8a) : segment de la variante où l'image commence (SEG.TABLE.03) ; absent
 * hors OTT.
 */
segment?: SegmentBrief,
/**
 * Ajout v1 (M8a) : événements actifs pour l'image (SEG.EVENT.01, SEG.EVENT.02) : unités
 * ID3 et SCTE-35 rendues par l'alignement de l'image, événements de manifeste de son
 * segment ; absent sans événement.
 */
events?: Array<EventView>,
/**
 * Ajout v1 (M8b) : échantillon MP4 de l'image (piste, numéro, temps, place) ; absent hors
 * MP4.
 */
mp4?: Mp4SampleView, };

/**
 * Données de séquence de la piste `video` (`Engine::seq_stats`, DATA.SEQ.01).
 */
export type SeqStats = { video: number,
/**
 * Entrées publiées.
 */
published: number,
/**
 * 90 kHz ; `None` sans horodatage ni fréquence d'images.
 */
duration: number | null,
/**
 * Débit moyen, en bit/s.
 */
mean_bps: number | null,
/**
 * Images au début perdu, comprises dans `published`, sans type ni taille d'image à compter ; leurs
 * octets reçus comptent dans `mean_bps`. Absent : aucune.
 */
start_lost?: number, };

/**
 * Configuration Dolby Vision déclarée par le conteneur.
 */
export type DoviView = { profile: number, level: number,
/**
 * `dv_bl_signal_compatibility_id`.
 */
compatibility: number, };

/**
 * Codage entropique (`vlc` : MPEG-2).
 */
export type EntropyName = "cavlc" | "cabac" | "vlc";

/**
 * Fait d'une ligne.
 */
export type FactName = "size" | "scan" | "aspect" | "crop" | "frame_rate" | "pic_struct" | "output_order" | "profile" | "level" | "chroma" | "bit_depth" | "entropy" | "references" | "tiles" | "primaries" | "transfer" | "matrix" | "range" | "chroma_loc" | "hdr_nature" | "mastering" | "content_light" | "dynamic_hdr" | "rap_interval" | "random_access" | "delimiters" | "bitrate";

/**
 * Unité d'où vient un champ.
 */
export type FactUnitName = "vps" | "sps" | "pps" | "sequence_header" | "sequence_extension" | "sequence_display_extension" | "picture_extension" | "sei";

/**
 * Champ à montrer dans la vue brute (`Engine::syntax_frame` de `decode_idx`) : dans les paramètres en
 * vigueur, ou dans l'image pour `sei` et `picture_extension`. Il y existe.
 */
export type FieldTarget = { decode_idx: number, kind: FactUnitName,
/**
 * Identifiant du jeu ; `sei` : `payloadType` ; 0 ailleurs.
 */
id: number, field: string, };

/**
 * Nature du signal.
 */
export type HdrNatureName = "sdr" | "pq" | "hdr10" | "hdr10_plus" | "hlg" | "dolby_vision";

/**
 * Débit et tampon d'une entrée de HRD.
 */
export type HrdRateView = { bit_rate: number,
/**
 * En bits.
 */
cpb_size: number, cbr: boolean, };

/**
 * Où en est le contrôle de conformité de la vidéo.
 */
export type PassState = { "type": "off" } | { "type": "waiting" } | { "type": "running", percent: number, } | { "type": "cancelled", percent: number, } | { "type": "failed", percent: number, } | { "type": "done" };

/**
 * Façon dont la séquence code ses images.
 */
export type PictureCodingName = "frames" | "frames_or_fields" | "mbaff" | "fields";

/**
 * Champ codé : nom et valeur des arbres de syntaxe.
 */
export type RawField = { name: string,
/**
 * Indices du champ, au plus 3.
 */
idx: Array<number>, value: NodeValue, };

/**
 * Sous-famille de règles, du nom de son réglage (`ConformanceSettings`).
 */
export type RuleFamilyName = "order" | "profile" | "level" | "output" | "systems" | "dvb" | "hdr";

/**
 * Une sous-famille, jugée (`on`) ou coupée lors d'un contrôle.
 */
export type RuleFamilyState = { family: RuleFamilyName, on: boolean, };

/**
 * Ce que valent les faits lus.
 */
export type SheetFacts = "sure" | "partial" | "doubtful" | "unread";

/**
 * Ligne de la fiche.
 */
export type SheetRow = { theme: SheetTheme, fact: FactName, value: SheetValue,
/**
 * Ajout v1 (M8e) : la valeur est déclarée par le conteneur (PMT, boîtes du MP4), pas par le flux ; `raw`
 * est alors vide.
 */
container?: boolean,
/**
 * Champs dont vient la valeur, tels que codés ; le premier est celui de `target`. Vide : valeur
 * mesurée, déduite, ou absente.
 */
raw: Array<RawField>, verdict: Verdict,
/**
 * Messages des règles qui jugent cette ligne dans cette séquence, informations comprises.
 */
messages: number,
/**
 * `seq` du 1er au rapport ; absent sans message, ou s'ils sont tous en sourdine.
 */
first_message: number | null, target: FieldTarget | null,
/**
 * Règles qui jugeraient cette ligne et ne l'ont pas pu : jamais « tenues ».
 */
unjudged: Array<UnjudgedRule>, };

/**
 * Thème d'une ligne, dans l'ordre de la fiche.
 */
export type SheetTheme = "image" | "rate" | "coding" | "colour" | "hdr" | "access" | "bitrate";

/**
 * Valeur d'un fait, sans texte.
 */
export type SheetValue = { "type": "absent" } | { "type": "size", width: number, height: number, coded_width: number, coded_height: number,
/**
 * HEVC codé en champs : ces hauteurs sont celles d'un champ, moitié de l'image vue.
 */
one_field: boolean, } | { "type": "scan", scan: ScanName, coding: PictureCodingName, } | { "type": "aspect", sar: RatioView | null, dar: RatioView | null, } | { "type": "crop", left: number, right: number, top: number, bottom: number, display_width: number | null, display_height: number | null, } | { "type": "frame_rate", rate: RatioView,
/**
 * Cadence des images codées, si elle diffère : champs par seconde en HEVC codé en champs.
 */
picture_rate: RatioView | null,
/**
 * H.264 : `fixed_frame_rate_flag`.
 */
fixed: boolean | null, } | { "type": "pic_struct", value: number, } | { "type": "output_order",
/**
 * H.264 : `pic_order_cnt_type`.
 */
poc_type: number | null,
/**
 * Images réordonnées au plus.
 */
max_reorder: number | null,
/**
 * HEVC : `sps_max_latency_increase_plus1` ; 0 : aucune limite.
 */
max_latency_plus1: number | null,
/**
 * MPEG-2.
 */
low_delay: boolean | null, } | { "type": "profile", name: InterpView, idc: number, } | { "type": "level",
/**
 * Absent : non défini par la norme.
 */
name: InterpView | null,
/**
 * HEVC.
 */
tier: InterpView | null, idc: number, } | { "type": "chroma", chroma: ChromaName, } | { "type": "bit_depth", luma: number, chroma: number, } | { "type": "entropy", mode: EntropyName, transform_8x8: boolean | null, } | { "type": "references", max_ref_frames: number | null, dpb: number | null, } | { "type": "tiles", columns: number, rows: number,
/**
 * Parallélisme par rangées (WPP).
 */
wavefront: boolean, ctb_size: number | null, } | { "type": "colour", code: number, name: InterpView | null, preferred: number | null, } | { "type": "range", full: boolean, } | { "type": "chroma_loc", top: number, bottom: number, } | { "type": "hdr", nature: HdrNatureName,
/**
 * Dolby Vision, s'il est déclaré.
 */
dovi_profile: number | null, } | { "type": "mastering",
/**
 * `[x, y]` du vert, du bleu, du rouge puis du blanc, par pas de 0,00002.
 */
primaries: Array<[number, number]>,
/**
 * Par pas de 0,0001 cd/m² ; absente : hors de la plage de la norme, inconnue.
 */
max_luminance: number | null, min_luminance: number | null, } | { "type": "content_light", max_cll: number | null, max_fall: number | null, } | { "type": "dynamic_hdr", hdr10plus: boolean, dolby_vision: boolean, dovi: DoviView | null, } | { "type": "rap_interval", max: number, mean: number | null, } | { "type": "random_access", flag: boolean, } | { "type": "delimiters", present: boolean, } | { "type": "bitrate", nal: Array<HrdRateView>, vcl: Array<HrdRateView>, vbv: VbvView | null,
/**
 * Plus grand débit sur une seconde glissante, en bits par seconde.
 */
measured_max: number | null, };

/**
 * Pourquoi une règle n'a pas été jugée dans la séquence.
 */
export type UnjudgedReason = "no_limits" | "no_rate" | "no_clock" | "unplaced" | "too_short" | "margin" | "sets_lost" | "boundaries" | "pmt_changed" | "no_descriptor" | "sub_layers" | "undecided" | "smaller_picture" | "out_of_scope" | "no_access_point" | "no_indicator" | "hlg_or_sdr" | "still_pictures" | "not_compared" | "uncomparable" | "au_skipped" | "au_cut" | "sequences_cut" | "no_facts" | "damaged" | "segment_unreachable" | "encrypted" | "profile_unjudged" | "start_lost" | "capture_start" | "before_pmt" | "near_pmt" | "before_access" | "disabled" | "other";

/**
 * Règle qui n'a pas pu juger une ligne.
 */
export type UnjudgedRule = {
/**
 * Identifiant de son message (`vid-level-rate`) ; absent : la valeur elle-même a pu être perdue.
 */
rule: string | null, why: UnjudgedReason,
/**
 * Elle a jugé les images intactes de la séquence, sans rien trouver ; les autres ont été perdues ou
 * sautées.
 */
partial: boolean, };

/**
 * Débit et tampon MPEG-2.
 */
export type VbvView = { bit_rate: number,
/**
 * En bits.
 */
buffer: number, };

/**
 * Verdict d'une ligne. Il vient toujours des règles : la fiche ne juge rien.
 */
export type Verdict = "ok" | "warning" | "error" | "pending" | "not_applicable" | "not_declared";

/**
 * Contrôle de conformité d'une vidéo, sans sa fiche (`Analyses::videos`) : ce qu'il faut pour dire
 * « saine » d'une vidéo qui n'est pas choisie. Lu en mémoire.
 */
export type VideoCheck = { video: number, pass: PassState,
/**
 * Comme `VideoSheet::wait`.
 */
wait?: AnalysisWait | null,
/**
 * Comme `VideoSheet::unjudged`.
 */
unjudged?: Array<UnjudgedRule> | null, };

/**
 * Suite d'images codées sous les mêmes paramètres de séquence, par rangs de décodage.
 */
export type VideoSequenceView = {
/**
 * Rang, donné à `Engine::video_sheet`.
 */
index: number, first: number,
/**
 * Comprise.
 */
last: number, };

/**
 * Séquences d'une vidéo (`Engine::video_sequences`), dans l'ordre de décodage : celles des images
 * indexées jusqu'ici.
 */
export type VideoSequences = { video: number, sequences: Array<VideoSequenceView>,
/**
 * La vidéo en compte davantage : la dernière absorbe les suivantes, et n'est pas jugée
 * (`sequences_cut`).
 */
truncated: boolean, };

/**
 * Fiche d'une séquence (`Engine::video_sheet`).
 */
export type VideoSheet = { video: number, sequence: number, codec: CodecName, pass: PassState,
/**
 * Pourquoi il n'y a pas de contrôle de conformité (`pass` = `off`) ; absent sinon. `on_demand`,
 * `remote_media`, `conformance_off` : `Engine::start_analysis` (`syntax`) le lance.
 */
wait?: AnalysisWait | null,
/**
 * Sous-familles de règles qui valent pour ce contenu, telles que ce contrôle les a prises : des réglages
 * changés depuis se voient ici. Absent sans contrôle commencé.
 */
rules?: Array<RuleFamilyState> | null, facts: SheetFacts,
/**
 * Messages de conformité de toute la vidéo (sept sous-familles), comme le rapport filtré sur elle.
 */
errors: number, warnings: number,
/**
 * Ajout v1 (M8e) : règles activées et valant pour ce contenu que le contrôle n'a pas pu juger, dans
 * toute la vidéo : vide, tout l'a été, et l'absence de message dit la vidéo saine. Une règle peut y
 * être pour plusieurs raisons. Absent tant que le contrôle de cette vidéo n'est pas fini.
 */
unjudged?: Array<UnjudgedRule> | null,
/**
 * Dans l'ordre des thèmes ; seulement les faits qui existent pour ce codec et ce conteneur.
 */
rows: Array<SheetRow>, };

/**
 * Piste audio à laquelle la vidéo peut se comparer.
 */
export type AudioChoice = { track: number,
/**
 * Celle de la courbe `av`, faite ou demandée.
 */
compared: boolean, };

/**
 * Hypothèses du CPB estimé, au début du flux.
 */
export type Assumptions = {
/**
 * Débit d'entrée, en bits par seconde.
 */
rate: number,
/**
 * Taille du buffer, en bits.
 */
size: number,
/**
 * Débit et taille déclarés par le flux ; sinon, valeurs par défaut de son niveau.
 */
declared: boolean,
/**
 * Attente avant le premier retrait.
 */
start_delay: number,
/**
 * Elles changent plus loin dans le flux.
 */
varies: boolean, };

/**
 * Ce qui ouvre un tronçon de l'axe.
 */
export type BreakCauseName = "pcr_discontinuity" | "pcr_pid" | "pcr_anomaly" | "pts_discontinuity" | "loss" | "period" | "init" | "other";

/**
 * Rupture de l'axe : début d'un tronçon, hors du premier.
 */
export type BreakView = { at: number, cause: BreakCauseName,
/**
 * Première image d'après, en ordre de décodage.
 */
first_idx: number,
/**
 * Cadence de référence du tronçon qui commence ; absente si elle est inconnue ou sans objet.
 */
cadence?: CadenceView | null, };

/**
 * Sous-familles jugées par une passe des buffers.
 */
export type BuffersRulesView = { timing: boolean, buffer: boolean, };

/**
 * Un des CPB déclarés par le flux.
 */
export type CpbTest = {
/**
 * HRD « VCL » ; sinon « NAL ».
 */
vcl: boolean,
/**
 * Rang du CPB dans le HRD (`SchedSelIdx`), à partir de 0.
 */
index: number, };

/**
 * Tous les défauts d'une règle, listés ou non.
 */
export type EpisodeGroup = {
/**
 * Identifiant de la règle.
 */
id: string, severity: Severity, episodes: number,
/**
 * Ceux que donne `TimingView::episodes`.
 */
listed: number, };

/**
 * Image décodée dans la fenêtre.
 */
export type PictureMark = {
/**
 * Son instant de décodage sur l'axe.
 */
t: number, decode_idx: number, kind: PictureKind, };

/**
 * D'où vient la cadence de référence.
 */
export type CadenceSourceName = "declared" | "recognised" | "measured";

/**
 * Cadence de référence, en images par seconde, hors images absentes.
 */
export type CadenceView = { num: number, den: number, source: CadenceSourceName,
/**
 * Écart de la moyenne mesurée à la cadence reconnue, en millionièmes.
 */
ppm: number | null,
/**
 * Des tronçons ont une autre cadence ([`BreakView::cadence`]) ; celle-ci est celle du plus long.
 */
varies: boolean, };

/**
 * Ce que la vue dit d'une courbe.
 */
export type CurveInfo = { id: CurveName,
/**
 * Des points existent.
 */
available: boolean,
/**
 * Pourquoi il n'y a aucun point ; absent tant que l'analyse de la courbe n'est pas finie.
 */
reason: TimingReason | null,
/**
 * Courbe estimée : les limites du flux ne sont pas déclarées.
 */
estimated: boolean,
/**
 * Taille du buffer, plafond de la courbe ; `None` : elle n'en a pas, ou pas encore (analyse en cours).
 */
max: number | null, unit: CurveUnit,
/**
 * Référence des courbes `cadence` et `av`.
 */
cadence: CadenceView | null,
/**
 * Le flux change de taille de buffer : la plus petite ; `max` est la plus grande. Le plafond n'est alors
 * pas une ligne droite, et la courbe seule ne dit pas où il est dépassé : les défauts le disent.
 */
max_least?: number | null,
/**
 * CPB de la courbe `cpb`.
 */
cpb?: CpbTest | null,
/**
 * Défauts de la courbe `cpb`, une fois la passe finie : un défaut de la vue ne dit pas de quel CPB il vient.
 * 0 : aucun n'est de celui-ci.
 */
faults?: number | null,
/**
 * La taille d'origine des images n'est connue qu'à peu près (MP4) : le remplissage de ce CPB est estimé, sans que
 * ses limites le soient (`estimated`). Absent : elle est exacte.
 */
sizes_estimated?: boolean | null,
/**
 * Hypothèses d'une courbe estimée.
 */
assumptions?: Assumptions | null, };

/**
 * Courbe d'une vidéo.
 */
export type CurveName = "margin" | "cadence" | "av" | "tb" | "mb" | "eb" | "cpb" | "dpb" | "vbv" | "cpb_estimated";

/**
 * Unité des valeurs d'une courbe.
 */
export type CurveUnit = "ticks" | "bytes" | "pictures";

/**
 * Défaut : suite d'images voisines qui manquent à une même règle.
 */
export type EpisodeView = {
/**
 * Identifiant de la règle et de son message.
 */
id: string, severity: Severity,
/**
 * Instants de la première et de la dernière image en défaut.
 */
start: number, end: number,
/**
 * Pire valeur, dans l'unité de la règle, et son image.
 */
worst: number, worst_idx: number, first_idx: number,
/**
 * Images en défaut.
 */
count: number,
/**
 * `seq` de son message au rapport ; `None` : en sourdine.
 */
message: number | null,
/**
 * Clé Fluent de la piste de solution.
 */
hint: string, };

/**
 * Horodatages d'une image (`Engine::timing_picture`), dans un même repère : arrivées et marge se comparent
 * au DTS.
 */
export type PictureTiming = { video: number, decode_idx: number,
/**
 * Arrivée du premier et du dernier octet, au paquet près ; `None` hors d'un TS, sans PCR pour la dater,
 * ou, pour le dernier, s'il vient après un saut d'horloge ou une perte : le DTS est d'avant.
 */
arrival_first: number | null, arrival_last: number | null, dts: number | null, pts: number | null,
/**
 * L'image ne porte pas de DTS : c'est son PTS.
 */
dts_derived: boolean, margin: number | null,
/**
 * Pourquoi la marge manque, ou ne se juge pas.
 */
margin_reason: TimingReason | null,
/**
 * L'image arrive après son décodage, au-delà de l'arrondi des horodatages, et sa marge se juge.
 */
late?: boolean,
/**
 * Octet du fichier où commence son PES (TS).
 */
pes: number | null,
/**
 * Octets de l'image.
 */
size: number,
/**
 * Son instant sur l'axe des courbes. `None` : analyse pas finie, image sans horodatage, ou DTS qui reculent
 * avant elle dans son tronçon.
 */
at?: number,
/**
 * Temps passé dans EB, de l'entrée de son premier octet à son retrait, d'après la passe des buffers ;
 * `None` : pas demandé (`TimingPictureRequest::eb_delay`), passe pas finie, pas d'EB,
 * `at` inconnu (famille `timing` coupée, DTS qui recule), séjour plus long que ce qui se relit, image
 * pas encore dans EB à l'instant de son décodage (`buf-eb-underflow`), ou média illisible.
 */
eb_delay: number | null, };

/**
 * Courbe sur la fenêtre.
 */
export type Series = { curve: CurveName, points: Array<SeriesPoint>,
/**
 * `None` : aucun point.
 */
stats: SeriesStats | null,
/**
 * CPB de la courbe `cpb`.
 */
cpb?: CpbTest | null,
/**
 * Fenêtre d'une seconde au plus : points exacts de la simulation, à relier par des droites. Un retrait en
 * donne deux au même instant : avant, puis après. Un point peut dépasser de chaque côté de la fenêtre.
 * Faux aussi pour une fenêtre courte que le média ne permet plus de relire (fichier réécrit) : tranches.
 */
exact?: boolean, };

/**
 * Point d'une série : valeurs extrêmes entre `t` et le point suivant.
 */
export type SeriesPoint = { t: number,
/**
 * `None`, comme `max` et `idx` : la courbe s'interrompt ici : rupture, ou plus d'une seconde sans
 * valeur. À grande échelle, un trou qui tient dans un point ou à cheval sur deux ne se voit pas ; une
 * rupture, toujours.
 */
min: number | null, max: number | null,
/**
 * Première image du point, en ordre de décodage.
 */
idx: number | null,
/**
 * Une rupture tombe à l'intérieur du point : ses valeurs mêlent deux tronçons. Le tracer relierait les deux
 * côtés, et il ne dit rien d'une image. Inconnu, donc absent, tant que l'analyse n'est pas finie.
 */
broken?: boolean, };

/**
 * Fenêtre demandée à `Engine::timing_series`.
 */
export type SeriesQuery = { video: number,
/**
 * Piste audio de la courbe `av` ; absente : celle de l'analyse. Une autre relance l'analyse.
 */
audio?: number | null, curves: Array<CurveName>, from: number,
/**
 * Exclu.
 */
to: number,
/**
 * Points qui portent des valeurs, au plus, par courbe : de 1 à `MAX_CURVE_POINTS`. Les points nuls des
 * interruptions s'y ajoutent, un au plus après chacun : jusqu'à deux fois plus en tout.
 */
points: number,
/**
 * CPB de la courbe `cpb` ; absent : le premier de [`TimingView::curves`].
 */
cpb?: CpbTest | null, };

/**
 * Chiffres clés d'une courbe sur la fenêtre, à une tranche de 100 ms près à ses bords.
 */
export type SeriesStats = { min: number, max: number,
/**
 * `None` : `no_slope` dit pourquoi, sauf pour un buffer, qui n'a jamais de pente.
 */
slope_ms_per_hour: number | null, no_slope?: NoSlope,
/**
 * Plus grande marche entre deux images voisines d'un même tronçon, avec son signe ; `None` : aucune image
 * jugée sur une partie de l'axe.
 */
max_step: number | null,
/**
 * Des images qui ne se jugent pas sont laissées de côté. Sur une partie de l'axe, seules celles que la
 * courbe montre comptent ; `TimingView::unjudged` les compte toutes.
 */
partial: boolean, };

/**
 * Pourquoi une courbe n'a pas de pente.
 */
export type NoSlope = "unfinished" | "unjudged" | "measured" | "short";

/**
 * Pourquoi une courbe manque, ou pourquoi une règle n'a pas jugé une image.
 */
export type TimingReason = "no_arrival" | "no_timestamps" | "too_few_pictures" | "variable_rate" | "no_audio" | "unknown_level" | "unknown_rate" | "encrypted" | "loss" | "not_copied" | "damaged" | "before_access" | "access_late" | "before_pcr" | "after_last_pcr" | "pcr_absent" | "clock_break" | "too_many_segments" | "no_stamp" | "unknown_duration" | "unknown_byte" | "second_field" | "picture24h" | "low_delay" | "trick_mode" | "backlog" | "no_schedule" | "before_buffering" | "buffering_late" | "hrd_delay" | "decoding_unit" | "unknown_size" | "stream_edge" | "sequence_edge" | "unreadable" | "unknown_refs" | "mixed_delays" | "removal_late" | "level_limit" | "nothing_declared" | "rate_too_high" | "buffer_too_large" | "unknown_schedule" | "several_cpbs" | "no_clock" | "extreme" | "dpb_too_large" | "no_rate" | "unknown_profile" | "mpeg1" | "maybe_still" | "no_hrd" | "no_sei" | "unknown_fill" | "start_lost" | "capture_start" | "before_pmt" | "near_pmt" | "other";

/**
 * Règles jugées par une analyse de timing : seuil et sous-familles.
 */
export type TimingRulesView = {
/**
 * 0 : les règles de seuil sont coupées.
 */
threshold_ms: number, timing: boolean, buffer: boolean, };

/**
 * Réponse de `Engine::timing_series`.
 */
export type TimingSeries = { from: number, to: number,
/**
 * Dans l'ordre demandé.
 */
series: Array<Series>,
/**
 * Une des analyses n'est pas finie : les courbes sont complètes jusqu'à cet instant. `None` : elles le
 * sont toutes.
 */
complete_to: number | null,
/**
 * Images de la fenêtre, avec les points exacts d'un buffer ([`Series::exact`]).
 */
pictures?: Array<PictureMark> | null, };

/**
 * Images qu'une règle n'a pas jugées, pour une raison.
 */
export type TimingUnjudged = {
/**
 * Identifiant du message de la règle.
 */
rule: string, why: TimingReason,
/**
 * Elle a jugé d'autres images.
 */
partial: boolean,
/**
 * Bord normal d'une capture prise en cours de diffusion : dit, mais n'empêche pas « conforme » si la
 * règle a jugé d'autres images. Exception, `tim-pts-missing` : même sans autre image jugée, car elle ne
 * vise que la première image du flux et celle qui suit une discontinuité, et une capture n'a souvent ni
 * l'une ni l'autre. Une autre règle doit alors avoir jugé quelque chose.
 */
edge: boolean,
/**
 * La règle est sans objet pour ces images : ce n'est ni une lacune, ni « conforme ».
 */
exempt: boolean,
/**
 * 0 : nombre inconnu (contenu tout chiffré : aucune image n'y a été trouvée ; `not_copied` : celles que la
 * copie locale n'a pas).
 */
count: number, };

/**
 * Vue de l'onglet Timing d'une vidéo (`Engine::timing_view`).
 */
export type TimingView = { video: number,
/**
 * La première est celle que l'analyse prend sans autre demande.
 */
audio: Array<AudioChoice>,
/**
 * Longueur de l'axe ; celle déjà calculée tant que l'analyse n'est pas finie.
 */
duration: number, breaks: Array<BreakView>, curves: Array<CurveInfo>,
/**
 * Défauts des deux analyses, dans l'ordre du temps : [`MAX_LISTED_EPISODES`] au plus, partagés entre les
 * règles, la pire valeur de chacune comprise ; `episodes_total` les compte tous, `groups` par règle.
 */
episodes: Array<EpisodeView>, episodes_total: number,
/**
 * Ensemble des règles des deux analyses : `error` ou `warning`, le pire défaut de celles qui sont finies ;
 * `ok`, tout ce qui se juge l'a été, sans défaut, aux bords normaux d'une capture près (si `rules.buffer`,
 * la passe des buffers est donc finie, selon ces règles) ; `pending`, analyse de timing pas finie ;
 * `not_applicable`, rien n'a été jugé, ou pas assez pour conclure : `buffers`, `buffers_rules`, `stale` et
 * `unjudged` disent pourquoi.
 */
verdict: Verdict,
/**
 * Règles de cette analyse : des réglages changés depuis se voient ici.
 */
rules: TimingRulesView, timing: PassState, buffers: PassState,
/**
 * Pourquoi l'analyse n'est pas partie (`timing` = `off`) ; absent sinon.
 */
timing_wait?: AnalysisWait | null,
/**
 * De même pour `buffers`. `remote_media` : elle relirait tout le média, donc jamais sans demande ;
 * `on_demand` : elle part à la première ouverture de l'onglet (`TimingViewRequest::opened`). Avec `buffers`
 * = `waiting`, `decode_mode` seul : elle partira après l'analyse du transport, ou tout de suite sur demande.
 */
buffers_wait?: AnalysisWait | null,
/**
 * `buffers` = `waiting` : tâche dont elle attend la fin, de cette session ou d'une autre ; absent si elle
 * n'attend qu'un fil libre.
 */
buffers_behind?: JobKind | null,
/**
 * Sous-familles de la passe des buffers, si ce ne sont plus celles de `rules` : la relancer applique les
 * réglages du moment. Absent sinon.
 */
buffers_rules?: BuffersRulesView | null,
/**
 * Défauts par règle, les plus graves puis les plus nombreux d'abord ; absent sans défaut.
 */
groups?: Array<EpisodeGroup> | null, unjudged: Array<TimingUnjudged>,
/**
 * Instant du premier point d'accès, s'il vient après plus de 10 s de flux ; `unjudged` compte alors les
 * images d'avant (`access_late`).
 */
first_access?: number | null,
/**
 * Aucune image n'est un point d'accès : toutes sont jugées quand même, `verdict` n'en dépend pas.
 */
no_access?: boolean,
/**
 * Le fichier a été réécrit depuis son ouverture : ces résultats ne sont plus les siens. Le rouvrir les
 * refait.
 */
stale: boolean, };

/**
 * Ordre des instants des images.
 */
export type PtsOrderName = "presentation" | "decode";

/**
 * Codec audio reconnu (`StreamKindName::Audio`, `TrackKindName::Audio`). `Ac4` n'est reconnu
 * que dans la PMT (aucune trame AC-4 n'est découpée : une piste AC-4 a `codec` absent).
 */
export type AudioCodecName = "aac_adts" | "aac" | "aac_latm" | "ac3" | "eac3" | "ac4" | "mpeg_audio";

/**
 * Nature d'une piste.
 */
export type TrackKindName = { "type": "audio", codec: AudioCodecName | null, } | { "type": "subtitles" } | { "type": "teletext" } | { "type": "scte35" } | { "type": "video_other" } | { "type": "data" };

/**
 * Unité d'une piste.
 */
export type UnitKindName = "audio_frame" | "pes" | "section";

/**
 * Origine de l'instant d'une unité.
 */
export type TimeKindName = "pts" | "derived" | "arrival" | "none";

/**
 * Règle de rattachement des unités d'une piste à une image.
 */
export type AlignRuleName = "overlap" | "last_at_or_before" | "starts_in";

/**
 * État de l'alignement d'une piste sur une image.
 */
export type AlignStatusName = { "type": "complete" } | { "type": "partial" } | { "type": "near_discontinuity", unaligned: number, };

/**
 * Pourquoi le début d'une image manque.
 */
export type LostWhyName = "slice_start" | "pes_start" | "nothing" | "capture_start" | "before_pmt";

/**
 * Unité horodatée d'une piste.
 */
export type UnitView = {
/**
 * Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
 */
pid: number,
/**
 * Rang de l'unité dans sa piste. `unit_idx` et `offset` sont des `number` en TypeScript :
 * exacts sous 2^53 (au-delà de tout fichier réel).
 */
unit_idx: number,
/**
 * Offset du paquet où elle commence.
 */
offset: number, size: number, kind: UnitKindName, time_kind: TimeKindName,
/**
 * Instant brut sur 33 bits (90 kHz) ; toujours absent pour un MP4/MOV.
 */
pts33: number | null,
/**
 * Instant brut d'un échantillon MP4/MOV dans le repère de sa piste (timescale de la piste,
 * liste d'édition appliquée, signé) ; absent pour un TS (champ omis : réponses d'un TS
 * inchangées). Affichage seulement.
 */
raw_time?: number | null,
/**
 * Durée en ticks de 90 kHz (trames audio).
 */
duration: number | null,
/**
 * Instant dans le repère de la vidéo choisie (celle de l'alignement demandé) ; `None` :
 * non alignée ou sans instant.
 */
time: number | null,
/**
 * Segment retenu dans le repère de la vidéo choisie.
 */
seg: number | null,
/**
 * Segment courant de la piste à l'extraction de l'unité.
 */
seg_hint: number, damaged: boolean, };

/**
 * Unités d'une piste rattachées à une image.
 */
export type TrackUnitsView = {
/**
 * Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
 */
pid: number, kind: TrackKindName,
/**
 * Unité de la piste, même sans unité dans l'image (une piste de données ID3 est faite de
 * PES, pas de sections).
 */
unit: UnitKindName, rule: AlignRuleName, status: AlignStatusName, units: Array<UnitView>,
/**
 * Unités sans instant qui peuvent tomber dans l'image.
 */
unplaced: number, };

/**
 * « Une image et tout ce qui l'accompagne » (`Engine::alignment`) : unités des autres pistes
 * du programme.
 */
export type Alignment = { video: number, pres_idx: number,
/**
 * `Decode` (ES brut) : `time` et `duration` sont une clé interne et son pas, jamais un
 * horodatage à présenter.
 */
order: PtsOrderName,
/**
 * Instant de l'image dans le repère de l'index (ticks de 90 kHz). 0, sans objet, comme `duration`, si
 * `pts_unknown`.
 */
time: number, duration: number,
/**
 * Image perdue dont le PTS n'a pas pu être déduit ; absent : faux.
 */
pts_unknown?: boolean,
/**
 * L'image porte des sous-titres CEA-608/708.
 */
captions: boolean,
/**
 * Le début de l'image est perdu et son instant n'est pas lu : aucune unité ne lui est rattachée, et
 * pourquoi.
 */
start_lost?: LostWhyName, tracks: Array<TrackUnitsView>, };

/**
 * État d'une analyse enregistrée.
 */
export type RunState = "running" | "complete" | "cancelled" | "failed";

/**
 * Analyse que la réponse reflète : la dernière lancée par la session pour ce genre.
 *
 * `run == 0` : analyse demandée mais pas encore commencée (tâche en attente de l'index, de la
 * passe en cours ou de l'arrêt de l'analyse qu'elle remplace) ; les listes de la réponse sont
 * alors vides, comme tant que la ligne de l'analyse n'est pas validée en base (`Running`,
 * `bytes_done == 0`).
 */
export type AnalysisRef = { kind: AnalysisKind, run: number, state: RunState, bytes_done: number, bytes_total: number,
/**
 * Tâche qui l'a lancée.
 */
job: JobId | null, };

/**
 * État d'une analyse pour la session (`Engine::analyses`).
 */
export type AnalysisStatus = { kind: AnalysisKind,
/**
 * Disponible pour ce format (TS : les trois ; ES brut : `Syntax` seule).
 */
available: boolean,
/**
 * Dernière analyse lancée par la session (état relevé par sa tâche, sans lire la base).
 */
current: AnalysisRef | null,
/**
 * Lancement automatique retenu pour cette session ; `None` tant que la décision n'est pas
 * prise (index pas fini, ou mode de décodage pas encore connu).
 *
 * Depuis M8e, propre à chaque genre : le contrôle vidéo (`Syntax`) n'attend pas le mode de
 * décodage.
 */
auto: boolean | null,
/**
 * Ajout v1 (M8e, Tâche 12) : pourquoi l'analyse attend une demande (`Engine::start_analysis`) ;
 * absent tant que la décision n'est pas prise, si elle a été lancée ou si elle n'est pas
 * disponible.
 */
wait?: AnalysisWait | null, };

/**
 * Pourquoi une analyse disponible n'a pas été lancée seule.
 */
export type AnalysisWait = "remote_media" | "on_demand" | "software_decoding" | "conformance_off" | "no_rule" | "index_incomplete" | "decode_mode";

/**
 * État de chaque genre d'analyse (`Engine::analyses`), dans l'ordre `Tr101290`, `Bitrate`, `Syntax`,
 * `Manifest` (session OTT seulement), `Timing` et `Buffers` (de la vidéo choisie).
 */
export type Analyses = { analyses: Array<AnalysisStatus>,
/**
 * Ajout v1 (M8e) : contrôle de conformité de chaque vidéo, dans l'ordre du fichier ; absent sans vidéo.
 */
videos?: Array<VideoCheck> | null,
/**
 * Ajout v1 (M8f) : dernière analyse de timing demandée pour chaque vidéo, choisie ou non ; absent sans
 * aucune. Lire `timing_view` d'une vidéo listée ne lance rien.
 */
timings?: Array<TimingJob> | null,
/**
 * Ajout v1 (M8f) : de même, dernière passe des buffers demandée pour chaque vidéo.
 */
buffers?: Array<TimingJob> | null, };

/**
 * Tâches créées par `Engine::start_analysis`, une par genre demandé, dans l'ordre de la demande.
 */
export type StartedAnalyses = { jobs: Array<JobId>, };

/**
 * Analyse de timing, ou des buffers, demandée pour une vidéo.
 */
export type TimingJob = { video: number, job: JobId, };

/**
 * Code normatif d'un indicateur TR 101 290 (« 1.1 » … « 2.6 », « 2.3a », « 2.3b ») : identifiant
 * non traduit, union de chaînes en TypeScript.
 */
export type TrIndicatorCode = "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "2.1" | "2.2" | "2.3a" | "2.3b" | "2.4" | "2.5" | "2.6";

/**
 * Priorité TR 101 290 : sous-famille des messages de la famille `tr101290` (`p1`, `p2`).
 */
export type TrPriority = "p1" | "p2";

/**
 * État d'un indicateur TR 101 290.
 */
export type IndicatorStateName = "pending" | "correct" | "not_evaluable" | "warning" | "error" | "disabled";

/**
 * État d'un indicateur sur un PID, un programme ou le flux.
 */
export type IndicatorRow = { indicator: TrIndicatorCode, pid: number | null, program: number | null, state: IndicatorStateName,
/**
 * Contrôles faits (créneaux évalués).
 */
checks: number,
/**
 * Débit moyen mesuré par 2.4, en bit/s.
 */
mean_bps: number | null, };

/**
 * Position d'une occurrence.
 */
export type OccurrenceRef = {
/**
 * Numéro du paquet (rang dans le fichier, à partir de 0).
 */
packet: number,
/**
 * Offset de l'octet 0x47 du paquet.
 */
offset: number,
/**
 * Instant d'arrivée, en ticks de 27 MHz.
 */
arrival: number | null,
/**
 * Image de la vidéo par défaut du programme où l'analyse a situé l'occurrence (celui de
 * son PID, à défaut le premier de la PAT en vigueur à cet instant) qui contient sa position
 * (comme `ReportRow::frame`) ; `None` sans image situable.
 */
frame: FrameRef | null, };

/**
 * Résumé d'un (indicateur, PID) : total exact (hors sourdine), première et dernière occurrence.
 */
export type SummaryRow = { indicator: TrIndicatorCode, pid: number | null, total: number, first: OccurrenceRef, last: OccurrenceRef, };

/**
 * Un indicateur sur les PID de la requête, tous réunis : la ligne du tableau de bord.
 */
export type IndicatorView = { indicator: TrIndicatorCode,
/**
 * Priorité de la norme (section du tableau de bord).
 */
priority: TrPriority,
/**
 * Pire état de ses lignes `states` (`IndicatorState::worst` : `Disabled` l'emporte, puis
 * `Error` > `Warning` > `NotEvaluable` > `Correct` > `Pending`) ; `Disabled` aussi quand
 * l'indicateur est désactivé et que le filtre de PID écarte sa ligne sans PID. Sans aucune
 * ligne (jamais contrôlé sur ces PID) : `None` (sans objet pour ces PID) seulement si
 * l'analyse est `Complete` ; `Pending` sinon (en cours, annulée ou en échec : le fichier n'a
 * pas été lu en entier).
 */
state: IndicatorStateName | null,
/**
 * Occurrences de ses résumés réunis (somme des `SummaryRow::total`).
 */
total: number,
/**
 * Première occurrence (plus petit numéro de paquet de ses résumés) ; `None` sans occurrence.
 */
first: OccurrenceRef | null,
/**
 * Dernière occurrence (plus grand numéro de paquet de ses résumés) ; `None` sans occurrence.
 */
last: OccurrenceRef | null, };

/**
 * Tableau de bord TR 101 290 : états des indicateurs (clés périmées filtrées, lignes sans PID
 * gardées) et résumés.
 */
export type TrDashboard = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier.
 */
analysis: AnalysisRef | null, states: Array<IndicatorRow>, summary: Array<SummaryRow>,
/**
 * Les 13 indicateurs, dans l'ordre de la norme, chacun sur les PID de la requête réunis
 * (vide sans analyse TR lancée).
 */
indicators: Array<IndicatorView>,
/**
 * Les réglages `[tr101290]` ont changé depuis que l'analyse a été lancée, et elle ne repart pas seule :
 * elle retéléchargerait le média. Une demande (`Engine::start_analysis`) la relance ; absent : faux.
 */
outdated?: boolean, };

/**
 * Histogramme des occurrences de l'indicateur `indicator` (sur `pid` et `pids` réunis, ou tous les
 * PID si aucun n'est donné) le long
 * du fichier, en octets : les `buckets` découpent `[offset_from, offset_to)` (de la 1re synchro
 * à la fin du fichier) en parts contiguës, par offset croissant. L'histogramme est tenu sur
 * 1 024 tranches égales de cette étendue ; la part `i` sur `n` en somme les tranches
 * `⌊i × 1024 / n⌋` à `⌊(i + 1) × 1024 / n⌋` exclue.
 */
export type TrHistogram = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier (`buckets` vide).
 */
analysis: AnalysisRef | null,
/**
 * Indicateur de la requête.
 */
indicator: TrIndicatorCode, pid: number | null,
/**
 * `pids` de la requête (les parts somment les occurrences de `pid` et de `pids` réunis).
 */
pids: Array<number>, offset_from: number, offset_to: number, buckets: Array<number>, };

/**
 * Informations PCR d'un PID sur un groupe de tranches de 100 ms d'arrivée.
 */
export type PcrInfoRowView = { pid: number,
/**
 * Tranche (arrivée / 100 ms) du groupe.
 */
slice: number,
/**
 * Débit moyen (pente de la droite de la dernière minute), en bit/s.
 */
mean_bps: number,
/**
 * Écarts extrêmes à cette droite, en ns, signés.
 */
dev_min_ns: number, dev_max_ns: number,
/**
 * PCR jugés.
 */
pcrs: number, };

/**
 * Informations PCR d'un PID.
 */
export type PcrInfo = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier (`rows` vide).
 */
analysis: AnalysisRef | null, pid: number, rows: Array<PcrInfoRowView>, };

/**
 * Débits d'un PID.
 */
export type PidRateView = { pid: number, packets: number,
/**
 * Part en paquets (somme des parts = 1).
 */
share: number,
/**
 * `share × mux_bps` ; `None` sans base de temps.
 */
mean_bps: number | null,
/**
 * Extrêmes sur la fenêtre glissante ; `None` sans base de temps ou sans tranche.
 */
min_bps: number | null, max_bps: number | null, };

/**
 * Débits de l'analyse de débits.
 */
export type BitrateStats = {
/**
 * `None` : aucune analyse de débits lancée pour ce fichier.
 */
analysis: AnalysisRef | null, total_packets: number,
/**
 * Débit du multiplex ; `None` sans base de temps.
 */
mux_bps: number | null,
/**
 * Par PID croissant.
 */
pids: Array<PidRateView>, };

/**
 * Débit moyen d'un PID sur un point de la série.
 */
export type PidBpsView = { pid: number, bps: number, };

/**
 * Point de la série des débits : tranches de 100 ms d'arrivée (arrivée / 100 ms)
 * `[slice_from, slice_to)`.
 */
export type SeriesPointView = { slice_from: number, slice_to: number,
/**
 * Premier paquet du groupe (ou, groupe vide, de la première tranche qui suit).
 */
offset: number, packet: number,
/**
 * Débit moyen de chaque PID demandé, par PID croissant.
 */
bps: Array<PidBpsView>,
/**
 * Débit du multiplex sur le groupe.
 */
total_bps: number,
/**
 * Image de la piste `video` de la requête qui contient `offset` (par la vidéo par défaut
 * de son programme ; index fini, la dernière image contient tout ce qui la suit) ; `None`
 * sans `video` demandée, piste qui n'est la vidéo par défaut d'aucun programme, position
 * avant sa première image, ou pas encore indexée (`frame_pending`).
 */
frame: FrameRef | null,
/**
 * `frame` est `None` parce que la position n'est pas encore indexée, l'indexation étant en
 * cours : l'image se saura quand elle avancera. Jamais vrai une fois l'indexation finie
 * (complète : la dernière image contient la fin du fichier ; annulée ou en échec : `frame`
 * reste `None`).
 */
frame_pending: boolean, };

/**
 * Série du graphe des débits (au plus `MAX_SERIES_POINTS` points).
 */
export type BitrateSeries = {
/**
 * `None` : aucune analyse de débits lancée pour ce fichier (`points` vide).
 */
analysis: AnalysisRef | null, points: Array<SeriesPointView>, };

/**
 * Compteurs du rapport sous les analyses courantes (`Engine::report_counts`, sous un filtre) :
 * messages enregistrés par gravité, occurrences en sourdine (`muted`, 0 sous une recherche plein
 * texte). Sous le filtre vide, ceux que relève le suivi d'une analyse (`Event::ReportCounts`),
 * relus après un `Event::Resync`.
 */
export type ReportCounts = { errors: number, warnings: number, infos: number, muted: number,
/**
 * Analyses comptées : l'indexation (0) et l'analyse courante de chaque genre, par numéro
 * croissant (comme `ReportPage::runs`).
 */
runs: Array<number>, };

/**
 * Famille d'un message.
 */
export type FamilyName = "file" | "transport" | "video" | "decode" | "tr101290" | "syntax" | "hls" | "mp4" | "dash";

/**
 * PID retenu par un filtre.
 */
export type PidFilter = { "type": "pid", pid: number, } | { "type": "none" };

/**
 * Filtre du rapport : chaque liste vide ne filtre pas ; les critères se combinent par ET, les
 * valeurs d'une même liste par OU. `text` : recherche dans le texte rendu dans la langue des
 * réglages (mots en préfixe, par ET, accents ignorés). Toujours restreint aux analyses
 * courantes (l'indexation et la dernière analyse de chaque genre). Champ absent du JSON : sa
 * valeur par défaut (liste vide, pas de texte).
 */
export type ReportFilter = { severities?: Array<Severity>, families?: Array<FamilyName>, sub_families?: Array<string>, pids?: Array<PidFilter>,
/**
 * Identifiants Fluent.
 */
ids?: Array<string>, text?: string | null,
/**
 * Ajout v1 (M8a, Tâche 17c, UI.MANIFEST.01) : messages de cette ligne de cette playlist
 * seulement (ceux dont `ReportRow::manifest` la désigne). Les compteurs gardent la sourdine
 * de la ligne (`muted` : ses occurrences non enregistrées ; groupes : `total` les compte) :
 * enregistrés plus en sourdine égalent le compteur de la ligne dans `ManifestLine`.
 */
manifest?: ManifestPos | null, };

/**
 * Début d'une page.
 */
export type ReportFrom = { "type": "start" } | { "type": "end" } | { "type": "after", seq: number, } | { "type": "before", seq: number, } | { "type": "row", row: number, };

/**
 * Image d'un message : `decode_idx` dans la piste `video` (identifiant des requêtes d'image) ;
 * `pres_idx` tant que l'image n'est pas publiée : `None`.
 */
export type FrameRef = { video: number, decode_idx: number, pres_idx: number | null, };

/**
 * Cause d'une occurrence TR 101 290.
 */
export type CauseRef = { "type": "indicator", indicator: TrIndicatorCode, packet: number, } | { "type": "transport_loss", packet: number, };

/**
 * Nature d'un [`SegmentUnit`].
 */
export type SegmentUnitKind = "segment" | "fragment";

/**
 * Segment d'une position MP4 : segment d'une variante (numéro de séquence de sa table) ou
 * fragment d'un fMP4 local (`sequence_number` de son `mfhd`, sinon son rang), comme dans la
 * table des segments. DASH : `$Number$`, sinon `$Time$`, sinon rang dans sa Period (à partir de
 * 0), avec la Period.
 */
export type SegmentUnit = { kind: SegmentUnitKind, number: number,
/**
 * Ajout v1 (M8d, DASH) : Period du segment (rang à partir de 0).
 */
period?: number | null, };

/**
 * Position d'un message MP4 dans l'arbre des boîtes (MP4.CHECK.01) : chemin de la boîte en
 * cause (« `moov/trak[1]/mdia/minf/stbl/stsz` », rangs entre crochets quand ils sont non nuls)
 * et son offset. Le segment éventuel est celui de `ReportRow::segment` (son rang), jamais répété
 * ici ; `unit` en donne le numéro à montrer.
 */
export type BoxPosView = { path: string,
/**
 * Offset de la boîte : relatif au début du segment de `ReportRow::segment` s'il y en a un,
 * absolu sinon.
 */
offset: number,
/**
 * Ajout v1 (M8b, Tâche 19) : segment de `ReportRow::segment` tel qu'il se montre
 * (« seg. 392 + 0x9C », « fragment 4 + 0x9C ») ; absent avec `ReportRow::segment`.
 */
unit?: SegmentUnit, };

/**
 * Ligne du rapport.
 */
export type ReportRow = {
/**
 * Identifiant du message (croissant dans l'ordre d'arrivée, avec des trous).
 */
seq: number,
/**
 * Analyse du message (0 : indexation).
 */
run: number, severity: Severity, family: FamilyName, sub_family: string,
/**
 * Indicateur TR 101 290 d'un message de cette famille ; `None` pour les autres messages
 * (et les informations TR). Identifiant, pas texte à afficher.
 */
indicator: TrIndicatorCode | null,
/**
 * Priorité de `indicator` (la sous-famille `sub_family` de la ligne, typée) ; `None` avec
 * lui.
 */
tr_priority: TrPriority | null,
/**
 * Colonne « Image » ; `None` pour un message global ou une position sans image.
 */
frame: FrameRef | null,
/**
 * Colonne « Position » : octet du fichier.
 */
offset: number | null,
/**
 * Colonne « Description ».
 */
description: MsgRef, pid: number | null,
/**
 * Numéro du paquet (rang dans le fichier, à partir de 0).
 */
packet: number | null, program: number | null,
/**
 * Instant d'arrivée, en ticks de 27 MHz. Toute heure d'arrivée est **estimée** d'après les
 * PCR (l'outil n'en lit aucune dans le fichier) : voir `RootInfo::TransportStream.arrival`.
 */
arrival: number | null, cause: CauseRef | null,
/**
 * Présent si le **contrôle** qui a levé ce message dépend de l'heure d'arrivée (1.3, 1.5,
 * 1.6, 2.6, 2.3a, 2.5) : il dit l'origine de cette heure, aujourd'hui toujours estimée
 * d'après les PCR (`RootInfo::TransportStream.arrival`). Absent si le contrôle n'en dépend
 * pas, même quand `arrival` est renseigné (cette heure-là est estimée elle aussi, mais le
 * verdict ne la lit pas) ; absent aussi d'un 2.6 confirmé sans aucune base de temps
 * (RPT.ARRIVAL.01, ajout v1).
 */
arrival_source?: ArrivalSource,
/**
 * Ajout v1 (M8a, RPT.POS.01) : segment de la variante (rang dans la table) du message,
 * d'après sa position ou son paramètre `segment` ; absent hors OTT.
 */
segment?: number,
/**
 * Ajout v1 (M8a, RPT.POS.01) : playlist et ligne d'un message de manifeste (paramètres
 * `playlist` et `line`).
 */
manifest?: ManifestPos,
/**
 * Ajout v1 (M8b, MP4.CHECK.01) : boîte d'un message MP4 (paramètre de contexte `box` et
 * position du message) ; colonne Position « chemin @ 0x… » ou « seg. n + 0x… ».
 */
box_pos?: BoxPosView,
/**
 * Ajout v1 (M8f) : clé Fluent de la piste de solution, sans paramètre ; absente si le message n'en a
 * pas.
 */
hint?: string, };

/**
 * Page du rapport.
 */
export type ReportPage = {
/**
 * Par `seq` croissant.
 */
rows: Array<ReportRow>,
/**
 * Lignes sous le filtre.
 */
total: number,
/**
 * Rang de la 1re ligne, pour `Start` et `Row`.
 */
first_row: number | null,
/**
 * Analyses dont viennent les lignes : l'indexation (0) et l'analyse courante de chaque
 * genre, par numéro croissant.
 */
runs: Array<number>, };

/**
 * Groupe de messages d'une même clé `(id, pid)` (RPT.GROUP.01) : gravité et famille de sa
 * première occurrence ; `stored` messages enregistrés sur `total` occurrences (sourdine) ;
 * `first_seq` : premier message enregistré (où naviguer), `None` si tous sont en sourdine.
 */
export type ReportGroup = { id: string, pid: number | null, severity: Severity, family: FamilyName, stored: number, total: number, first_seq: number | null, };

/**
 * Groupes du rapport (`Engine::report_groups`) : les `MAX_GROUPS` premiers par première
 * occurrence.
 */
export type ReportGroups = { groups: Array<ReportGroup>,
/**
 * D'autres groupes suivent, au-delà de `MAX_GROUPS`.
 */
truncated: boolean,
/**
 * Analyses dont viennent les groupes (comme `ReportPage::runs`).
 */
runs: Array<number>, };

/**
 * Messages de l'image `decode_idx` de la piste `video` (`Engine::report_of_frame`, rappelées
 * comme dans les autres réponses par image), par `seq` : exactement ceux dont `ReportRow::frame`
 * est cette image (rattachés à l'image, ou situés par leur seule position dans un programme
 * dont `video` est la vidéo par défaut).
 */
export type ReportOfFrame = { video: number, decode_idx: number, rows: Array<ReportRow>,
/**
 * D'autres messages de l'image suivent, au-delà de `limit`.
 */
more: boolean, };

/**
 * Langue d'un rendu Fluent côté moteur (recherche, exports texte).
 */
export type Locale = "fr" | "en";

/**
 * Format d'un export.
 *
 * `csv` : CSV machine, UTF-8 sans BOM, séparateur `,`, fin de ligne `\n`, point décimal, aucune
 * date ; octet pour octet le même en toute langue. En-tête : `seq`, `run`, `severity`,
 * `family`, `sub_family`, `video`, `decode_idx`, `offset`, `pid`, `packet`, `program`,
 * `arrival_s`, `id`, `params`, `arrival_source` (séparés par `,`). `arrival_s` : toute heure
 * d'arrivée est estimée d'après les PCR. `arrival_source`, ajoutée en dernier : `estimated` si
 * le contrôle du message dépend de cette heure (estimée), vide sinon (voir
 * `ReportRow::arrival_source`). Le texte d'un TS dit l'origine de l'heure d'arrivée dans son
 * en-tête. `severity` et `family` : noms du contrat ;
 * `video` et `decode_idx` : image du message ; `arrival_s` : secondes, 9 décimales. `params` :
 * `nom=valeur` séparés par `;`, noms triés ; les noms sont ceux du catalogue (`[a-z0-9_-]`) ;
 * dans une valeur, `%`, `;` et `=` sont encodés en `%25`, `%3B` et `%3D` (découper sur `;`,
 * puis sur le premier `=`, puis décoder). Champ absent : vide ; champ qui contient `,`, `"`
 * ou un saut de ligne : entre guillemets, guillemet doublé.
 *
 * `text` : texte lisible dans la langue `lang` : quatre lignes d'en-tête (fichier, date UTC,
 * filtre, compteurs), une ligne vide, les titres des six colonnes du rapport, puis une ligne
 * par message, colonnes séparées par une tabulation : Type, Famille, Sous-famille, Image
 * (`pres_idx`, numéro de l'image dans l'ordre de présentation, celui de la navigation ; « — »
 * sans image ou tant que l'image n'est pas publiée), Position (octet, « — » si absente),
 * Description rendue (tabulations et sauts de ligne remplacés par des espaces).
 */
export type ExportFormat = "csv" | "text";

/**
 * Export du rapport demandé à `Engine::export_report`.
 */
export type ReportExport = {
/**
 * Chemin absolu du fichier à écrire. Il est remplacé une fois l'export réussi, s'il existe :
 * un fichier (même en lecture seule : seul le droit d'écrire dans le dossier compte) ou un
 * lien symbolique (le lien est remplacé par le fichier, sa cible n'est pas touchée). Un
 * dossier est refusé (`Io { kind: "is_directory" }`), le contenu ouvert aussi, par quelque
 * chemin ou lien que ce soit (`Io { kind: "opened_media" }`). Annulé ou en échec, l'export
 * ne touche pas ce chemin.
 */
path: string, format: ExportFormat,
/**
 * Filtre du rapport (celui de l'écran) ; absent : tous les messages des analyses
 * courantes.
 */
filter?: ReportFilter,
/**
 * Langue du texte ; absente : celle des réglages (`ui.language`). Sans effet sur le CSV.
 */
lang?: Locale | null, };

/**
 * Réponse de `Engine::export_report` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
 * progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
 */
export type ExportReport = { job: JobId, };

/**
 * Vue dont le contenu est exporté par `Engine::export_view` : les données de la requête de la
 * vue (`structure`, `syntax_frame`, `frame_data`, `tr_dashboard`, `bitrate_stats`), mêmes
 * paramètres, mêmes erreurs.
 *
 * `csv` : mêmes règles d'écriture que l'export du rapport (voir `ExportFormat`) ; nombres
 * entiers en décimal ; énumérations par leur nom du contrat ; champ absent : vide. Colonnes :
 * - `structure` : `depth`, `id`, `kind`, `pid`, `program`, `stream_type`, `codec`, `state`,
 *   `errors`, `warnings` ; un nœud par ligne, parent avant enfants (`depth` 0 : racine).
 *   `kind` : nature du nœud (`NodeKind` : `transport_stream`, `pat`, `program`…), pour un
 *   flux sa nature (`StreamKindName` : `video`, `audio`…) ; les deux ensembles de noms sont
 *   disjoints, `kind` dit donc à lui seul de quelle sorte est la ligne. `pid` : PID du flux,
 *   PID de la PMT d'un programme ; `program` : numéro du programme, hérité par ses flux ;
 *   `codec` : `CodecName`, ou `AudioCodecName` d'un flux audio.
 * - `syntax_tree` : `tree`, `unit`, `depth`, `name`, `idx`, `bit_offset`, `bit_len`, `value`,
 *   `interp`, `fault_id`, `fault_clause` ; un nœud par ligne, arbre de gauche puis arbre de
 *   droite. `tree` : `active` (jeux en vigueur) ou `picture` (unités de l'image) ; `unit` : rang
 *   de l'unité dans son arbre ; `idx` : indices de l'élément (`[2][0]`) ; `value` : entier
 *   (drapeau `0` ou `1`), `opaque`, vide pour un groupe ; `interp` : nom normatif, ou identifiant
 *   du message suivi de `;nom=valeur` (valeurs encodées comme `params`) ; `fault_id`,
 *   `fault_clause` : identifiant et clause de la règle violée.
 * - `frame_data` : `scope`, `key`, `value`. `key` : chemin du champ dans `FrameData`, `.`
 *   entre deux noms ; `scope` : `picture` (clés `video`, `entry.*`, `size`, `poc`, `pic.*`) ou
 *   `sequence` (clés `sequence.*`, si la séquence est connue). Rapports `num:den` ; code
 *   temporel `HH:MM:SS:FF` (`;` avant les images en sautant des images) ; listes séparées par
 *   `;` ; `entry.rap` : étiquette de `RapName` (`none`, `idr`, `cra`, `bla`, `recovery`,
 *   `intra`), suivie pour `intra` de la ligne `entry.rap.closed_gop` (`0` ou `1`). Grilles des
 *   tranches et tiles non exportées.
 * - `tr_summary` : `indicator`, `pid`, `program`, `state`, `checks`, `total`, `first_packet`,
 *   `first_offset`, `last_packet`, `last_offset` ; une ligne par état d'indicateur, avec le
 *   résumé de son couple (indicateur, PID), puis les résumés sans état (`program` : celui
 *   d'un état du même PID, vide s'il n'y en a pas).
 * - `bitrates` : `pid`, `packets`, `share`, `mean_bps`, `min_bps`, `max_bps` ; 1re ligne : le
 *   multiplex (`pid` vide, `share` 1, débit du multiplex), puis un PID par ligne. `share` :
 *   6 décimales ; débits : 3 décimales ; point décimal.
 * - `timing` : `decode_index`, `picture_type`, `arrival_ms`, `dts_ms`, `pts_ms`, `margin_ms`,
 *   `cadence_gap_ms`, `av_gap_ms`, puis une colonne par buffer ; une ligne par image de la fenêtre,
 *   en ordre de décodage. `arrival_ms` (dernier octet), `dts_ms` (le PTS, si l'image ne porte pas de
 *   DTS) et `pts_ms` : repère des horodatages du flux (`PictureTiming`) ; écarts : ceux des courbes,
 *   même là où aucune règle ne juge. `arrival_ms` et `margin_ms` sont vides là où l'arrivée n'est
 *   qu'estimée : avant le premier PCR, après le dernier, à travers une perte ou un saut non annoncé ; et
 *   là où un saut d'horloge ou une perte sépare le DTS du dernier octet : ils n'ont plus la même base.
 *   Millisecondes, 6 décimales. Buffers : remplissage que le modèle donne juste avant le retrait de
 *   l'image, jamais interpolé ; vide pour une image qu'il n'a pas simulée, ou qu'il ne retire pas à
 *   son instant de décodage (image en retard d'un TS ou d'un VBV à faible délai, ou sans instant sûr),
 *   et tant que le contenu du buffer est inconnu : VBV sans `vbv_delay` (0xFFFF) pris en route, au début
 *   d'un TS, après une perte ou après un intervalle inconnu (ainsi après la première image), jusqu'à ce
 *   qu'il soit forcément plein. `tb_bits`, `mb_bits`, `eb_bits`, `cpb_nal_0_bits` (HRD NAL ou VCL, rang
 *   du CPB), `vbv_bits`, `dpb_pictures` ; suffixe `_estimated` d'une estimation : `cpb_bits_estimated` (sans HRD), et `cpb_nal_0_bits_estimated` d'un MP4, qui ne
 *   garde pas la taille d'origine des images (le CPB VCL, lui, n'en dépend pas).
 *   Champ vide : sans objet ou inconnu, jamais 0 ; ainsi des buffers que la passe n'a pas simulés.
 *
 * `text` : les mêmes lignes dans la langue `lang` : deux lignes d'en-tête (vue et fichier, date
 * UTC), une ligne vide, les titres des colonnes, puis une ligne par ligne du CSV, colonnes
 * séparées par une tabulation ; titres et valeurs d'énumération rendus par Fluent, noms
 * d'éléments de norme non traduits, arbres indentés de deux espaces par niveau (sans colonne
 * `depth`), nombres décimaux avec le séparateur de la langue, valeur absente « — ».
 *
 * Le texte de `timing` fait exception : ce sont les défauts de la vidéo entière, un par ligne, chacun avec son
 * message et sa piste de solution. Son en-tête dit aussi ce qui n'a pas été contrôlé, et pourquoi.
 */
export type ExportedView = { "type": "structure" } | { "type": "syntax_tree", video: number, decode_idx: number, } | { "type": "frame_data", video: number, decode_idx: number, } | { "type": "tr_summary", pids?: Array<number>, } | { "type": "bitrates", window_ms: number, } | { "type": "timing", video: number,
/**
 * Piste audio de `av_gap_ms` ; absente : celle de l'analyse.
 */
audio?: number | null,
/**
 * Fenêtre de l'axe du CSV, en ticks de 27 MHz : début compris, fin exclue ; absents : tout.
 */
from?: number | null, to?: number | null, };

/**
 * Export du contenu d'une vue demandé à `Engine::export_view`.
 */
export type ViewExport = {
/**
 * Chemin absolu du fichier à écrire, aux mêmes règles que `ReportExport::path`.
 */
path: string, format: ExportFormat, view: ExportedView,
/**
 * Langue du texte ; absente : celle des réglages (`ui.language`). Sans effet sur le CSV.
 */
lang?: Locale | null, };

/**
 * Réponse de `Engine::export_view` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
 * progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
 */
export type ExportView = { job: JobId, };

/**
 * Image choisie d'un export de diagnostic.
 */
export type DiagnosticPicture = { video: number, pres_idx: number, };

/**
 * Export de diagnostic demandé à `Engine::export_diagnostic` : un texte à envoyer pour étudier un
 * défaut. Aucun nom réel n'y est écrit (fichier, dossier, machine, URL, service…) : des noms
 * fabriqués les remplacent.
 */
export type DiagnosticExport = {
/**
 * Chemin absolu du fichier à écrire, aux mêmes règles que `ReportExport::path`.
 */
path: string,
/**
 * Image dont les paquets, l'index et le décodage sont décrits, en plus du début du fichier.
 */
picture?: DiagnosticPicture | null,
/**
 * Langue de l'en-tête et des titres ; absente : celle des réglages (`ui.language`). Le reste du
 * fichier est le même en toute langue.
 */
lang?: Locale | null, };

/**
 * Réponse de `Engine::export_diagnostic` : la tâche de fond qui écrit le fichier (`JobKind::Export`,
 * progression, annulation ; `job_result` de la tâche finie : `JobResult::Unit`).
 */
export type ExportDiagnostic = { job: JobId, };

/**
 * Genre d'échec réseau (`ApiError::Io.net`).
 */
export type NetErrorName = "unreachable" | "timeout" | "status" | "certificate" | "protocol" | "too_large" | "cancelled" | "refused" | "not_copied" | "not_copied_pending" | "not_copied_not_media" | "not_copied_unreadable" | "not_copied_place" | "not_copied_uncopiable" | "copy_altered";

/**
 * Échec réseau d'une ouverture ou d'une lecture (`ApiError::Io.net`).
 */
export type NetFailure = { kind: NetErrorName,
/**
 * Statut HTTP pour `status`.
 */
status: number | null,
/**
 * URL entière (identifiants et chaîne de requête compris).
 */
url: string, };

/**
 * Réglages du réseau (NET.HTTP.04, NET.TLS.01, NET.TLS.02) : valent pour l'ouverture suivante
 * (le client HTTP est reconstruit à chaque ouverture).
 */
export type NetworkSettings = {
/**
 * Délai de connexion, TLS compris (ms), de 100 à 60 000.
 */
connect_timeout_ms: number,
/**
 * Délai de chaque lecture (ms), de 500 à 120 000.
 */
read_timeout_ms: number,
/**
 * Reprises après une erreur réseau ou un 5xx, de 0 à 5.
 */
retries: number,
/**
 * Fichier PEM d'autorités ou de certificat de serveur, ajoutés à ceux du système.
 */
ca_file?: string | null,
/**
 * Ignorer les erreurs de certificat (désactivé par défaut) : chaque hôte ouvert malgré une
 * erreur laisse `Event::TlsInsecure` et un avertissement `net-tls-insecure` au rapport.
 */
insecure_tls: boolean, };

/**
 * Réglages de l'espace de travail (WORK.MAX.01).
 */
export type WorkspaceSettings = {
/**
 * Taille maximale des bases et du cache des segments de l'instance (Mio), de 1 024 à
 * 1 048 576 ; appliquée aussitôt.
 */
max_size_mib: number, };

/**
 * Réglages des sources OTT.
 */
export type OttSettings = {
/**
 * Reconstituer les segments non listés d'une playlist en direct (HLS.RECON.04).
 */
reconstruct: boolean,
/**
 * Tolérance de l'alignement des segments entre variantes (ms) ; 0 : automatique
 * (demi-durée d'image). Ne touche pas l'alignement des pistes d'un programme sur une image.
 */
align_tolerance_ms: number, };

/**
 * Réglages des contrôles MP4 (M8c).
 */
export type Mp4Settings = {
/**
 * Tolérance des débits déclarés (`btrt`, `esds`) contre les débits mesurés, en % ; 1 à 100 ;
 * lue à l'ouverture d'un fichier (un fichier déjà ouvert garde celle de son ouverture).
 */
bitrate_tolerance_pct: number, };

/**
 * Contrôles de conformité vidéo (M8e) : quand ils tournent, et lesquels. Un changement vaut pour le
 * contrôle suivant ; la fiche d'une vidéo dit celui qui a tourné.
 */
export type ConformanceSettings = {
/**
 * Contrôler dès l'ouverture, sans attendre le mode de décodage (sauf `analysis.launch` =
 * `on_demand`, ou un média à télécharger). Faux : à la demande ; la syntaxe seule suit alors
 * `analysis.launch`.
 */
auto: boolean,
/**
 * Ordre et présence des unités.
 */
order: boolean,
/**
 * Outils et drapeaux du profil déclaré.
 */
profile: boolean,
/**
 * Limites du niveau déclaré.
 */
level: boolean,
/**
 * Ordre de sortie des images.
 */
output: boolean,
/**
 * Transport en TS (H.222.0) ; sans effet ailleurs.
 */
systems: boolean,
/**
 * Règles de diffusion DVB (ETSI TS 101 154) ; en TS seulement, désactivées par défaut.
 */
dvb: boolean,
/**
 * Cohérence HDR.
 */
hdr: boolean, };

/**
 * Quand part la passe des buffers, qui relit le fichier (M8f).
 */
export type BuffersLaunch = "on_open" | "after_index";

/**
 * Réglages de l'analyse de timing (M8f). Un changement du seuil ou d'une sous-famille refait aussitôt
 * l'analyse de timing, sans relire le fichier. La passe des buffers, qui le relirait, ne se refait que sur
 * demande : `TimingView::buffers_rules` dit d'ici là selon quelles règles elle a jugé.
 */
export type TimingSettings = {
/**
 * Seuil de la marge avant décodage et des écarts, en ms, de 0 à 1 000 ; 0 : leurs règles sont coupées.
 */
drift_threshold_ms: number, buffers: BuffersLaunch,
/**
 * Règles « timing » : horodatages, marge, écarts. Coupées, ni message ni voyant ; les courbes restent.
 */
timing: boolean,
/**
 * Règles « buffer ».
 */
buffer: boolean, };

/**
 * Format d'un manifeste.
 */
export type OttFormatName = "hls" | "dash";

/**
 * Genre d'un rendu (`EXT-X-MEDIA:TYPE`).
 */
export type RenditionKindName = "audio" | "video" | "subtitles" | "closed_captions";

/**
 * État d'un segment de la table (`SEG.TABLE.01`).
 */
export type SegmentStateName = "unread" | "cached" | "read" | "missing";

/**
 * Marque d'un segment.
 */
export type SegmentMarkName = "discontinuity" | "init_change" | "period_change" | "after_missing";

/**
 * Ligne de l'onglet Segments.
 */
export type SegmentView = {
/**
 * Rang dans la table (à partir de 0).
 */
index: number,
/**
 * Numéro de séquence (média séquence HLS). DASH : clé de la table, jamais un numéro à
 * montrer ; voir `period`, `number` et `time`.
 */
seq: number,
/**
 * URI résolue, entière (identifiants et chaîne de requête compris).
 */
uri: string,
/**
 * Segment reconstitué (absent de la playlist, HLS.RECON.07).
 */
reconstructed: boolean,
/**
 * Début dans la variante (s) : déclaré (somme des `EXTINF`) ; `None` pour un segment
 * reconstitué dont le début n'est pas encore connu.
 */
start_s: number | null,
/**
 * Durée (s) : `EXTINF` d'un segment listé ; mesurée (`measured`) pour un reconstitué
 * indexé ; `None` sinon.
 */
duration_s: number | null,
/**
 * `duration_s` est mesurée (segment reconstitué), pas déclarée.
 */
measured: boolean,
/**
 * Taille (octets) ; `None` tant qu'elle n'est pas connue.
 */
size: number | null, state: SegmentStateName,
/**
 * Échec d'un segment `missing` : statut HTTP (« 404 ») ou genre (`timeout`,
 * `unreachable`, `certificate`, `protocol`, `too_large`, `cancelled`, `refused`, `not_copied`
 * (ou `not_copied_pending`, `not_copied_not_media`, `not_copied_unreadable`, `not_copied_place`,
 * `not_copied_uncopiable`),
 * `copy_altered`), ou `gap` : absent
 * déclaré par la playlist (`EXT-X-GAP`), jamais demandé, ce n'est pas un défaut.
 */
error: string | null,
/**
 * État agrégé du segment (messages qu'il porte).
 */
led: NodeState, errors: number, warnings: number,
/**
 * Événements du segment (d'octets et de manifeste).
 */
events: number,
/**
 * 1re image (ordre de décodage, piste montrée) qui commence dans le segment ; `None` tant
 * qu'aucune n'est indexée.
 */
first_frame: number | null, marks: Array<SegmentMarkName>,
/**
 * Ajout v1 (M8d) : origine du segment.
 */
origin?: SegmentOriginName | null,
/**
 * Ajout v1 (M8d, DASH) : Period du segment (rang à partir de 0).
 */
period?: number | null,
/**
 * Ajout v1 (M8d, DASH) : `$Number$` du segment, si son adressage en a un.
 */
number?: number,
/**
 * Ajout v1 (M8d, DASH) : `$Time$` du segment, si son adressage en a un.
 */
time?: number,
/**
 * Ajout v1 (M8d, DASH) : événements du MPD parmi `events` ; absent si `events` vaut 0.
 */
manifest_events?: number | null, };

/**
 * Page de la table des segments (`Engine::segments`).
 */
export type SegmentPage = {
/**
 * Segments de la table.
 */
total: number, rows: Array<SegmentView>,
/**
 * Ajout v1 (M8d, DASH) : compte des segments de toute la table (pas de la page), par Period
 * puis par origine, dans l'ordre de la table.
 */
tallies?: Array<SegmentTally> | null, };

/**
 * Paquet marquant d'un segment TS (PAT et PMT en tête, paquets d'événements).
 */
export type PsiPacketView = {
/**
 * Octet du paquet dans la ressource virtuelle.
 */
offset: number,
/**
 * Rang du paquet dans la ressource virtuelle.
 */
packet: number,
/**
 * PID du paquet (`u32` : numéro de piste d'une source d'octets, sans troncature).
 */
pid: number,
/**
 * Nom normatif : « PAT », « PMT », « SCTE-35 », « ID3 ».
 */
table: string,
/**
 * `version_number` d'une section ; `None` pour un PES.
 */
version: number | null, };

/**
 * Genre d'un événement (`SEG.EVENT`).
 */
export type EventKindName = "id3" | "scte35_section" | "hls_date_range" | "hls_cue" | "emsg" | "emib" | "dash_event";

/**
 * Source d'un événement.
 */
export type EventSourceView = { "type": "bytes", offset: number, track: number, } | { "type": "manifest", line: number, } | { "type": "dash_event", period: number, stream: number, event: number, line: number,
/**
 * Ajout v1 (M8d) : chemin de l'`Event` dans le MPD, tel que dans une position du rapport.
 */
path?: string | null, };

/**
 * Événement relevé.
 */
export type EventView = {
/**
 * Rang (à partir de 1), ordre de relevé.
 */
seq: number, kind: EventKindName, source: EventSourceView,
/**
 * Segment de la table : par l'octet (événement d'octets), par la balise (manifeste) ;
 * `None` hors de la table ou pour un événement non placé.
 */
segment: number | null,
/**
 * Image (ordre de décodage, piste montrée) : TS, celle qui commence au plus tard à l'octet
 * de l'événement ; MP4 (`emsg`, `emib`), celle de l'alignement qui porte son instant dans
 * sa période (`None` non placé) ; `Event` d'un MPD : celle affichée à son instant (`None` non
 * placé, segment absent ou image pas encore indexée) ; `None` pour une balise d'une playlist HLS.
 */
frame: number | null,
/**
 * Instant dans la variante (s) : événement de manifeste placé ; PTS de l'unité (s) pour
 * un événement d'octets TS ; instant de l'événement dans l'horloge commune (s) pour un
 * événement MP4.
 */
time_s: number | null, duration_s: number | null, scheme: string | null, value: string | null, id: string | null,
/**
 * Charge utile en hexadécimal (coupée à `MAX_EVENT_PAYLOAD` octets).
 */
payload_hex: string,
/**
 * Placé dans le temps ; faux : gardé dans la liste, « non placé ».
 */
placed: boolean,
/**
 * `timescale` de l'événement MP4 (`emsg` : le sien ; `emib` : celui de sa piste,
 * MP4.EVENT.01) ou de l'`EventStream` d'un MPD ; absent pour un événement TS ou d'une playlist
 * HLS.
 */
timescale?: number | null, };

/**
 * Page des événements (`Engine::events`).
 */
export type EventPage = {
/**
 * Événements sous le filtre.
 */
total: number, rows: Array<EventView>,
/**
 * Ajout v1 (M8b, Tâche 19) : rang (à partir de 1, dans l'ordre demandé) de la 1re ligne,
 * rendu pour une page demandée par `EventsRequest::at_seq` ; absent si l'événement n'est
 * pas dans la liste.
 */
from?: number, };

/**
 * Ajout v1 (M8b, Tâche 19) : ordre de la liste des événements.
 */
export type EventOrder = "seq" | "time";

/**
 * Détail d'un segment (`Engine::segment_detail`) : paquets marquants (les 64 premiers) et
 * événements.
 */
export type SegmentDetail = { index: number, psi: Array<PsiPacketView>, events: Array<EventView>,
/**
 * Ajout v1 (M8b) : premier niveau des boîtes du segment (fMP4 ; absent pour un TS).
 */
boxes?: BoxPage, };

/**
 * Segment d'une image (`FrameData.segment`, SEG.TABLE.03).
 */
export type SegmentBrief = { index: number, seq: number, uri: string,
/**
 * Ajout v1 (M8d, DASH) : comme `SegmentView::period`.
 */
period?: number | null,
/**
 * Ajout v1 (M8d, DASH) : comme `SegmentView::number`.
 */
number?: number,
/**
 * Ajout v1 (M8d, DASH) : comme `SegmentView::time`.
 */
time?: number, };

/**
 * Case de la barre de position qui porte des événements.
 */
export type OttEventBucket = {
/**
 * Position de la case (fraction de la ressource virtuelle, par octet).
 */
fraction: number, count: number,
/**
 * 1er événement de la case : cible du clic.
 */
seq: number,
/**
 * Au moins un événement de manifeste dans la case.
 */
manifest: boolean, };

/**
 * Marques de la barre de position d'une variante (`Engine::ott_marks`) : fractions de la
 * ressource virtuelle (par octet), dans les mêmes cases que `markerBuckets`
 * (`app/src/components/PositionBar/position.ts`).
 */
export type OttMarks = {
/**
 * Limites entre segments (une de moins que de segments).
 */
boundaries: Array<number>,
/**
 * Cases qui portent des événements, dans l'ordre.
 */
events: Array<OttEventBucket>,
/**
 * Zones `[début, fin)` des segments reconstitués, à teinter (HLS.RECON.07).
 */
reconstructed: Array<[number, number]>,
/**
 * Ajout v1 (M8d, DASH) : limites de Period, dans l'ordre (la première Period n'en a pas ;
 * vide pour une seule Period).
 */
periods?: Array<PeriodMark> | null, };

/**
 * Playlist d'un manifeste. Le MPD d'une session DASH est `Master`.
 */
export type ManifestRef = { "type": "master" } | { "type": "variant", variant: number, } | { "type": "rendition", rendition: number, };

/**
 * Position d'un message de manifeste : playlist et ligne (à partir de 1).
 */
export type ManifestPos = { playlist: ManifestRef, line: number,
/**
 * Ajout v1 (M8d, RPT.POS.02) : élément du MPD
 * (« `Period[0]/AdaptationSet[0]/Representation[v720]` », « `MPD` » pour un message sans
 * élément précis) ; `line` est celle où il commence. Absent pour une playlist HLS. Sans effet
 * dans un filtre du rapport, qui ne regarde que la ligne.
 */
path?: string | null, };

/**
 * Nature d'une ligne de `ManifestText`.
 */
export type ManifestLineKind = { "type": "original", line: number, } | { "type": "reconstructed", segment: number, };

/**
 * Ajout v1 (M8d) : place d'un élément du MPD dans sa ligne.
 */
export type ManifestElement = {
/**
 * Écrit comme `ManifestPos::path`.
 */
path: string,
/**
 * Rang de son « < » dans `ManifestLine::text`, à partir de 0, en unités UTF-16 (indice d'une
 * chaîne JavaScript).
 */
column: number, };

/**
 * Ligne du texte d'une playlist, avec les messages qui la citent : `errors`, `warnings` et
 * `infos` comptent toutes les occurrences du contrôle, enregistrées au rapport ou en sourdine
 * (le rapport filtré sur la ligne en montre la somme : lignes plus `muted`).
 */
export type ManifestLine = { kind: ManifestLineKind, text: string, errors: number, warnings: number, infos: number,
/**
 * Ajout v1 (M8d) : dernière ligne du bloc repliable qui commence ici (élément d'un MPD sur
 * plusieurs lignes).
 */
fold_end?: number | null,
/**
 * Ajout v1 (M8d) : élément du MPD qui commence à cette ligne (le plus extérieur s'il y en a
 * plusieurs), écrit comme `ManifestPos::path`.
 */
path?: string | null,
/**
 * Ajout v1 (M8d) : éléments du MPD qui commencent à cette ligne, dans l'ordre du texte, quand
 * il y en a plusieurs (MPD sur une seule ligne) ; au plus `MAX_LINE_ELEMENTS` par texte.
 */
elements?: Array<ManifestElement> | null, };

/**
 * Texte d'une playlist (`Engine::manifest_text`) : texte d'origine intact, lignes
 * reconstituées insérées à leur place (HLS.RECON.07).
 */
export type ManifestText = { uri: string, lines: Array<ManifestLine>,
/**
 * Un texte d'origine existe à part, que `manifest_text` rend avec `original`. Toujours `false`
 * depuis M8g : une copie locale montre directement le texte reçu. Ajout de la Tâche 9d (M8c).
 */
has_original?: boolean | null, };

/**
 * Ligne d'une variante du résumé des variantes.
 */
export type VariantSummaryRow = { variant: number,
/**
 * Libellé technique (résolution, sinon débit ; jamais traduit).
 */
label: string, bandwidth: number | null, resolution: [number, number] | null, codecs: string | null,
/**
 * Segments listés.
 */
segments: number,
/**
 * Durée listée (somme des `EXTINF`, s).
 */
listed_s: number,
/**
 * Durée **mesurée** des segments reconstitués (s) ; `None` tant qu'elle n'est pas mesurée
 * (jamais une estimation présentée comme mesure ; M8a ne la mesure pas encore).
 */
reconstructed_s?: number | null, led: NodeState, errors: number, warnings: number, encrypted: boolean,
/**
 * Playlist injoignable : comme `SegmentView.error`.
 */
error: string | null,
/**
 * Variante de la session ouverte.
 */
analyzed: boolean,
/**
 * Segments hors tolérance de l'alignement (contrôle de fond).
 */
misaligned: number,
/**
 * Ajout v1 (M8d) : sa Representation (DASH). `segments` vaut alors 0 tant que
 * `dash.segments` est `None`, et `listed_s` est la durée de ces segments
 * (0 aussi tant qu'ils ne sont pas connus).
 */
dash?: DashRepInfo | null, };

/**
 * Ligne d'un rendu du résumé.
 */
export type RenditionSummaryRow = { rendition: number, kind: RenditionKindName, name: string, language: string | null, group_id: string, led: NodeState, analyzed: boolean,
/**
 * Ajout v1 (M8d) : sa Representation (DASH), pour la ranger sous sa Period et son
 * `AdaptationSet`.
 */
dash?: DashRepInfo | null,
/**
 * Ajout v1 (M8d) : playlist injoignable ou illisible (HLS), comme `VariantSummaryRow.error` ;
 * absent sinon, et pour un rendu absent d'une copie locale.
 */
error?: string | null, };

/**
 * Résumé des variantes et rendus du manifeste (`Engine::variants`).
 */
export type VariantsSummary = { variants: Array<VariantSummaryRow>, renditions: Array<RenditionSummaryRow>,
/**
 * Tolérance de l'alignement des segments en vigueur (ms ; 0 : automatique).
 */
tolerance_ms: number,
/**
 * Ajout v1 (M8d) : format du manifeste.
 */
format?: OttFormatName | null,
/**
 * Ajout v1 (M8d, DASH) : Period du MPD, dans l'ordre.
 */
periods?: Array<PeriodSummary> | null,
/**
 * Ajout v1 (M8d, DASH) : `AdaptationSet` du MPD, par Period.
 */
sets?: Array<SetSummary> | null, };

/**
 * Ligne de l'alignement des segments entre variantes : une séquence.
 */
export type AlignmentRow = { seq: number,
/**
 * Hors de la fenêtre listée par la variante de base.
 */
reconstructed: boolean,
/**
 * 1er PTS mesuré (s), par colonne (ordre de `AlignmentPage.variants`). DASH : instant dans la
 * présentation, comme `ComputedSegmentLine.start_s`.
 */
starts_s: Array<number | null>,
/**
 * Écart au début du segment de la variante de base (ms), par colonne.
 */
offsets_ms: Array<number | null>, out_of_tolerance: Array<boolean>,
/**
 * Ajout v1 (M8d, DASH) : Period du segment (rang à partir de 0) ; `seq` n'est qu'une clé.
 */
period?: number | null,
/**
 * Ajout v1 (M8d, DASH) : `$Number$` du segment de la 1re variante mesurée de
 * la ligne.
 */
number?: number,
/**
 * Ajout v1 (M8d, DASH) : `$Time$` du segment de la 1re variante mesurée de
 * la ligne.
 */
time?: number,
/**
 * Ajout v1 (M8d, DASH) : segment de ce rang dans chaque colonne (ordre de
 * `AlignmentPage.variants`), avec ses propres `$Number$` et `$Time$` ; `null` : la
 * Representation n'a pas de segment à ce rang (autre Period, ou moins de segments).
 */
places?: Array<SegmentPlace | null> | null, };

/**
 * Page de l'alignement des segments entre variantes (`Engine::segment_alignment`,
 * HLS.CHECK.07). N'a rien à voir avec l'alignement des pistes d'un programme sur une image.
 */
export type AlignmentPage = {
/**
 * Une colonne par playlist vidéo distincte : sa 1re variante.
 */
variants: Array<number>,
/**
 * Autres variantes de la playlist de chaque colonne (mêmes mesures).
 */
shared: Array<Array<number>>,
/**
 * Variante de base (1re variante vidéo analysable).
 */
base: number,
/**
 * Séquences mesurées.
 */
total: number, rows: Array<AlignmentRow>,
/**
 * Tolérance en vigueur (ms ; 0 : automatique, demi-durée d'image).
 */
tolerance_ms: number,
/**
 * Ajout v1 (M8d, DASH) : variante de base de chaque colonne (celle de son `AdaptationSet` ;
 * une Representation seule dans le sien est sa propre base). `base` est celle du premier.
 */
bases?: Array<number> | null, };

/**
 * Occupation de l'espace de travail (`Engine::workspace_usage`).
 */
export type WorkspaceUsageView = {
/**
 * Octets des bases et caches du dossier, toutes instances comprises.
 */
used_bytes: number,
/**
 * Borne de l'instance (`workspace.max_size_mib`).
 */
max_bytes: number | null, free_disk_bytes: number | null,
/**
 * « Vider l'espace de travail » permis : aucun contenu ouvert (WORK.EMPTY.01).
 */
can_empty: boolean, };

/**
 * Bilan de `Engine::empty_workspace`.
 */
export type CleanupSummary = { removed_files: number, freed_bytes: number, };

/**
 * Ajout v1 (M8d) : d'où vient un segment.
 */
export type SegmentOriginName = "listed" | "reconstructed" | "computed";

/**
 * Ajout v1 (M8d) : contenu d'un `AdaptationSet`.
 */
export type DashContentName = "video" | "audio" | "text" | "image" | "other";

/**
 * Ajout v1 (M8d) : adressage des segments d'un MPD.
 */
export type AddressingName = "template_number" | "template_timeline" | "list" | "base";

/**
 * Ajout v1 (M8d) : Representation d'une variante ou d'un rendu DASH.
 */
export type DashRepInfo = {
/**
 * Rang de sa Period (à partir de 0).
 */
period: number,
/**
 * Rang de son `AdaptationSet` dans la Period.
 */
aset: number,
/**
 * `Representation@id` (son rang à défaut).
 */
rep_id: string,
/**
 * Segments : ceux de la fenêtre à l'heure de l'ouverture pour un direct (jamais un total de
 * la Period) ; `None` : index pas encore lu, illisible, ou nombre incalculable.
 */
segments?: number | null, origin: SegmentOriginName,
/**
 * Les segments sont ceux d'un `sidx` pas encore lu : « à lire » (DASH.SEG.04).
 */
index_pending: boolean,
/**
 * Ajout v1 (M8d) : l'index (`sidx`) n'a pas pu être lu : ses segments sont inconnus. Une
 * réouverture de la Representation le relit.
 */
index_failed?: boolean,
/**
 * `Representation@bandwidth` (bit/s), d'un rendu comme d'une variante.
 */
bandwidth?: number | null,
/**
 * Protection déclarée par la Representation ou son `AdaptationSet` (DASH.ENC.01).
 */
protected: boolean, };

/**
 * Ajout v1 (M8d) : Period d'un MPD.
 */
export type PeriodSummary = { period: number, id: string | null,
/**
 * Début dans la présentation (s).
 */
start_s: number,
/**
 * `None` : Period ouverte d'un direct.
 */
duration_s: number | null, };

/**
 * Ajout v1 (M8d) : `AdaptationSet` d'un MPD.
 */
export type SetSummary = { period: number, aset: number, content: DashContentName,
/**
 * `@codecs` de l'ensemble, sinon celui que toutes ses Representations partagent.
 */
codecs: string | null,
/**
 * Adressage que toutes ses Representations partagent ; `None` s'il diffère.
 */
addressing: AddressingName | null, lang: string | null,
/**
 * Au moins une protection (`ContentProtection`).
 */
protected: boolean, };

/**
 * Ajout v1 (M8d) : segment calculé d'un `SegmentTemplate`.
 */
export type ComputedSegmentLine = {
/**
 * Rang (à partir de 0) parmi les segments calculés.
 */
rank: number,
/**
 * `$Number$`.
 */
number: number | null,
/**
 * `$Time$`.
 */
time: number | null,
/**
 * URI résolue, entière (identifiants et chaîne de requête compris).
 */
uri: string,
/**
 * Début dans la présentation (s).
 */
start_s: number, duration_s: number, };

/**
 * Ajout v1 (M8d) : page des segments calculés d'une Representation (`Engine::computed_segments`,
 * DASH.SEG.02).
 */
export type ComputedPage = {
/**
 * Ligne du MPD sous laquelle les montrer : celle où finit la balise ouvrante de la
 * `SegmentTimeline`, sinon de l'élément de segment le plus bas ; 0 si la Representation n'a
 * aucun segment calculé.
 */
anchor_line: number,
/**
 * Segments calculés (ceux de la fenêtre à l'heure de l'ouverture pour un direct) ; 0 : aucun
 * calcul (HLS, `SegmentList`, `SegmentBase`, adressage incalculable).
 */
total: number,
/**
 * Le calcul s'est arrêté à la borne d'expansion : `total` en est le nombre gardé.
 */
capped: boolean, rows: Array<ComputedSegmentLine>, };

/**
 * Ajout v1 (M8d) : messages qui citent une ligne d'une playlist, comptés comme dans `ManifestLine`.
 */
export type LineCounts = {
/**
 * Ligne du texte d'origine (à partir de 1).
 */
line: number, errors: number, warnings: number, infos: number, };

/**
 * Ajout v1 (M8d) : compteurs par ligne d'une playlist (`Engine::manifest_counts`), sans son texte.
 */
export type ManifestCounts = {
/**
 * Lignes citées par au moins un message, dans l'ordre.
 */
lines: Array<LineCounts>, };

/**
 * Ajout v1 (M8d, DASH) : segments d'une même Period et d'une même origine, dans toute la table.
 */
export type SegmentTally = {
/**
 * Rang de la Period (à partir de 0).
 */
period: number, origin: SegmentOriginName, count: number,
/**
 * `$Number$` du premier et du dernier, si leur adressage en a un.
 */
numbers?: [number, number],
/**
 * `$Time$` du premier et du dernier, si leur adressage en a un.
 */
times?: [number, number], };

/**
 * Ajout v1 (M8d, DASH) : place d'un segment dans sa Representation ; vide pour un segment tiré
 * d'un index (`sidx`).
 */
export type SegmentPlace = { number?: number, time?: number, };

/**
 * Ajout v1 (M8d, DASH) : début d'une Period sur la barre de position, qui est aussi une limite de
 * segment.
 */
export type PeriodMark = {
/**
 * Rang de la Period (à partir de 0).
 */
period: number, fraction: number, };

/**
 * Forme d'un fichier ISO BMFF.
 */
export type BmffKindName = "mp4" | "mov" | "fragmented" | "fragment";

/**
 * Portée d'un chemin de boîtes : le fichier (pour une variante : la ressource virtuelle de ses
 * segments), un segment (ligne de la table d'une variante, ou fragment d'un fMP4 local), un
 * segment d'initialisation d'une variante.
 */
export type BoxScopeRef = { "type": "file" } | { "type": "segment", index: number, } | { "type": "init", index: number, };

/**
 * État d'une boîte dans l'arbre.
 */
export type BoxStateName = "ok" | "truncated" | "overflow" | "opaque" | "limit_reached" | "invalid";

/**
 * Ce que le registre sait d'une boîte.
 */
export type BoxKnownName = "decoded" | "recognized" | "unknown";

/**
 * Boîte d'un niveau de l'arbre.
 */
export type BoxView = {
/**
 * Chemin de rangs depuis la portée.
 */
path: Array<number>,
/**
 * Type (quatre caractères, octets non imprimables en `\xNN`).
 */
kind: string,
/**
 * Nom au registre.
 */
name: string | null, known: BoxKnownName, offset: number, size: number, header_len: number, has_children: boolean, state: BoxStateName,
/**
 * Boîte du chiffrement commun (entrée chiffrée, protection, informations auxiliaires).
 */
encrypted: boolean,
/**
 * Note (marques, piste, nombre d'échantillons ou d'entrées, séquence) : clé `box-note-*`.
 */
note: MsgRef | null,
/**
 * Pire gravité des messages placés dans la boîte (descendants compris).
 */
led: Severity | null, };

/**
 * Page d'un niveau de l'arbre (au plus [`MAX_BOX_PAGE`] boîtes).
 */
export type BoxPage = { boxes: Array<BoxView>,
/**
 * D'autres boîtes suivent, non rendues.
 */
truncated: boolean, };

/**
 * Champ décodé d'une boîte : nom de la norme, valeur ; note (clé `box-field-*` ou
 * `box-note-*`) et gravité du message qui le désigne.
 */
export type BoxFieldView = { name: string, value: ParamValue, note: MsgRef | null, led: Severity | null, };

/**
 * Page d'une table d'entrées (au plus [`MAX_BOX_ENTRIES`] lignes).
 */
export type BoxEntriesView = {
/**
 * Entrées annoncées.
 */
total: number, from: number, columns: Array<string>, rows: Array<Array<ParamValue>>, };

/**
 * Détail d'une boîte (`box_detail`).
 */
export type BoxDetail = { kind: string, name: string | null,
/**
 * Norme qui la définit.
 */
spec: string | null, known: BoxKnownName, state: BoxStateName, offset: number, size: number, header_len: number,
/**
 * Taille sur 64 bits.
 */
large: boolean, version: number | null, flags: number | null, fields: Array<BoxFieldView>, entries: BoxEntriesView | null,
/**
 * Événements portés par la boîte (`emsg`).
 */
events: Array<EventView>,
/**
 * Message placé à l'offset de la boîte (rang `seq` du rapport).
 */
message: number | null, };

/**
 * Octets d'une boîte (`box_bytes`), en hexadécimal (au plus [`MAX_BOX_BYTES_PAGE`] octets).
 */
export type BoxBytes = {
/**
 * Depuis le 1er octet de la boîte (en-tête compris).
 */
from: number,
/**
 * Taille de la boîte.
 */
total: number, hex: string, };

/**
 * Piste du résumé MP4.
 */
export type Mp4TrackRow = { track_id: number, kind: StreamKindName, handler: string, codec: string | null, duration_s: number | null, samples: number,
/**
 * Débit moyen (octets des échantillons sur la durée), bits par seconde.
 */
mean_bps: number | null, encrypted: boolean,
/**
 * Ajout v1 (M8b, Tâche 18) : timescale de la piste (`mdhd`) ; absent pour une piste d'un
 * fragment seul (sans `moov`).
 */
timescale?: number | null,
/**
 * Ajout v1 (M8b, Tâche 18) : entrées de la liste d'édition (`edts/elst`, 0 sans liste) ;
 * absent sans `moov`.
 */
edits?: number | null, };

/**
 * Fragments du résumé MP4 : nombre, durées extrêmes, `sidx` vu, marque CMAF.
 */
export type Mp4FragmentSummary = { count: number, min_s: number | null, max_s: number | null, sidx: boolean, cmaf: boolean,
/**
 * Ajout v1 (M8b, Tâche 18) : discontinuités de `tfdt` relevées (messages `mp4-tfdt-gap`
 * des analyses courantes).
 */
tfdt_gaps?: number | null,
/**
 * Ajout v1 (M8b, Tâche 18) : événements relevés (`emsg`, `emib` ; d'une variante, aussi
 * ceux de son manifeste).
 */
events?: number | null, };

/**
 * Résumé d'un MP4 (`mp4_summary`) : pistes (sans la pseudo-piste des événements), fragments.
 */
export type Mp4Summary = { kind: BmffKindName, tracks: Array<Mp4TrackRow>, fragments: Mp4FragmentSummary | null,
/**
 * Échantillons des `traf` d'aucune piste suivie (`track_ID` absent du film, ou au-delà de
 * la limite de pistes) ; `None` s'il n'y en a pas.
 */
untracked: Mp4Untracked | null,
/**
 * Ajout v1 (M8b, Tâche 18) : disposition des boîtes de premier niveau du fichier ; absent
 * pour un fragment seul (aucun `moov`) ; d'une variante fMP4, celle de sa ressource lue
 * (segment d'initialisation en tête : son `moov`, aucun `mdat` compté).
 */
layout?: Mp4Layout | null, };

/**
 * Échantillons comptés hors des pistes (`Mp4Summary::untracked`).
 */
export type Mp4Untracked = { trafs: number, samples: number, bytes: number, };

/**
 * Disposition des boîtes de premier niveau d'un fichier MP4 (`Mp4Summary::layout`) : `moov`
 * (offset, taille, placé après un `mdat` : fichier sans `+faststart`) et `mdat` (nombre, taille
 * totale ; d'un MP4 fragmenté, ceux d'avant le `moov` seulement).
 */
export type Mp4Layout = { moov_offset: number | null, moov_size: number | null, moov_after_mdat: boolean, mdat_count: number, mdat_bytes: number, };

/**
 * Échantillon MP4 d'une image (`FrameData::mp4`).
 */
export type Mp4SampleView = { track_id: number,
/**
 * Numéro de l'échantillon, à partir de 1.
 */
sample: number,
/**
 * Temps de décodage, en timescale de la piste.
 */
dts: number, timescale: number, cts_offset: number, offset: number, size: number,
/**
 * Morceau (`stco`, à partir de 1) d'un MP4 non fragmenté.
 */
chunk: number | null,
/**
 * Fragment (rang à partir de 0, celui de `segments`) d'un MP4 fragmenté.
 */
fragment: number | null, };

/**
 * Bloc de la carte des boîtes : boîte d'un niveau, sa LED (pire gravité des messages placés
 * dans sa plage) et le nombre d'événements (`emsg`) qu'elle contient.
 */
export type BoxMapBlock = { path: Array<number>, kind: string, offset: number, size: number, known: BoxKnownName, led: Severity | null, events: number, };

/**
 * Carte des boîtes (`box_map`, G1) : bande des boîtes de 1er niveau et un étage (filles) par
 * boîte du chemin demandé ; au plus `MAX_BOX_PAGE` boîtes par étage.
 */
export type BoxMap = {
/**
 * Taille de la portée.
 */
total: number, top: Array<BoxMapBlock>, levels: Array<Array<BoxMapBlock>>,
/**
 * Un étage au moins est coupé (boîtes non rendues).
 */
truncated: boolean, };

/**
 * Tranche de l'entrelacement : octets par piste des morceaux qui y commencent.
 */
export type InterleaveSlice = { start_s: number,
/**
 * `[track_ID, octets]`, par `track_ID` croissant.
 */
bytes: Array<[number, number]>,
/**
 * Plus petit offset d'un morceau de la tranche et fin du dernier (0 et 0 : vide).
 */
first_offset: number, end_offset: number, };

/**
 * Entrelacement des pistes dans le `mdat` (`interleave`, G2) d'un MP4 non fragmenté, d'après
 * `stsc`, `stco`/`co64`, `stsz` et `stts` (jamais le `mdat`) ; vide pour un fMP4.
 */
export type Interleave = { slice_s: number,
/**
 * Tranches contiguës depuis 0.
 */
slices: Array<InterleaveSlice>,
/**
 * Au-delà de `MAX_INTERLEAVE_SLICES` tranches, ou table illisible ou coupée.
 */
truncated: boolean, };

/**
 * Bloc de la frise : un fragment (`moof`) sur sa piste de référence.
 */
export type FragmentBlock = {
/**
 * Segment de la variante qui le porte (`None` : fMP4 local).
 */
segment: number | null, fragment: number, track: number,
/**
 * Instant de décodage de son 1er échantillon (son `tfdt`), en secondes de l'horloge
 * commune : la frise est en temps de décodage.
 */
tfdt_s: number | null,
/**
 * Ajout v1 (M8d, DASH) : place de `tfdt_s` dans la présentation (début de sa Period,
 * `presentationTimeOffset` retiré) ; absent hors DASH, où `tfdt_s` est la place.
 */
start_s?: number | null, duration_s: number | null,
/**
 * Son 1er échantillon est un point d'accès.
 */
rap: boolean, emsg: number,
/**
 * Un `sidx` le précède.
 */
sidx: boolean,
/**
 * Écart à la fin du précédent de la piste : positif, trou ; négatif, recouvrement.
 */
gap_s: number | null, reconstructed: boolean, };

/**
 * Fragments consécutifs agrégés au-delà de `MAX_TIMELINE_BLOCKS` blocs.
 */
export type FragmentAggregate = { from_s: number, to_s: number, fragments: number, gaps: number, overlaps: number, emsg: number, };

/**
 * Frise des fragments (`fragment_timeline`, G3). DASH (M8d) : fenêtre demandée et bornes des
 * agrégats dans la présentation, comme `FragmentBlock.start_s` ; blocs dans l'ordre de lecture.
 */
export type FragmentTimeline = { blocks: Array<FragmentBlock>, aggregates: Array<FragmentAggregate>, };

/**
 * Genre d'un groupe de l'arbre.
 */
export type BoxGroupKind = "hour" | "ten_minutes" | "count";

/**
 * Groupe de l'arbre d'un fMP4 local : fragments `first..first + count` (portée
 * `segment` de chacun).
 */
export type BoxGroupView = { index: number, kind: BoxGroupKind, start_s: number | null, first: number, count: number, led: Severity | null,
/**
 * Ajout (M8b, tour 1) : rangs de 1er niveau (portée `file`) de ses boîtes,
 * `first_rank..end_rank` : page de l'arbre du groupe par `boxes` (`from` = `first_rank`) ;
 * `null` si ses fragments ne sont pas rangés.
 */
first_rank: number | null, end_rank: number | null, };

/**
 * Groupes de l'arbre (`box_groups`, Q4 · B) ; vide sans groupement.
 */
export type BoxGroups = { groups: Array<BoxGroupView>, };

/**
 * Cible de « Aller à » (`box_goto`).
 */
export type BoxTarget = { "type": "offset", offset: number, } | { "type": "time", time_s: number, };

/**
 * Page de la recherche (`box_search`).
 */
export type BoxSearchPage = {
/**
 * Occurrences, au plus `MAX_SEARCH_HITS`.
 */
total: number,
/**
 * Chemins des occurrences `from..from + SEARCH_PAGE`, ordre du fichier.
 */
hits: Array<Array<number>>,
/**
 * Ajout (M8b, tour 1) : place de chaque occurrence de `hits` (même ordre).
 */
places: Array<BoxPlace>,
/**
 * Plus de `MAX_SEARCH_HITS` occurrences.
 */
capped: boolean, };

/**
 * Place d'une boîte trouvée (`box_search`, `box_goto`) : offset dans la portée, fragment
 * qui la contient (`null` hors de tout fragment listé : `ftyp`, `moov`, `mfra`…) ; son
 * groupe est celui dont `first..first + count` contient le fragment.
 */
export type BoxPlace = { offset: number, fragment: number | null, };

/**
 * Cible de « Aller à » (`box_goto`) : chemin de la boîte, offset dans la portée, fragment.
 */
export type BoxLocation = { path: Array<number>, offset: number, fragment: number | null, };

/**
 * Destination d'un téléchargement.
 */
export type DownloadDest = "workspace" | "downloads";

/**
 * Téléchargement : compteur du processus à partir de 1, jamais réutilisé.
 */
export type DownloadId = number;

/**
 * Requête d'un téléchargement (`download_start`).
 */
export type DownloadRequest = {
/**
 * URL `http` ou `https` (identifiants `user:pass@` permis).
 */
url: string, dest: DownloadDest,
/**
 * Copie locale HLS (`NET.DL.02`) : playlists et segments choisis, rangés dans un
 * dossier de la destination au nom de l'hôte et du jour ; `None` : ressource seule (une playlist est
 * alors refusée, `download-is-playlist`). Ajout de la Tâche 9c (le contrat ne fait que
 * grandir).
 */
hls?: HlsCopyChoice | null,
/**
 * Copie locale DASH (`NET.DL.03`) : MPD et segments choisis, rangés de même. Avec `hls` : requête
 * refusée. Ajout de M8d (Tâche 17).
 */
dash?: DashCopyChoiceView | null,
/**
 * Copie locale : nom de dossier annoncé par le plan ([`CopyFolder::name`]), pour une copie neuve ; s'il
 * est pris entre-temps, le suivant libre. Une copie de la même adresse à compléter garde son dossier,
 * quel que soit ce nom. `DownloadInfo::folder` dit le vrai dossier. `None` : nom fabriqué au
 * lancement, à la date UTC. Sans effet sur une ressource seule. Ajout de M8g.
 */
folder?: string | null, };

/**
 * État d'un téléchargement.
 */
export type DownloadState = "running" | "done" | "cancelled" | "failed";

/**
 * État d'un téléchargement (`download_info`, `Event::Download`).
 */
export type DownloadInfo = { id: DownloadId,
/**
 * URL telle que demandée, identifiants compris (décision du porteur du 2026-12-22), comme
 * `NetFailure::url`.
 */
url: string, state: DownloadState,
/**
 * Octets reçus (écrits).
 */
received: number,
/**
 * Taille entière, si le serveur la donne ; pour une copie HLS en cours, l'estimation
 * (débit déclaré × durée), puis les octets reçus une fois finie.
 */
total: number | null,
/**
 * Fichiers finis (1 pour une ressource seule, une fois finie ; pour une copie HLS, fichiers
 * traités : copiés, sautés car déjà complets, ou notés absents).
 */
files_done: number,
/**
 * Fichiers à télécharger, si connu.
 */
files_total: number | null,
/**
 * Débit récent, en octets par seconde.
 */
rate_bps: number,
/**
 * Fichier (ou manifeste local) à ouvrir, fini.
 */
path: string | null,
/**
 * Ressources absentes (copie HLS ou DASH) ; vide pour une ressource seule.
 */
missing: Array<string>,
/**
 * Ressources absentes d'une copie finie, avec leur raison (même ordre que `missing`) ;
 * `null` pour une ressource seule. Ajout de la Tâche 9c, ronde 1.
 */
missing_detail?: Array<MissingResource> | null,
/**
 * Ressources absentes d'une copie finie au-delà des 10 000 listées dans `missing` :
 * comptées, non listées (Ruling 13) ; `null` pour une ressource seule. Ajout de la
 * Tâche 9c, ronde 3.
 */
missing_more?: number | null,
/**
 * Representations d'une copie DASH finie lues en ligne (adresses restées
 * distantes), toujours 0 depuis M8g ; `null` hors d'une telle copie. Ajout de M8d (Tâche 17).
 */
online?: number | null,
/**
 * Copie finie, relancée sur une précédente : fichiers remplacés, leur taille ayant changé sur
 * le serveur ; `null` pour une ressource seule. Ajout de M8d (Tâche 19).
 */
replaced?: number | null,
/**
 * Copie finie, relancée sur une précédente : fichiers que les réponses du serveur n'ont pas permis de
 * juger (rien ne dit qu'ils sont encore les siens) ; `null` pour une ressource
 * seule. Ajout de M8d (Tâche 19).
 */
unverified?: number | null,
/**
 * Copie finie, relancée sur une précédente : fichiers de la copie abîmés depuis (tronqués, vidés,
 * changés), reçus ou écrits de nouveau à leur place ; `null` pour une ressource seule. Ajout de M8g.
 */
repaired?: number | null,
/**
 * Dossier de la copie (chemin complet), dès qu'il existe ; `null` pour une ressource seule, ou si
 * une copie arrêtée n'a rien laissé. Ajout de M8g.
 */
folder?: string | null,
/**
 * Copie finie : fichiers de son dossier qui n'en font pas partie, jamais touchés (chemins dans ce
 * dossier, 100 au plus) ; `null` sinon. Ajout de M8g.
 */
foreign?: Array<string> | null,
/**
 * Fichiers de même sorte au-delà de ceux listés ; `null` hors d'une copie finie. Ajout de M8g.
 */
foreign_more?: number | null,
/**
 * Cause d'un échec (`Failed`).
 */
error: ApiError | null, };

/**
 * Choix d'une copie locale HLS (`NET.DL.02`).
 */
export type HlsCopyChoice = {
/**
 * Rangs des variantes du maître ; `null` : toutes.
 */
variants: Array<number> | null,
/**
 * Rendus audio (`EXT-X-MEDIA`) des groupes des variantes choisies.
 */
audio: boolean,
/**
 * Playlists I-frame (`EXT-X-I-FRAME-STREAM-INF`).
 */
iframe: boolean, };

/**
 * Variante proposée dans la fenêtre de choix d'une copie HLS.
 */
export type HlsVariantChoice = {
/**
 * Rang dans le maître (0 pour une playlist média seule).
 */
rank: number,
/**
 * `BANDWIDTH` déclaré, en bit/s (0 s'il manque).
 */
bandwidth: number, resolution: [number, number] | null,
/**
 * Somme des `EXTINF` de sa playlist, en secondes (0 si elle n'a pas pu être lue).
 */
duration_s: number, };

/**
 * Plan d'une copie HLS (`download_plan`) : variantes proposées (toutes, choisies ou non),
 * estimation de la taille des choisies et place disponible dans la destination.
 */
export type HlsCopyPlanView = { variants: Array<HlsVariantChoice>,
/**
 * Σ `BANDWIDTH` × durée / 8 des variantes (et playlists I-frame) choisies, en octets ;
 * le débit d'une variante couvre ses rendus audio. 0 pour une playlist média seule.
 */
estimate_bytes: number,
/**
 * Place disponible : disque moins la marge, borne restante de l'espace de travail, moins
 * les téléchargements en cours. `download_start` refuse une estimation au-delà, sauf celle d'une copie
 * complétée ([`CopyFolder::resumed`]) : seul ce qui lui manque compte alors, pour son choix d'avant et
 * le nouveau.
 */
free_bytes: number,
/**
 * Une playlist choisie est en direct : la copie sera un instantané.
 */
live: boolean,
/**
 * Le manifeste copié est réécrit, toujours : la copie a ses propres noms. L'original est gardé
 * dans `origine/`. Ajout de la Tâche 9d, ronde 1 (le contrat ne fait que grandir).
 */
master_rewritten?: boolean | null,
/**
 * Dossier où la copie s'écrira. Ajout de M8g.
 */
folder?: CopyFolder | null, };

/**
 * Ressource absente d'une copie (`DownloadInfo::missing_detail`).
 */
export type MissingResource = {
/**
 * URL entière (identifiants compris, décision du porteur du 2026-12-22).
 */
url: string, cause: MissingCause,
/**
 * Vrai : pas reçue, mais son fichier, abîmé ou illisible pour l'instant, est gardé dans la copie. Ajout
 * de M8g.
 */
kept?: boolean | null, };

/**
 * Raison d'une ressource absente d'une copie.
 */
export type MissingCause = { "type": "refused" } | { "type": "unreachable", net: NetFailure, } | { "type": "too_large", limit: number, } | { "type": "not_media" } | { "type": "name_collision" } | { "type": "unwritable" } | { "type": "link", path: string, outside: boolean, } | { "type": "occupied", path: string, } | { "type": "unreadable" } | { "type": "uncopiable" } | { "type": "mount", path: string, };

/**
 * Representation d'un MPD, par ses rangs dans le document (à partir de 0).
 */
export type DashRepKey = { period: number, aset: number, rep: number, };

/**
 * Dossier d'une copie, annoncé avant de la lancer (`COPY.PATH.01`). Ajout de M8g.
 */
export type CopyFolder = {
/**
 * Chemin complet.
 */
path: string,
/**
 * Nom à rendre dans [`DownloadRequest::folder`] : celui du dossier, sauf une copie reprise que
 * l'utilisateur a renommée hors de l'alphabet de l'application ; c'est alors le nom qu'aurait une
 * copie neuve, si elle ne pouvait plus être reprise au lancement.
 */
name: string,
/**
 * Copie de la même adresse, déjà là, qui sera complétée ; sinon le dossier sera créé.
 */
resumed: boolean,
/**
 * Ce que d'autres lecteurs peuvent faire du chemin ; n'empêche rien.
 */
risks: Array<CopyPathRisk>, };

/**
 * Risque du chemin d'une copie DASH : `FFmpeg` peut lire un dossier voisin au lieu de la copie. Ajout de
 * M8g.
 */
export type CopyPathRisk = "ampersand" | "dollars";

/**
 * Choix d'une copie locale DASH (`NET.DL.03`).
 */
export type DashCopyChoiceView = {
/**
 * Representations à copier ; `null` : toutes les vidéos.
 */
reps: Array<DashRepKey> | null,
/**
 * Toutes les Representations audio, en plus.
 */
audio: boolean,
/**
 * Tous les sous-titres.
 */
text: boolean,
/**
 * Toutes les images (vignettes).
 */
images: boolean, };

/**
 * Representation proposée dans la fenêtre de choix d'une copie DASH.
 */
export type DashRepChoice = { key: DashRepKey,
/**
 * `@id` (vide s'il manque).
 */
id: string, kind: DashContentName,
/**
 * `@bandwidth` déclaré, en bit/s.
 */
bandwidth: number | null, resolution: [number, number] | null, lang: string | null,
/**
 * Retenue par le choix demandé.
 */
chosen: boolean, };

/**
 * Plan d'une copie DASH (`download_plan_dash`) : Representations du MPD (toutes, choisies ou non),
 * estimation de la taille des choisies et place disponible dans la destination.
 */
export type DashCopyPlanView = { reps: Array<DashRepChoice>,
/**
 * Σ `@bandwidth` × durée / 8 des Representations choisies, audio compris, en octets ; taille
 * annoncée du fichier d'une Representation en `SegmentBase`, si le serveur la donne.
 */
estimate_bytes: number,
/**
 * Place disponible, comme `HlsCopyPlanView::free_bytes`.
 */
free_bytes: number,
/**
 * MPD en direct : la copie sera un instantané.
 */
live: boolean,
/**
 * Le MPD copié est réécrit, toujours : la copie a ses propres noms. L'original est gardé dans
 * `origine/`.
 */
mpd_rewritten: boolean,
/**
 * Éléments `xlink:href` : ni résolus ni copiés.
 */
xlinks: number,
/**
 * Representations choisies lues en ligne (adresses que la copie ne peut pas rendre locales) : elle
 * ne sera pas lisible entièrement hors ligne. Toujours 0 depuis M8g.
 */
online: number,
/**
 * Dossier où la copie s'écrira. Ajout de M8g.
 */
folder?: CopyFolder | null, };

/**
 * `open` : ouvre `path` (chaîne UTF-8 ; format imposé par `format`, sinon détecté).
 */
export type OpenRequest = { path: string, format?: FormatChoice | null,
/**
 * Format imposé sur une extension inconnue : `false` ouvre sans mémoriser l'association
 * (case « toujours pour cette extension » décochée) ; absent ou `true` : mémorisée une fois
 * le fichier ouvert (STRUCT.OPEN.05).
 */
remember?: boolean | null, };

/**
 * `close` : ferme la session.
 */
export type CloseRequest = { session: SessionId, };

/**
 * `session` : session courante (méthode globale, sans paramètre).
 */
export type SessionRequest = Record<symbol, never>;

/**
 * `lifecycle` : journal du cycle de vie (méthode globale, sans paramètre).
 */
export type LifecycleRequest = Record<symbol, never>;

/**
 * `jobs` : tâches de la session.
 */
export type JobsRequest = { session: SessionId, };

/**
 * `cancel_job` : annule la tâche `job`.
 */
export type CancelJobRequest = { session: SessionId, job: JobId, };

/**
 * `job_result` : résultat d'une tâche finie ou d'une requête différée.
 */
export type JobResultRequest = { session: SessionId, job: JobId, };

/**
 * `settings` : réglages courants (méthode globale, sans paramètre).
 */
export type SettingsRequest = Record<symbol, never>;

/**
 * `set_settings` : applique `settings` (méthode globale).
 */
export type SetSettingsRequest = { settings: Settings,
/**
 * Écriture conditionnelle : les réglages lus (méthode `settings`) sur lesquels ce
 * `settings` a été calculé ; s'ils ont changé depuis (extension mémorisée à l'ouverture, autre écriture),
 * rien n'est écrit et l'appel échoue en `ApiError::SettingsChanged`. Absent : écriture
 * inconditionnelle (tout est remplacé).
 */
expected?: Settings | null, };

/**
 * `structure` : arbre de structure du fichier.
 */
export type StructureRequest = { session: SessionId, };

/**
 * `select_video` : piste montrée.
 */
export type SelectVideoRequest = { session: SessionId, video: number, };

/**
 * `frames_window` : `count` images du mode `mode` à partir de l'image `pres_idx`.
 */
export type FramesWindowRequest = { session: SessionId, video: number, mode: NavMode, pres_idx: number, count: number, };

/**
 * `nav_targets` : cibles des boutons depuis l'image `pres_idx`.
 */
export type NavTargetsRequest = { session: SessionId, video: number, mode: NavMode, pres_idx: number, };

/**
 * `goto_frame` : « aller à l'image `pres_idx` ».
 */
export type GotoFrameRequest = { session: SessionId, video: number, pres_idx: number, };

/**
 * `request_frame` : demande l'image `request` de la vue.
 */
export type RequestFrameRequest = { session: SessionId, request: FrameRequest, };

/**
 * `request_thumbnails` : vignettes des images `pres_idx` à la taille `out_width × out_height`.
 */
export type RequestThumbnailsRequest = { session: SessionId, video: number, pres_idx?: Array<number>, out_width: number, out_height: number, };

/**
 * `wait_frame` : issue du ticket, attendue au plus `timeout_ms` (ramené à `QUERY_BUDGET_MS`).
 */
export type WaitFrameRequest = { session: SessionId, ticket: FrameTicket, timeout_ms?: number, };

/**
 * `decode_mode` : mode de décodage effectif.
 */
export type DecodeModeRequest = { session: SessionId, };

/**
 * `syntax_frame` : syntaxe de l'image `decode_idx`.
 */
export type SyntaxFrameRequest = { session: SessionId, video: number, decode_idx: number, };

/**
 * `frame_data` : données Séquence et Image de l'image `decode_idx`.
 */
export type FrameDataRequest = { session: SessionId, video: number, decode_idx: number, };

/**
 * `seq_stats` : nombre d'images, durée et débit moyen de la piste.
 */
export type SeqStatsRequest = { session: SessionId, video: number, };

/**
 * `video_sequences` : séquences de la piste, choix de la fiche.
 */
export type VideoSequencesRequest = { session: SessionId, video: number, };

/**
 * `video_sheet` : fiche de la séquence `sequence` (`VideoSequenceView::index`) de la piste.
 */
export type VideoSheetRequest = { session: SessionId, video: number, sequence: number, };

/**
 * `timing_view` : vue de l'onglet Timing de la vidéo ; lance l'analyse de timing si elle attendait.
 */
export type TimingViewRequest = { session: SessionId, video: number,
/**
 * L'onglet est ouvert : lance aussi la passe des buffers qui l'attendait. Absent : simple lecture (LED).
 */
opened?: boolean, };

/**
 * `timing_series` : points et chiffres clés des courbes sur une fenêtre.
 */
export type TimingSeriesRequest = { session: SessionId, query: SeriesQuery, };

/**
 * `timing_picture` : horodatages, arrivée et marge de l'image `decode_idx`.
 */
export type TimingPictureRequest = { session: SessionId, video: number, decode_idx: number,
/**
 * Calcule aussi `PictureTiming::eb_delay`, ce qui relit quelques secondes du média.
 */
eb_delay?: boolean, };

/**
 * `alignment` : unités des autres pistes rattachées à l'image `pres_idx`.
 */
export type AlignmentRequest = { session: SessionId, video: number, pres_idx: number, };

/**
 * `start_analysis` : lance les analyses `kinds`.
 */
export type StartAnalysisRequest = { session: SessionId, kinds: Array<AnalysisKind>, };

/**
 * `analyses` : état de chaque genre d'analyse.
 */
export type AnalysesRequest = { session: SessionId, };

/**
 * `report_page` : page du rapport sous `filter`, à partir de `from`, `limit` lignes au plus.
 */
export type ReportPageRequest = { session: SessionId, filter?: ReportFilter, from: ReportFrom, limit: number, };

/**
 * `report_counts` : compteurs du rapport sous `filter`.
 */
export type ReportCountsRequest = { session: SessionId, filter?: ReportFilter, };

/**
 * `report_groups` : groupes `(id, pid)` du rapport sous `filter`.
 */
export type ReportGroupsRequest = { session: SessionId, filter?: ReportFilter, };

/**
 * `report_of_frame` : messages de l'image `decode_idx`, `limit` au plus.
 */
export type ReportOfFrameRequest = { session: SessionId, video: number, decode_idx: number, limit: number, };

/**
 * `report_target` : image à rendre courante pour le message `seq`.
 */
export type ReportTargetRequest = { session: SessionId, seq: number, };

/**
 * `tr_dashboard` : tableau de bord TR 101 290 pour les PID `pids` (vide : tous).
 */
export type TrDashboardRequest = { session: SessionId, pids?: Array<number>, };

/**
 * `tr_histogram` : histogramme de l'indicateur `indicator` sur `pid` et `pids` réunis (aucun :
 * tous les PID), en `points` sommes.
 */
export type TrHistogramRequest = { session: SessionId, indicator: TrIndicatorCode, pid?: number | null,
/**
 * PID ajoutés à `pid` (par exemple ceux d'un programme) : les parts somment leurs
 * occurrences. Vide : absent du JSON (requêtes d'avant ce champ inchangées).
 */
pids?: Array<number>, points: number, };

/**
 * `pcr_info` : informations PCR du PID `pid`, en `points` groupes.
 */
export type PcrInfoRequest = { session: SessionId, pid: number, points: number, };

/**
 * `bitrate_stats` : débits, extrêmes sur une fenêtre glissante de `window_ms`.
 */
export type BitrateStatsRequest = { session: SessionId, window_ms: number, };

/**
 * `bitrate_series` : série du graphe des débits pour `pids` (vide : tous), en `points` points ;
 * chaque point situé dans les images de la piste `video` s'il est donné (`SeriesPointView::frame`).
 */
export type BitrateSeriesRequest = { session: SessionId, pids?: Array<number>, points: number, video?: number | null, };

/**
 * `export_report` : exporte le rapport filtré dans `export.path` (tâche de fond).
 */
export type ExportReportRequest = { session: SessionId, export: ReportExport, };

/**
 * `export_view` : exporte le contenu d'une vue dans `export.path` (tâche de fond).
 */
export type ExportViewRequest = { session: SessionId, export: ViewExport, };

/**
 * `export_diagnostic` : exporte dans `export.path` de quoi étudier un défaut, sans nom réel (tâche de
 * fond). Accepte aussi une session en cours d'ouverture ou en échec, tant qu'elle n'est pas fermée.
 */
export type ExportDiagnosticRequest = { session: SessionId, export: DiagnosticExport, };

/**
 * `open_url` (M8a) : ferme le contenu courant et ouvre l'URL `url` (`http`, `https` : manifeste
 * HLS ou ressource TS ; `file` : comme `open`). Rend la nouvelle session sans attendre.
 */
export type OpenUrlRequest = { url: string, };

/**
 * `analyze_variant` (M8a) : analyse la variante `variant` du manifeste de la session (nouvelle
 * session sur le même manifeste, contrôle de fond gardé). `variant` absent (`null`) : retour au
 * manifeste seul, aucune variante analysée (même état de manifeste : contrôle, reconstitutions et
 * client avec identifiants gardés) ; accepté aussi sur une session en ouverture, dont il annule
 * l'attente.
 */
export type AnalyzeVariantRequest = { session: SessionId, variant: number | null, };

/**
 * `analyze_rendition` (M8a) : ouvre le rendu `rendition` du manifeste (table des segments ;
 * rendu audio : analyse en M9).
 */
export type AnalyzeRenditionRequest = { session: SessionId, rendition: number, };

/**
 * `segments` (M8a) : page de la table des segments de la variante ouverte.
 */
export type SegmentsRequest = { session: SessionId, from: number, count: number, };

/**
 * `segment_detail` (M8a) : paquets marquants et événements du segment `segment`.
 */
export type SegmentDetailRequest = { session: SessionId, segment: number, };

/**
 * `events` (M8a) : page des événements à partir du rang `from` (à partir de 1), ceux du
 * segment `segment` s'il est donné.
 */
export type EventsRequest = { session: SessionId, from: number, count: number, segment?: number | null,
/**
 * Ajout v1 (M8b, Tâche 19) : ordre de la liste (`seq` par défaut).
 */
order?: EventOrder | null,
/**
 * Ajout v1 (M8b, Tâche 19) : avec `order: time`, page qui commence à l'événement de ce
 * `seq` (`from` ignoré), son rang rendu dans `EventPage::from` ; sans effet dans l'ordre
 * des `seq` (le rang d'un événement de la liste entière y est son `seq`).
 */
at_seq?: number, };

/**
 * `ott_marks` (M8a) : marques de la barre de position (limites des segments, événements en
 * `buckets` cases, zones reconstituées).
 */
export type OttMarksRequest = { session: SessionId, buckets: number, };

/**
 * `reconstruct` (M8a) : reconstitue les segments de la variante `variant` (même VOD) puis la
 * rouvre avec eux ; rend la nouvelle session.
 */
export type ReconstructRequest = { session: SessionId, variant: number, };

/**
 * `manifest_text` (M8a) : texte d'une playlist du manifeste, lignes reconstituées insérées.
 */
export type ManifestTextRequest = { session: SessionId, playlist: ManifestRef,
/**
 * Texte d'origine gardé à part ([`ManifestText::has_original`]) : il n'y en a plus depuis M8g,
 * `true` est refusé ; absent ou `false` : le texte montré.
 * Ajout de la Tâche 9d (M8c ; le contrat ne fait que grandir).
 */
original?: boolean | null, };

/**
 * `manifest_counts` (ajout v1, M8d) : messages par ligne d'une playlist, sans relire son texte.
 */
export type ManifestCountsRequest = { session: SessionId, playlist: ManifestRef, };

/**
 * `variants` (M8a) : résumé des variantes et rendus du manifeste.
 */
export type VariantsRequest = { session: SessionId, };

/**
 * `segment_alignment` (M8a) : page de l'alignement des segments entre variantes (HLS.CHECK.07),
 * sans rapport avec `alignment` (pistes d'un programme sur une image).
 */
export type SegmentAlignmentRequest = { session: SessionId, from: number, count: number, };

/**
 * `computed_segments` (ajout v1, M8d) : page des segments calculés de la variante `variant`, ou du
 * rendu `rendition` s'il est donné (`variant` est alors ignorée) (DASH.SEG.02), à partir du rang `from` (à partir de 0) ; au plus `MAX_COMPUTED_PAGE` lignes.
 */
export type ComputedSegmentsRequest = { session: SessionId, variant: number, from: number, count: number,
/**
 * Rendu (Representation audio) au lieu d'une variante.
 */
rendition?: number | null, };

/**
 * `workspace_usage` (M8a) : occupation de l'espace de travail (méthode globale).
 */
export type WorkspaceUsageRequest = Record<symbol, never>;

/**
 * `empty_workspace` (M8a) : vide l'espace de travail ; refusé tant qu'un contenu est ouvert
 * (WORK.EMPTY.01).
 */
export type EmptyWorkspaceRequest = Record<symbol, never>;

/**
 * `boxes` (M8b) : un niveau de l'arbre des boîtes : premier niveau de la portée `scope`
 * (`path` vide) ou filles de la boîte au chemin `path` (au plus `MAX_BOX_PAGE`).
 */
export type BoxesRequest = { session: SessionId, scope: BoxScopeRef, path: Array<number>,
/**
 * Ajout (M8b, tour 1) : à partir de la boîte de rang `from` du niveau (absent : 0).
 */
from?: number | null, };

/**
 * `box_detail` (M8b) : détail de la boîte au chemin `path` (registre, champs décodés), page
 * `from..from + count` de sa table d'entrées (`count` ≤ `MAX_BOX_ENTRIES`).
 */
export type BoxDetailRequest = { session: SessionId, scope: BoxScopeRef, path: Array<number>, from: number, count: number, };

/**
 * `box_bytes` (M8b) : `len` octets (≤ `MAX_BOX_BYTES_PAGE`) de la boîte au chemin `path`, à
 * partir de `from` (depuis son 1er octet, en-tête compris).
 */
export type BoxBytesRequest = { session: SessionId, scope: BoxScopeRef, path: Array<number>, from: number, len: number, };

/**
 * `mp4_summary` (M8b) : résumé d'un MP4 (pistes, fragments).
 */
export type Mp4SummaryRequest = { session: SessionId, };

/**
 * `set_init_segment` (M8b) : rouvre le fragment seul de la session avec le segment
 * d'initialisation `init` (chemin ou URL) dans une nouvelle session, rendue ; refusé
 * (`mp4-init-incompatible`), la session du fragment reste ouverte.
 */
export type SetInitSegmentRequest = { session: SessionId, init: string, };

/**
 * `box_map` (M8b) : carte des boîtes de la portée `scope` : 1er niveau, et un étage (filles)
 * par boîte du chemin `path` (G1).
 */
export type BoxMapRequest = { session: SessionId, scope: BoxScopeRef, path: Array<number>, };

/**
 * `interleave` (M8b) : octets par piste et par tranche de `INTERLEAVE_SLICE_S` du `mdat`
 * d'un MP4 non fragmenté (G2).
 */
export type InterleaveRequest = { session: SessionId, };

/**
 * `fragment_timeline` (M8b) : frise des fragments qui recoupent la fenêtre `from_s..to_s`
 * (toute la présentation sans borne), au plus `MAX_TIMELINE_BLOCKS` blocs (G3).
 */
export type FragmentTimelineRequest = { session: SessionId, from_s?: number | null, to_s?: number | null, };

/**
 * `box_groups` (M8b) : groupes de l'arbre d'un fMP4 local (Q4 · B) : 1er niveau des groupes
 * (`group` absent), ou sous-groupes du groupe `group`.
 */
export type BoxGroupsRequest = { session: SessionId, scope: BoxScopeRef, group?: number | null, };

/**
 * `box_goto` (M8b) : chemin et place (offset, fragment) de la boîte la plus profonde qui
 * contient l'offset, ou du `moof` du fragment qui contient l'instant ; `null` hors de la
 * portée ou des fragments.
 */
export type BoxGotoRequest = { session: SessionId, scope: BoxScopeRef, target: BoxTarget, };

/**
 * `box_search` (M8b) : boîtes de type `kind` (4CC ; toutes sans type) de toute la portée, et
 * seulement celles que vise un message si `with_message` ; page de `SEARCH_PAGE` chemins à
 * partir de l'occurrence `from`.
 */
export type BoxSearchRequest = { session: SessionId, scope: BoxScopeRef, kind?: string | null, with_message: boolean, from: number, };

/**
 * `download_start` (M8c, NET.DL.01) : télécharge la ressource `request.url` dans la destination
 * `request.dest`, sur un fil dédié ; rend l'identifiant sans attendre (`Event::Download`).
 */
export type DownloadStartRequest = { request: DownloadRequest, };

/**
 * `download_cancel` (M8c) : arrête le téléchargement `download` et supprime son fichier
 * partiel ; sans effet s'il est fini.
 */
export type DownloadCancelRequest = { download: DownloadId, };

/**
 * `download_info` (M8c) : état du téléchargement `download`.
 */
export type DownloadInfoRequest = { download: DownloadId, };

/**
 * `download_plan` (M8c, NET.DL.02) : lit le maître (ou la playlist média) `url` et les
 * playlists des variantes, rend les variantes proposées, l'estimation de la taille de `choice`
 * et la place disponible dans `dest` ; délai borné.
 */
export type DownloadPlanRequest = { url: string, choice: HlsCopyChoice, dest: DownloadDest,
/**
 * Date locale « AAAA-MM-JJ » du nom de dossier annoncé ; absente : date UTC. Ajout de M8g.
 */
date?: string | null, };

/**
 * `download_plan_dash` (M8d, NET.DL.03) : lit le MPD `url` (une requête, et la taille annoncée des
 * fichiers entiers), rend ses Representations, l'estimation de la taille de `choice` et la place
 * disponible dans `dest` ; délai borné.
 */
export type DownloadDashPlanRequest = { url: string, choice: DashCopyChoiceView, dest: DownloadDest,
/**
 * Date locale « AAAA-MM-JJ » du nom de dossier annoncé ; absente : date UTC. Ajout de M8g.
 */
date?: string | null, };

/**
 * `frame_pixels` : octets de l'image d'un ticket, hors JSON.
 */
export type FramePixelsRequest = { session: SessionId, ticket: FrameTicket, };

/**
 * `syntax_bytes` : octets de l'entrée `decode_idx`, hors JSON.
 */
export type SyntaxBytesRequest = { session: SessionId, video: number, decode_idx: number, };

/**
 * Méthodes du moteur à réponse JSON : pour chacune, sa requête (paramètres nommés) et sa
 * réponse. Toute méthode peut échouer en `ApiError`, sauf `open`, `session`, `lifecycle`
 * et `settings`.
 */
export type EngineMethods = {
  open: { request: OpenRequest, response: SessionId },
  close: { request: CloseRequest, response: null },
  session: { request: SessionRequest, response: Session },
  lifecycle: { request: LifecycleRequest, response: Lifecycle },
  jobs: { request: JobsRequest, response: Answer<Jobs> },
  cancel_job: { request: CancelJobRequest, response: null },
  job_result: { request: JobResultRequest, response: Answer<JobResult> },
  settings: { request: SettingsRequest, response: Settings },
  set_settings: { request: SetSettingsRequest, response: Settings },
  structure: { request: StructureRequest, response: Reply<Structure> },
  select_video: { request: SelectVideoRequest, response: Answer<null> },
  frames_window: { request: FramesWindowRequest, response: Reply<FramesWindow> },
  nav_targets: { request: NavTargetsRequest, response: Answer<NavTargets> },
  goto_frame: { request: GotoFrameRequest, response: Answer<GotoFrame> },
  request_frame: { request: RequestFrameRequest, response: Answer<FrameTicket> },
  request_thumbnails: { request: RequestThumbnailsRequest, response: Answer<Thumbnails> },
  wait_frame: { request: WaitFrameRequest, response: Answer<FrameDescriptor | null> },
  decode_mode: { request: DecodeModeRequest, response: Answer<DecodeModeName> },
  syntax_frame: { request: SyntaxFrameRequest, response: Reply<SyntaxFrame> },
  frame_data: { request: FrameDataRequest, response: Reply<FrameData> },
  seq_stats: { request: SeqStatsRequest, response: Reply<SeqStats> },
  video_sequences: { request: VideoSequencesRequest, response: Reply<VideoSequences> },
  video_sheet: { request: VideoSheetRequest, response: Reply<VideoSheet> },
  timing_view: { request: TimingViewRequest, response: Reply<TimingView> },
  timing_series: { request: TimingSeriesRequest, response: Reply<TimingSeries> },
  timing_picture: { request: TimingPictureRequest, response: Reply<PictureTiming> },
  alignment: { request: AlignmentRequest, response: Reply<Alignment> },
  start_analysis: { request: StartAnalysisRequest, response: Answer<StartedAnalyses> },
  analyses: { request: AnalysesRequest, response: Answer<Analyses> },
  report_page: { request: ReportPageRequest, response: Reply<ReportPage> },
  report_counts: { request: ReportCountsRequest, response: Reply<ReportCounts> },
  report_groups: { request: ReportGroupsRequest, response: Reply<ReportGroups> },
  report_of_frame: { request: ReportOfFrameRequest, response: Reply<ReportOfFrame> },
  report_target: { request: ReportTargetRequest, response: Reply<FrameRef | null> },
  tr_dashboard: { request: TrDashboardRequest, response: Reply<TrDashboard> },
  tr_histogram: { request: TrHistogramRequest, response: Reply<TrHistogram> },
  pcr_info: { request: PcrInfoRequest, response: Reply<PcrInfo> },
  bitrate_stats: { request: BitrateStatsRequest, response: Reply<BitrateStats> },
  bitrate_series: { request: BitrateSeriesRequest, response: Reply<BitrateSeries> },
  export_report: { request: ExportReportRequest, response: Answer<ExportReport> },
  export_view: { request: ExportViewRequest, response: Answer<ExportView> },
  export_diagnostic: { request: ExportDiagnosticRequest, response: Answer<ExportDiagnostic> },
  open_url: { request: OpenUrlRequest, response: SessionId },
  analyze_variant: { request: AnalyzeVariantRequest, response: SessionId },
  analyze_rendition: { request: AnalyzeRenditionRequest, response: SessionId },
  segments: { request: SegmentsRequest, response: Reply<SegmentPage> },
  segment_detail: { request: SegmentDetailRequest, response: Reply<SegmentDetail> },
  events: { request: EventsRequest, response: Reply<EventPage> },
  ott_marks: { request: OttMarksRequest, response: Reply<OttMarks> },
  reconstruct: { request: ReconstructRequest, response: SessionId },
  manifest_text: { request: ManifestTextRequest, response: Reply<ManifestText> },
  manifest_counts: { request: ManifestCountsRequest, response: Reply<ManifestCounts> },
  variants: { request: VariantsRequest, response: Reply<VariantsSummary> },
  segment_alignment: { request: SegmentAlignmentRequest, response: Reply<AlignmentPage> },
  computed_segments: { request: ComputedSegmentsRequest, response: Reply<ComputedPage> },
  workspace_usage: { request: WorkspaceUsageRequest, response: WorkspaceUsageView },
  empty_workspace: { request: EmptyWorkspaceRequest, response: CleanupSummary },
  boxes: { request: BoxesRequest, response: Reply<BoxPage> },
  box_detail: { request: BoxDetailRequest, response: Reply<BoxDetail> },
  box_bytes: { request: BoxBytesRequest, response: Reply<BoxBytes> },
  mp4_summary: { request: Mp4SummaryRequest, response: Reply<Mp4Summary> },
  set_init_segment: { request: SetInitSegmentRequest, response: SessionId },
  box_map: { request: BoxMapRequest, response: Reply<BoxMap> },
  interleave: { request: InterleaveRequest, response: Reply<Interleave> },
  fragment_timeline: { request: FragmentTimelineRequest, response: Reply<FragmentTimeline> },
  box_groups: { request: BoxGroupsRequest, response: Reply<BoxGroups> },
  box_goto: { request: BoxGotoRequest, response: Reply<BoxLocation | null> },
  box_search: { request: BoxSearchRequest, response: Reply<BoxSearchPage> },
  download_start: { request: DownloadStartRequest, response: DownloadId },
  download_cancel: { request: DownloadCancelRequest, response: null },
  download_info: { request: DownloadInfoRequest, response: DownloadInfo },
  download_plan: { request: DownloadPlanRequest, response: HlsCopyPlanView },
  download_plan_dash: { request: DownloadDashPlanRequest, response: DashCopyPlanView },
};

/**
 * Méthodes du moteur qui rendent des octets hors JSON (pixels d'une image, octets d'une
 * AU) : leur requête seule. Échec en `ApiError`.
 */
export type EngineByteMethods = {
  frame_pixels: { request: FramePixelsRequest },
  syntax_bytes: { request: SyntaxBytesRequest },
};
