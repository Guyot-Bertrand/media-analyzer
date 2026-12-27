// Vue Transport et proposition des analyses sur le pont (vrai moteur, corpus généré). Décodage
// logiciel (`video.hw_decode = "off"`) et lancement à la demande (`analysis.launch = "on_demand"`) :
// rien n'est lancé d'office, le moteur propose les analyses à la fin de l'indexation
// (`analysis_available`) et chaque test les lance lui-même. Valeurs écrites en dur :
// - du manifeste du corpus : six erreurs 1.4 sur `tr_cc` (paquets 5 403, 16 060, 21 361, 21 362,
//   21 378 sur 0x0101, 31 922 sur 0x0100), la première au paquet 5 403 ; un seul 2.4 sur
//   `tr_pcr` (paquet 15 958) ; programmes de `tr_cc` (comme `ts_tr`) : 1 (PMT 0x1000, 0x0100
//   porteur du PCR, 0x0101), 2 (PMT 0x1001, 0x0201 seul), aucune occurrence prévue sur le 2 ;
// - relevées sur le moteur, pas dans le manifeste : les images 50 (paquet 5 403) et 300 (paquet
//   31 922). Que chaque occurrence 1.4 de `tr_cc` mène à l'image qui contient sa position
//   (`frame_at` de l'index) est vérifié côté moteur par `first_cc_error_of_tr_cc_leads_to_its_frame`
//   et `cc_errors_of_tr_cc_lead_to_their_frames_on_each_pid` (`ma-tr101290/tests/corpus_oracle.rs`).
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { analysisProposed, bridgePerFile, expect, test, type AppPage } from "./fixtures";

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
  await analysisProposed(page);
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
  // Première occurrence : paquet 5 403 du manifeste, image 50 (relevée sur le moteur) courante.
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

test("tr_cc program filter gathers the pids of each program", async ({ app }) => {
  covers("TS.TR.VIEW.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  const cc = row(page, "1.4");
  // Programme 1 (0x1000, 0x0100, 0x0101) : les six 1.4, histogramme sommé par le moteur.
  await page.getByTestId("tr-filter-program").selectOption("1");
  await expect(cc).toHaveAttribute("data-led", "err");
  await expect(cc.getByTestId("tr-occ")).toHaveText("6");
  expect(plain(await cc.getByTestId("tr-first").getAttribute("data-tip"))).toContain("Paquet 5 403");
  await expect(cc.locator('[data-testid="tr-bin"][data-hit="true"]').first()).toBeVisible();
  // Programme 2 (0x1001, 0x0201) : 1.4 contrôlé, aucune occurrence, aucune part touchée.
  await page.getByTestId("tr-filter-program").selectOption("2");
  await expect(cc).toHaveAttribute("data-led", "ok");
  await expect(cc.getByTestId("tr-occ")).toHaveText("0");
  await expect(cc.locator('[data-testid="tr-bin"][data-hit="true"]')).toHaveCount(0);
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

test("analyses on demand are proposed after indexing with the reason of the engine", async ({ app }) => {
  const { page } = app;
  await app.openFile("tr_cc.ts");
  // Fin de l'indexation, analyses à la demande : le moteur propose, rien n'est lancé.
  const banner = page.getByTestId("analysis-banner");
  await expect(banner).toBeVisible({ timeout: 60_000 });
  expect(plain(await banner.textContent())).toContain("Analyses lancées à la demande (réglages)");
  expect(plain(await banner.textContent())).toContain("À lancer : TR 101 290, débits, syntaxe et conformité vidéo");
  await transportTab(page);
  await expect(page.getByTestId("tr-state")).toHaveAttribute("data-run", "none");
  await expect(page.getByTestId("tr-run")).toBeVisible();
  // Lancement sur demande : le bandeau se retire, l'analyse se fait.
  await page.getByTestId("analysis-launch").click();
  await expect(banner).toHaveCount(0);
  await expect(page.getByTestId("tr-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  await expect(row(page, "1.4").getByTestId("tr-occ")).toHaveText("6");
});

test("analysis_banner_does_not_shift_launch_button", async ({ app }) => {
  const { page } = app;
  await app.openFile("tr_cc.ts");
  await transportTab(page);
  const launch = page.getByTestId("tr-run");
  await expect(launch).toBeVisible();
  // Place du bandeau réservée sous les onglets : le bouton « Lancer » de la vue ne bouge ni à
  // l'arrivée du bandeau (fin de l'indexation), ni à son retrait (« Plus tard »).
  const before = await launch.boundingBox();
  await analysisProposed(page);
  const shown = await launch.boundingBox();
  await page.getByTestId("analysis-later").click();
  await expect(page.getByTestId("analysis-banner")).toHaveCount(0);
  const after = await launch.boundingBox();
  expect(before).not.toBeNull();
  expect(shown).toEqual(before);
  expect(after).toEqual(shown);
});

test("tts file says timing analyses are not guaranteed in the transport view", async ({ app }) => {
  covers("STRUCT.OPEN.02");
  const { page } = app;
  await app.openFile("tts_h264.ts");
  await transportTab(page);
  await expect(page.getByTestId("transport-view").getByTestId("tts-notice")).toHaveText(
    "TTS\u00a0: analyses de temps (PCR, tampons) non garanties",
  );
});

test("ts_ref transport view has no timing notice", async ({ app }) => {
  covers("STRUCT.OPEN.02");
  const { page } = app;
  await app.openFile("ts_ref.ts");
  await transportTab(page);
  await expect(page.getByTestId("transport-view").getByTestId("tts-notice")).toHaveCount(0);
});
