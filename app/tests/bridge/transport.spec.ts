// Vue Transport et proposition des analyses sur le pont (vrai moteur, corpus généré). Décodage
// logiciel (`video.hw_decode = "off"`) et lancement à la demande (`analysis.launch = "on_demand"`) :
// rien n'est lancé d'office, le moteur propose les analyses à la fin de l'indexation
// (`analysis_available`) et chaque test les lance lui-même. Les valeurs fixées par les critères
// (YAML, manifeste du corpus) sont écrites en dur : six erreurs 1.4 sur `tr_cc` (paquets 5 403,
// 16 060, 21 361, 21 362, 21 378 sur 0x0101, 31 922 sur 0x0100), la première au paquet 5 403,
// image 50 ; une seule 1.4 sur 0x0100, image 300 ; un seul 2.4 sur `tr_pcr` (paquet 15 958).
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test, type AppPage } from "./fixtures";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "on_demand"\n[video]\nhw_decode = "off"\n' });

// Fenêtre large : tableau de bord, histogrammes et rapport visibles.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Texte, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const row = (page: Page, code: string): Locator => page.locator(`[data-testid="tr-row"][data-code="${code}"]`);

/** Onglet Transport. */
async function transportTab(page: Page): Promise<void> {
  await page.locator("#tab-transport").click();
  await expect(page.getByTestId("transport-view")).toBeVisible();
}

/** Ouvre `name`, lance l'analyse depuis la vue Transport et attend sa fin. */
async function analysed(app: AppPage, name: string): Promise<void> {
  const { page } = app;
  await app.openFile(name);
  await transportTab(page);
  await page.getByTestId("tr-run").click();
  await expect(page.getByTestId("tr-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
}

test("tr_cc shows 1.4 in error with its count and first occurrence frame", async ({ app }) => {
  covers("TS.TR.VIEW.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  const cc = row(page, "1.4");
  await expect(cc).toHaveAttribute("data-led", "err");
  await expect(cc.getByTestId("tr-name")).toHaveText("Continuity_count_error");
  await expect(cc.getByTestId("tr-occ")).toHaveText("6");
  // Première occurrence : paquet 5 403 du manifeste, image 50 courante dans les vues.
  const first = cc.getByTestId("tr-first");
  expect(plain(await first.getAttribute("data-tip"))).toContain("Paquet 5 403");
  await expect(first).toHaveAttribute("data-pres", "50");
  await first.click();
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", "50");
  await expect(page.locator('[data-testid="thumb"][data-pres="50"]')).toHaveAttribute("aria-selected", "true");
  // Histogramme : des parts touchées, toute la durée analysée.
  await expect(cc.locator('[data-testid="tr-bin"][data-hit="true"]').first()).toBeVisible();

  // Filtre sur 0x0100 : les occurrences de 0x0101 sont masquées, reste celle du paquet 31 922.
  await page.getByTestId("tr-filter-pid").selectOption(String(0x0100));
  await expect(cc.getByTestId("tr-occ")).toHaveText("1");
  expect(plain(await cc.getByTestId("tr-first").getAttribute("data-tip"))).toContain("Paquet 31 922");
  await expect(cc.getByTestId("tr-first")).toHaveAttribute("data-pres", "300");
});

test("tr_pcr shows 2.4 as a warning with its count", async ({ app }) => {
  covers("TS.TR.VIEW.01");
  const { page } = app;
  await analysed(app, "tr_pcr.ts");
  const acc = row(page, "2.4");
  await expect(acc).toHaveAttribute("data-led", "warn");
  await expect(acc.getByTestId("tr-name")).toHaveText("PCR_accuracy_error");
  await expect(acc.getByTestId("tr-occ")).toHaveText("1");
  expect(plain(await acc.getByTestId("tr-first").getAttribute("data-tip"))).toContain("Paquet 15 958");
  // Informations PCR du PID du PCR (0x0100) lues.
  await expect(page.getByTestId("tr-pcr-row").first()).toBeVisible();
});

test("software decoding proposes the analyses after indexing", async ({ app }) => {
  const { page } = app;
  await app.openFile("tr_cc.ts");
  // Fin de l'indexation en décodage logiciel : le moteur propose, rien n'est lancé.
  const banner = page.getByTestId("analysis-banner");
  await expect(banner).toBeVisible({ timeout: 60_000 });
  expect(plain(await banner.textContent())).toContain("Décodage logiciel");
  expect(plain(await banner.textContent())).toContain("À lancer : TR 101 290, débits, syntaxe");
  await transportTab(page);
  await expect(page.getByTestId("tr-state")).toHaveAttribute("data-run", "none");
  await expect(page.getByTestId("tr-run")).toBeVisible();
  // Lancement sur demande : le bandeau se retire, l'analyse se fait.
  await page.getByTestId("analysis-launch").click();
  await expect(banner).toHaveCount(0);
  await expect(page.getByTestId("tr-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  await expect(row(page, "1.4").getByTestId("tr-occ")).toHaveText("6");
});
