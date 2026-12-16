// Focus dans la liste des vignettes : il suit la vignette courante (flèches, Début, Fin). Vignette
// focalisée retirée (molette) : le focus irait au corps de la page ; il passe à l'arrêt de
// tabulation (vignette courante, sinon la première montrée). Sans vignette focalisable, le focus
// est considéré comme quitté : il ne revient pas de lui-même avec les vignettes suivantes.
import { useEffect, useRef, type FocusEvent, type RefObject } from "react";

export interface ThumbFocus {
  onListFocus: () => void;
  onListBlur: (e: FocusEvent<HTMLDivElement>) => void;
}

export function useThumbFocus(
  listRef: RefObject<HTMLElement | null>,
  presIdx: number | null,
  shownKey: string,
  tabStop: number | null,
): ThumbFocus {
  const focusInList = useRef(false);
  const onListFocus = (): void => {
    focusInList.current = true;
  };
  const onListBlur = (e: FocusEvent<HTMLDivElement>): void => {
    const target = e.target;
    const list = e.currentTarget;
    if (e.relatedTarget instanceof Node && list.contains(e.relatedTarget)) return;
    // Un retrait du document peut aussi rendre le focus (Chromium) : seul un vrai départ compte.
    queueMicrotask(() => {
      if (target.isConnected) focusInList.current = false;
    });
  };
  useEffect(() => {
    const list = listRef.current;
    if (list === null || presIdx === null) return;
    const active = document.activeElement;
    const dropped = focusInList.current && (active === null || active === document.body);
    if (!list.contains(active) && !dropped) return;
    const target =
      list.querySelector<HTMLElement>(`[data-pres="${presIdx}"]`) ??
      (dropped && tabStop !== null ? list.querySelector<HTMLElement>(`[data-pres="${tabStop}"]`) : null);
    if (target === null) {
      // Rien de focalisable : le focus n'est plus dans la liste.
      if (dropped) focusInList.current = false;
      return;
    }
    target.focus();
  }, [listRef, presIdx, shownKey, tabStop]);
  return { onListFocus, onListBlur };
}
