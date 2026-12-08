// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.

export const API_VERSION = 1;

export type SessionId = number;

export type JobId = number;

export type ParamValue = { "type": "int", "value": number } | { "type": "uint", "value": number } | { "type": "pid", "value": number } | { "type": "text", "value": string };

export type MsgRef = { id: string, params: Array<[string, ParamValue]>, };

export type Severity = "error" | "warning" | "info";

export type IoKind = "truncated" | "modified" | "discarded" | "not_found" | "access_denied" | "other";

export type NotReadyReason = "opening" | "not_published" | "not_committed" | "index_incomplete" | "no_analysis" | "job_running";

export type ApiError = { "type": "no_session" } | { "type": "session_closed", session: SessionId, } | { "type": "not_ready", reason: NotReadyReason, } | { "type": "unknown_video", video: number, } | { "type": "unknown_frame", video: number, index: number, } | { "type": "unknown_job", job: JobId, } | { "type": "invalid_request", field: string, } | { "type": "cancelled" } | { "type": "io", kind: IoKind, } | { "type": "decode", message: MsgRef, } | { "type": "unsupported" } | { "type": "workspace", message: MsgRef, } | { "type": "internal", message: MsgRef, };

export type Reply<T> = { "type": "ready", session: SessionId, value: T, } | { "type": "deferred", session: SessionId, job: JobId, };

export type Answer<T> = { session: SessionId, value: T, };

export type SessionState = "idle" | "opening" | "needs_format" | "ready" | "failed" | "closed";

export type Priority = "interactive" | "near" | "background";

export type JobKind = "index" | "transport" | "syntax_check" | "export" | "search_rebuild" | "query";

export type JobState = "pending" | "running" | "done" | "cancelled" | "failed";

export type JobStep = "waiting_for_index" | "waiting_for_slot" | "reading" | "writing" | "finishing";

export type AnalysisKind = "tr" | "bitrate" | "syntax";

export type RunRef = { kind: AnalysisKind, run: number, };

export type JobInfo = { id: JobId, session: SessionId, kind: JobKind, priority: Priority, state: JobState,
/**
 * De 0 à 1 ; `None` si la tâche n'a pas de mesure d'avancement.
 */
progress: number | null, step: JobStep | null, runs: Array<RunRef>, error: ApiError | null, };

export type JobResult = { "type": "unit" } | { "type": "structure", value: StructureTree, } | { "type": "frame_window", value: FrameWindow, };

export type LifecycleMessage = { seq: number, severity: Severity, message: MsgRef, };

export type VideoFrames = { video: number, published: number, };

export type FrameTicket = number;

export type ViewRect = { x: number, y: number, w: number, h: number, };

export type FrameRequest = { video: number, pres_idx: number,
/**
 * Partie de l'image à rendre. `None` : toute l'image.
 */
region: ViewRect | null,
/**
 * Taille de sortie en pixels.
 */
out_w: number, out_h: number, };

export type PixelLayoutName = "planar8" | "planar10" | "semi_planar8" | "semi_planar10";

export type DecodeModeName = "unknown" | "hardware" | "software";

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
full_w: number, full_h: number,
/**
 * Région réellement rendue (bornée à l'image, alignée sur le pair).
 */
region: ViewRect, out_w: number, out_h: number, layout: PixelLayoutName, planes: Array<PlaneDesc>,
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

export type DecodeNotice = { "type": "fell_back_to_software", at_pres: number | null, reason: MsgRef, } | { "type": "corrupt_frames", count: number, first_decode_idx: number | null, };

export type Event = { "type": "session", session: SessionId | null, state: SessionState, error: ApiError | null, } | { "type": "index_progress", session: SessionId, bytes_done: number, bytes_total: number, complete: boolean, frames: Array<VideoFrames>, } | { "type": "job", job: JobInfo, } | { "type": "lifecycle", message: LifecycleMessage, } | { "type": "structure_changed", session: SessionId, generation: number, } | { "type": "frame", session: SessionId, ticket: FrameTicket, outcome: FrameOutcome, } | { "type": "decode_mode", session: SessionId, video: number, mode: DecodeModeName, } | { "type": "decode", session: SessionId, video: number, notice: DecodeNotice, } | { "type": "resync" };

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
 * Codes des indicateurs actifs (« 1.1 », « 2.3a »…).
 */
enabled: Array<string>, pat_interval_ms: number, pmt_interval_ms: number, pid_missing_ms: number, pid_missing_all_streams: boolean, pcr_interval_ms: number, pcr_discontinuity_ms: number, pcr_accuracy_ns: number, pts_interval_ms: number, ignore_tei: boolean,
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
 * PID d'un TS ; identifiant interne de la piste pour un ES brut.
 */
id: number, codec: CodecName,
/**
 * Programme (TS) ; `None` hors programme ou sans programme.
 */
program: number | null,
/**
 * Images publiées à cet instant (le nombre grandit pendant l'indexation).
 */
frames: number, };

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

export type SessionInfo = {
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

export type StreamKindName = "video" | "audio" | "audio_aac" | "audio_aac_latm" | "audio_ac3" | "audio_eac3" | "audio_ac4" | "audio_mpeg" | "subtitles" | "teletext" | "scte35" | "data";

export type NodeKind = { "type": "transport_stream", ts_id: number | null, packet_size: number, } | { "type": "pat" } | { "type": "cat" } | { "type": "sdt" } | { "type": "program", number: number, pmt_pid: number, pcr_pid: number | null, service_name: string | null, provider: string | null, } | { "type": "stream", pid: number, stream_type: number, kind: StreamKindName, codec: CodecName | null, carries_pcr: boolean, analysed: boolean, video: number | null, } | { "type": "raw_es", codec: CodecName, video: number, } | { "type": "other", name: string, };

export type StructureNode = { id: string, kind: NodeKind, state: NodeState, errors: number, warnings: number, children: Array<StructureNode>, };

export type StructureTree = { generation: number, root: StructureNode, };

export type NavMode = "all" | "rap" | "intra";

export type NavAction = "first" | "prev_intra" | "prev" | "next" | "next_intra" | "last";

export type NavTarget = { "type": "frame", pres_idx: number, } | { "type": "none" } | { "type": "unknown" };

export type NavTargets = { from: number, mode: NavMode,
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

export type FrameWindow = { video: number, mode: NavMode,
/**
 * Images publiées de la piste.
 */
published: number, items: Array<FrameItem>, };
