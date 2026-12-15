// Hauteur visible d'un défileur des vues virtualisées (Syntaxe, Hexa, Rapport), mesurée avant
// l'affichage (`useLayoutEffect`) puis à chaque redimensionnement : le premier rendu montré a déjà
// toutes ses lignes visibles, jamais une seule ligne le temps d'un effet passif (revue finale V-I2).
import { useLayoutEffect, useRef, useState } from "react";

/**
 * Hauteur visible de `scroller` (0 tant qu'il n'est pas monté). `onMeasure`, s'il est donné, est
 * appelé à chaque mesure avec la nouvelle hauteur (par exemple pour garder une ligne en vue).
 */
export function useViewport(scroller: HTMLElement | null, onMeasure?: (height: number) => void): number {
  const [viewport, setViewport] = useState(0);
  const listener = useRef(onMeasure);
  useLayoutEffect(() => {
    listener.current = onMeasure;
  });
  useLayoutEffect(() => {
    if (scroller === null) return;
    const measure = (): void => {
      const h = scroller.clientHeight;
      setViewport(h);
      listener.current?.(h);
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(scroller);
    return () => ro.disconnect();
  }, [scroller]);
  return viewport;
}
