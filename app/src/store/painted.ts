// Images peintes par la vue Vidéo, pour ceux qui attendent qu'une image demandée soit à l'écran
// (« Aller à » au-delà de l'index, PERF.OPEN.01). La vue s'inscrit tant qu'elle est montée ; sans
// vue montée, aucune image n'est à attendre.
import type { SessionId } from "@contract";
import type { StoreApi } from "zustand";
import type { AppState } from "./app";

/** Image de la vue Vidéo : session, piste, rang de présentation. */
export interface PaintedFrame {
  session: SessionId;
  video: number;
  presIdx: number;
}

interface Painters {
  views: number;
  /** Dernière image peinte (ou renoncée) par la vue montée. */
  last: PaintedFrame | null;
  waiters: Set<Waiter>;
}

interface Waiter {
  frame: PaintedFrame;
  done: () => void;
}

const painters = new WeakMap<StoreApi<AppState>, Painters>();

function of(store: StoreApi<AppState>): Painters {
  let p = painters.get(store);
  if (p === undefined) {
    p = { views: 0, last: null, waiters: new Set() };
    painters.set(store, p);
  }
  return p;
}

function same(a: PaintedFrame, b: PaintedFrame): boolean {
  return a.session === b.session && a.video === b.video && a.presIdx === b.presIdx;
}

function release(p: Painters, which: (w: Waiter) => boolean): void {
  for (const w of [...p.waiters]) {
    if (!which(w)) continue;
    p.waiters.delete(w);
    w.done();
  }
}

/** Vue Vidéo montée ; la fonction rendue la retire (les attentes en cours finissent alors). */
export function attachVideoView(store: StoreApi<AppState>): () => void {
  const p = of(store);
  p.views += 1;
  let attached = true;
  return () => {
    if (!attached) return;
    attached = false;
    p.views -= 1;
    if (p.views > 0) return;
    p.last = null;
    release(p, () => true);
  };
}

/** La vue a peint `frame` (ou renoncé à la peindre, après un échec). */
export function notePainted(store: StoreApi<AppState>, frame: PaintedFrame): void {
  const p = of(store);
  p.last = frame;
  release(p, (w) => same(w.frame, frame));
}

/** `frame` est la dernière image peinte (ou renoncée) ; vrai aussi sans vue Vidéo montée : rien à attendre. */
export function isPainted(store: StoreApi<AppState>, frame: PaintedFrame): boolean {
  const p = of(store);
  return p.views === 0 || (p.last !== null && same(p.last, frame));
}

/**
 * Appelle `done` quand `frame` est peinte, ou aussitôt (à la microtâche) si aucune vue Vidéo n'est
 * montée. La fonction rendue abandonne l'attente sans appeler `done`.
 */
export function whenPainted(store: StoreApi<AppState>, frame: PaintedFrame, done: () => void): () => void {
  const p = of(store);
  const w: Waiter = { frame, done };
  if (p.views === 0) {
    let live = true;
    queueMicrotask(() => {
      if (live) done();
    });
    return () => {
      live = false;
    };
  }
  p.waiters.add(w);
  return () => {
    p.waiters.delete(w);
  };
}
