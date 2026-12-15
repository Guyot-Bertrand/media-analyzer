// Défilement de la barre des vignettes à la molette (NAV.THUMB.04) : crans d'un événement `wheel`,
// début de fenêtre décalé en mode « toutes les images ».
import { windowStart } from "./thumbnails";

/** Événement en pixels au-delà duquel le delta vient d'une molette de souris (Chromium : 100 par cran). */
const MOUSE_DELTA = 50;
/** Pixels d'un cran de molette de souris. */
const MOUSE_NOTCH = 100;

/** Crans de molette : `acc` en pixels reportés d'un événement à l'autre. */
export function wheelSteps(
  acc: number,
  e: { deltaX: number; deltaY: number; deltaMode: number },
  thumbWidth: number,
): { steps: number; acc: number } {
  // `deltaMode` lu AVANT les deltas : Firefox rend des lignes si `deltaMode` est lu en premier, des
  // pixels sinon (compatibilité) ; lu après, une molette donnerait des pixels sans fin de cran sûre.
  const mode = e.deltaMode;
  const delta = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
  // Lignes ou pages : un cran par événement.
  if (mode !== 0) return { steps: Math.sign(delta), acc: 0 };
  // Souris en pixels : cran de 100 (Chromium), 120 ou 125 (autres) : arrondi, au moins un.
  if (Math.abs(delta) >= MOUSE_DELTA)
    return { steps: Math.sign(delta) * Math.max(1, Math.round(Math.abs(delta) / MOUSE_NOTCH)), acc: 0 };
  // Pavé tactile : un cran par largeur de vignette parcourue, le reste gardé.
  const total = acc + delta;
  const steps = Math.trunc(total / Math.max(1, thumbWidth)) + 0; // jamais -0
  return { steps, acc: total - steps * thumbWidth };
}

/** Début de fenêtre décalé en mode « toutes les images ». */
export function allStart(current: number, offset: number, count: number, published: number): number {
  const start = windowStart(current, count, published) + offset;
  return Math.max(0, Math.min(start, Math.max(0, published - count)));
}
