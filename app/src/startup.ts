// Démarrage de la page (`main.tsx`), à part pour être testé : stockage des préférences gardé et
// rendu qui ne laisse jamais une page blanche.
import { localPrefs, memoryPrefs, type PrefsStorage } from "./store/prefs";

/**
 * Préférences dans le stockage local de `win` ; stockage inaccessible (lire `localStorage` lève
 * quand le navigateur le refuse) : préférences en mémoire, valables pour la session de l'onglet.
 */
export function browserPrefs(win: Pick<Window, "localStorage">): PrefsStorage {
  try {
    return localPrefs(win.localStorage);
  } catch (e) {
    console.error("local storage unavailable, prefs kept in memory", e);
    return memoryPrefs();
  }
}

/**
 * Rend l'application une fois `ready` réglée. Chargement en échec (pseudo-langue) : journalisé, et
 * l'application est rendue sans lui (`render(false)`). Rendu qui lève : l'erreur est journalisée et
 * son texte écrit dans `root`, jamais une page blanche.
 */
export function startWhenReady(
  root: HTMLElement,
  ready: Promise<void>,
  render: (loaded: boolean) => void,
): Promise<void> {
  const draw = (loaded: boolean): void => {
    try {
      render(loaded);
    } catch (e) {
      console.error("app render failed", e);
      root.textContent = e instanceof Error ? e.message : String(e);
    }
  };
  return ready.then(
    () => draw(true),
    (e: unknown) => {
      console.error("startup load failed", e);
      draw(false);
    },
  );
}
