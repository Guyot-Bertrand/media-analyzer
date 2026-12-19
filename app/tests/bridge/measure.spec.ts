// Mesures de l'interface réelle en mode navigateur (M6b, Tâche 13 ; `docs/13-mesures-m6b.md`) :
// pas, sauts et rapport, comme dans la fenêtre (`tests/tauri/measure.e2e.ts`), pour comparer.
// Lancé seulement avec `MA_MEASURE=1` (`playwright.config.ts` l'ignore sinon), jamais par la CI ;
// aucun `covers`. Pont `$MA_BRIDGE_BIN` (construit en release pour la mesure), Chromium de
// Playwright, fenêtre de 1920 × 1080. Résultats : `$MA_MEASURE_OUT/browser.json`.
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";
import { navSeries, navWith, recorder, summary, type Nav } from "../measure/common";
import { analysesDone, bridgePerFile, expect, test } from "./fixtures";
import { type NavPlan, type NavResult, pacedNextPlan, pageNav, pageReportEnd, pageReportShow, stats, waitCalm } from "./measure";

const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m7/ui", import.meta.url));
const FLOOD_TOTAL = "220 194 messages";
const FLOOD_LAST = 220_193;
const OPENINGS = 20;
/**
 * Parties du banc (`MA_MEASURE_PARTS`, liste séparée par des virgules : `cbr`, `flood`, `uhd`) ;
 * toutes par défaut. `cbr` seul : série courte de vérification de la chaîne.
 */
const PARTS = new Set((process.env["MA_MEASURE_PARTS"] ?? "cbr,flood,uhd").split(",").map((p) => p.trim()));

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n[report]\nmute_after = 0\n' });
test.use({ viewport: { width: 1920, height: 1080 } });
test.skip(process.env["MA_MEASURE"] !== "1", "banc de mesure : MA_MEASURE=1");

const rec = recorder(OUT, "browser.json");
const { results } = rec;

/**
 * Série dans la page, bornée côté Node (`navWith`) : au-delà elle échoue. Une sonde (`1 + 1`, puis
 * une image) est lancée après 2 min sans réponse et son résultat est journalisé (page figée ou
 * seulement lente).
 */
function pageNavOf(page: Page): Nav {
  return navWith(async (plan: NavPlan): Promise<NavResult> => {
    const probeTimer = setTimeout(() => {
      const probe = (name: string, p: Promise<unknown>): void => {
        void Promise.race([p.then((v) => String(v)), new Promise<string>((r) => setTimeout(() => r("sans réponse en 5 s"), 5000))]).then((v) =>
          console.log(`[mesure] ${new Date().toISOString()} sonde ${plan.label} ${name} : ${v}`),
        );
      };
      probe("1+1", page.evaluate(() => 1 + 1));
      probe("image", page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r("peinte")))));
      probe("état", page.evaluate(() => `${document.visibilityState} focus=${document.hasFocus()} pres=${document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres")}`));
    }, 120_000);
    try {
      return await page.evaluate(pageNav, plan);
    } finally {
      clearTimeout(probeTimer);
    }
  });
}

test("measure browser steps jumps and report", async ({ app }) => {
  test.setTimeout(3 * 3_600_000);
  const { page } = app;
  // Messages de la console de la page (« GPU stall due to ReadPixels », lecture des pixels du banc) et
  // erreurs de page, enregistrés dans `consoleMessages`. Leur absence n'était pas la cause du blocage.
  const consoleMessages: string[] = [];
  page.on("console", (m) => consoleMessages.push(m.text().slice(0, 200)));
  page.on("pageerror", (e) => consoleMessages.push(`pageerror : ${e.message.slice(0, 200)}`));
  results["consoleMessages"] = consoleMessages;
  results["inner"] = await page.evaluate(() => [window.innerWidth, window.innerHeight, window.devicePixelRatio, navigator.userAgent]);
  results["parts"] = [...PARTS];
  const nav = pageNavOf(page);
  await app.openFile("ts_cbr25.ts");
  await analysesDone(page);
  // Capture avant la première série : sans elle, la série restait bloquée dès le premier pas (deux
  // essais, cause non établie ; la même série passe après une capture).
  await page.screenshot({ path: join(OUT, "browser-start.png") });
  results["cbrMode"] = await page.getByTestId("video-mode").getAttribute("data-mode");
  if (PARTS.has("cbr")) await navSeries(rec, nav, "ts_cbr25", 250, 65_536, 100);

  if (PARTS.has("flood")) await rec.record("tr_flood:report", async () => {
    const show: number[] = [];
    const end: number[] = [];
    const whole: number[] = [];
    for (let i = 0; i < OPENINGS; i++) {
      await waitCalm();
      const t0 = Date.now();
      await app.openFile("tr_flood.ts");
      await analysesDone(page);
      const group = page.getByTestId("report-group");
      if (await group.isChecked()) await group.uncheck();
      await expect(page.getByTestId("report-total")).toHaveText(/^220\s194 messages/, { timeout: 60_000 });
      whole.push(Date.now() - t0);
      show.push(await page.evaluate(pageReportShow, FLOOD_TOTAL));
      // Le panneau remonté reprend l'affichage par groupes : retiré avant la fin du rapport.
      if (await group.isChecked()) await group.uncheck();
      await expect(page.getByTestId("report-table")).toHaveAttribute("aria-rowcount", String(FLOOD_LAST + 2), { timeout: 60_000 });
      end.push(await page.evaluate(pageReportEnd, FLOOD_LAST));
    }
    return { show: { ...stats(show), raw: show }, end: { ...stats(end), raw: end }, openToReportMs: stats(whole) };
  });

  if (PARTS.has("uhd")) {
    await waitCalm();
    await app.openFile("uhd_big.ts");
    await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: 600_000 });
    await analysesDone(page);
    results["uhdMode"] = await page.getByTestId("video-mode").getAttribute("data-mode");
    await navSeries(rec, nav, "uhd_big", 62_000, 1000, 100);
    // Après les autres séries, dont les conditions restent celles des campagnes précédentes.
    await rec.record("uhd_big:next-200ms", async () => summary(await nav(pacedNextPlan("uhd_big", 62_000, 1000))));
  }
  results["finished"] = new Date().toISOString();
  rec.save();
});
