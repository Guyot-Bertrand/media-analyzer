// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.

export const API_VERSION = 1;

export type SessionId = number;

export type JobId = number;

export type ParamValue = { "type": "int", "value": number } | { "type": "uint", "value": number } | { "type": "pid", "value": number } | { "type": "text", "value": string };

export type MsgRef = { id: string, params: Array<[string, ParamValue]>, };

export type Severity = "error" | "warning" | "info";

export type IoKind = "truncated" | "modified" | "discarded" | "not_found" | "access_denied" | "other";

export type NotReadyReason = "opening" | "not_published" | "not_committed" | "index_incomplete" | "job_running" | "au_not_loaded";

export type UnsupportedReason = "empty_file" | "unrecognized" | "no_video" | "no_transport" | "not_reference_video" | "codec" | "no_syntax" | "path_not_utf8";

export type NotDecodableReason = "before_first_rap" | "leading_of_first_rap" | "broken_link" | "out_of_range";

export type RequestField = "count" | "kinds" | "limit" | "pres_idx" | "region" | "ticket" | "tr101290" | "out_width" | "out_height";

export type FrameIndex = { "order": "pres", pres_idx: number, } | { "order": "decode", decode_idx: number, };

export type ApiError = { "type": "no_session" } | { "type": "session_closed", session: SessionId, } | { "type": "not_ready", reason: NotReadyReason, } | { "type": "unknown_video", video: number, } | { "type": "unknown_frame", video: number, frame: FrameIndex, } | { "type": "unknown_job", job: JobId, } | { "type": "invalid_request", field: RequestField, } | { "type": "cancelled" } | { "type": "io", kind: IoKind, } | { "type": "not_decodable", reason: NotDecodableReason, } | { "type": "decode", message: MsgRef, } | { "type": "unsupported", reason: UnsupportedReason, } | { "type": "workspace", message: MsgRef, } | { "type": "internal", message: MsgRef, };

export type Reply<T> = { "type": "ready", session: SessionId, value: T, } | { "type": "deferred", session: SessionId, job: JobId, };

export type Answer<T> = { session: SessionId, value: T, };

export type SessionState = "idle" | "opening" | "needs_format" | "ready" | "failed" | "closed";

export type Priority = "interactive" | "near" | "background";

export type JobKind = "index" | "transport" | "syntax_check" | "export" | "search_rebuild" | "query";

export type JobState = "pending" | "running" | "done" | "cancelled" | "failed";

export type JobStep = "waiting_for_index" | "waiting_for_slot" | "reading" | "writing" | "finishing";

export type AnalysisKind = "tr101290" | "bitrate" | "syntax";

export type RunRef = { kind: AnalysisKind, run: number, };

export type JobInfo = { job: JobId, session: SessionId, kind: JobKind, priority: Priority, state: JobState,
/**
 * De 0 à 1 ; `None` si la tâche n'a pas de mesure d'avancement.
 */
progress: number | null, step: JobStep | null, runs: Array<RunRef>, error: ApiError | null, };

export type Jobs = { jobs: Array<JobInfo>, };

export type JobResult = { "type": "unit" } | { "type": "structure", value: Structure, } | { "type": "frames_window", value: FramesWindow, } | { "type": "syntax_frame", value: SyntaxFrame, } | { "type": "frame_data", value: FrameData, } | { "type": "alignment", value: Alignment, } | { "type": "seq_stats", value: SeqStats, } | { "type": "tr_dashboard", value: TrDashboard, } | { "type": "tr_histogram", value: TrHistogram, } | { "type": "pcr_info", value: PcrInfo, } | { "type": "bitrate_stats", value: BitrateStats, } | { "type": "bitrate_series", value: BitrateSeries, } | { "type": "report_page", value: ReportPage, } | { "type": "report_counts", value: ReportCounts, } | { "type": "report_groups", value: ReportGroups, } | { "type": "report_of_frame", value: ReportOfFrame, } | { "type": "report_target", value: FrameRef | null, };

export type LifecycleMessage = { seq: number, severity: Severity, message: MsgRef, };

export type Lifecycle = {
/**
 * Les `LIFECYCLE_CAP` derniers messages, par numéro croissant.
 */
messages: Array<LifecycleMessage>, };

export type VideoFrames = { video: number, published: number, };

export type FrameTicket = number;

export type Thumbnails = { tickets: Array<FrameTicket>, };

export type ViewRect = { x: number, y: number, width: number, height: number, };

export type FrameRequest = { video: number, pres_idx: number,
/**
 * Partie de l'image à rendre. `None` : toute l'image.
 */
region: ViewRect | null,
/**
 * Taille de sortie en pixels.
 */
out_width: number, out_height: number, };

export type PixelLayoutName = "planar8" | "planar10" | "semi_planar8" | "semi_planar10";

export type DecodeModeName = "unknown" | "hardware" | "software" | "unavailable";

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
mode: DecodeModeName, };

export type FrameOutcome = { "type": "ready", descriptor: FrameDescriptor, } | { "type": "failed", error: ApiError, };

export type DecodeNotice = { "type": "fell_back_to_software", pres_idx: number | null, reason: MsgRef, } | { "type": "corrupt_frames", count: number, first_decode_idx: number | null, };

export type Event = { "type": "session", session: SessionId | null, state: SessionState, error: ApiError | null, } | { "type": "index_progress", session: SessionId, index: IndexInfo, frames: Array<VideoFrames>, } | { "type": "job", job: JobInfo, } | { "type": "lifecycle", message: LifecycleMessage, } | { "type": "structure_changed", session: SessionId, generation: number, } | { "type": "frame", session: SessionId, ticket: FrameTicket, outcome: FrameOutcome, } | { "type": "decode_mode", session: SessionId, video: number, mode: DecodeModeName, } | { "type": "decode", session: SessionId, video: number, notice: DecodeNotice, } | { "type": "analysis_available", session: SessionId, kinds: Array<AnalysisKind>, } | { "type": "report_counts", session: SessionId, counts: ReportCounts, } | { "type": "resync" };

export type Language = "system" | "fr" | "en";

export type Theme = "dark" | "light";

export type HwDecode = "auto" | "off";

export type LaunchPolicy = "auto" | "on_demand" | "always";

export type FormatChoice = "ts" | "h264" | "hevc" | "mpeg2";

export type UiSettings = { language: Language, theme: Theme,
/**
 * Hexadécimal en majuscules.
 */
hex_uppercase: boolean, };

export type VideoSettings = { hw_decode: HwDecode,
/**
 * Nombre de GOP décodés lors d'un saut, de 1 à 4 (décision D14).
 */
jump_gops: number, };

export type AnalysisSettings = { launch: LaunchPolicy, };

export type ReportSettings = {
/**
 * Nombre de messages par code au-delà duquel les suivants sont mis en sourdine ; 0 : pas de
 * sourdine. Pris en compte à la prochaine ouverture.
 */
mute_after: number, };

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

export type FormatSettings = {
/**
 * Extension en minuscules, sans point → format.
 */
extensions: { [key in string]: FormatChoice }, };

export type Settings = { version: number, ui: UiSettings, video: VideoSettings, analysis: AnalysisSettings, report: ReportSettings, tr101290: TrSettings, formats: FormatSettings, };

export type CodecName = "h264" | "hevc" | "mpeg2";

export type RootInfo = { "type": "transport_stream", packet_size: number, } | { "type": "raw_es", codec: CodecName, } | { "type": "other", name: string, };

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

export type NodeState = "error" | "warning" | "ok" | "pending";

export type StreamKindName = { "type": "video" } | { "type": "audio", codec: AudioCodecName | null, } | { "type": "subtitles" } | { "type": "teletext" } | { "type": "scte35" } | { "type": "data" };

export type NodeKind = { "type": "transport_stream", ts_id: number | null, packet_size: number, } | { "type": "pat" } | { "type": "cat" } | { "type": "sdt" } | { "type": "program",
/**
 * `program_number` de la PAT.
 */
program: number, pmt_pid: number, pcr_pid: number | null, service_name: string | null, provider: string | null, } | { "type": "stream", pid: number, stream_type: number, kind: StreamKindName, codec: CodecName | null, carries_pcr: boolean,
/**
 * Flux analysé (piste vidéo indexée).
 */
analyzed: boolean, video: number | null, } | { "type": "raw_es", codec: CodecName, video: number, } | { "type": "other", name: string, };

export type StructureNode = { id: string, kind: NodeKind, state: NodeState, errors: number, warnings: number, children: Array<StructureNode>, };

export type Structure = { generation: number, root: StructureNode, };

export type NavMode = "all" | "rap" | "intra";

export type NavAction = "first" | "prev_intra" | "prev" | "next" | "next_intra" | "last";

export type NavTarget = { "type": "frame", pres_idx: number, } | { "type": "none" } | { "type": "unknown" };

export type NavTargets = { video: number, from: number, mode: NavMode,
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

export type GotoFrame = { video: number, pres_idx: number, target: NavTarget, };

export type PictureKind = "I" | "P" | "B";

export type RapName = { "type": "none" } | { "type": "idr" } | { "type": "cra" } | { "type": "bla" } | { "type": "recovery" } | { "type": "intra", closed_gop: boolean, };

export type LeadingName = "none" | "skippable" | "decodable";

export type ParamSetName = "vps" | "sps" | "pps" | "sei" | "aud" | "seq_header" | "seq_ext" | "gop_header";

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
 * PTS du flux, 90 kHz.
 */
pts: number | null,
/**
 * DTS du flux ; `None` pour un PTS estimé ou sans horodatage.
 */
dts: number | null, pts_estimated: boolean,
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
decodable: boolean, };

export type FramesWindow = { video: number, mode: NavMode,
/**
 * Images publiées de la piste.
 */
published: number, items: Array<FrameItem>, };

export type InterpView = { "type": "name", name: string, } | { "type": "msg", message: MsgRef, };

export type NodeValue = { "type": "u", value: number, } | { "type": "s", value: number, } | { "type": "flag", value: boolean, } | { "type": "opaque" };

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
 * Rangs des enfants dans `nodes` : `[first, end)` (tout le sous-arbre, contigu ; vide pour
 * une feuille).
 */
children: [number, number], };

export type TreeEnd = "complete" | "cut" | "truncated" | "unreadable";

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

export type ParamUnitView = {
/**
 * 1er octet de l'unité (après le code de début) dans l'AU de l'image qui porte le jeu
 * (`ActiveParamView::decode_idx`, octets rendus par `syntax_bytes`), comme
 * `AuUnitView::offset` ; `None` si le jeu n'est pas dans les octets de cette AU (jeu porté
 * par un PES que l'entrée ne contient pas).
 */
offset: number | null, tree: UnitTreeView, };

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
 * Octet du fichier (TS : octet 0x47 du paquet).
 */
offset: number,
/**
 * Un arbre par unité, avec sa place dans l'AU qui porte le jeu : un, sauf `SeqHeader`
 * (en-tête et extensions).
 */
trees: Array<ParamUnitView>, };

export type AuUnitView = {
/**
 * 1er octet de l'unité dans l'AU (après le code de début).
 */
offset: number,
/**
 * Type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2).
 */
unit_type: number, tree: UnitTreeView, };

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

export type FrameEntryView = { decode_idx: number, pres_idx: number,
/**
 * Instant de l'index (90 kHz, PTS), clé de l'image ; ES brut : clé interne, jamais un
 * horodatage (`PtsOrderName::Decode`).
 */
time: number, picture: PictureKind, rap: RapName, leading: LeadingName, };

export type RatioView = { num: number, den: number, };

export type ScanName = "progressive" | "interlaced" | "unknown";

export type ChromaName = "monochrome" | "c420" | "c422" | "c444";

export type PicStructureName = "frame" | "top_field" | "bottom_field" | "field_pair" | "mbaff";

export type TimecodeView = { hours: number, minutes: number, seconds: number, frames: number,
/**
 * Images sautées pour compenser une cadence NTSC.
 */
drop_frame: boolean, };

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
 * Jeux de paramètres présents dans l'entrée (`SeqHeader`, `GopHeader` en MPEG-2).
 */
param_sets: Array<ParamSetName>, timecode: TimecodeView | null,
/**
 * `active_format` (AFD).
 */
afd: number | null, };

export type BlockRunView = { y: number, x0: number, x1: number, };

export type SliceShapeName = "runs" | "fmo" | "rows";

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

export type SliceGridView = {
/**
 * 16, ou la taille du CTB.
 */
block: number, width_blocks: number, height_blocks: number,
/**
 * Champ : les lignes de blocs sont celles de ce champ.
 */
structure: PicStructureName, shape: SliceShapeName, slices: Array<SliceAreaView>, };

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
tiles: TileGridView | null, };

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
mean_bps: number | null, };

export type PtsOrderName = "presentation" | "decode";

export type AudioCodecName = "aac_adts" | "aac_latm" | "ac3" | "eac3" | "ac4" | "mpeg_audio";

export type TrackKindName = { "type": "audio", codec: AudioCodecName | null, } | { "type": "subtitles" } | { "type": "teletext" } | { "type": "scte35" } | { "type": "video_other" } | { "type": "data" };

export type UnitKindName = "audio_frame" | "pes" | "section";

export type TimeKindName = "pts" | "derived" | "arrival" | "none";

export type AlignRuleName = "overlap" | "last_at_or_before" | "starts_in";

export type AlignStatusName = { "type": "complete" } | { "type": "partial" } | { "type": "near_discontinuity", unaligned: number, };

export type UnitView = { pid: number,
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
 * Instant brut sur 33 bits (90 kHz).
 */
pts33: number | null,
/**
 * Durée en ticks de 90 kHz (trames audio).
 */
duration: number | null,
/**
 * Instant dans le repère de l'index ; `None` : non alignée ou sans instant.
 */
time: number | null,
/**
 * Segment retenu de la vidéo de référence.
 */
seg: number | null,
/**
 * Segment courant de la vidéo de référence à l'extraction de l'unité.
 */
seg_hint: number, damaged: boolean, };

export type TrackUnitsView = { pid: number, kind: TrackKindName, rule: AlignRuleName, status: AlignStatusName, units: Array<UnitView>,
/**
 * Unités sans instant qui peuvent tomber dans l'image.
 */
unplaced: number, };

export type Alignment = { video: number, pres_idx: number,
/**
 * `Decode` (ES brut) : `time` et `duration` sont une clé interne et son pas, jamais un
 * horodatage à présenter.
 */
order: PtsOrderName,
/**
 * Instant de l'image dans le repère de l'index (ticks de 90 kHz).
 */
time: number, duration: number,
/**
 * L'image porte des sous-titres CEA-608/708.
 */
captions: boolean, tracks: Array<TrackUnitsView>, };

export type RunState = "running" | "complete" | "cancelled" | "failed";

export type AnalysisRef = { kind: AnalysisKind, run: number, state: RunState, bytes_done: number, bytes_total: number,
/**
 * Tâche qui l'a lancée.
 */
job: JobId | null, };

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
 */
auto: boolean | null, };

export type Analyses = { analyses: Array<AnalysisStatus>, };

export type StartedAnalyses = { jobs: Array<JobId>, };

export type TrIndicatorCode = "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "2.1" | "2.2" | "2.3a" | "2.3b" | "2.4" | "2.5" | "2.6";

export type TrPriority = "p1" | "p2";

export type IndicatorStateName = "pending" | "correct" | "not_evaluable" | "warning" | "error" | "disabled";

export type IndicatorRow = { indicator: TrIndicatorCode, pid: number | null, program: number | null, state: IndicatorStateName,
/**
 * Contrôles faits (créneaux évalués).
 */
checks: number,
/**
 * Débit moyen mesuré par 2.4, en bit/s.
 */
mean_bps: number | null, };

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
 * Image de la vidéo de référence du programme où l'analyse a situé l'occurrence (celui de
 * son PID, à défaut le premier de la PAT en vigueur à cet instant) qui contient sa position
 * (comme `ReportRow::frame`) ; `None` sans image situable.
 */
frame: FrameRef | null, };

export type SummaryRow = { indicator: TrIndicatorCode, pid: number | null, total: number, first: OccurrenceRef, last: OccurrenceRef, };

export type TrDashboard = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier.
 */
analysis: AnalysisRef | null, states: Array<IndicatorRow>, summary: Array<SummaryRow>, };

export type TrHistogram = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier (`buckets` vide).
 */
analysis: AnalysisRef | null,
/**
 * Indicateur de la requête.
 */
indicator: TrIndicatorCode, pid: number | null, offset_from: number, offset_to: number, buckets: Array<number>, };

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

export type PcrInfo = {
/**
 * `None` : aucune analyse TR lancée pour ce fichier (`rows` vide).
 */
analysis: AnalysisRef | null, pid: number, rows: Array<PcrInfoRowView>, };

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

export type PidBpsView = { pid: number, bps: number, };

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
total_bps: number, };

export type BitrateSeries = {
/**
 * `None` : aucune analyse de débits lancée pour ce fichier (`points` vide).
 */
analysis: AnalysisRef | null, points: Array<SeriesPointView>, };

export type ReportCounts = { errors: number, warnings: number, infos: number, muted: number,
/**
 * Analyses comptées : l'indexation (0) et l'analyse courante de chaque genre, par numéro
 * croissant (comme `ReportPage::runs`).
 */
runs: Array<number>, };

export type FamilyName = "file" | "transport" | "video" | "decode" | "tr101290" | "syntax";

export type PidFilter = { "type": "pid", pid: number, } | { "type": "none" };

export type ReportFilter = { severities: Array<Severity>, families: Array<FamilyName>, sub_families: Array<string>, pids: Array<PidFilter>,
/**
 * Identifiants Fluent.
 */
ids: Array<string>, text: string | null, };

export type ReportFrom = { "type": "start" } | { "type": "end" } | { "type": "after", seq: number, } | { "type": "before", seq: number, } | { "type": "row", row: number, };

export type FrameRef = { video: number, decode_idx: number, pres_idx: number | null, };

export type CauseRef = { "type": "indicator", indicator: TrIndicatorCode, packet: number, } | { "type": "transport_loss", packet: number, };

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
 * Instant d'arrivée, en ticks de 27 MHz.
 */
arrival: number | null, cause: CauseRef | null, };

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

export type ReportGroup = { id: string, pid: number | null, severity: Severity, family: FamilyName, stored: number, total: number, first_seq: number | null, };

export type ReportGroups = { groups: Array<ReportGroup>,
/**
 * D'autres groupes suivent, au-delà de [`MAX_GROUPS`].
 */
truncated: boolean,
/**
 * Analyses dont viennent les groupes (comme `ReportPage::runs`).
 */
runs: Array<number>, };

export type ReportOfFrame = { rows: Array<ReportRow>,
/**
 * D'autres messages de l'image suivent, au-delà de `limit`.
 */
more: boolean, };

export type Locale = "fr" | "en";
