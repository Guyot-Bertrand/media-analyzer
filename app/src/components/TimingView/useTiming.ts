// Lectures de l'onglet Timing : la vue (`timing_view`, dont la première lecture lance l'analyse de timing
// qui attend ; `opened`, l'onglet étant ouvert, aussi la passe des buffers), puis les courbes, d'abord sur tout le fichier (elles placent les images sur
// l'axe), ensuite sur la fenêtre. Le moteur remplace une lecture de courbes par la suivante : elles passent une
// à une, et une relecture demandée pendant l'une d'elles la suit toujours (la fin de l'analyse n'est pas
// perdue). Rien d'une autre vidéo n'est jamais rendu.
import type { Event, PictureTiming, SessionId, TimingSeries, TimingView } from "@contract";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { replacedByEngine } from "../../api/client";
import { EngineFailure, type TransportFailure, asFailure, isAbort, isSessionClosed } from "../../api/errors";
import { errorOf, useEngineQuery, valueOf } from "../../hooks/useEngineQuery";
import { useApp, useClient } from "../../store/context";
import type { Span } from "./axis";
import { CURVES } from "./format";

/** Attente avant de redemander une réponse pas encore prête (ms). */
const RETRY_MS = 500;
/** Repos avant de lire une fenêtre qui change (molette, glisser). */
const SETTLE_MS = 80;

type Failure = EngineFailure | TransportFailure;

const notReady = (e: unknown): boolean => e instanceof EngineFailure && e.error.type === "not_ready";
/** Pas prête, ou remplacée dans le moteur par une lecture plus récente (autre lecteur) : à redemander. */
const toRepeat = (e: unknown): boolean => notReady(e) || replacedByEngine(e);

function concerns(e: Event, session: SessionId): boolean {
  return e.type === "resync" || (e.type === "job" && e.job.session === session && (e.job.kind === "timing" || e.job.kind === "buffers"));
}

/** Relance d'une lecture : à la main, ou seule tant qu'elle n'a pas pu aboutir (ce n'est pas une erreur). */
function useAttempt(): { attempt: number; retry: () => void; settle: (error: Failure | null) => Failure | null } {
  const [attempt, setAttempt] = useState(0);
  const [waiting, setWaiting] = useState(false);
  useEffect(() => {
    if (!waiting) return undefined;
    const id = setInterval(() => setAttempt((n) => n + 1), RETRY_MS);
    return () => clearInterval(id);
  }, [waiting]);
  return {
    attempt,
    retry: () => setAttempt((n) => n + 1),
    settle: (error) => {
      const early = toRepeat(error);
      if (early !== waiting) setWaiting(early);
      return early ? null : error;
    },
  };
}

/**
 * `progress` : relue aussi à l'avancement de l'analyse, pas seulement quand elle change d'état. `opened` : l'onglet
 * est ouvert, donc la passe des buffers qui l'attendait démarre.
 */
export function useTimingView(session: SessionId | null, video: number | null, { progress = true, opened = false } = {}): { view: TimingView | null; error: Failure | null; retry: () => void } {
  const { attempt, retry, settle } = useAttempt();
  const indexEnded = useApp((s) => s.index?.complete === true || s.index?.cancelled === true);
  const settings = useApp((s) => (s.settings === null ? "" : JSON.stringify([s.settings.timing, s.settings.analysis.launch])));
  // Le moteur ne lance rien pour une vidéo qu'il n'a pas encore choisie : relue quand il l'a fait.
  const taken = useApp((s) => s.videoTaken);
  const q = useEngineQuery("timing_view", session === null || video === null ? null : { session, video, ...(opened ? { opened } : {}) }, {
    attempt,
    version: `${indexEnded} ${settings} ${taken}`,
    refreshOn: (e) =>
      session !== null && (e.type === "report_counts" ? e.session === session : concerns(e, session) && (progress || e.type !== "job" || e.job.state !== "running")),
  });
  const read = valueOf(q);
  const error = settle(errorOf(q));
  return { view: read?.video === video ? read : null, error, retry };
}

/** Horodatages, marge et instant de l'image `idx` (rang de décodage) ; `pending` : pas encore lus. */
export function useTimingPicture(session: SessionId | null, video: number | null, idx: number | null): { picture: PictureTiming | null; pending: boolean } {
  const { attempt, settle } = useAttempt();
  const q = useEngineQuery("timing_picture", session !== null && video !== null && idx !== null ? { session, video, decode_idx: idx } : null, {
    attempt,
    refreshOn: (e) => session !== null && concerns(e, session),
  });
  const error = settle(errorOf(q));
  const read = valueOf(q);
  const picture = read !== null && read.video === video && read.decode_idx === idx ? read : null;
  return { picture, pending: picture === null && error === null };
}

export interface TimingCurves {
  /** Courbes de tout le fichier. */
  whole: TimingSeries | null;
  /** Dernières courbes d'une fenêtre ; `null` : jamais zoomé. */
  detail: TimingSeries | null;
  /** `detail` (ou `whole` sans zoom) est bien celles de la fenêtre montrée. */
  current: boolean;
  error: Failure | null;
  retry: () => void;
}

interface Read {
  owner: string;
  whole: TimingSeries | null;
  detail: TimingSeries | null;
  error: Failure | null;
}

export function useTimingCurves(o: {
  session: SessionId | null;
  video: number | null;
  audio: number | null;
  /** L'analyse a de quoi répondre. */
  enabled: boolean;
  duration: number;
  /** `null` : tout le fichier. */
  window: Span | null;
  points: number;
}): TimingCurves {
  const client = useClient();
  const { session, video, audio, enabled, points } = o;
  const owner = JSON.stringify([session, video, audio]);
  const [read, setRead] = useState<Read | null>(null);
  const [attempt, setAttempt] = useState(0);
  // Fenêtre lue : la dernière demandée, une fois posée.
  const wanted = o.window === null ? null : ([Math.floor(o.window[0]), Math.ceil(o.window[1])] as const);
  const wantedKey = JSON.stringify(wanted);
  const [asked, setAsked] = useState(wantedKey);
  useEffect(() => {
    const id = setTimeout(() => setAsked(wantedKey), SETTLE_MS);
    return () => clearTimeout(id);
  }, [wantedKey]);

  const duration = useRef(o.duration);
  const again = useRef<() => void>(() => undefined);
  useLayoutEffect(() => {
    if (duration.current === o.duration) return;
    duration.current = o.duration;
    again.current();
  });

  useEffect(() => {
    if (!enabled || session === null || video === null) return undefined;
    const ctrl = new AbortController();
    const mine = JSON.stringify([session, video, audio]);
    const zoom = JSON.parse(asked) as [number, number] | null;
    let busy = false;
    let dirty = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ask = (from: number, to: number): Promise<TimingSeries> =>
      client.query(
        "timing_series",
        { session, query: { video, ...(audio === null ? {} : { audio }), curves: [...CURVES], from, to: Math.max(to, from + 1), points } },
        { signal: ctrl.signal },
      );
    const run = async (): Promise<void> => {
      busy = true;
      do {
        dirty = false;
        try {
          const whole = await ask(0, duration.current);
          setRead((r) => ({ owner: mine, whole, detail: r?.owner === mine ? r.detail : null, error: null }));
          if (zoom !== null && !dirty) {
            const detail = await ask(...zoom);
            setRead((r) => (r?.owner === mine ? { ...r, detail } : r));
          }
        } catch (e) {
          if (ctrl.signal.aborted || isAbort(e) || isSessionClosed(e)) return;
          if (toRepeat(e)) timer = setTimeout(start, RETRY_MS);
          else setRead((r) => ({ owner: mine, whole: null, detail: null, ...(r?.owner === mine ? r : {}), error: asFailure(e) }));
        }
      } while (dirty && !ctrl.signal.aborted);
      busy = false;
    };
    function start(): void {
      clearTimeout(timer);
      if (busy) dirty = true;
      else void run();
    }
    again.current = start;
    const off = client.onEvent((e) => {
      if (concerns(e, session)) start();
    });
    start();
    return () => {
      off();
      clearTimeout(timer);
      again.current = () => undefined;
      ctrl.abort();
    };
  }, [client, session, video, audio, enabled, points, asked, attempt]);

  const kept = enabled && read?.owner === owner ? read : null;
  const detail = kept?.detail ?? null;
  return {
    whole: kept?.whole ?? null,
    detail,
    current: wanted === null ? kept?.whole?.to === o.duration : detail !== null && detail.from === wanted[0] && detail.to === wanted[1],
    error: kept?.error ?? null,
    retry: () => setAttempt((n) => n + 1),
  };
}
