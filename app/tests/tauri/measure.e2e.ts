// Mesures de l'interface réelle dans la fenêtre Tauri (M6b, Tâche 13 ; `docs/13-mesures-m6b.md`).
// Lancé seulement avec `MA_MEASURE=1` (`wdio.conf.ts` ne prend alors que ce fichier), jamais par la
// CI ; aucun `covers` : ce banc ne couvre aucune exigence. Fichiers déposés par `test_drop` (corpus
// généré, `uhd_big` compris) ; durées prises dans la page (`../bridge/measure.ts`), appels du moteur
// relevés autour de `__TAURI_INTERNALS__.invoke`, mémoire résidente lue dans `/proc` pour
// `media-analyzer` et ses processus WebKit (ceux de cette exécution seulement). Résultats :
// `$MA_MEASURE_OUT/window.json` (défaut `target/bench/m7/ui`). `MA_MEASURE_SCREEN=real` (script
// `measure:screen`) : fenêtre sur l'écran réel, sans Xvfb ; le fichier enregistre alors `screen: "real"`.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { $, $$, browser } from "@wdio/globals";
import {
  jumpTargets,
  lastFrame,
  limited,
  type NavAction,
  type NavPlan,
  type NavResult,
  pacedNextPlan,
  pageNav,
  pageProgress,
  pageReportEnd,
  pageReportShow,
  pageWatchProgress,
  SERIES_LIMIT_MS,
  stats,
  stepActions,
  waitCalm,
} from "../bridge/measure";
import { pageCalls, pageInstrument, type Call } from "./calls";
import { guardConsole, instancePids, invoke, session, until, waitFilesReady, waitOpened } from "./harness";

const ENABLED = process.env["MA_MEASURE"] === "1";
const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m7/ui", import.meta.url));

/** Images de `uhd_big` (segment de 1000 images bouclé, `11-mesures-m5.md`) et de `ts_cbr25`. */
const UHD_FRAMES = 62_000;
const CBR_FRAMES = 250;
/** Total du rapport de `tr_flood` (sans groupes) et rang de sa dernière ligne. */
const FLOOD_TOTAL = "220 194 messages";
const FLOOD_LAST = 220_193;
const OPENINGS = 20;
/** Repos de la fenêtre avant le relevé (10 min ; `MA_MEASURE_REST_S` pour un essai court). */
const REST_MS = Number(process.env["MA_MEASURE_REST_S"] ?? 600) * 1000;

// ── Relevés du processus ─────────────────────────────────────────────────────────────────────

interface Proc {
  pid: number;
  ppid: number;
  comm: string;
}

function procs(): Proc[] {
  const out: Proc[] = [];
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try {
      const stat = readFileSync(`/proc/${d}/stat`, "utf8");
      const close = stat.lastIndexOf(")");
      const fields = stat.slice(close + 2).split(" ");
      out.push({ pid: Number(d), ppid: Number(fields[1]), comm: stat.slice(stat.indexOf("(") + 1, close) });
    } catch {
      // Processus parti entre la liste et la lecture.
    }
  }
  return out;
}

/** `media-analyzer` de cette exécution et ses descendants (WebKitWebProcess, WebKitNetworkProcess). */
function tree(root: number): Proc[] {
  const all = procs();
  const mine = all.filter((p) => p.pid === root);
  for (let i = 0; i < mine.length; i++) {
    const parent = mine[i];
    if (parent !== undefined) mine.push(...all.filter((p) => p.ppid === parent.pid));
  }
  return mine;
}

function statusKiB(pid: number, field: string): number {
  try {
    const m = new RegExp(`^${field}:\\s+(\\d+) kB`, "m").exec(readFileSync(`/proc/${pid}/status`, "utf8"));
    return m === null ? 0 : Number(m[1]);
  } catch {
    return 0;
  }
}

/** Tops d'horloge par seconde des temps de `/proc/<pid>/stat` (`getconf CLK_TCK`, 100 à défaut). */
const CLK_TCK = (() => {
  try {
    const v = Number(execFileSync("getconf", ["CLK_TCK"], { encoding: "utf8" }).trim());
    return Number.isInteger(v) && v > 0 ? v : 100;
  } catch {
    return 100;
  }
})();

function cpuTicks(pid: number): number {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
    return Number(f[11]) + Number(f[12]);
  } catch {
    return 0;
  }
}

interface Rss {
  t: number;
  totalMiB: number;
  byComm: Record<string, number>;
}

function rss(root: number): Rss {
  const byComm: Record<string, number> = {};
  for (const p of tree(root)) byComm[p.comm] = (byComm[p.comm] ?? 0) + statusKiB(p.pid, "VmRSS") / 1024;
  return { t: Date.now(), totalMiB: Object.values(byComm).reduce((a, b) => a + b, 0), byComm };
}

/** Échantillonneurs en cours : arrêtés après chaque test, même en échec (voir `afterEach`). */
const samplers = new Set<ReturnType<typeof setInterval>>();

/** Relevé de la mémoire toutes les 200 ms jusqu'à `stop()`. */
function sampler(root: number): { stop(): Rss[] } {
  const seen: Rss[] = [rss(root)];
  const timer = setInterval(() => seen.push(rss(root)), 200);
  samplers.add(timer);
  return {
    stop: () => {
      clearInterval(timer);
      samplers.delete(timer);
      seen.push(rss(root));
      return seen;
    },
  };
}

/** Arrête les échantillonneurs restés en route (test en échec avant `stop()`). */
function stopSamplers(): void {
  for (const timer of samplers) clearInterval(timer);
  samplers.clear();
}

/** PID de l'unique instance de l'application ; échoue plutôt que de relever 0 Mio sur `NaN`. */
function appPid(): number {
  const pids = instancePids();
  const pid = Number(pids[0]);
  if (pids.length !== 1 || !Number.isInteger(pid) || pid <= 0) {
    throw new Error(`measure : une instance attendue, PID lus : ${JSON.stringify(pids)}`);
  }
  return pid;
}

function peak(samples: Rss[]): Rss {
  return samples.reduce((a, b) => (b.totalMiB > a.totalMiB ? b : a));
}

// ── Relevé des appels du moteur ─────────────────────────────────────────────────────────────

/** Durées d'une méthode : appel seul, et appel + `job_result` de sa tâche différée. */
function callStats(calls: Call[], method: string): Record<string, unknown> {
  const direct = calls.filter((c) => c.m === method);
  const results = new Map(calls.filter((c) => c.m === "job_result" && c.job !== null).map((c) => [c.job, c.t1]));
  const full = direct.map((c) => (c.job !== null && c.m !== "job_result" ? (results.get(c.job) ?? c.t1) : c.t1) - c.t0);
  return { call: stats(direct.map((c) => c.t1 - c.t0)), withResult: stats(full), deferred: direct.filter((c) => c.job !== null).length };
}

// ── Pilotage ────────────────────────────────────────────────────────────────────────────────

const results: Record<string, unknown> = { started: new Date().toISOString(), series: [] as unknown[] };
const series = results["series"] as unknown[];

function save(): void {
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, "window.json"), JSON.stringify(results, null, 2));
}

async function record(name: string, run: () => Promise<Record<string, unknown>>): Promise<void> {
  const guard = await waitCalm();
  await assertVisible();
  const t0 = new Date().toISOString();
  const value = await run();
  series.push({ name, started: t0, launchLoad: guard.load, waitedS: guard.waitedS, endLoad: loadNow(), ...value });
  save();
}

/** Limite des petits `execute` de la page (relevés, sondes) : large, mais jamais une heure de silence. */
const EXEC_LIMIT_MS = 120_000;
/** Limite d'un affichage ou d'une fin de rapport (leurs attentes internes sont de 60 s). */
const REPORT_LIMIT_MS = 300_000;

/** Échoue si la page n'est pas visible : une page masquée n'est pas peinte, la mesure n'aurait aucun sens. */
async function assertVisible(): Promise<void> {
  const state = await limited("visibilityState", EXEC_LIMIT_MS, browser.execute(() => document.visibilityState));
  if (state !== "visible") throw new Error(`document.visibilityState vaut « ${state} » avant une série : fenêtre non visible`);
}

/** Écran, taille intérieure, `devicePixelRatio` et rendu WebGL de la page (relevé de `screen`). */
async function pageScreen(): Promise<Record<string, unknown>> {
  const page = await limited("pageScreen", EXEC_LIMIT_MS, browser.execute(() => {
    const gl = document.createElement("canvas").getContext("webgl");
    const ext = gl?.getExtension("WEBGL_debug_renderer_info");
    return {
      inner: [window.innerWidth, window.innerHeight, window.devicePixelRatio],
      webglRenderer: gl !== null && ext ? String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)) : null,
    };
  }));
  return { screen: process.env["MA_MEASURE_SCREEN"] === "real" ? "real" : "xvfb", ...page };
}

/** Charge à la fin d'une série (relevé, pas une garde). */
function loadNow(): number {
  return Number(readFileSync("/proc/loadavg", "utf8").split(" ")[0]);
}

async function nav(plan: NavPlan): Promise<NavResult> {
  return limited(plan.label, SERIES_LIMIT_MS, browser.execute(pageNav, plan));
}

/** Appels bruts des séries, à part de `window.json` (`window-calls.json`) : détail d'un pas lent. */
const rawCalls: Record<string, Call[]> = {};

/** Durées de chaque méthode appelée pendant `run` (appels du moteur et octets de `frame://`). */
async function withCalls(name: string, run: () => Promise<Record<string, unknown>>): Promise<Record<string, unknown>> {
  await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
  const value = await run();
  const calls = await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
  rawCalls[name] = calls;
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, "window-calls.json"), JSON.stringify(rawCalls));
  const timers = calls.flatMap((c) => (c.m === "nav_targets" && c.timerMs !== null ? [c.timerMs] : []));
  const methods = [...new Set(calls.map((c) => c.m))].sort();
  return { ...value, timerAtNavTargets: stats(timers), calls: Object.fromEntries(methods.map((m) => [m, stats(calls.filter((c) => c.m === m).map((c) => c.t1 - c.t0))])) };
}

function summary(r: NavResult): Record<string, unknown> {
  return {
    ...stats(r.ms),
    commit: stats(r.commitMs),
    bytes: stats(r.bytesMs.filter((v) => !Number.isNaN(v))),
    ...(r.gateMs.length > 0 ? { gate: stats(r.gateMs) } : {}),
    badPixels: r.badPixels,
    unchecked: r.unchecked,
    ...(r.thumbsAfterMs !== null ? { thumbsAfterMs: r.thumbsAfterMs, thumbsFailed: r.thumbsFailed } : {}),
    startMs: r.startMs,
    commitRaw: r.commitMs,
    raw: r.ms.map((v) => Math.round(v * 10) / 10),
  };
}

/** Onglet de la vue centrale (`video`, `transport`…). */
async function tab(id: string): Promise<void> {
  await $(`#tab-${id}`).click();
}

/** Bouton de zoom de la vue Vidéo : 0 Ajustée, 1 50 %, 2 100 %… */
async function zoom(i: number): Promise<string> {
  const b = (await $$('[data-testid="video-zoom-presets"] button').getElements())[i];
  if (b === undefined) throw new Error(`bouton de zoom ${i} absent`);
  await b.click();
  return b.getText();
}

async function open(name: string): Promise<number> {
  const file = join(session().corpus, name);
  if (!existsSync(file)) throw new Error(`corpus absent : ${file}`);
  const t0 = Date.now();
  await invoke("test_drop", { paths: [file] });
  await waitOpened(file, 120_000);
  await until(`image 0 de ${name}`, async () => (await $('[data-testid="video-info"]').getAttribute("data-pres")) === "0", 120_000);
  return Date.now() - t0;
}

async function indexed(timeout = 600_000): Promise<void> {
  await until("index complet", async () => (await $('[data-testid="status-index"]').getAttribute("data-state")) === "complete", timeout);
}

/** Analyses finies ; `started` : attend d'abord de les voir lancées (au plus 30 s, sans échec). */
async function analysesDone(started = false, timeout = 900_000): Promise<void> {
  const view = $('[data-testid="report-view"]');
  if (started) {
    await browser
      .waitUntil(async () => (await view.getAttribute("data-running")) === "true", { timeout: 30_000, interval: 20 })
      .catch(() => undefined);
  }
  await until("analyses finies", async () => (await $('[data-testid="report-view"]').getAttribute("data-running")) === "false", timeout);
}

/** Relance la passe de transport (« Relancer », ou « Lancer » sans résultat). */
async function relaunch(): Promise<void> {
  await until(
    "bouton de lancement",
    async () => (await $('[data-testid="tr-rerun"]').isClickable()) || (await $('[data-testid="tr-run"]').isClickable()),
    60_000,
  );
  const rerun = $('[data-testid="tr-rerun"]');
  await ((await rerun.isExisting()) ? rerun : $('[data-testid="tr-run"]')).click();
}

async function decodeMode(): Promise<string | null> {
  const m = $('[data-testid="video-mode"]');
  return (await m.isExisting()) ? m.getAttribute("data-mode") : null;
}

/** 200 pas suivants, 200 précédents (un toutes les 200 ms, le 1er après le saut exclu), sauts. */
async function navSeries(file: string, total: number, modulo: number, jumps: number): Promise<void> {
  const fwdFrom = total > 1000 ? Math.floor(total / 4) : 0;
  const backFrom = total > 1000 ? Math.floor(total / 2) : total - 1;
  const prevActions = stepActions("ArrowLeft", backFrom, 200, true);
  await record(`${file}:next`, () =>
    withCalls(`${file}:next`, async () =>
      summary(
        await nav({ label: `${file}-next`, actions: stepActions("ArrowRight", fwdFrom, 200, false), paceMs: 0, timeoutMs: 30_000, modulo, thumbsAfter: true }),
      ),
    ),
  );
  await record(`${file}:prev`, () =>
    withCalls(`${file}:prev`, async () =>
      summary(
        await nav({
          label: `${file}-prev`,
          actions: prevActions,
          paceMs: 200,
          timeoutMs: 30_000,
          modulo,
          thumbsAfter: true,
        }),
      ),
    ),
  );
  await record(`${file}:jump`, () =>
    withCalls(`${file}:jump`, async () => {
      const targets = jumpTargets(total, jumps, lastFrame(prevActions));
      const r = await nav({
        label: `${file}-jump`,
        actions: targets.map((to) => ({ type: "jump", to, measure: true })),
        paceMs: 0,
        timeoutMs: 30_000,
        modulo,
        thumbsAfter: true,
      });
      return { ...summary(r), first50: stats(r.ms.slice(0, 50)) };
    }),
  );
}

describe("measure", function () {
  guardConsole();

  afterEach(stopSamplers);

  before(async function () {
    if (!ENABLED) this.skip();
    await browser.setTimeout({ script: 3_600_000 });
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
    await waitFilesReady();
    await browser.setWindowSize(1920, 1080);
    const screen = await pageScreen();
    results["screen"] = screen["screen"];
    results["inner"] = screen["inner"];
    results["webglRenderer"] = screen["webglRenderer"];
    await assertVisible();
    results["instrumented"] = await limited("pageInstrument", EXEC_LIMIT_MS, browser.execute(pageInstrument));
    results["load"] = readFileSync("/proc/loadavg", "utf8").trim();
    save();
  });

  it("ts_cbr25 steps and jumps", async function () {
    this.timeout(1_800_000);
    results["cbrOpenMs"] = await open("ts_cbr25.ts");
    await indexed();
    await analysesDone(true);
    results["cbrMode"] = await decodeMode();
    await navSeries("ts_cbr25", CBR_FRAMES, 65_536, 100);
    results["cbrCalls"] = { cancel_job: callStats(await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls)), "cancel_job") };
  });

  it("tr_flood report, 20 openings", async function () {
    this.timeout(3_600_000);
    await record("tr_flood:report", async () => {
      const show: number[] = [];
      const end: number[] = [];
      const whole: number[] = [];
      let calls: Call[] = [];
      for (let i = 0; i < OPENINGS; i++) {
        await waitCalm();
        const t0 = Date.now();
        await invoke("test_drop", { paths: [join(session().corpus, "tr_flood.ts")] });
        await waitOpened(join(session().corpus, "tr_flood.ts"), 120_000);
        await analysesDone();
        const group = $('[data-testid="report-group"]');
        if (await group.isSelected()) await group.click();
        await until(
          "total sans groupes",
          async () => (await $('[data-testid="report-total"]').getText()).replace(/[\u00a0\u202f]/g, " ").startsWith(FLOOD_TOTAL),
          60_000,
        );
        whole.push(Date.now() - t0);
        show.push(await limited("pageReportShow", REPORT_LIMIT_MS, browser.execute(pageReportShow, FLOOD_TOTAL)));
        // Le panneau remonté reprend l'affichage par groupes : retiré avant la fin du rapport.
        if (await group.isSelected()) await group.click();
        await until(
          "liste complète sans groupes (aria-rowcount)",
          async () => Number(await $('[data-testid="report-table"]').getAttribute("aria-rowcount")) === FLOOD_LAST + 2,
          60_000,
        );
        end.push(await limited("pageReportEnd", REPORT_LIMIT_MS, browser.execute(pageReportEnd, FLOOD_LAST)));
        calls = calls.concat(await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls)));
      }
      return {
        show: { ...stats(show), raw: show },
        end: { ...stats(end), raw: end },
        openToReportMs: stats(whole),
        report_page: callStats(calls, "report_page"),
        report_counts: callStats(calls, "report_counts"),
        cancel_job: callStats(calls, "cancel_job"),
      };
    });
  });

  it("mpts_long tree aggregate and cancellations", async function () {
    this.timeout(3_600_000);
    await record("mpts_long:tree-cancel", async () => {
      await waitCalm();
      const openMs = await open("mpts_long.ts");
      await indexed();
      await tab("transport");
      const stops: number[] = [];
      for (let i = 0; i < 5; i++) {
        const stop = $('[data-testid="tr-stop"]');
        if (i > 0) await relaunch();
        await until("passe de transport en cours", () => stop.isClickable(), 120_000);
        await browser.pause(1_000);
        const t0 = Date.now();
        await stop.click();
        await until("passe interrompue", async () => !(await stop.isExisting()) || !(await stop.isClickable()), 30_000);
        stops.push(Date.now() - t0);
      }
      await relaunch();
      await analysesDone(true);
      const calls = await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
      return {
        openMs,
        stopClickToIdleMs: stops,
        report_counts: callStats(calls, "report_counts"),
        structure: callStats(calls, "structure"),
        cancel_job: callStats(calls, "cancel_job"),
        report_page: callStats(calls, "report_page"),
      };
    });
  });

  it("uhd_big course, cadence, memory and rest", async function () {
    this.timeout(5_400_000);
    await waitCalm();
    const t0 = Date.now();
    await invoke("test_drop", { paths: [join(session().corpus, "uhd_big.ts")] });
    await waitOpened(join(session().corpus, "uhd_big.ts"), 120_000);
    results["uhdOpenToTitleMs"] = Date.now() - t0;
    const pid = appPid();
    const mem = sampler(pid);
    results["pid"] = pid;
    await tab("transport");
    await limited("pageWatchProgress", EXEC_LIMIT_MS, browser.execute(pageWatchProgress));
    await indexed();
    results["uhdIndexedMs"] = Date.now() - t0;
    await analysesDone(true);
    const progress = await limited("pageProgress", EXEC_LIMIT_MS, browser.execute(pageProgress));
    const gaps = progress.slice(1).map((p, i) => p.t - (progress[i]?.t ?? p.t));
    series.push({
      name: "uhd_big:tr-progress",
      changes: progress.length,
      gaps: stats(gaps),
      first: progress[0],
      last: progress.at(-1),
      texts: progress.slice(0, 5).map((p) => p.text),
    });
    results["uhdAnalysesDoneMs"] = Date.now() - t0;
    save();
    await tab("video");
    await until("image affichée", async () => (await decodeMode()) !== null, 60_000);
    results["uhdMode"] = await decodeMode();
    results["uhdStatusDecode"] = await $('[data-testid="status-decode"]').getText();
    const course = sampler(pid);
    await navSeries("uhd_big", UHD_FRAMES, 1000, 100);
    const courseSamples = course.stop();
    series.push({ name: "uhd_big:memory-course", peak: peak(courseSamples), samples: courseSamples.length });
    save();
    // Après le relevé de mémoire du parcours, qui reste celui des campagnes précédentes.
    await record("uhd_big:next-200ms", () =>
      withCalls("uhd_big:next-200ms", async () => summary(await nav(pacedNextPlan("uhd_big", UHD_FRAMES, 1000)))),
    );
    // Zoom à 100 % (région visible seulement), puis Ajustée.
    results["zoomLabel"] = await zoom(2);
    // À 100 %, la bande du numéro incrusté n'est pas dans la région visible : pas de contrôle des pixels.
    await record("uhd_big:next-100pct", async () =>
      summary(
        await nav({
          label: "uhd_big-next-100",
          actions: stepActions("ArrowRight", 40_000, 200, false),
          paceMs: 0,
          timeoutMs: 30_000,
          modulo: 1000,
          check: false,
        }),
      ),
    );
    await zoom(0);
    // Pas qui suivent un lot de vignettes lointaines (2 000 images plus loin), 10 lots de 10 pas.
    await record("uhd_big:after-thumbs", async () => {
      const lots: NavResult[] = [];
      let at = 20_000;
      await nav({
        label: "uhd-lot-start",
        actions: [{ type: "jump", to: at, measure: false }],
        paceMs: 0,
        timeoutMs: 30_000,
        modulo: 1000,
      });
      for (let lot = 0; lot < 10; lot++) {
        await browser.pause(300);
        const actions: NavAction[] = [{ type: "wheel", frames: 2000, from: at + 2000 - 100 }];
        for (let i = 0; i < 10; i++) actions.push({ type: "step", key: "ArrowRight", expect: ++at, measure: true });
        lots.push(await nav({ label: `uhd-lot-${lot}`, actions, paceMs: 0, timeoutMs: 30_000, modulo: 1000 }));
      }
      const all = lots.flatMap((l) => l.ms);
      return {
        ...stats(all),
        firstAfterLot: stats(lots.map((l) => l.ms[0] ?? NaN)),
        thumbsReadyMs: stats(lots.flatMap((l) => l.wheelMs)),
        badPixels: lots.reduce((a, l) => a + l.badPixels, 0),
        unchecked: lots.reduce((a, l) => a + l.unchecked, 0),
        raw: lots.map((l) => l.ms.map((v) => Math.round(v * 10) / 10)),
      };
    });
    results["uhdCalls"] = { cancel_job: callStats(await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls)), "cancel_job") };
    const all = mem.stop();
    const hwm: Record<string, number> = {};
    for (const p of tree(pid)) hwm[`${p.comm}:${p.pid}`] = statusKiB(p.pid, "VmHWM") / 1024;
    series.push({ name: "memory-run", peak: peak(all), hwmMiB: hwm });
    save();
    // Repos : fichier ouvert, aucune action pendant 10 min ; mémoire puis CPU sur la dernière minute.
    await browser.pause(REST_MS - 60_000);
    const ticks0 = tree(pid).map((p) => [p.pid, cpuTicks(p.pid)] as const);
    const restStart = Date.now();
    await browser.pause(60_000);
    const restS = (Date.now() - restStart) / 1000;
    const cpu = ticks0.map(([p, t]) => (cpuTicks(p) - t) / CLK_TCK / restS);
    series.push({
      name: "rest-10min",
      rss: rss(pid),
      cpuShare: cpu.reduce((a, b) => a + b, 0),
      cpuByPid: Object.fromEntries(ticks0.map(([p], i) => [p, cpu[i]])),
      load: readFileSync("/proc/loadavg", "utf8").trim(),
    });
    results["finished"] = new Date().toISOString();
    save();
  });
});
