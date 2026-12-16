// Vue Débits sur le pont (vrai moteur, corpus généré). Décodage logiciel (`video.hw_decode =
// "off"`) et lancement à la demande (`analysis.launch = "on_demand"`) : chaque test lance l'analyse
// des débits depuis la vue. Valeurs écrites en dur, tirées des critères et du manifeste :
// - TS.BR.01 : `ts_cbr25` est le TS CBR du corpus à 25 Mb/s vidéo (PID 0x0100, `expected_bps` du
//   manifeste) ; le débit moyen affiché est à ±1 % de 25 Mb/s ; la somme des parts vaut 100 % ;
// - TS.BR.02 : `ts_ref` (100 images au manifeste) ; cliquer à 50 % de la durée du graphe mène à
//   l'image médiane, la 50 ; une série par PID et une courbe totale.
// Que le point à 50 % de `ts_ref` soit situé à l'image 50 est aussi vérifié côté moteur
// (`series_points_locate_their_frame_in_the_requested_video`, `ma-engine/tests/transport.rs`).
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { analysisProposed, bridgePerFile, expect, test, type AppPage } from "./fixtures";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "on_demand"\n[video]\nhw_decode = "off"\n' });

// Fenêtre large : graphe et tableau visibles.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Texte, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Nombre écrit en français (« 25,00 »). */
const frNumber = (s: string | null): number => Number(plain(s).replace(/ /g, "").replace(",", "."));

async function bitrateTab(page: Page): Promise<void> {
  await page.locator("#tab-bitrate").click();
  await expect(page.getByTestId("bitrate-view")).toBeVisible();
}

/** Ouvre `name`, lance l'analyse des débits depuis la vue et attend sa fin. */
async function analysed(app: AppPage, name: string): Promise<void> {
  const { page } = app;
  await app.openFile(name);
  await analysisProposed(page);
  await bitrateTab(page);
  await page.getByTestId("br-run").click();
  await expect(page.getByTestId("br-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
}

test("ts_cbr25 mean video rate and shares", async ({ app }) => {
  covers("TS.BR.01");
  const { page } = app;
  await analysed(app, "ts_cbr25.ts");
  const video = page.locator('[data-testid="br-row"][data-pid="256"]');
  await expect(video).toBeVisible();
  // Débit moyen de la vidéo affiché (Mbit/s) : à ±1 % de 25 Mb/s.
  const mean = frNumber(await video.getByTestId("br-mean-cell").textContent());
  expect(Math.abs(mean - 25) / 25).toBeLessThanOrEqual(0.01);
  // Parts : celles du moteur (data-share) font 100 %, et les parts affichées aussi, à l'arrondi
  // d'une décimale près par PID.
  const rows = page.getByTestId("br-row");
  const n = await rows.count();
  expect(n).toBeGreaterThan(1);
  let engine = 0;
  let shown = 0;
  for (let i = 0; i < n; i++) {
    engine += Number(await rows.nth(i).getAttribute("data-share"));
    shown += frNumber((await rows.nth(i).getByTestId("br-share").textContent())?.replace("%", "") ?? null);
  }
  expect(Math.abs(engine - 1)).toBeLessThan(1e-9);
  expect(Math.abs(shown - 100)).toBeLessThanOrEqual(0.05 * n);
});

test("ts_ref graph has one series per pid and a total, click at half goes to the median frame", async ({ app }) => {
  covers("TS.BR.02", "UI.SYNC.01");
  const { page } = app;
  await analysed(app, "ts_ref.ts");
  // Une série par PID du tableau, et la courbe du total.
  const pids = await page.getByTestId("br-row").count();
  expect(pids).toBeGreaterThan(1);
  await expect(page.getByTestId("br-chart")).toHaveAttribute("data-series", String(pids));
  await expect(page.getByTestId("br-legend-item")).toHaveCount(pids);
  await expect(page.getByTestId("br-legend-total")).toBeVisible();
  await expect(page.getByTestId("br-plot")).toHaveAttribute("data-ready", "true");
  // Clic au milieu de la zone tracée (50 % de la durée) : image médiane, courante partout.
  const over = page.locator('[data-testid="br-plot"] .u-over');
  const box = await over.boundingBox();
  if (box === null) throw new Error("zone tracée absente");
  await over.click({ position: { x: box.width / 2, y: box.height / 2 } });
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", "50");
  await expect(page.locator('[data-testid="thumb"][data-pres="50"]')).toHaveAttribute("aria-selected", "true");
});

test("marker_follows_navigation", async ({ app }) => {
  covers("TS.BR.02");
  const { page } = app;
  await analysed(app, "ts_ref.ts");
  await expect(page.getByTestId("br-plot")).toHaveAttribute("data-ready", "true");
  const chart = page.getByTestId("br-chart");
  const cursor = page.getByTestId("posbar-cursor");
  // L'image 0 précède les premiers paquets datés du graphe : repère au bord gauche, jamais absent.
  // L'image 25 le déplace ; « I suivante » (image 50) plus loin encore sur l'axe des temps.
  await expect(chart).toHaveAttribute("data-marker", /.+/);
  const edge = Number(await chart.getAttribute("data-marker"));
  const input = page.getByTestId("goto-input");
  await input.fill("25");
  await input.press("Enter");
  await expect(cursor).toHaveAttribute("data-pres", "25");
  await expect(chart).toHaveAttribute("data-marker", /.+/);
  const before = Number(await chart.getAttribute("data-marker"));
  expect(before).toBeGreaterThan(edge);
  await page.getByTestId("nav-next_intra").click();
  await expect(cursor).toHaveAttribute("data-pres", "50");
  await expect.poll(async () => Number(await chart.getAttribute("data-marker"))).toBeGreaterThan(before);
});
