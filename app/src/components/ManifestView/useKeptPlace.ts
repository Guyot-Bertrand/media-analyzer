// Place de la vue Manifeste gardée d'un montage à l'autre : la première ligne visible, et la part de
// cette ligne cachée au-dessus. Rétablie une fois, dès que les lignes et la hauteur visible sont
// connues, avant toute demande ; relevée quand la vue est retirée.
import { useLayoutEffect, useRef, type RefObject } from "react";
import { scrollTopKeeping, windowFor } from "../ReportTable/pages";
import type { GridScroll } from "../SegmentsView/VirtualGrid";

function moveTo(el: HTMLElement, scroll: GridScroll, top: number): void {
  el.scrollTop = top;
  scroll.setTop(top);
}

export function useKeptPlace(
  scroller: RefObject<HTMLElement | null>,
  scroll: GridScroll,
  count: number,
  /** Rang de la ligne gardée et sa part cachée ; `null` : rien à rétablir. */
  find: () => { row: number; part: number } | null,
  /** Garde la ligne du rang `row`. */
  keep: (row: number, part: number) => void,
): void {
  const restored = useRef(false);
  const last = useRef({ scroll, count, keep });
  useLayoutEffect(() => {
    last.current = { scroll, count, keep };
    const el = scroller.current;
    if (restored.current || count === 0 || scroll.viewport === 0 || el === null) return;
    restored.current = true;
    const at = find();
    if (at === null) return;
    moveTo(el, scroll, Math.round(scrollTopKeeping(0, count, { row: at.row + at.part, count }, scroll.rowH, 0, scroll.viewport)));
  });
  useLayoutEffect(
    () => () => {
      const { scroll: s, count: n, keep: save } = last.current;
      if (!restored.current || n === 0) return;
      const win = windowFor(n, s.rowH, s.top, s.viewport);
      save(win.first, Math.min(1, Math.max(0, (s.top - win.top) / s.rowH)));
    },
    [],
  );
}
