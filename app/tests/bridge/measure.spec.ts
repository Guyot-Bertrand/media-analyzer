// Mesures de l'interface réelle en mode navigateur (M6b, Tâche 13 ; `docs/13-mesures-m6b.md`) :
// pas, sauts et rapport, comme dans la fenêtre (`tests/tauri/measure.e2e.ts`), pour comparer.
// Lancé seulement avec `MA_MEASURE=1` (`playwright.config.ts` l'ignore sinon), jamais par la CI ;
// aucun `covers`. Pont `$MA_BRIDGE_BIN` (construit en release pour la mesure), Chromium de
// Playwright, fenêtre de 1920 × 1080. Résultats : `$MA_MEASURE_OUT/browser.json`.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";
import { bridgePerFile, expect, test } from "./fixtures";
import { jumpTargets, lastFrame, type NavPlan, type NavResult, pageNav, pageReportEnd, pageReportShow, stats, stepActions, waitCalm } from "./measure";

const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m6b/ui", import.meta.url));
const FLOOD_TOTAL = "220 194 messages";
const FLOOD_LAST = 220_193;
const OPENINGS = 20;

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n[report]\nmute_after = 0\n' });
test.use({ viewport: { width: 1920, height: 1080 } });
test.skip(process.env["MA_MEASURE"] !== "1", "banc de mesure : MA_MEASURE=1");

const results: Record<string, unknown> = { started: new Date().toISOString(), series: [] as unknown[] };
const series = results["series"] as unknown[];

function save(): void {
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, "browser.json"), JSON.stringify(results, null, 2));
}

async function record(name: string, run: () => Promise<Record<string, unknown>>): Promise<void> {
  const guard = await waitCalm();
  console.log(`[mesure] ${new Date().toISOString()} ${name}`);
  const started = new Date().toISOString();
  const value = await run();
  console.log(`[mesure] ${new Date().toISOString()} ${name} fini`);
  const endLoad = Number(readFileSync("/proc/loadavg", "utf8").split(" ")[0]);
  series.push({ name, started, launchLoad: guard.load, waitedS: guard.waitedS, endLoad, ...value });
  save();
}

function summary(r: NavResult): Record<string, unknown> {
  return {
    ...stats(r.ms),
    commit: stats(r.commitMs),
    bytes: stats(r.bytesMs.filter((v) => !Number.isNaN(v))),
    badPixels: r.badPixels,
    unchecked: r.unchecked,
    timeouts: r.timeouts,
    raw: r.ms.map((v) => Math.round(v * 10) / 10),
  };
}

function nav(page: Page, plan: NavPlan): Promise<NavResult> {
  return page.evaluate(pageNav, plan);
}

/** Analyses finies, après les avoir vues lancées (au plus 30 s). */
async function analysesDone(page: Page): Promise<void> {
  const view = page.getByTestId("report-view");
  await expect(view)
    .toHaveAttribute("data-running", "true", { timeout: 30_000 })
    .catch(() => undefined);
  await expect(view).toHaveAttribute("data-running", "false", { timeout: 900_000 });
}

async function navSeries(page: Page, file: string, total: number, modulo: number): Promise<void> {
  const fwdFrom = total > 1000 ? Math.floor(total / 4) : 0;
  const backFrom = total > 1000 ? Math.floor(total / 2) : total - 1;
  const prevActions = stepActions("ArrowLeft", backFrom, 200, true);
  await record(`${file}:next`, async () =>
    summary(
      await nav(page, {
        label: `${file}-next`,
        actions: stepActions("ArrowRight", fwdFrom, 200, false),
        paceMs: 0,
        timeoutMs: 30_000,
        modulo,
      }),
    ),
  );
  await record(`${file}:prev`, async () =>
    summary(
      await nav(page, {
        label: `${file}-prev`,
        actions: prevActions,
        paceMs: 200,
        timeoutMs: 30_000,
        modulo,
      }),
    ),
  );
  await record(`${file}:jump`, async () => {
    const r = await nav(page, {
      label: `${file}-jump`,
      actions: jumpTargets(total, 100, lastFrame(prevActions)).map((to) => ({ type: "jump", to, measure: true })),
      paceMs: 0,
      timeoutMs: 30_000,
      modulo,
    });
    return { ...summary(r), first50: stats(r.ms.slice(0, 50)) };
  });
}

test("measure browser steps jumps and report", async ({ app }) => {
  test.setTimeout(3 * 3_600_000);
  const { page } = app;
  results["inner"] = await page.evaluate(() => [window.innerWidth, window.innerHeight, window.devicePixelRatio, navigator.userAgent]);
  await app.openFile("ts_cbr25.ts");
  await analysesDone(page);
  // Capture avant la première série : sans elle, la série restait bloquée dès le premier pas (deux
  // essais, cause non établie ; la même série passe après une capture).
  await page.screenshot({ path: join(OUT, "browser-start.png") });
  results["cbrMode"] = await page.getByTestId("video-mode").getAttribute("data-mode");
  await navSeries(page, "ts_cbr25", 250, 65_536);

  await record("tr_flood:report", async () => {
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

  await waitCalm();
  await app.openFile("uhd_big.ts");
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: 600_000 });
  await analysesDone(page);
  results["uhdMode"] = await page.getByTestId("video-mode").getAttribute("data-mode");
  await navSeries(page, "uhd_big", 62_000, 1000);
  results["finished"] = new Date().toISOString();
  save();
});
