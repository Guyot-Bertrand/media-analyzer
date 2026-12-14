// Parcours commun des balayages de l'écran principal (`sweeps.spec.ts`, `pseudo.spec.ts`) : un
// fichier ouvert et analysé, puis chaque état de l'écran — les quatre onglets de la vue centrale
// croisés avec les deux rubriques du panneau Données —, chacun attendu chargé avant d'être balayé.
import type { Page } from "@playwright/test";
import { expect, type AppPage } from "./fixtures";

/** Onglets de la vue centrale (identifiants des boutons d'onglet). */
export const CENTRAL_TABS = ["video", "syntax", "transport", "bitrate"] as const;
/** Rubriques du panneau Données. */
export const DATA_TABS = ["seq", "ts"] as const;

/** Attente bornée de la fin des analyses (garde, pas un minutage de test). */
const ANALYSIS_TIMEOUT_MS = 60_000;

/** Ouvre `name` du corpus généré et attend la fin des analyses lancées à l'indexation. */
export async function analysed(app: AppPage, name: string): Promise<void> {
  await app.openFile(name);
  await expect(app.page.getByTestId("report-view")).toHaveAttribute("data-running", "false", { timeout: ANALYSIS_TIMEOUT_MS });
}

/** Attend que la vue centrale `tab` ait affiché son contenu. */
async function centralLoaded(page: Page, tab: (typeof CENTRAL_TABS)[number]): Promise<void> {
  switch (tab) {
    case "video":
      await expect(page.getByTestId("video-info")).toBeVisible();
      break;
    case "syntax":
      await expect(page.getByTestId("syntax-sub-au")).toBeVisible();
      await expect(page.getByTestId("syntax-el").first()).toBeVisible();
      break;
    case "transport":
      await expect(page.getByTestId("tr-row").first()).toBeVisible();
      break;
    case "bitrate":
      await expect(page.getByTestId("br-state")).toHaveAttribute("data-run", "complete", { timeout: ANALYSIS_TIMEOUT_MS });
      await expect(page.getByTestId("br-plot")).toHaveAttribute("data-ready", "true");
      break;
  }
}

/** Attend que la rubrique `tab` du panneau Données ait affiché ses valeurs. */
async function dataLoaded(page: Page, tab: (typeof DATA_TABS)[number]): Promise<void> {
  const key = tab === "seq" ? "data-pres" : "data-pid";
  await expect(page.getByTestId("data-panel").locator(`[data-testid="kv"][data-key="${key}"]`)).toBeVisible();
}

/**
 * Appelle `sweep` dans chaque état de l'écran principal (« vue/rubrique », p. ex. `syntax/ts`),
 * contenus chargés ; rend l'écran sur la vue Vidéo et la rubrique Séquence / Image.
 */
export async function eachState(page: Page, sweep: (state: string) => Promise<void>): Promise<void> {
  for (const central of CENTRAL_TABS) {
    await page.locator(`#tab-${central}`).click();
    await centralLoaded(page, central);
    for (const data of DATA_TABS) {
      await page.locator(`#data-tab-${data}`).click();
      await dataLoaded(page, data);
      // Infobulle éventuellement ouverte par le clic : fermée (pointeur hors de l'écran).
      await page.mouse.move(0, 0);
      await sweep(`${central}/${data}`);
    }
  }
  await page.locator("#tab-video").click();
  await page.locator("#data-tab-seq").click();
}
