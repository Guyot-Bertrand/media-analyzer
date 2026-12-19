// Vue vidéo qui reçoit le focus après un saut (« Aller à ») : la vue s'inscrit auprès du store
// tant qu'elle est montée, au lieu d'être cherchée dans le document par un sélecteur global
// (Tâche 17c). Plusieurs inscriptions : la dernière vaut.
import type { StoreApi } from "zustand";
import type { AppState } from "./app";

const views = new WeakMap<StoreApi<AppState>, HTMLElement[]>();

/** Inscrit `el` ; la fonction rendue le retire. */
export function registerVideoFocus(store: StoreApi<AppState>, el: HTMLElement): () => void {
  const list = views.get(store) ?? [];
  list.push(el);
  views.set(store, list);
  return () => {
    const i = list.lastIndexOf(el);
    if (i >= 0) list.splice(i, 1);
  };
}

/** Donne le focus à la vue vidéo inscrite ; faux sans vue. */
export function focusVideo(store: StoreApi<AppState>): boolean {
  const el = views.get(store)?.at(-1);
  if (el === undefined) return false;
  el.focus();
  return true;
}
