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

/**
 * Langues du système d'après une locale POSIX (`de_DE.UTF-8` ⇒ `de-DE`) : jeu de caractères et
 * modificateur (`@euro`) retirés ; `C`, `POSIX` (avec ou sans jeu de caractères) et le vide ne
 * désignent aucune langue (⇒ français par défaut).
 */
export function systemLanguages(posix: string): string[] {
  const base = (posix.trim().split("@")[0] ?? "").split(".")[0] ?? "";
  if (base === "" || base === "C" || base === "POSIX") return [];
  return [base.replace("_", "-")];
}

/**
 * Locale du système posée par la fenêtre de bureau avant les scripts de la page
 * (`window.__MA_SYSTEM_LANG`, lue dans l'environnement : WebKitGTK la tire de la locale chargée et
 * annonce `en-US` pour une locale absente ou `C`) ; `undefined` hors de la fenêtre (le pont garde
 * les langues du navigateur).
 */
export function windowSystemLanguages(w: object): string[] | undefined {
  const raw = (w as { __MA_SYSTEM_LANG?: unknown }).__MA_SYSTEM_LANG;
  return typeof raw === "string" ? systemLanguages(raw) : undefined;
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
