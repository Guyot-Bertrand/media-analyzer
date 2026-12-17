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

const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m7/ui", import.meta.url));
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

/** Durée maximale d'une série dans la page (la plus longue, 100 sauts de `uhd_big`, en prend 3 à 5 min). */
const NAV_LIMIT_MS = 15 * 60_000;

/**
 * Série dans la page, bornée côté Node : au-delà de `NAV_LIMIT_MS` elle échoue. Une sonde (`1 + 1`,
 * puis une image) est lancée après 2 min sans réponse et son résultat est journalisé (page figée ou
 * seulement lente).
 */
async function nav(page: Page, plan: NavPlan): Promise<NavResult> {
  let timer: NodeJS.Timeout | undefined;
  const limit = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${plan.label} : série sans fin après ${NAV_LIMIT_MS / 60_000} min`)), NAV_LIMIT_MS);
  });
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
    return await Promise.race([page.evaluate(pageNav, plan), limit]);
  } finally {
    clearTimeout(timer);
    clearTimeout(probeTimer);
  }
}

/** Analyses finies, après les avoir vues lancées (au plus 30 s). */
async function analysesDone(page: Page): Promise<void> {
  const view = page.getByTestId("report-view");
  await expect(view)
    .toHaveAttribute("data-running", "true", { timeout: 30_000 })
    .catch(() => undefined);
  await expect(view).toHaveAttribute("data-running", "false", { timeout: 900_000 });
}

/**
 * Amorçage avant chaque série : juste après la fin des analyses, la première touche envoyée sans
 * attente après le saut de départ est perdue (l'image ne change pas, puis la série attendait en
 * silence ; observé 3 fois sur 3 sans amorçage, cause non établie, l'interface n'est pas en cause
 * ici). La touche est renvoyée chaque seconde jusqu'à ce que l'image change, au plus 30 s (sinon
 * échec) ; l'image 0 est rétablie par le saut de départ de la série. Tentatives : `warmUp:<fichier>`.
 */
async function warmUp(page: Page): Promise<number> {
  return page.evaluate(async () => {
    const pres = (): string | null | undefined => document.querySelector('[data-testid="video-info"]')?.getAttribute("data-pres");
    const before = pres();
    for (let attempt = 1; attempt <= 30; attempt++) {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", code: "ArrowRight", bubbles: true, cancelable: true }));
      await new Promise((r) => setTimeout(r, 1000));
      if (pres() !== before) return attempt;
    }
    throw new Error(`amorçage : aucune touche acceptée en 30 s (image ${before})`);
  });
}

async function navSeries(page: Page, file: string, total: number, modulo: number): Promise<void> {
  const fwdFrom = total > 1000 ? Math.floor(total / 4) : 0;
  const backFrom = total > 1000 ? Math.floor(total / 2) : total - 1;
  const prevActions = stepActions("ArrowLeft", backFrom, 200, true);
  results[`warmUp:${file}`] = await warmUp(page);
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
  // Messages de la console de la page (« GPU stall due to ReadPixels », lecture des pixels du banc) et
  // erreurs de page, enregistrés dans `consoleMessages`. Leur absence n'était pas la cause du blocage.
  const consoleMessages: string[] = [];
  page.on("console", (m) => consoleMessages.push(m.text().slice(0, 200)));
  page.on("pageerror", (e) => consoleMessages.push(`pageerror : ${e.message.slice(0, 200)}`));
  results["consoleMessages"] = consoleMessages;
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
