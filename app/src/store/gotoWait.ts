// « Aller à » une image pas encore indexée (PERF.OPEN.01, 2e critère) : au lieu d'un refus, le saut
// attend l'indexation. L'attente suit la progression publiée par le moteur (`index_progress`, tâche
// `index`) et redemande `goto_frame` quand la piste a publié au-delà de l'image, ou quand
// l'indexation s'arrête. L'attente est posée dans le store (`gotoPending`) : l'interface en montre
// l'indicateur jusqu'à ce que l'image soit peinte.
import type { NavTarget, SessionId } from "@contract";
import type { StoreApi } from "zustand";
import type { EngineClient } from "../api/client";
import type { AppState } from "./app";
import { publishedOf } from "./app";
import { gotoTrace } from "./gotoTrace";
import { whenPainted } from "./painted";

/**
 * Saut en attente : de la première réponse de `goto_frame` (`asking`, après
 * `GOTO_ASK_INDICATOR_MS`), de l'indexation (`waiting`), puis de l'image peinte (`landing`).
 */
export interface GotoPending {
  session: SessionId;
  video: number;
  presIdx: number;
  phase: "asking" | "waiting" | "landing";
}

/**
 * Délai avant l'indicateur d'une première demande `goto_frame` encore sans réponse (Ruling 10 de
 * M8c) : une réponse rapide (10 à 160 ms relevés sur `uhd_big` à cache froid) ne le fait pas
 * clignoter ; une réponse lente le montre au plus tard après ce délai.
 */
export const GOTO_ASK_INDICATOR_MS = 150;

/**
 * Délai maximal de la première réponse de `goto_frame` (Ruling 10 de M8c) : au-delà, le saut finit
 * avec un message (`goto-no-answer`) et une réponse tardive est ignorée. 20 fois le seuil d'un saut
 * (PERF.SEEK.01, 500 ms), sous le plafond de 30 s des reprises du pont (`MAX_AUTO_RETRY_MS`).
 */
export const GOTO_ASK_TIMEOUT_MS = 10_000;

/**
 * Suit la première demande `goto_frame` d'un saut : indicateur (`asking`) après
 * `GOTO_ASK_INDICATOR_MS`, retiré dès qu'un autre geste invalide la navigation (`holds`) ;
 * `onTimeout` sans réponse après `GOTO_ASK_TIMEOUT_MS` (seulement si la navigation vaut encore :
 * sinon le dernier geste gagne, sans message). La fonction rendue s'appelle à l'arrivée de la
 * réponse : elle retire l'indicateur et dit si la réponse compte encore (`false` : délai dépassé).
 */
export function watchGotoAnswer(
  store: StoreApi<AppState>,
  req: { session: SessionId; video: number; presIdx: number },
  holds: () => boolean,
  onTimeout: () => void,
): () => boolean {
  const mine: GotoPending = { ...req, phase: "asking" };
  let done = false;
  const end = (): void => {
    done = true;
    clearTimeout(show);
    clearTimeout(expire);
    unsubscribe();
    if (store.getState().gotoPending === mine) store.setState({ gotoPending: null });
  };
  const show = setTimeout(() => {
    if (!done && holds()) store.setState({ gotoPending: mine });
  }, GOTO_ASK_INDICATOR_MS);
  const expire = setTimeout(() => {
    if (done) return;
    const ok = holds();
    gotoTrace("ask-timeout", { holds: ok });
    end();
    if (ok) onTimeout();
  }, GOTO_ASK_TIMEOUT_MS);
  const unsubscribe = store.subscribe((s) => {
    if (!done && s.gotoPending === mine && !holds()) store.setState({ gotoPending: null });
  });
  return () => {
    if (done) {
      gotoTrace("late-answer");
      return false;
    }
    end();
    return true;
  };
}

/** Fin d'une attente sans saut. */
export type GotoWaitEnd =
  /** L'indexation est finie et l'image n'existe pas (`goto-beyond-end`). */
  | { type: "none" }
  /** L'indexation s'est arrêtée (échec, annulation, fichier fermé) avant l'image. */
  | { type: "stopped" }
  /** `goto_frame` a échoué. */
  | { type: "failed"; error: unknown }
  /** Autre geste de l'utilisateur, autre session : rien à dire (le dernier geste gagne). */
  | { type: "cancelled" };

/** Indexation de la session arrêtée sans être allée au bout (annulée ou en échec). */
function indexStopped(s: AppState, session: SessionId): boolean {
  if (s.index?.cancelled === true) return true;
  let last: { job: number; state: string } | null = null;
  for (const j of Object.values(s.jobs)) {
    if (j.session !== session || j.kind !== "index") continue;
    if (last === null || j.job > last.job) last = j;
  }
  return last !== null && (last.state === "failed" || last.state === "cancelled");
}

/** Indexation finie ou arrêtée : `goto_frame` dit désormais le dernier mot. */
function indexEnded(s: AppState, session: SessionId): boolean {
  return s.index?.complete === true || indexStopped(s, session);
}

/**
 * Attend que l'image `presIdx` de `video` soit indexée, puis appelle `go` (qui la rend courante) et
 * garde l'indicateur jusqu'à ce qu'elle soit peinte. `holds` dit si la navigation vaut encore
 * (`beginNavigation` : le dernier geste gagne). `end` dit une fin sans saut.
 */
export function waitForIndexedFrame(
  store: StoreApi<AppState>,
  client: EngineClient,
  req: { session: SessionId; video: number; presIdx: number },
  holds: () => boolean,
  on: { go: (presIdx: number) => void; end: (e: GotoWaitEnd) => void },
): void {
  let mine: GotoPending = { ...req, phase: "waiting" };
  gotoTrace("wait-begin", { presIdx: req.presIdx });
  store.setState({ gotoPending: mine });
  let inFlight = false;
  // Images publiées de la piste à la dernière demande, et fin de l'indexation déjà demandée : une
  // nouvelle demande seulement quand l'une ou l'autre a changé.
  let askedPublished: number | null = null;
  let askedEnd = false;
  let stopPaint: (() => void) | null = null;
  let unsubscribe = (): void => undefined;

  const finish = (e: GotoWaitEnd | null): void => {
    unsubscribe();
    stopPaint?.();
    stopPaint = null;
    if (store.getState().gotoPending === mine) store.setState({ gotoPending: null });
    if (e !== null) on.end(e);
  };

  /**
   * L'attente vaut encore ; sinon elle est retirée : sans message pour un autre geste de
   * l'utilisateur, avec sa cause (`stopped`) pour le fichier fermé. Un état de session passager
   * (autre que fermé ou en échec) ne la retire pas : elle reprend au retour de l'état prêt.
   */
  const alive = (): boolean => {
    const s = store.getState();
    if (s.gotoPending !== mine) {
      gotoTrace("wait-replaced", { phase: mine.phase });
      finish(null);
      return false;
    }
    const state = s.sessionId === req.session ? s.session?.state : undefined;
    if (mine.phase === "waiting" && (state === "closed" || state === "failed")) {
      gotoTrace("wait-stopped", { state });
      finish({ type: "stopped" });
      return false;
    }
    const ok =
      mine.phase === "waiting"
        ? holds()
        : s.sessionId === req.session && s.current?.video === req.video && s.current.presIdx === req.presIdx;
    if (!ok) {
      gotoTrace("wait-cancelled", {
        phase: mine.phase,
        holds: holds(),
        state: s.session?.state ?? null,
        sessionId: s.sessionId,
        current: s.current,
      });
      finish({ type: "cancelled" });
    }
    return ok;
  };

  // Image trouvée : elle devient courante, l'indicateur reste jusqu'à ce qu'elle soit peinte.
  const land = (): void => {
    // Le saut change l'image courante : l'abonnement est suspendu le temps de passer à l'attente de
    // l'image peinte (sinon ce changement passerait pour un autre geste).
    unsubscribe();
    on.go(req.presIdx);
    mine = { ...req, phase: "landing" };
    store.setState({ gotoPending: mine });
    if (!alive()) return;
    unsubscribe = store.subscribe(check);
    stopPaint = whenPainted(store, req, () => {
      stopPaint = null;
      finish(null);
    });
  };

  const ask = (): void => {
    inFlight = true;
    const s = store.getState();
    askedPublished = publishedOf(s.published, req.video) ?? 0;
    const atEnd = indexEnded(s, req.session);
    if (atEnd) askedEnd = true;
    client.answer("goto_frame", { session: req.session, video: req.video, pres_idx: req.presIdx }).then(
      (g) => {
        inFlight = false;
        gotoTrace("wait-answer", { target: g.target.type, atEnd, published: askedPublished });
        if (!alive()) return;
        const t: NavTarget = g.target;
        if (t.type === "frame") land();
        else if (t.type === "none") finish({ type: "none" });
        // Indexation arrêtée et image toujours inconnue : elle ne viendra plus.
        else if (atEnd) finish({ type: "stopped" });
        else check();
      },
      (error: unknown) => {
        inFlight = false;
        if (!alive()) return;
        finish({ type: "failed", error });
      },
    );
  };

  function check(): void {
    if (!alive() || mine.phase !== "waiting" || inFlight) return;
    const s = store.getState();
    // État passager : l'attente reste, la demande attend le retour de l'état prêt.
    if (s.session?.state !== "ready") return;
    const published = publishedOf(s.published, req.video) ?? 0;
    const grown = published > req.presIdx && published !== askedPublished;
    if (grown || (indexEnded(s, req.session) && !askedEnd)) ask();
  }

  unsubscribe = store.subscribe(check);
  check();
}
