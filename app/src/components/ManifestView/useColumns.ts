// Caractères par ligne de la vue d'un MPD : largeur du défileur, moins la gouttière, sur celle d'un
// caractère de la police à chasse fixe. Mesurés avant l'affichage, puis à chaque redimensionnement et
// quand les polices sont chargées.
import { useLayoutEffect, useState } from "react";

/** Numéro, marge, chevron et retraits d'une ligne (ManifestView.css), en pixels. */
const GUTTER = 127;
const GUTTER_COMPACT = 111;
/** Sans mise en page mesurable (jsdom). */
const DEFAULT_COLS = 160;
const MIN_COLS = 20;

function measure(el: HTMLElement, gutter: number): number {
  const probe = document.createElement("span");
  probe.textContent = "0".repeat(100);
  probe.style.cssText = "position:absolute;visibility:hidden;white-space:pre";
  el.append(probe);
  const char = probe.getBoundingClientRect().width / 100;
  probe.remove();
  if (char === 0 || el.clientWidth === 0) return DEFAULT_COLS;
  return Math.max(MIN_COLS, Math.floor((el.clientWidth - gutter) / char));
}

/** `null` tant que `scroller` n'est pas monté. */
export function useColumns(scroller: HTMLElement | null, compact: boolean): number | null {
  const [cols, setCols] = useState<number | null>(null);
  useLayoutEffect(() => {
    if (scroller === null) return;
    let live = true;
    const update = (): void => {
      if (live) setCols(measure(scroller, compact ? GUTTER_COMPACT : GUTTER));
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(scroller);
    void document.fonts?.ready.then(update);
    return () => {
      live = false;
      ro.disconnect();
    };
  }, [scroller, compact]);
  return cols;
}
