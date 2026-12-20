// Banc Playwright des balayages de l'écran principal (`sweeps.spec.ts`, `pseudo.spec.ts`) : un
// fichier ouvert et analysé, puis chaque état de l'écran (`probes.ts` : les quatre onglets de la
// vue centrale croisés avec les deux rubriques du panneau Données, dans chaque disposition des
// panneaux), chacun attendu chargé avant d'être balayé.
import type { Page } from "@playwright/test";
import { expect, type AppPage } from "./fixtures";
import { closeFile as closeFileWith, eachPopup as eachPopupWith, eachSection as eachSectionWith, eachState as eachStateWith, type PopupKind, type SweepDriver } from "./probes";

export { CENTRAL_TABS, DATA_TABS, MAIN_AREAS, SETTINGS, SWEEP_VIEWPORTS, WELCOME } from "./probes";

/** Attente bornée de la fin des analyses (garde, pas un minutage de test). */
const ANALYSIS_TIMEOUT_MS = 60_000;

/**
 * Ouvre `name` du corpus généré et attend la fin des analyses lancées à l'indexation, dite par le
 * rapport ; rapport replié (écran étroit) : ouvert le temps de l'attente (Ctrl+2), puis replié.
 */
export async function analysed(app: AppPage, name: string): Promise<void> {
  const { page } = app;
  await app.openFile(name);
  await expect(page.getByTestId("shell")).toBeVisible();
  const folded = (await page.getByTestId("report-view").count()) === 0;
  if (folded) await page.keyboard.press("Control+2");
  await expect(page.getByTestId("report-view")).toHaveAttribute("data-running", "false", { timeout: ANALYSIS_TIMEOUT_MS });
  if (folded) {
    await page.keyboard.press("Control+2");
    await expect(page.getByTestId("report-view")).toHaveCount(0);
  }
}

/** Pilote des parcours communs (`probes.ts`) sur une page Playwright. */
export function driver(page: Page): SweepDriver {
  return {
    run: <R>(probe: (arg: string) => R, arg: string) => page.evaluate<R, string>(probe, arg),
    click: (selector) => page.locator(selector).first().click(),
    tab: () => page.keyboard.press("Tab"),
    escape: () => page.keyboard.press("Escape"),
    pointerAway: () => page.mouse.move(0, 0),
    waitFor: async (what, probe, arg) => {
      await expect.poll(() => page.evaluate(probe, arg), { message: what, timeout: ANALYSIS_TIMEOUT_MS }).toBe(true);
    },
    until: async (what, cond) => {
      await expect.poll(cond, { message: what, timeout: ANALYSIS_TIMEOUT_MS }).toBe(true);
    },
  };
}

/** Appelle `sweep` dans chaque état de l'écran principal (`probes.ts`, `eachState`). */
export function eachState(page: Page, sweep: (state: string) => Promise<void>): Promise<void> {
  return eachStateWith(driver(page), sweep);
}

/** Appelle `sweep` sur chaque section des réglages (`probes.ts`, `eachSection`). */
export function eachSection(page: Page, sweep: (state: string) => Promise<void>): Promise<void> {
  return eachSectionWith(driver(page), sweep);
}

/** Ferme le fichier : accueil, avec le fichier dans les récents (`probes.ts`, `closeFile`). */
export function closeFile(page: Page): Promise<void> {
  return closeFileWith(driver(page));
}

/** Appelle `sweep` sur chaque panneau, menu et dialogue de l'Aide (`probes.ts`, `eachPopup`). */
export function eachPopup(page: Page, sweep: (state: string, root: string, kind: PopupKind) => Promise<void>): Promise<void> {
  return eachPopupWith(driver(page), sweep);
}
