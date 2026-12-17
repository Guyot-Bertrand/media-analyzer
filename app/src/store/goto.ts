// Image courante amenée à l'image `presIdx` de la piste `video` (UI.SYNC.01) : une autre piste est
// d'abord sélectionnée (son PID dans un TS). Partagé par la navigation et le rapport.
import type { StoreApi } from "zustand";
import type { AppState } from "./app";

/** Dernière navigation asynchrone de chaque store (objet neuf à chaque demande). */
const latest = new WeakMap<StoreApi<AppState>, object>();

/**
 * Début d'une navigation dont la cible vient du moteur (« Aller à », message du rapport, F8) : la
 * dernière action gagne. La fonction rendue dit, à l'arrivée de la réponse, si celle-ci vaut encore :
 * ni autre navigation de ce genre demandée depuis, ni image courante changée (pas, vignette, clic :
 * `setCurrent` pose toujours un objet neuf), ni autre session.
 */
export function beginNavigation(store: StoreApi<AppState>): () => boolean {
  const mine = {};
  latest.set(store, mine);
  const { current, sessionId } = store.getState();
  return () => {
    const s = store.getState();
    return latest.get(store) === mine && s.current === current && s.sessionId === sessionId;
  };
}

export function goToFrame(s: AppState, presIdx: number, video: number): void {
  if (video !== s.current?.video) {
    const pid = s.session?.file?.root.type === "transport_stream" ? video : null;
    s.selectStream(pid, video);
  }
  s.setCurrent(presIdx, video);
}
