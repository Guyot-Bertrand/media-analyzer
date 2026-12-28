// `uplot` et ce que ses graphes partagent : chargement à la demande, couleurs du thème.
import { useEffect, useState } from "react";
import type uPlot from "uplot";

/**
 * `uplot`, chargé à la première vue d'un graphe : le module lit `matchMedia` dès son import, et
 * n'a rien à faire dans le reste de l'interface.
 */
let loading: Promise<typeof uPlot> | null = null;
export function loadPlot(): Promise<typeof uPlot> {
  loading ??= import("uplot").then(
    (m) => m.default,
    (e: unknown) => {
      // Chargement en échec : le suivant (« Réessayer ») retente l'import.
      loading = null;
      throw e;
    },
  );
  return loading;
}

function readTokens<T extends string>(names: readonly T[]): Record<T, string> {
  const style = getComputedStyle(document.documentElement);
  const out = {} as Record<T, string>;
  for (const name of names) out[name] = style.getPropertyValue(name).trim();
  return out;
}

/** Variables `names` du thème courant (un canevas veut des couleurs concrètes), relues quand il change. */
export function useThemeTokens<T extends string>(names: readonly T[]): Record<T, string> {
  const [colors, setColors] = useState(() => readTokens(names));
  useEffect(() => {
    const obs = new MutationObserver(() => setColors(readTokens(names)));
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "style", "class"] });
    return () => obs.disconnect();
  }, [names]);
  return colors;
}
