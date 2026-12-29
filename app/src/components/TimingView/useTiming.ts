// Lectures de l'onglet Timing : la vue (`timing_view`, dont la première lecture lance l'analyse de timing
// qui attend ; `opened`, l'onglet étant ouvert, aussi la passe des buffers), puis les courbes, d'abord sur tout le
// fichier (elles placent les images sur l'axe), ensuite sur la fenêtre. La dérive et les buffers se lisent à part :
// `complete_to` vaut pour toutes les courbes d'une même lecture. Le moteur remplace une lecture de courbes par la
// suivante : elles passent une à une, et une relecture demandée pendant l'une d'elles la suit toujours (la fin de
// l'analyse n'est pas perdue). Ce qui est déjà lu ne se relit pas. Rien d'une autre vidéo n'est jamais rendu.
import type { CpbTest, CurveName, Event, PictureTiming, SessionId, TimingSeries, TimingView } from "@contract";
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

/**
 * Horodatages, marge et instant de l'image `idx` (rang de décodage) ; `pending` : pas encore lus. `delay` : aussi son
 * temps passé dans EB, que le moteur simule à nouveau.
 */
export function useTimingPicture(session: SessionId | null, video: number | null, idx: number | null, { delay = false } = {}): { picture: PictureTiming | null; pending: boolean } {
  const { attempt, settle } = useAttempt();
  const q = useEngineQuery("timing_picture", session !== null && video !== null && idx !== null ? { session, video, decode_idx: idx, ...(delay ? { eb_delay: true } : {}) } : null, {
    attempt,
    refreshOn: (e) => session !== null && concerns(e, session),
  });
  const error = settle(errorOf(q));
  const read = valueOf(q);
  const picture = read !== null && read.video === video && read.decode_idx === idx ? read : null;
  return { picture, pending: picture === null && error === null };
}

/** Courbes d'un panneau. */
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

/** Courbes de buffer à lire. */
export interface BufferCurves {
  curves: readonly CurveName[];
  cpb: CpbTest | null;
}

type Lane = "drift" | "buffer";
const LANES: readonly Lane[] = ["drift", "buffer"];

interface Read {
  owner: string;
  whole: TimingSeries | null;
  detail: TimingSeries | null;
  error: Failure | null;
}

/** Ce qui est lu et vaut encore, par ses paramètres ; `turn` change quand le moteur a du nouveau. */
interface Fresh {
  owner: string;
  whole: string;
  detail: string;
  turn: number;
}

export function useTimingCurves(o: {
  session: SessionId | null;
  video: number | null;
  audio: number | null;
  /** L'analyse de timing a de quoi répondre. */
  drift: boolean;
  /** `null` : aucune courbe de buffer. */
  buffer: BufferCurves | null;
  duration: number;
  /** `null` : tout le fichier. */
  window: Span | null;
  points: number;
}): Record<Lane, TimingCurves> {
  const client = useClient();
  const { session, video, audio, points } = o;
  // Clés de lecture de chaque panneau ; vide : rien à lire.
  const drift = o.drift ? JSON.stringify([session, video, audio, CURVES, null]) : "";
  const buffer = o.buffer === null ? "" : JSON.stringify([session, video, null, o.buffer.curves, o.buffer.cpb]);
  const [read, setRead] = useState<Record<Lane, Read | null>>({ drift: null, buffer: null });
  const [attempt, setAttempt] = useState(0);
  // Fenêtre lue : la dernière demandée, une fois posée.
  const wanted = o.window === null ? null : ([Math.floor(o.window[0]), Math.ceil(o.window[1])] as const);
  const wantedKey = JSON.stringify(wanted);
  const [asked, setAsked] = useState(wantedKey);
  useEffect(() => {
    const id = setTimeout(() => setAsked(wantedKey), SETTLE_MS);
    return () => clearTimeout(id);
  }, [wantedKey]);

  const fresh = useRef<Record<Lane, Fresh>>({ drift: { owner: "", whole: "", detail: "", turn: 0 }, buffer: { owner: "", whole: "", detail: "", turn: 0 } });
  const duration = useRef(o.duration);
  const again = useRef<() => void>(() => undefined);
  useLayoutEffect(() => {
    if (duration.current === o.duration) return;
    duration.current = o.duration;
    again.current();
  });

  useEffect(() => {
    const owners: Record<Lane, string> = { drift, buffer };
    if (session === null || video === null || (drift === "" && buffer === "")) return undefined;
    const ctrl = new AbortController();
    const zoom = JSON.parse(asked) as [number, number] | null;
    let busy = false;
    let dirty = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ask = (owner: string, from: number, to: number): Promise<TimingSeries> => {
      const [, , track, curves, cpb] = JSON.parse(owner) as [number, number, number | null, CurveName[], CpbTest | null];
      return client.query(
        "timing_series",
        { session, query: { video, ...(track === null ? {} : { audio: track }), curves, from, to: Math.max(to, from + 1), points, ...(cpb === null ? {} : { cpb }) } },
        { signal: ctrl.signal },
      );
    };
    const readLane = async (lane: Lane): Promise<void> => {
      const owner = owners[lane];
      const now = fresh.current[lane];
      if (now.owner !== owner) [now.owner, now.whole, now.detail] = [owner, "", ""];
      const keep = (change: Partial<Read>): void =>
        setRead((r) => {
          const last = r[lane]?.owner === owner ? r[lane] : { owner, whole: null, detail: null, error: null };
          return { ...r, [lane]: { ...last, error: null, ...change } };
        });
      const step = async (part: "whole" | "detail", [from, to]: readonly [number, number]): Promise<void> => {
        const key = JSON.stringify([from, to, points, attempt]);
        if (now[part] === key) return;
        const turn = now.turn;
        const value = await ask(owner, from, to);
        // Du nouveau pendant la lecture : elle se montre, et se refait.
        if (now.turn === turn) now[part] = key;
        keep({ [part]: value });
      };
      try {
        await step("whole", [0, duration.current]);
        if (zoom !== null && !dirty) await step("detail", zoom);
      } catch (e) {
        if (ctrl.signal.aborted || isAbort(e) || isSessionClosed(e)) throw e;
        if (toRepeat(e)) timer = setTimeout(start, RETRY_MS);
        else keep({ error: asFailure(e) });
      }
    };
    const run = async (): Promise<void> => {
      busy = true;
      try {
        do {
          dirty = false;
          for (const lane of LANES) if (owners[lane] !== "") await readLane(lane);
        } while (dirty && !ctrl.signal.aborted);
      } catch {
        // Vue fermée, ou paramètres changés : la lecture suivante est déjà partie.
        return;
      }
      busy = false;
    };
    function start(): void {
      clearTimeout(timer);
      if (busy) dirty = true;
      else void run();
    }
    /** Ce qui a été lu de ces panneaux ne vaut plus. */
    const forget = (lanes: readonly Lane[]): void => {
      for (const lane of lanes) {
        const f = fresh.current[lane];
        [f.whole, f.detail, f.turn] = ["", "", f.turn + 1];
      }
      start();
    };
    again.current = start;
    const off = client.onEvent((e) => {
      // La passe des buffers ne change rien à la dérive.
      if (concerns(e, session)) forget(e.type === "job" && e.job.kind === "buffers" ? ["buffer"] : LANES);
    });
    start();
    return () => {
      off();
      clearTimeout(timer);
      again.current = () => undefined;
      ctrl.abort();
    };
  }, [client, session, video, drift, buffer, points, asked, attempt]);

  const lane = (id: Lane, owner: string): TimingCurves => {
    const kept = owner !== "" && read[id]?.owner === owner ? read[id] : null;
    const detail = kept?.detail ?? null;
    return {
      whole: kept?.whole ?? null,
      detail,
      current: wanted === null ? kept?.whole?.to === o.duration : detail !== null && detail.from === wanted[0] && detail.to === wanted[1],
      error: kept?.error ?? null,
      retry: () => setAttempt((n) => n + 1),
    };
  };
  return { drift: lane("drift", drift), buffer: lane("buffer", buffer) };
}
