// Image courante amenée à l'image `presIdx` de la piste `video` (UI.SYNC.01) : une autre piste est
// d'abord sélectionnée (son PID dans un TS). Partagé par la navigation et le rapport.
import type { StoreApi } from "zustand";
import type { AppState } from "./app";

/** Dernière navigation asynchrone de chaque store (objet neuf à chaque demande). */
const latest = new WeakMap<StoreApi<AppState>, object>();

/**
 * Images courantes posées par la sélection automatique de la première vidéo, avec l'image courante
 * qu'elles remplacent : ce n'est pas une action de l'utilisateur, elle n'invalide aucune navigation.
 */
const automatic = new WeakMap<object, object | null>();

/** Note `next` comme image courante automatique, venue de `previous`. */
export function markAutomaticCurrent(next: object, previous: object | null): void {
  automatic.set(next, previous);
}

/**
 * `now` vient de `before` par des images courantes automatiques seulement (aucune, une ou
 * plusieurs à la suite) : aucun geste de l'utilisateur entre les deux.
 */
function automaticSince(now: object | null, before: object | null): boolean {
  for (let c = now; c !== before; c = automatic.get(c) ?? null) {
    if (c === null || !automatic.has(c)) return false;
  }
  return true;
}

/**
 * Début d'une navigation dont la cible vient du moteur (« Aller à », message du rapport, F8) : la
 * dernière action gagne. La fonction rendue dit, à l'arrivée de la réponse, si celle-ci vaut encore :
 * ni autre navigation de ce genre demandée depuis, ni image courante changée par l'utilisateur (pas,
 * vignette, clic : `setCurrent` pose toujours un objet neuf ; les images courantes automatiques, une
 * ou plusieurs, ne comptent pas), ni autre session.
 */
export function beginNavigation(store: StoreApi<AppState>): () => boolean {
  const mine = {};
  latest.set(store, mine);
  const { current, sessionId } = store.getState();
  return () => {
    const s = store.getState();
    return latest.get(store) === mine && automaticSince(s.current, current) && s.sessionId === sessionId;
  };
}

/**
 * La piste déjà courante ne se choisit pas à nouveau : un flux audio choisi dans l'arbre le reste d'une image à
 * l'autre. Qui doit montrer la vidéo elle-même (« Voir dans Timing ») la choisit d'abord (`openTiming`).
 */
export function goToFrame(s: AppState, presIdx: number, video: number): void {
  if (video !== s.current?.video) {
    const pid = s.session?.file?.root.type === "transport_stream" ? video : null;
    s.selectStream(pid, video);
  }
  s.setCurrent(presIdx, video);
}
