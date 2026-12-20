// États de l'écran principal pour la comparaison aux maquettes (M7, Tâche 9) : fichier `ts_ref.ts`
// du corpus généré (celui des enregistrements du mock) ouvert depuis l'accueil, à 1920 × 1080, en
// français ou en anglais, thème sombre ou clair.
//
// L'application parle au vrai moteur, par le pont : le mock n'a ni octets (vidéo et vignettes
// vides) ni les requêtes que l'écran fait à 1920 × 1080 (vignettes, image, rapport et panneau
// Données disent « réponse absente »). La langue et le thème sont les réglages du moteur
// (`ui.language`, `ui.theme`), posés dans son `settings.toml` avant son lancement : l'interface
// suit son vrai chemin, sans rien de propre à la comparaison dans son code.
//
// Mêmes états pour les captures de référence (`tests/bridge/visual.spec.ts`, M7 Tâche 10).
//
// Module chargé aussi par Node (`scripts/compare-mockups.mjs`, types effacés) : syntaxe TypeScript
// effaçable seulement, aucun import relatif.
import { copyFileSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";

/** Langue de l'interface comparée. */
export type VisualLang = "fr" | "en";
/** Thème de l'interface comparé. */
export type VisualTheme = "dark" | "light";

/** État comparé : langue et thème. */
export interface VisualState {
  lang: VisualLang;
  theme: VisualTheme;
}

/** Taille des maquettes de l'écran principal (`Main.dc.html`). */
export const VISUAL_VIEWPORT = Object.freeze({ width: 1920, height: 1080 });

/** Les quatre états comparés, dans l'ordre de la page. */
export const VISUAL_STATES: readonly VisualState[] = Object.freeze([
  { lang: "fr", theme: "dark" },
  { lang: "en", theme: "dark" },
  { lang: "fr", theme: "light" },
  { lang: "en", theme: "light" },
]);

/** Fichier du corpus généré ouvert (celui de l'enregistrement `ts_ref` du mock). */
export const VISUAL_FILE = "ts_ref.ts";

/**
 * Dossier fixe d'où le fichier est ouvert (copie) : la barre de titre montre son dossier, le même à
 * chaque capture, sur toute machine, sans le chemin du dépôt ni nom d'utilisateur. Chemin écrit en
 * dur (pas `os.tmpdir()`, qui suit `$TMPDIR`) : il fait partie des captures de référence.
 */
export const VISUAL_SHOWN_DIR = "/tmp/media-analyzer-visual";

/** Copie `source` (le `ts_ref.ts` du corpus) dans `VISUAL_SHOWN_DIR` ; rend le chemin à ouvrir. */
export function stageVisualFile(source: string): string {
  mkdirSync(VISUAL_SHOWN_DIR, { recursive: true });
  const shown = join(VISUAL_SHOWN_DIR, VISUAL_FILE);
  copyFileSync(source, shown);
  return shown;
}

/** Retire la copie faite par `stageVisualFile`. */
export function unstageVisualFile(): void {
  rmSync(VISUAL_SHOWN_DIR, { recursive: true, force: true });
}

/** Nom court d'un état (`fr-dark`…), pour les fichiers. */
export function visualName(s: VisualState): string {
  return `${s.lang}-${s.theme}`;
}

/**
 * `settings.toml` du moteur pour l'état `s` : langue et thème, analyses lancées à l'ouverture (LED
 * des onglets et rapport remplis, comme la maquette), décodage logiciel (rendu reproductible).
 */
export function visualSettings(s: VisualState): string {
  return [
    "version = 1",
    "[analysis]",
    'launch = "always"',
    "[video]",
    'hw_decode = "off"',
    "[ui]",
    `language = "${s.lang}"`,
    `theme = "${s.theme}"`,
    "",
  ].join("\n");
}

/** Attente bornée de l'ouverture et des analyses du fichier (garde, pas un minutage). */
const READY_TIMEOUT_MS = 120_000;
/** Ouverture dite lente dans la sortie du test (diagnostic, sans échec). */
const SLOW_OPEN_MS = 5_000;

/**
 * État de la page quand la session ne vient pas : session (état, `data-*`), dialogue d'ouverture
 * (chemin saisi, liste, messages), alertes et notices affichées, connexion au moteur.
 */
async function openState(page: Page): Promise<string> {
  try {
    return await page.evaluate(() => {
      const text = (el: Element | null): string | null => el?.textContent?.trim().slice(0, 300) ?? null;
      const session = document.querySelector<HTMLElement>('[data-testid="session"]');
      const path = document.querySelector<HTMLInputElement>('[data-testid="open-path"]');
      return JSON.stringify({
        session: session === null ? null : { ...session.dataset, text: text(session) },
        connection: document.querySelector<HTMLElement>('[data-testid="connection"]')?.dataset["state"] ?? null,
        dialog: path === null ? null : { path: path.value, text: text(path.closest('[role="dialog"]')) },
        alerts: [...document.querySelectorAll('[role="alert"], [role="status"]')].map(text).filter((t) => t !== null && t !== ""),
      });
    });
  } catch (e) {
    return `page illisible (${String(e)})`;
  }
}

/**
 * Écran principal à l'état `s` : page du pont `url` (réglages de `visualSettings(s)`), accueil,
 * ouverture de `path` par le dialogue (au clavier : le pointeur ne survole rien), session prête,
 * langue et thème posés, analyses finies, image et vignettes affichées, polices chargées.
 */
export async function openVisual(page: Page, url: string, path: string, s: VisualState): Promise<void> {
  await page.setViewportSize(VISUAL_VIEWPORT);
  await page.goto(url);
  await page.getByTestId("welcome-open").focus();
  await page.keyboard.press("Enter");
  await page.getByTestId("open-path").fill(path);
  await page.getByTestId("open-path").press("Enter");
  const asked = Date.now();
  try {
    await page
      .locator('[data-testid="session"][data-state="ready"]')
      .waitFor({ state: "attached", timeout: READY_TIMEOUT_MS });
  } catch (e) {
    // Diagnostic (Tâche 17c, attente vue une fois sur 360 et non reproduite) : ce que la page
    // montrait quand la session n'est pas venue.
    throw new Error(`session pas prête ${Date.now() - asked} ms après l'ouverture : ${await openState(page)}`, { cause: e });
  }
  const took = Date.now() - asked;
  if (took > SLOW_OPEN_MS) console.warn(`ouverture lente : session prête en ${took} ms (${path})`);
  await page.waitForFunction(
    ([lang, theme]) =>
      document.documentElement.lang === lang && document.documentElement.dataset["theme"] === theme,
    [s.lang, s.theme] as const,
    { timeout: READY_TIMEOUT_MS },
  );
  // Analyses finies : LED des onglets Syntaxe et Transport ni éteintes ni en cours.
  await page.waitForFunction(
    () => {
      const leds = [...document.querySelectorAll('[role="tablist"] [role="tab"] .led')];
      return leds.length >= 2 && leds.every((l) => !["run", "off"].includes(l.getAttribute("data-state") ?? ""));
    },
    undefined,
    { timeout: READY_TIMEOUT_MS },
  );
  // Image courante affichée, vignettes dessinées (ou en échec dit), aucune en attente.
  await page.getByTestId("video-info").waitFor({ timeout: READY_TIMEOUT_MS });
  await page.waitForFunction(
    () => {
      const thumbs = [...document.querySelectorAll(".thumb-canvas")];
      return (
        document.querySelector('[data-testid="video-pending"]') === null &&
        thumbs.length > 0 &&
        thumbs.every((t) => t.getAttribute("data-state") !== "loading")
      );
    },
    undefined,
    { timeout: READY_TIMEOUT_MS },
  );
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  // Focus rendu au document : aucun anneau de focus sur les captures.
  await page.evaluate(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
}
