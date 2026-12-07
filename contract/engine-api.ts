// Généré par ma-engine (cargo nextest run -p ma-engine contract). Ne pas modifier.

export const API_VERSION = 1;

export type SessionId = number;

export type JobId = number;

export type ParamValue = { "type": "int", "value": number } | { "type": "u_int", "value": number } | { "type": "pid", "value": number } | { "type": "text", "value": string };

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

export type LifecycleMessage = { seq: number, severity: Severity, message: MsgRef, };

export type Event = { "type": "session", session: SessionId | null, state: SessionState, error: ApiError | null, } | { "type": "index_progress", session: SessionId, bytes_done: number, bytes_total: number, complete: boolean, } | { "type": "job", job: JobInfo, } | { "type": "lifecycle", message: LifecycleMessage, } | { "type": "resync" };
