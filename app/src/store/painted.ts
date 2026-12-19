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
    p = { views: 0, waiters: new Set() };
    painters.set(store, p);
  }
  return p;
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
    if (p.views === 0) release(p, () => true);
  };
}

/** La vue a peint `frame` (ou renoncé à la peindre, après un échec). */
export function notePainted(store: StoreApi<AppState>, frame: PaintedFrame): void {
  release(of(store), (w) => w.frame.session === frame.session && w.frame.video === frame.video && w.frame.presIdx === frame.presIdx);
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
