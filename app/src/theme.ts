// Thème de l'interface : réglage `ui.theme` du moteur (sombre par défaut), ou thème du système si
// la préférence « suivre le système » est cochée (SET.DISPLAY.01). Le thème se pose par
// `data-theme` sur <html> : les variables de `tokens.css` suivent. La densité des tableaux
// (préférence) se pose de même par `data-density` (hauteur des lignes, `global.css`).
import type { Theme } from "@contract";
import { useEffect } from "react";
import { useApp } from "./store/context";

/** Requête média du thème du système. */
const DARK_QUERY = "(prefers-color-scheme: dark)";

/** Thème rendu : celui du système s'il est suivi (et connu), sinon le réglage, sombre par défaut. */
export function resolveTheme(
  theme: Theme | null,
  followsSystem: boolean,
  media: Pick<MediaQueryList, "matches"> | null,
): Theme {
  if (followsSystem && media !== null) return media.matches ? "dark" : "light";
  return theme ?? "dark";
}

/** Pose le thème rendu sur <html> (`data-theme`). */
export function applyTheme(theme: Theme, followsSystem: boolean, media: MediaQueryList | null): void {
  document.documentElement.dataset["theme"] = resolveTheme(theme, followsSystem, media);
}

/** Tient `data-theme` à jour : réglage du moteur, préférence et changements du système. */
export function useTheme(): void {
  const theme = useApp((s) => s.settings?.ui.theme ?? "dark");
  const follows = useApp((s) => s.prefs.themeFollowsSystem);
  const density = useApp((s) => s.prefs.density);
  useEffect(() => {
    document.documentElement.dataset["density"] = density;
  }, [density]);
  useEffect(() => {
    const media = typeof window.matchMedia === "function" ? window.matchMedia(DARK_QUERY) : null;
    applyTheme(theme, follows, media);
    if (media === null || !follows) return;
    const onChange = (): void => applyTheme(theme, follows, media);
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, [theme, follows]);
}
