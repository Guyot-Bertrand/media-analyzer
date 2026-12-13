// Langue de l'interface : réglage (`Language` du contrat) résolu contre les langues du système.
import type { Language } from "@contract";

/** Langue d'affichage réelle de l'interface. */
export type UiLocale = "fr" | "en";

/** Langue de rendu : une `UiLocale` ou la pseudo-langue (`?pseudo=1`, développement et tests). */
export type RenderLocale = UiLocale | "pseudo";

/** Vrai si l'étiquette BCP 47 (ou POSIX, `en_US`) désigne l'anglais. */
function isEnglish(tag: string): boolean {
  const t = tag.toLowerCase();
  return t === "en" || t.startsWith("en-") || t.startsWith("en_");
}

/**
 * Langue de l'interface : celle du réglage, ou pour `system` la première langue du système si
 * elle est anglaise, le français sinon (le français est la langue par défaut).
 */
export function resolveLocale(setting: Language, navigatorLanguages: readonly string[]): UiLocale {
  if (setting !== "system") return setting;
  const first = navigatorLanguages[0];
  return first !== undefined && isEnglish(first) ? "en" : "fr";
}

/** Mode de construction (sous-ensemble de `import.meta.env`). */
export interface BuildEnv {
  readonly DEV: boolean;
  readonly MODE: string;
}

/**
 * Pseudo-langue demandée par l'URL (`?pseudo=1`) : seulement en développement et dans la
 * construction `mock` (tests Playwright), jamais dans l'application servie par le pont.
 */
export function pseudoRequested(search: string, env: BuildEnv): boolean {
  if (!env.DEV && env.MODE !== "mock") return false;
  return new URLSearchParams(search).get("pseudo") === "1";
}
