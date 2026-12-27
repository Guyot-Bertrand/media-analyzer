// Lectures de la fiche : séquences de la vidéo courante, séquence de l'image courante, puis sa fiche,
// relue quand le contrôle avance. Une réponse « pas encore prête » n'est jamais un échec : elle est
// redemandée. Pendant l'indexation, les séquences ne sont relues que par paliers (leur lecture parcourt
// les jeux de paramètres déjà indexés).
import type { CodecName, Event, SessionId, VideoCheck, VideoSequenceView, VideoSheet } from "@contract";
import { useEffect, useRef, useState } from "react";
import { EngineFailure, type TransportFailure } from "../../api/errors";
import { useAnalyses } from "../../hooks/useAnalyses";
import { type QueryState, errorOf, useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useFrameItem } from "../../hooks/useFrameItem";
import { useApp } from "../../store/context";
import { syntaxJob } from "../SyntaxView/CheckStatus";
import { isRewritten } from "./check";

/** Attente avant de redemander une réponse pas encore prête (ms). */
const RETRY_MS = 500;
/** Relectures au plus pendant l'indexation. */
const INDEX_STEPS = 20;
/** Au plus une relecture de la fiche par ce délai pendant le contrôle (ms) ; ses changements d'état, toujours. */
const RUNNING_MS = 1000;

export interface SheetState {
  session: SessionId | null;
  video: number | null;
  codec: CodecName | null;
  /** Indexation finie, annulée ou en échec : plus aucune image à venir. */
  indexEnded: boolean;
  indexComplete: boolean;
  /** `null` : pas encore lues. */
  sequences: readonly VideoSequenceView[] | null;
  /** Liste lue indexation finie : vide, elle le restera. */
  sequencesFinal: boolean;
  truncated: boolean;
  /** Image courante au-delà de la liste tronquée : `sequence` n'est pas la sienne. */
  beyond: boolean;
  /** Image courante avant la première séquence : `sequence` est celle qui suit. */
  before: boolean;
  /** Séquence montrée : celle de l'image courante. */
  sequence: VideoSequenceView | null;
  /** Fiche de `sequence` ; `null` : pas encore lue. */
  sheet: VideoSheet | null;
  /** Dernière fiche lue de cette vidéo, de n'importe quelle séquence : son contrôle et ses comptes. */
  latest: VideoSheet | null;
  /** Contrôle de chaque vidéo du fichier ; `null` : pas encore lu. */
  checks: readonly VideoCheck[] | null;
  /** Échec d'une lecture (jamais « pas encore prête »). */
  error: EngineFailure | TransportFailure | null;
  retry: () => void;
}

function notReady<T>(q: QueryState<T>): boolean {
  const e = errorOf(q);
  return e instanceof EngineFailure && e.error.type === "not_ready";
}

/** Fiche d'un contrôle qui a échoué depuis : plus rien n'y est dit conforme. */
function asFailed(sheet: VideoSheet): VideoSheet {
  if (sheet.pass.type === "failed") return sheet;
  return {
    ...sheet,
    pass: { type: "failed", percent: 0 },
    unjudged: null,
    rows: sheet.rows.map((r) => (r.verdict === "ok" ? { ...r, verdict: "pending" } : r)),
  };
}

/**
 * `live` : la fiche est à l'écran. Sinon (son état seul est montré, barre d'état et rapport), elle n'est pas
 * relue à chaque pas du contrôle, seulement quand il change d'état.
 */
export function useVideoSheet(live = true): SheetState {
  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const file = useApp((s) => s.session?.file ?? null);
  const current = useApp((s) => s.current);
  const index = useApp((s) => s.index);
  const jobs = useApp((s) => s.jobs);
  const conformance = useApp((s) => s.settings?.conformance);
  const launch = useApp((s) => s.settings?.analysis.launch);
  const session = ready ? sessionId : null;
  const video = current?.video ?? file?.video ?? null;
  const base = session !== null && video !== null ? { session, video } : null;

  const indexFailed = Object.values(jobs).some((j) => j.session === session && j.kind === "index" && j.state === "failed");
  const indexComplete = index?.complete === true;
  const indexEnded = indexComplete || index?.cancelled === true || indexFailed;
  const step =
    index === null || index.bytes_total === 0 ? 0 : Math.floor((index.bytes_done / index.bytes_total) * INDEX_STEPS);
  const indexed = indexEnded ? "end" : String(step);

  const checks = useAnalyses(session)?.videos ?? null;
  const [attempt, setAttempt] = useState(0);
  const sequencesQ = useEngineQuery("video_sequences", base, { attempt, version: indexed });
  const read = valueOf(sequencesQ);
  const list = read !== null && read.video === video ? read : null;
  const { item } = useFrameItem(base, current?.presIdx ?? null, attempt);
  const at = item?.decode_idx ?? null;
  // Image courante pas (encore) située : la dernière séquence qui l'était, sinon la 1re.
  const [last, setLast] = useState<{ owner: string; index: number }>({ owner: "", index: 0 });
  const owner = `${session ?? ""}:${video ?? ""}`;
  const sequences = list?.sequences ?? null;
  const own = at === null ? undefined : sequences?.find((s) => at >= s.first && at <= s.last);
  const before = at !== null && at < (sequences?.[0]?.first ?? 0);
  const found = at === null ? undefined : (own ?? (before ? sequences?.[0] : sequences?.at(-1)));
  if (found !== undefined && (last.owner !== owner || last.index !== found.index)) setLast({ owner, index: found.index });
  const kept = last.owner === owner ? last.index : 0;
  const sequence = found ?? sequences?.find((s) => s.index === kept) ?? sequences?.[0] ?? null;

  const checking = Object.values(jobs).some((j) => j.session === session && j.kind === "syntax_check" && j.state === "running");
  // Dernier état du contrôle annoncé par le moteur.
  const seenJob = useRef("");
  const readAt = useRef(-RUNNING_MS);
  /** Une relecture au plus par `RUNNING_MS`. */
  const due = (): boolean => {
    const now = performance.now();
    if (now - readAt.current < RUNNING_MS) return false;
    readAt.current = now;
    return true;
  };
  const refreshOn = (e: Event): boolean => {
    switch (e.type) {
      case "job": {
        if (e.job.session !== session || e.job.kind !== "syntax_check") return false;
        const state = `${session}:${e.job.job}:${e.job.state}`;
        if (seenJob.current === state) return live && due();
        seenJob.current = state;
        readAt.current = performance.now();
        return true;
      }
      // Pendant l'indexation, ces comptes ne sont pas ceux du contrôle.
      case "report_counts":
        return e.session === session && indexEnded && (!checking || (live && due()));
      case "analysis_available":
        return e.session === session;
      case "resync":
        return true;
      default:
        return false;
    }
  };
  const sheetQ = useEngineQuery("video_sheet", base !== null && sequence !== null ? { ...base, sequence: sequence.index } : null, {
    attempt,
    version: JSON.stringify([indexed, conformance ?? null, launch ?? null, live]),
    refreshOn,
  });
  const failed = (notReady(sequencesQ) ? null : errorOf(sequencesQ)) ?? (notReady(sheetQ) ? null : errorOf(sheetQ));
  // Contrôle en échec, et fiche qui ne peut plus être relue : la dernière lue dit encore ce qui ne tient plus.
  const job = syntaxJob(jobs);
  const lost = isRewritten(job) || (job?.state === "failed" && failed !== null);
  const read2 = valueOf(sheetQ);
  const value = read2 !== null && lost ? asFailed(read2) : read2;
  // Jamais la fiche d'une autre vidéo ni d'une autre séquence.
  const sheet = value !== null && value.video === video && value.sequence === sequence?.index ? value : null;

  const waiting = notReady(sequencesQ) || notReady(sheetQ);
  useEffect(() => {
    if (!waiting) return undefined;
    const timer = setTimeout(() => setAttempt((a) => a + 1), RETRY_MS);
    return () => clearTimeout(timer);
  }, [waiting, attempt]);

  return {
    session,
    video,
    codec: file?.videos.find((v) => v.video === video)?.codec ?? null,
    indexEnded,
    indexComplete,
    sequences,
    sequencesFinal: indexEnded && sequencesQ.status === "ready",
    truncated: list?.truncated ?? false,
    beyond: list?.truncated === true && at !== null && own === undefined && at > (sequences?.at(-1)?.last ?? at),
    before,
    sequence,
    sheet,
    checks,
    latest: value !== null && value.video === video ? value : null,
    error: failed,
    retry: () => setAttempt((a) => a + 1),
  };
}
