// Mesures de l'interface réelle dans la fenêtre Tauri (M6b, Tâche 13 ; `docs/13-mesures-m6b.md` ;
// M7, Tâches 13 et 14 : `cargo xtask measure`). Lancé seulement avec `MA_MEASURE=1` (`wdio.conf.ts`
// ne prend alors que ce fichier), jamais par la CI ; aucun `covers` : les exigences mesurées sont
// jugées par `cargo xtask measure` d'après `window.json`. Fichiers déposés par `test_drop` (corpus
// généré, `uhd_big` et `tr_flood_5m` compris) ; durées prises dans la page (`../bridge/measure.ts`,
// `./measure-page.ts`), appels du moteur relevés autour de `__TAURI_INTERNALS__.invoke`, mémoire
// résidente lue dans `/proc` pour `media-analyzer` et ses processus WebKit (ceux de cette exécution
// seulement). Résultats : `$MA_MEASURE_OUT/window.json` (défaut `target/bench/m7/ui`).
// `MA_MEASURE_SCREEN=real` (script `measure:screen`) : fenêtre sur l'écran réel, sans Xvfb ; le
// fichier enregistre alors `screen: "real"`.
//
// Étiquettes des tests lancés par `cargo xtask measure` (`MA_MEASURE_GREP`) : `@uhd` (deux tests sur
// `uhd_big` : d'abord le parcours des campagnes de la 1re partie, pas, sauts et mémoire, dans leurs
// conditions, sur l'application tout juste lancée ; puis ouverture à cache froid du fichier, saut
// au-delà de l'index, réponse pendant les tâches de fond, annulation et transferts), `@scale`
// (rapport à 5 M de messages, application relancée), `@nfs` (partage NFS de
// `packaging/ci/nfs-latency.sh`, `MA_MEASURE_NFS_DIR`), `@software` (passe en décodage logiciel,
// application relancée avec `video.hw_decode = off`, résultats dans `window-software.json`), `@ott`,
// `@dash-open` et `@dash-nav` (manifestes et segments servis en local) ;
// `@measure` : tous.
// `MA_MEASURE_CHAIN=1` : vérification de la chaîne, sans les longues séries de pas et de sauts ni le
// repos (résultats incomplets, jamais une campagne).
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { $, $$, browser } from "@wdio/globals";
import {
  JUMP_SEED,
  jumpTargets,
  lastFrame,
  limited,
  type NavAction,
  type NavResult,
  pacedNextPlan,
  pageNav,
  pageProgress,
  pageReportEnd,
  pageReportShow,
  pageWatchProgress,
  seeded,
  stats,
  stepActions,
  waitCalm,
} from "../bridge/measure";
import { startTestHttpServer } from "../bridge/http-server";
import { jumpSeries, jumpStart, navSeries, navWith, recorder, summary } from "../measure/common";
import { pageCalls, pageInstrument, type Call } from "./calls";
import { catalogue, guardConsole, instancePids, invoke, relaunch as restartSession, session, until, waitFilesReady, waitOpened } from "./harness";
import { GOTO_PENDING, jumpBeyondFailed, pageCancel, pageHasText, pageJumpBeyond, pageOpenFirst, pageRespond, pageSizes } from "./measure-page";

const ENABLED = process.env["MA_MEASURE"] === "1";
const OUT = process.env["MA_MEASURE_OUT"] || fileURLToPath(new URL("../../../target/bench/m7/ui", import.meta.url));
const REPO = fileURLToPath(new URL("../../..", import.meta.url));
/** Vérification de la chaîne : séries longues et repos sautés. */
const CHAIN = process.env["MA_MEASURE_CHAIN"] === "1";

/** Images de `uhd_big` (segment de 1000 images bouclé, `11-mesures-m5.md`) et de `ts_cbr25`. */
const UHD_FRAMES = 62_000;
const CBR_FRAMES = 250;
/** Total du rapport de `tr_flood` (sans groupes) et rang de sa dernière ligne. */
const FLOOD_TOTAL = "220 194 messages";
const FLOOD_LAST = 220_193;
const OPENINGS = 20;
/** Repos de la fenêtre avant le relevé (10 min ; `MA_MEASURE_REST_S` pour un essai court). */
const REST_MS = Number(process.env["MA_MEASURE_REST_S"] ?? 600) * 1000;
/** Ouvertures de `uhd_big` à cache froid (PERF.OPEN.01). */
const COLD_OPENINGS = 3;
/** Essais d'annulation de l'analyse de `uhd_big` (PERF.JOB.01). */
const CANCELS = 5;
/** Affichages et fins du rapport de `tr_flood_5m` (RPT.SCALE.01). */
const SCALE_RUNS = 10;
/** Séries de chaque tour du banc de bisection (`@bisect`) : suivant, précédent, sauts, suivant à 200 ms. */
const BISECT_SERIES = 4;
/** Pas de la série des transferts au zoom Ajusté (PERF.XFER.01). */
const XFER_STEPS = 50;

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

/** Tops d'horloge de toute la machine (`/proc/stat`, ligne `cpu`) : occupés, et au repos (idle + iowait). */
function machineTicks(): { busy: number; idle: number } {
  const f = (readFileSync("/proc/stat", "utf8").split("\n")[0] ?? "").trim().split(/\s+/).slice(1, 8).map(Number);
  const idle = (f[3] ?? 0) + (f[4] ?? 0);
  return { busy: f.reduce((a, b) => a + b, 0) - idle, idle };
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

const rec = recorder(OUT, "window.json", assertVisible);
const { results, series, save, record } = rec;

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

/** Série de navigation dans la page, bornée côté Node (`navWith`). */
const nav = navWith(async (plan) => await browser.execute(pageNav, plan));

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

// ── Cache de pages, mémoire du moteur, lectures de la page (bancs de la Tâche 14) ──────────────

/** Outil du cache de pages du banc NFS de M2a : `POSIX_FADV_DONTNEED` et `mincore`, sans droits. */
const CACHE_PY = join(REPO, "tools/nfs-bench/cache.py");

/** Retire `files` du cache de pages, puis rend la plus grande part encore résidente (%). */
function evict(files: string[]): number {
  execFileSync("python3", ["-I", CACHE_PY, "drop", ...files], { timeout: 60_000 });
  const out = execFileSync("python3", ["-I", CACHE_PY, "resident", ...files], { encoding: "utf8", timeout: 60_000 });
  const parts = [...out.matchAll(/\(([\d.]+) %\)/g)].map((m) => Number(m[1]));
  if (parts.length !== files.length) throw new Error(`cache.py resident : sortie inattendue : ${out}`);
  return Math.max(...parts);
}

/** Mémoire résidente du seul processus `media-analyzer` (le moteur), toutes les 200 ms jusqu'à `stop()`. */
function engineSampler(pid: number): { stop(): number[] } {
  const seen = [statusKiB(pid, "VmRSS") / 1024];
  const timer = setInterval(() => seen.push(statusKiB(pid, "VmRSS") / 1024), 200);
  samplers.add(timer);
  return {
    stop: () => {
      clearInterval(timer);
      samplers.delete(timer);
      seen.push(statusKiB(pid, "VmRSS") / 1024);
      return seen;
    },
  };
}

/** Dépose `path` et attend sa 1re image peinte (mesure dans la page). */
async function openFirst(path: string, timeoutMs = 120_000): Promise<{ ms: number; titleMs: number }> {
  return await limited("pageOpenFirst", timeoutMs + EXEC_LIMIT_MS, browser.execute(pageOpenFirst, { path, timeoutMs }));
}

/** Saut (« Aller à ») vers `to`, non mesuré : l'image affichée n'est plus l'image 0. */
async function moveTo(to: number, modulo: number): Promise<void> {
  await nav({ label: `move-${to}`, actions: [{ type: "jump", to, measure: false }], paceMs: 0, timeoutMs: 60_000, modulo });
}

/** Session ouverte, lue dans les requêtes du moteur relevées (`request.session`). */
function sessionOf(calls: Call[]): number | null {
  for (const c of [...calls].reverse()) {
    const s = (c.request as { session?: unknown } | null)?.session;
    if (typeof s === "number") return s;
  }
  return null;
}

/**
 * Tailles des corps `frame://` relevés (`size`), séparées entre images principales (tickets rendus
 * par `request_frame`) et autres (vignettes de `request_thumbnails`).
 */
function mainSizes(calls: Call[]): { main: number[]; thumbs: number[] } {
  const tickets = new Set(calls.flatMap((c) => (c.m === "request_frame" && c.ticket !== null ? [c.ticket] : [])));
  const main: number[] = [];
  const thumbs: number[] = [];
  for (const c of calls) {
    if (c.m !== "bytes:frame_pixels" || c.size === null) continue;
    const ticket = ticketOf(c);
    (ticket !== null && tickets.has(ticket) ? main : thumbs).push(c.size);
  }
  return { main, thumbs };
}

/** Ticket d'une lecture d'octets `frame://…?q={…"ticket":n…}`, `null` si l'adresse n'en porte pas. */
function ticketOf(c: Call): number | null {
  if (typeof c.request !== "string") return null;
  try {
    const q = new URL(c.request).searchParams.get("q");
    const t = q === null ? null : (JSON.parse(q) as { ticket?: unknown }).ticket;
    return typeof t === "number" ? t : null;
  } catch {
    return null;
  }
}

/**
 * Découpe de chaque pas mesuré de `r` (Tâche 17a) d'après les appels relevés pendant la série :
 * touche → envoi de `request_frame` (`toRequest`), envoi → octets de son ticket reçus (`engine` :
 * appel, décodage, événement `frame` et lecture des octets), octets → image peinte (`page`), et
 * durée de l'appel `request_frame` seul (`requestCall`). Un pas sans `request_frame` ou sans
 * octets de son ticket entre la touche et le rendu n'est pas découpé (`unsplit`).
 */
function stepSplit(r: NavResult, calls: Call[]): Record<string, unknown> {
  const toRequest: number[] = [];
  const engine: number[] = [];
  const page: number[] = [];
  const requestCall: number[] = [];
  let unsplit = 0;
  r.startMs.forEach((t0, i) => {
    const end = t0 + (r.commitMs[i] ?? NaN);
    const req = calls.filter((c) => c.m === "request_frame" && c.t0 >= t0 && c.t0 <= end).at(-1);
    const bytes =
      req === undefined
        ? undefined
        : calls.find((c) => c.m === "bytes:frame_pixels" && c.t1 >= req.t0 && c.t1 <= end && (req.ticket === null || ticketOf(c) === req.ticket));
    const ms = r.ms[i];
    if (req === undefined || bytes === undefined || ms === undefined) {
      unsplit += 1;
      return;
    }
    toRequest.push(req.t0 - t0);
    engine.push(bytes.t1 - req.t0);
    page.push(ms - (bytes.t1 - t0));
    requestCall.push(req.t1 - req.t0);
  });
  const navTargets = calls.filter((c) => c.m === "nav_targets").map((c) => c.t1 - c.t0);
  return { toRequest: stats(toRequest), engine: stats(engine), page: stats(page), requestCall: stats(requestCall), navTargets: stats(navTargets), unsplit };
}

/** Compteurs du service d'images de `session` (`test_frame_stats`), `null` sans image demandée. */
async function frameStats(sessionId: number): Promise<{ full_res_transfers: number } | null> {
  return invoke<{ full_res_transfers: number } | null>("test_frame_stats", { session: sessionId });
}

/** Messages d'erreur d'un fichier tronqué ou modifié pendant la lecture, en français et en anglais. */
function readErrorTexts(): string[] {
  return (["fr", "en"] as const).flatMap((l) => ["err-io-truncated", "err-io-modified"].map((id) => catalogue(l, id)));
}

/** Type du système de fichiers qui porte `path` (`/proc/mounts`, point de montage le plus long). */
function fsType(path: string): string | null {
  let best: { mnt: string; type: string } | null = null;
  for (const line of readFileSync("/proc/mounts", "utf8").split("\n")) {
    const [, mnt, type] = line.split(" ");
    if (mnt === undefined || type === undefined) continue;
    const dir = mnt.replace(/\\040/g, " ");
    if ((path === dir || path.startsWith(dir.endsWith("/") ? dir : `${dir}/`)) && (best === null || dir.length > best.mnt.length)) {
      best = { mnt: dir, type };
    }
  }
  return best?.type ?? null;
}

/**
 * Fenêtre prête pour le banc : accueil, abonnements, taille, visibilité, relevé des appels ; écran
 * et instrumentation relevés dans `into` (résultats de `window.json` par défaut).
 */
async function prepareWindow(into: Record<string, unknown> = results): Promise<void> {
  await browser.setTimeout({ script: 3_600_000 });
  await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
  await waitFilesReady();
  await browser.setWindowSize(1920, 1080);
  const screen = await pageScreen();
  into["screen"] = screen["screen"];
  into["inner"] = screen["inner"];
  into["webglRenderer"] = screen["webglRenderer"];
  await assertVisible();
  into["instrumented"] = await limited("pageInstrument", EXEC_LIMIT_MS, browser.execute(pageInstrument));
}

/** Application relancée (instance neuve : moteur sans fichier ouvert avant), fenêtre prête. */
async function restartApp(into: Record<string, unknown> = results): Promise<void> {
  await restartSession({});
  await prepareWindow(into);
}

/** Réglages de la session (`settings.toml` écrit par `wdio.conf.ts`, lu au démarrage du moteur). */
function settingsFile(): string {
  return join(session().root, "config", "media-analyzer", "settings.toml");
}

// ── Banc OTT (M8a, Tâche 20) ────────────────────────────────────────────────────────────────

/** Corpus de mesure OTT (`ott_fixtures` de `xtask/src/measure.rs`) : variantes et segments de `open/`. */
const OTT_VARIANTS = 5;
const OTT_OPEN_SEGMENTS = 1800;
/** Ouvertures du gros manifeste (PERF.OTT.OPEN.01). */
const OTT_OPENINGS = 5;
/** Sauts vers des segments hors cache (PERF.OTT.SEEK.01). */
const OTT_SEEKS = 50;
/** Images d'un segment de 6 s à 25 i/s (`seek/`). */
const OTT_SEGMENT_FRAMES = 150;
/** Borne basse de l'espace de travail (Mio) : la variante de `seek/` n'y tient pas. */
const OTT_WORKSPACE_MIB = 1024;
/** Espacement minimal des segments visés : la lecture anticipée met en cache les 2 suivants. */
const OTT_SPACING = 3;

/** Ligne de la table des segments (`segments` du moteur), champs lus par le banc. */
interface SegRow {
  index: number;
  state: string;
  first_frame: number | null;
}

/** Table des segments de `session`, page par page (`engine_call`, réponses différées comprises). */
async function segmentRows(session: number): Promise<SegRow[]> {
  type Page = { total: number; rows: SegRow[] };
  const out: SegRow[] = [];
  for (let from = 0; ; ) {
    const reply = await invoke<{ type: string; value?: Page; job?: number }>("engine_call", { method: "segments", request: { session, from, count: 200 } });
    let page: Page | null = reply.type === "ready" && reply.value !== undefined ? reply.value : null;
    const t0 = Date.now();
    while (page === null) {
      if (reply.job === undefined || Date.now() - t0 > 60_000) throw new Error(`segments : réponse sans page (${JSON.stringify(reply)})`);
      try {
        const answer = await invoke<{ value: { type: string; value: Page } }>("engine_call", { method: "job_result", request: { session, job: reply.job } });
        page = answer.value.value;
      } catch {
        await browser.pause(100);
      }
    }
    out.push(...page.rows.map((r) => ({ index: r.index, state: r.state, first_frame: r.first_frame })));
    from += page.rows.length;
    if (page.rows.length === 0 || from >= page.total) return out;
  }
}

/**
 * `count` segments hors cache (`unread` ou `read`), espacés d'au moins `OTT_SPACING`, dans un ordre
 * tiré de la graine des sauts : moins s'il n'y en a pas assez (le critère compte alors manquant).
 */
function uncachedTargets(rows: SegRow[], count: number): SegRow[] {
  const picked: SegRow[] = [];
  for (const r of rows) {
    if ((r.state === "unread" || r.state === "read") && (picked.at(-1)?.index ?? -OTT_SPACING) + OTT_SPACING <= r.index) picked.push(r);
  }
  const next = seeded(JUMP_SEED);
  const pool = picked.slice(0, count);
  const out: SegRow[] = [];
  while (pool.length > 0) out.push(...pool.splice(next(pool.length), 1));
  return out;
}

/**
 * Dans la page : clique « Ouvrir » de la boîte « Ouvrir une URL », puis mesure jusqu'à l'animation
 * qui suit l'arbre des `variants` variantes de la nouvelle session (numéro de session changé).
 * `first` : texte attendu dans la 1re variante ; l'arbre d'avant peut rester affiché un instant sous le
 * numéro de la nouvelle session, seul un nom propre à chaque ouverture l'écarte (`null` : non jugé).
 */
async function pageOpenTree(a: { variants: number; first: string | null; timeoutMs: number }): Promise<{ ms: number; ok: boolean }> {
  const marker = (): string | null => document.querySelector('[data-testid="session"]')?.getAttribute("data-session") ?? null;
  const frame = (): Promise<void> => new Promise((r) => requestAnimationFrame(() => r()));
  const before = marker();
  const button = document.querySelector<HTMLButtonElement>('[data-testid="open-url-open"]');
  if (button === null) return { ms: NaN, ok: false };
  const t0 = performance.now();
  button.click();
  for (;;) {
    await frame();
    const now = marker();
    const own = a.first === null || (document.querySelector('[data-testid="tree-row"][data-node="variant:0"]')?.textContent ?? "").includes(a.first);
    if (own && now !== null && now !== before && document.querySelectorAll('[data-testid="tree-row"][data-node^="variant:"]').length >= a.variants) {
      await frame();
      return { ms: performance.now() - t0, ok: true };
    }
    if (performance.now() - t0 > a.timeoutMs) return { ms: performance.now() - t0, ok: false };
  }
}

/**
 * Dans la page : `count` clics sur les variantes de l'arbre, à tour de rôle, un toutes les `paceMs` ;
 * chacun mesuré jusqu'à l'animation qui suit la ligne devenue active (`st-active` ; une variante
 * n'a pas de flux à sélectionner), `NaN` au-delà de `timeoutMs`.
 */
async function pageTreeRespond(a: { variants: number; count: number; paceMs: number; timeoutMs: number }): Promise<number[]> {
  const frame = (): Promise<void> => new Promise((r) => requestAnimationFrame(() => r()));
  const out: number[] = [];
  for (let i = 0; i < a.count; i++) {
    const row = (): HTMLElement | null => document.querySelector(`[data-testid="tree-row"][data-node="variant:${(i + 1) % a.variants}"]`);
    const el = row();
    if (el === null) {
      out.push(NaN);
      continue;
    }
    const t0 = performance.now();
    el.click();
    let ms = NaN;
    while (performance.now() - t0 < a.timeoutMs) {
      await frame();
      if (row()?.classList.contains("st-active") === true) {
        await frame();
        ms = performance.now() - t0;
        break;
      }
    }
    out.push(ms);
    await new Promise((r) => setTimeout(r, a.paceMs));
  }
  return out;
}

/** Attend le bouton « Ouvrir » de la boîte « Ouvrir une URL », ouverte par Ctrl+U et remplie de `url`. */
async function typeUrl(url: string): Promise<void> {
  await browser.keys(["Control", "u"]);
  const field = $('[data-testid="open-url-field"]');
  await field.waitForDisplayed({ timeout: 10_000 });
  await field.setValue(url);
  await until("bouton Ouvrir actif", async () => (await $('[data-testid="open-url-open"]').getAttribute("disabled")) === null);
}

/** Application relancée avec l'espace de travail à sa borne basse pendant `run` ; réglages remis ensuite. */
async function withSmallWorkspace(key: string, run: () => Promise<void>): Promise<void> {
  const file = settingsFile();
  const saved = readFileSync(file, "utf8");
  if (/^\s*\[workspace\]/m.test(saved)) throw new Error(`${file} a déjà une section [workspace] : borne de l'espace non posée`);
  writeFileSync(file, `${saved}[workspace]\nmax_size_mib = ${OTT_WORKSPACE_MIB}\n`);
  try {
    await restartApp();
    results[key] = `workspace.max_size_mib = ${OTT_WORKSPACE_MIB}`;
    save();
    await run();
  } finally {
    writeFileSync(file, saved);
  }
}

/**
 * Série `name` : `OTT_OPENINGS` ouvertures (URL et texte de la 1re variante de chacune : `opening`), du clic sur « Ouvrir » à l'arbre peint, puis 20
 * clics sur les variantes pendant le contrôle de fond ; `facts` : champs ajoutés à la série, lus après.
 */
async function openTreeSeries(name: string, opening: (i: number) => { url: string; first: string | null }, facts: () => Promise<Record<string, unknown>>): Promise<void> {
  await record(name, async () => {
    const tree: number[] = [];
    let failures = 0;
    for (let i = 0; i < OTT_OPENINGS; i++) {
      const { url, first } = opening(i);
      await typeUrl(url);
      const r = await limited("pageOpenTree", 120_000, browser.execute(pageOpenTree, { variants: OTT_VARIANTS, first, timeoutMs: 60_000 }));
      if (r.ok) tree.push(r.ms);
      else failures += 1;
    }
    const respond = await limited("pageTreeRespond", 120_000, browser.execute(pageTreeRespond, { variants: OTT_VARIANTS, count: 20, paceMs: 150, timeoutMs: 3_000 }));
    return {
      latencyMs: 1,
      treeMs: stats(tree),
      failures,
      respond: stats(respond.filter((v) => Number.isFinite(v))),
      respondFailures: respond.filter((v) => !Number.isFinite(v)).length,
      raw: tree.map((v) => Math.round(v * 10) / 10),
      respondRaw: respond.map((v) => Math.round(v * 10) / 10),
      ...(await facts()),
    };
  });
}

/**
 * Séries `<prefix>:seek-uncached`, `:step-cached` et `:seek-cached` sur la variante unique de `url`
 * (segments de 6 s à 6 Mb/s qui ne tiennent pas dans l'espace de travail), analysée d'office.
 */
async function seekSeries(prefix: string, url: string): Promise<void> {
  await typeUrl(url);
  const [opened] = await browser.execute(() => [document.querySelector('[data-testid="session"]')?.getAttribute("data-session") ?? null]);
  await $('[data-testid="open-url-open"]').click();
  await until("nouvelle session", async () => (await $('[data-testid="session"]').getAttribute("data-session")) !== opened, 120_000);
  await until("variante analysée", async () => (await $('[data-testid="tree-row"][data-node="variant:0"]').getAttribute("aria-current")) === "true", 120_000);
  await indexed(1_800_000);
  await analysesDone(true, 1_800_000);
  await tab("video");
  await until("image affichée", async () => (await decodeMode()) !== null, 60_000);
  const sessionId = Number(await $('[data-testid="session"]').getAttribute("data-session"));
  const before = await segmentRows(sessionId);
  const states = (rows: SegRow[]): Record<string, number> =>
    rows.reduce<Record<string, number>>((acc, r) => ({ ...acc, [r.state]: (acc[r.state] ?? 0) + 1 }), {});
  results[`${prefix}SegmentsBefore`] = states(before);
  const targets = uncachedTargets(before, OTT_SEEKS);
  const frameOf = (r: SegRow): number => (r.first_frame ?? r.index * OTT_SEGMENT_FRAMES) + OTT_SEGMENT_FRAMES / 2;
  await record(`${prefix}:seek-uncached`, async () => {
    const ms: number[] = [];
    let failures = 0;
    for (const [i, r] of targets.entries()) {
      try {
        const res = await nav({ label: `${prefix}-seek-${i}`, actions: [{ type: "jump", to: frameOf(r), measure: true }], paceMs: 0, timeoutMs: 30_000, modulo: 65_536, check: false });
        ms.push(...res.ms);
      } catch {
        failures += 1;
      }
    }
    return { ...stats(ms), failures, uncachedTargets: targets.length, segments: before.length, raw: ms.map((v) => Math.round(v * 10) / 10), targets: targets.map((r) => r.index) };
  });
  const after = await segmentRows(sessionId);
  const cached = targets.filter((t) => after.find((r) => r.index === t.index)?.state === "cached");
  results[`${prefix}SegmentsAfter`] = states(after);
  save();
  await record(`${prefix}:step-cached`, async () => {
    const from = cached[0] === undefined ? 0 : frameOf(cached[0]);
    const r = await nav({ label: `${prefix}-step`, actions: stepActions("ArrowRight", from, 200, true), paceMs: 0, timeoutMs: 30_000, modulo: 65_536, check: false });
    return { ...summary(r), cachedTargets: cached.length };
  });
  await record(`${prefix}:seek-cached`, async () => {
    const next = seeded(JUMP_SEED);
    const to: number[] = [];
    while (cached.length > 0 && to.length < 100) {
      const r = cached[next(cached.length)];
      if (r === undefined) continue;
      const t = (r.first_frame ?? r.index * OTT_SEGMENT_FRAMES) + next(OTT_SEGMENT_FRAMES);
      if (t !== to.at(-1)) to.push(t);
    }
    const r = await nav({ label: `${prefix}-seek-cached`, actions: to.map((t) => ({ type: "jump", to: t, measure: true })), paceMs: 0, timeoutMs: 30_000, modulo: 65_536, check: false });
    return { ...summary(r), cachedTargets: cached.length };
  });
}

/**
 * Dans la page : clique `click`, puis mesure jusqu'à l'animation qui suit `count` éléments `rows`
 * présents (au moins), `NaN` au-delà de `timeoutMs`.
 */
async function pageShowRows(a: { click: string; rows: string; count: number; timeoutMs: number }): Promise<number> {
  const frame = (): Promise<void> => new Promise((r) => requestAnimationFrame(() => r()));
  const button = document.querySelector<HTMLElement>(a.click);
  if (button === null) return NaN;
  const t0 = performance.now();
  button.click();
  while (performance.now() - t0 < a.timeoutMs) {
    await frame();
    if (document.querySelectorAll(a.rows).length >= a.count) {
      await frame();
      return performance.now() - t0;
    }
  }
  return NaN;
}

/** [`pageShowRows`], arrondi au dixième ; `null` : pas affiché à temps. */
async function showRows(click: string, rows: string, count: number, timeoutMs = 120_000): Promise<number | null> {
  const ms = await limited("pageShowRows", timeoutMs + EXEC_LIMIT_MS, browser.execute(pageShowRows, { click, rows, count, timeoutMs }));
  return typeof ms === "number" && Number.isFinite(ms) ? Math.round(ms * 10) / 10 : null;
}

/**
 * Dans la page : `count` changements de fenêtre de l'onglet Timing. `redraw` : du clic à l'animation qui suit les
 * graphes redessinés ; `detail` : à la fin de la dernière lecture de cette fenêtre (`timing_series`), dessin non compris.
 */
async function pageZooms(a: { count: number }): Promise<{ redraw: number[]; detail: number[] }> {
  const frame = (): Promise<void> => new Promise((r) => requestAnimationFrame(() => r()));
  const wait = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  const page = window as unknown as { __maBenchCalls?: { m: string; t0: number; t1: number }[]; __maBenchInFlight?: number };
  const button = (id: string): HTMLElement | null => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const shown = (): string => button("timing-zoom-all")?.textContent ?? "";
  const out: { redraw: number[]; detail: number[] } = { redraw: [], detail: [] };
  for (let i = 0; i < a.count; i++) {
    // Dix fois plus près, puis retour à tout le fichier.
    const click = button(i % 11 === 10 ? "timing-zoom-all" : "timing-zoom-in");
    if (click === null) break;
    const before = shown();
    const t0 = performance.now();
    click.click();
    while (shown() === before && performance.now() - t0 < 5_000) await frame();
    if (shown() === before) break;
    await frame();
    out.redraw.push(performance.now() - t0);
    // Lectures de cette fenêtre : finies, et aucune autre pendant un quart de seconde.
    let quiet = performance.now();
    while (performance.now() - quiet < 250 && performance.now() - t0 < 10_000) {
      await wait(10);
      if ((page.__maBenchInFlight ?? 0) > 0) quiet = performance.now();
    }
    const reads = (page.__maBenchCalls ?? []).filter((c) => c.m === "timing_series" && c.t0 >= t0);
    if (reads.length > 0) out.detail.push(Math.max(...reads.map((c) => c.t1)) - t0);
  }
  return out;
}

/** MPD statique d'un AdaptationSet vidéo, corps des Representations donné. */
function mpdOf(seconds: number, body: string): string {
  return (
    `<?xml version="1.0" encoding="utf-8"?>\n<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" profiles="urn:mpeg:dash:profile:full:2011" type="static" mediaPresentationDuration="PT${seconds}S" minBufferTime="PT12S">\n` +
    `\t<Period id="0" start="PT0S">\n\t\t<AdaptationSet id="0" contentType="video" mimeType="video/mp4" startWithSAP="1" segmentAlignment="true" frameRate="25/1">\n${body}\t\t</AdaptationSet>\n\t</Period>\n</MPD>\n`
  );
}
const repOf = (id: number, body: string): string =>
  `\t\t\t<Representation id="r${id}" codecs="avc1.64000c" bandwidth="${500_000 + id}" width="320" height="180">\n${body}\t\t\t</Representation>\n`;

/** Dossier `MA_MEASURE_OTT_DIR`, ses sous-dossiers `parts` complets, sinon échec explicite. */
function ottDir(parts: string[], only: string): string {
  const dir = process.env["MA_MEASURE_OTT_DIR"] ?? "";
  if (dir === "" || parts.some((p) => !existsSync(join(dir, p, ".complete")))) {
    throw new Error(`corpus de mesure absent (${dir || "MA_MEASURE_OTT_DIR non défini"} : ${parts.join(", ")}) : lancé par cargo xtask measure --only ${only}`);
  }
  return dir;
}

/** Passe en décodage logiciel : ses séries, à part (`window-software.json`, lu par `cargo xtask measure`). */
const soft = recorder(OUT, "window-software.json", assertVisible);

describe("measure", function () {
  guardConsole();

  afterEach(stopSamplers);

  before(async function () {
    if (!ENABLED) this.skip();
    await prepareWindow();
    results["load"] = readFileSync("/proc/loadavg", "utf8").trim();
    save();
  });

  it("ts_cbr25 steps and jumps", async function () {
    this.timeout(1_800_000);
    results["cbrOpenMs"] = await open("ts_cbr25.ts");
    await indexed();
    await analysesDone(true);
    results["cbrMode"] = await decodeMode();
    await navSeries(rec, nav, "ts_cbr25", CBR_FRAMES, 65_536, 100, withCalls);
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

  // Parcours de `uhd_big` dans l'ordre et les conditions des campagnes de la 1re partie (`t4b`,
  // `docs/14-mesures-m7.md` §7) : 1er test étiqueté d'une campagne, donc sur l'application tout
  // juste lancée ; les séries de la Tâche 14 viennent après (test suivant).
  it("uhd_big course, cadence, memory and rest @measure @uhd", async function () {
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
    if (CHAIN) {
      // Vérification de la chaîne : quelques pas seulement.
      await record("uhd_big:chain", async () => summary(await nav({ label: "uhd_big-chain", actions: stepActions("ArrowRight", 0, 20, true), paceMs: 0, timeoutMs: 30_000, modulo: 1000 })));
      series.push({ name: "memory-run", peak: peak(mem.stop()) });
      save();
      return;
    }
    const course = sampler(pid);
    await navSeries(rec, nav, "uhd_big", UHD_FRAMES, 1000, 100, withCalls);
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
    if (CHAIN) return;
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


  // Banc de bisection de la navigation (Tâche 17a, `cargo xtask nav-bisect`) : début du parcours
  // ci-dessus (ouverture, indexation, analyses, sur l'application tout juste lancée), puis
  // `MA_MEASURE_BISECT_RUNS` tours de pas suivants (200, enchaînés), précédents (200, un toutes
  // les 200 ms), sauts (100) et pas suivants à 200 ms (200), dans l'ordre des séries de `t4b`. Le
  // 1er tour part des images de `t4b`, les suivants 4 000 images plus loin chacun (même place dans
  // le GOP, images jamais vues ; sauts : autre graine). Chaque
  // pas est découpé : touche → `request_frame`, `request_frame` → octets reçus (moteur),
  // octets → image peinte (page). Charge (`/proc/loadavg`) relevée au début et à la fin de chaque
  // série. Étiquette `@bisect` seulement : jamais dans une campagne `@measure`.
  it("uhd_big step bisection @bisect", async function () {
    const runs = Number(process.env["MA_MEASURE_BISECT_RUNS"] ?? 3);
    if (!Number.isInteger(runs) || runs < 1 || runs > 10) throw new Error(`MA_MEASURE_BISECT_RUNS invalide : ${runs} (1 à 10)`);
    // 30 min d'ouverture et d'analyses, puis par série 30 min de garde de charge au plus et 2 min de
    // pas ; même calcul que `bench_limit` de `xtask/src/bisect.rs` (qui ajoute 15 min de lancement).
    this.timeout((30 + runs * BISECT_SERIES * 32) * 60_000);
    await waitCalm();
    await invoke("test_drop", { paths: [join(session().corpus, "uhd_big.ts")] });
    await waitOpened(join(session().corpus, "uhd_big.ts"), 120_000);
    await tab("transport");
    await indexed();
    await analysesDone(true);
    await tab("video");
    await until("image affichée", async () => (await decodeMode()) !== null, 60_000);
    results["uhdMode"] = await decodeMode();
    results["bisectRuns"] = runs;
    const pid = appPid();
    save();
    const bisectSeries = async (name: string, plan: Parameters<typeof nav>[0]): Promise<void> => {
      await record(name, async () => {
        const loadStart = readFileSync("/proc/loadavg", "utf8").trim();
        await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
        const ticks0 = tree(pid).map((p) => [p.pid, p.comm, cpuTicks(p.pid)] as const);
        const machine0 = machineTicks();
        const r = await nav(plan);
        const machine1 = machineTicks();
        const ticks1 = new Map(tree(pid).map((p) => [p.pid, cpuTicks(p.pid)]));
        const calls = await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
        const loadEnd = readFileSync("/proc/loadavg", "utf8").trim();
        // Temps processeur de l'application pendant la série (ms par processus, cumulés par nom) :
        // le travail fait, peu sensible à la charge, à l'inverse des durées.
        const cpuMs: Record<string, number> = {};
        for (const [p, comm, t] of ticks0) cpuMs[comm] = (cpuMs[comm] ?? 0) + (((ticks1.get(p) ?? t) - t) * 1000) / CLK_TCK;
        const busy = machine1.busy - machine0.busy;
        const total = busy + machine1.idle - machine0.idle;
        const appMs = Object.values(cpuMs).reduce((a, b) => a + b, 0);
        const { raw, ...rest } = summary(r);
        return {
          ...rest,
          split: stepSplit(r, calls),
          cpuMs,
          // Part occupée de toute la machine pendant la série, et part hors de l'application.
          machineBusy: total > 0 ? busy / total : null,
          othersBusy: total > 0 ? Math.max(0, busy - (appMs * CLK_TCK) / 1000) / total : null,
          loadavgStart: loadStart,
          loadavgEnd: loadEnd,
          mode: await decodeMode(),
          raw,
        };
      });
    };
    for (let i = 0; i < runs; i++) {
      const shift = 4000 * i;
      await bisectSeries(`uhd_big:bisect-next-${i}`, {
        label: `uhd_big-bisect-next-${i}`,
        actions: stepActions("ArrowRight", Math.floor(UHD_FRAMES / 4) + shift, 200, false),
        paceMs: 0,
        timeoutMs: 30_000,
        modulo: 1000,
        thumbsAfter: true,
      });
      const prevActions = stepActions("ArrowLeft", Math.floor(UHD_FRAMES / 2) + shift, 200, true);
      await bisectSeries(`uhd_big:bisect-prev-${i}`, {
        label: `uhd_big-bisect-prev-${i}`,
        actions: prevActions,
        paceMs: 200,
        timeoutMs: 30_000,
        modulo: 1000,
        thumbsAfter: true,
      });
      // Sauts et pas avant à 200 ms, comme `t4b` (`navSeries`, `pacedNextPlan`) ; tour 0 : mêmes
      // cibles et même départ, tours suivants : autre graine et départ décalé (images jamais vues).
      await bisectSeries(`uhd_big:bisect-jump-${i}`, {
        label: `uhd_big-bisect-jump-${i}`,
        actions: jumpTargets(UHD_FRAMES, 100, lastFrame(prevActions), JUMP_SEED + i).map((to) => ({ type: "jump", to, measure: true })),
        paceMs: 0,
        timeoutMs: 30_000,
        modulo: 1000,
        thumbsAfter: true,
      });
      await bisectSeries(`uhd_big:bisect-next200-${i}`, {
        ...pacedNextPlan("uhd_big", UHD_FRAMES, 1000),
        label: `uhd_big-bisect-next200-${i}`,
        actions: stepActions("ArrowRight", Math.floor(UHD_FRAMES / 8) + shift, 200, true),
      });
    }
    results["finished"] = new Date().toISOString();
    save();
  });

  // Séries de la Tâche 14 sur `uhd_big` (PERF.OPEN.01, PERF.JOB.01, PERF.XFER.01), après le parcours
  // des campagnes précédentes, dans la même application (cache froid du fichier, application
  // lancée).
  it("uhd_big cold openings, background tasks and transfers @measure @uhd", async function () {
    this.timeout(3_600_000);
    const uhd = join(session().corpus, "uhd_big.ts");
    const cbr = join(session().corpus, "ts_cbr25.ts");
    // Ouvertures à cache froid du fichier (PERF.OPEN.01) : `uhd_big` retiré du cache de pages avant
    // chacune ; avant chacune, `ts_cbr25` est ouvert et déplacé (son image 0 ne passe pas pour celle
    // de `uhd_big`). Après la 1re : saut au-delà de la partie indexée. Après la dernière : réponse aux
    // pas pendant l'indexation et les analyses (PERF.JOB.01, onglet Vidéo : l'image est attendue
    // entre deux pas).
    let jumpBeyond: Record<string, unknown> = { tested: 0 };
    let responses: Awaited<ReturnType<typeof pageRespond>> = [];
    await record("uhd_big:open-cold", async () => {
      const first: number[] = [];
      const title: number[] = [];
      const resident: number[] = [];
      for (let i = 0; i < COLD_OPENINGS; i++) {
        if (i > 0) await waitCalm();
        await openFirst(cbr);
        await moveTo(100, 65_536);
        resident.push(evict([uhd]));
        const r = await openFirst(uhd);
        first.push(r.ms);
        title.push(r.titleMs);
        if (i === 0) {
          const j = await limited(
            "pageJumpBeyond",
            300_000,
            browser.execute(pageJumpBeyond, { to: UHD_FRAMES - 1000, timeoutMs: 180_000, pending: GOTO_PENDING }),
          );
          jumpBeyond = { tested: j.indexState === "running" ? 1 : 0, failures: jumpBeyondFailed(j) ? 1 : 0, ...j };
          await indexed();
          await analysesDone(true);
        }
        if (i === COLD_OPENINGS - 1) {
          responses = await limited("pageRespond", 900_000, browser.execute(pageRespond, { count: 600, paceMs: 100, timeoutMs: 30_000, idleMs: 3_000 }));
        } else if (i > 0) {
          await indexed();
          await analysesDone(true);
        }
      }
      return { firstImageMs: stats(first), titleMs: stats(title), residentPct: stats(resident), raw: first, resident };
    });
    series.push({ name: "uhd_big:jump-beyond-index", ...jumpBeyond });
    const phase = (p: string): number[] => responses.filter((r) => r.phase === p).map((r) => r.ms);
    series.push({
      name: "uhd_big:job-respond",
      indexing: stats(phase("indexing")),
      analysis: stats(phase("analysis")),
      gate: stats(responses.map((r) => r.gateMs)),
      raw: responses.map((r) => ({ ms: Math.round(r.ms * 10) / 10, phase: r.phase })),
    });
    save();
    await indexed();
    await analysesDone(true);
    await tab("transport");
    // Annulations de l'analyse de transport (PERF.JOB.01) : chacune après 1 s de passe ; résultats
    // partiels lus ensuite. Puis passe complète.
    await record("uhd_big:job-cancel", async () => {
      const ms: number[] = [];
      const trials: Record<string, unknown>[] = [];
      let partialFailures = 0;
      for (let i = 0; i < CANCELS; i++) {
        await relaunch();
        await until("passe de transport en cours", () => $('[data-testid="tr-stop"]').isClickable(), 120_000);
        await browser.pause(1_000);
        const c = await limited("pageCancel", 120_000, browser.execute(pageCancel, { timeoutMs: 60_000 }));
        ms.push(c.ms);
        trials.push({ ...c });
        if (c.rows === 0 || c.alert !== null) partialFailures += 1;
      }
      await relaunch();
      await analysesDone(true);
      return { ...stats(ms), partialFailures, trials, raw: ms };
    });
    await tab("video");
    await until("image affichée", async () => (await decodeMode()) !== null, 60_000);
    // Transferts au zoom Ajusté (PERF.XFER.01) : octets de chaque image principale reçue
    // (`frame_pixels` des tickets de `request_frame`, vignettes exclues) et compteur du moteur des
    // transferts GPU → RAM d'images pleine résolution, avant et après.
    await record("uhd_big:xfer-fit", async () => {
      results["xferZoomLabel"] = await zoom(0);
      await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
      await moveTo(30_000, 1000);
      const sessionId = sessionOf(await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls)));
      if (sessionId === null) throw new Error("session ouverte introuvable dans les appels relevés");
      const before = await frameStats(sessionId);
      await limited("pageSizes", EXEC_LIMIT_MS, browser.execute(pageSizes, true));
      let r: NavResult;
      try {
        r = await nav({ label: "uhd_big-xfer", actions: stepActions("ArrowRight", 30_000, XFER_STEPS, true), paceMs: 0, timeoutMs: 30_000, modulo: 1000 });
        // Corps des dernières réponses lus avant le relevé.
        await browser.pause(1_000);
      } finally {
        await limited("pageSizes", EXEC_LIMIT_MS, browser.execute(pageSizes, false));
      }
      const after = await frameStats(sessionId);
      const calls = await limited("pageCalls", EXEC_LIMIT_MS, browser.execute(pageCalls));
      const { main, thumbs } = mainSizes(calls);
      const transfers = before !== null && after !== null && after.full_res_transfers >= before.full_res_transfers ? after.full_res_transfers - before.full_res_transfers : null;
      return { ...summary(r), bytes: stats(main), thumbBytes: stats(thumbs), transfers, before, after, mode: await decodeMode() };
    });
    results["finishedT14"] = new Date().toISOString();
    save();
  });

  // Rapport d'au moins 5 millions de messages (RPT.SCALE.01) : `tr_flood_5m` (`corpus gen --big`).
  // Application relancée d'abord : la hausse de mémoire se mesure sur un moteur neuf (un moteur qui
  // a déjà ouvert un gros fichier réutilise la mémoire libérée et la sous-estime ; `freshInstance`
  // à 1, exigé par `cargo xtask measure`). Référence : `ts_cbr25` ouvert, analyses finies ; pic
  // relevé du dépôt de `tr_flood_5m` à la dernière mesure. 10 affichages du rapport et 10 fins
  // (touche Fin).
  it("tr_flood_5m report @measure @scale", async function () {
    this.timeout(3_600_000);
    const flood = join(session().corpus, "tr_flood_5m.ts");
    if (!existsSync(flood)) {
      console.log(`[mesure] ${flood} absent (cargo xtask corpus gen --big) : RPT.SCALE.01 non mesurée`);
      results["scaleMissing"] = `${flood} absent`;
      save();
      return;
    }
    await restartApp();
    await record("tr_flood_5m:report", async () => {
      await openFirst(join(session().corpus, "ts_cbr25.ts"));
      await analysesDone(true);
      const pid = appPid();
      await browser.pause(5_000);
      const base = engineSampler(pid);
      await browser.pause(2_000);
      const baseSamples = base.stop();
      const baseMiB = baseSamples.reduce((a, b) => a + b, 0) / baseSamples.length;
      const engine = engineSampler(pid);
      const t0 = Date.now();
      await invoke("test_drop", { paths: [flood] });
      await waitOpened(flood, 120_000);
      await analysesDone(true, 1_800_000);
      const analysedMs = Date.now() - t0;
      const group = $('[data-testid="report-group"]');
      if (await group.isSelected()) await group.click();
      let totalText = "";
      await until(
        "total du rapport sans groupes",
        async () => {
          totalText = (await $('[data-testid="report-total"]').getText()).replace(/[\u00a0\u202f]/g, " ");
          return /^[\d ]+ messages/.test(totalText);
        },
        120_000,
      );
      const prefix = /^[\d ]+ messages/.exec(totalText)?.[0] ?? "";
      const messages = Number(prefix.replace(/\D/g, ""));
      const show: number[] = [];
      const end: number[] = [];
      for (let i = 0; i < SCALE_RUNS; i++) {
        show.push(await limited("pageReportShow", REPORT_LIMIT_MS, browser.execute(pageReportShow, prefix)));
        // Le panneau remonté reprend l'affichage par groupes : retiré avant la fin du rapport.
        if (await group.isSelected()) await group.click();
        await until(
          "liste complète sans groupes (aria-rowcount)",
          async () => Number(await $('[data-testid="report-table"]').getAttribute("aria-rowcount")) === messages + 1,
          120_000,
        );
        end.push(await limited("pageReportEnd", REPORT_LIMIT_MS, browser.execute(pageReportEnd, messages - 1)));
      }
      const samples = engine.stop();
      const peakMiB = Math.max(...samples);
      return {
        messages,
        analysedMs,
        show: { ...stats(show), raw: show },
        end: { ...stats(end), raw: end },
        engineBaseMiB: baseMiB,
        enginePeakMiB: peakMiB,
        engineRiseMiB: peakMiB - baseMiB,
        // Instance relancée au début du test : aucun autre fichier ouvert avant `ts_cbr25`.
        freshInstance: 1,
        samples: samples.length,
      };
    });
  });

  // Partage NFS à 5 ms (PERF.NET.01), monté par `packaging/ci/nfs-latency.sh` (`MA_MEASURE_NFS_DIR` ;
  // dossier exporté vu de l'hôte : `MA_MEASURE_NFS_SERVER_DIR`). `uhd_big` : 1re image à cache froid
  // (client et serveur, même hôte) et 100 sauts, publiés. Puis copie de `ts_cbr25` (`trunc.ts`)
  // tronquée de moitié côté serveur pendant la navigation : message d'erreur, puis un autre fichier
  // s'ouvre (application utilisable).
  it("nfs uhd_big and truncation @measure @nfs", async function () {
    this.timeout(3_600_000);
    const dir = process.env["MA_MEASURE_NFS_DIR"];
    const server = process.env["MA_MEASURE_NFS_SERVER_DIR"];
    if (dir === undefined || dir === "" || server === undefined || server === "") {
      console.log("[mesure] partage NFS non monté (MA_MEASURE_NFS_DIR) : PERF.NET.01 non mesurée");
      results["nfsMissing"] = "partage NFS non monté";
      save();
      return;
    }
    const type = fsType(dir);
    const onNfs = type !== null && type.startsWith("nfs") ? 1 : 0;
    const uhd = join(dir, "uhd_big.ts");
    await record("nfs:uhd_big", async () => {
      if (await $('[data-testid="video-info"]').isExisting()) await moveTo(1, 65_536);
      const residentPct = evict([uhd, join(server, "uhd_big.ts")]);
      const r = await openFirst(uhd, 300_000);
      await indexed(1_800_000);
      const j = await nav({
        label: "nfs-uhd_big-jump",
        actions: jumpTargets(UHD_FRAMES, 100, 0).map((to) => ({ type: "jump", to, measure: true })),
        paceMs: 0,
        timeoutMs: 60_000,
        modulo: 1000,
      });
      return { fs: type, onNfs, residentPct, firstImageMs: r.ms, titleMs: r.titleMs, jump: { ...summary(j), raw: undefined } };
    });
    await record("nfs:truncate", async () => {
      const trunc = join(dir, "trunc.ts");
      const serverTrunc = join(server, "trunc.ts");
      await moveTo(1000, 1000);
      await openFirst(trunc, 300_000);
      await indexed(600_000);
      await nav({ label: "nfs-trunc-before", actions: stepActions("ArrowRight", 0, 20, false), paceMs: 0, timeoutMs: 60_000, modulo: 65_536 });
      const size = Number(execFileSync("stat", ["-c", "%s", serverTrunc], { encoding: "utf8", timeout: 10_000 }).trim());
      // truncate(2) par chemin (bail de délégation NFSv4 : `truncate` de coreutils échoue en EAGAIN).
      execFileSync("python3", ["-I", "-c", "import os, sys; os.truncate(sys.argv[1], int(sys.argv[2]))", serverTrunc, String(Math.floor(size / 2))], { timeout: 60_000 });
      const texts = readErrorTexts();
      let message: string | null = null;
      const t0 = Date.now();
      // Sauts au-delà de la moitié du fichier jusqu'au message (au plus 60 s).
      for (let i = 0; message === null && Date.now() - t0 < 60_000; i++) {
        await limited(
          "saut après troncature",
          EXEC_LIMIT_MS,
          browser.execute((to: number) => {
            const input = document.querySelector<HTMLInputElement>('[data-testid="goto-input"]');
            if (input === null) return;
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(input, String(to));
            input.dispatchEvent(new Event("input", { bubbles: true }));
            input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true, cancelable: true }));
          }, CBR_FRAMES - 1 - (i % 50)),
        );
        await browser.pause(500);
        message = await limited("message après troncature", EXEC_LIMIT_MS, browser.execute(pageHasText, texts));
      }
      const messageMs = message === null ? null : Date.now() - t0;
      // Application utilisable : un autre fichier s'ouvre et montre son image.
      let usable = false;
      try {
        await openFirst(join(session().corpus, "ts_ref.ts"), 60_000);
        usable = true;
      } catch (e) {
        console.log(`[mesure] après la troncature : ${String(e)}`);
      }
      return { fs: type, onNfs, tested: 1, failures: message !== null && usable ? 0 : 1, message, messageMs, usable, truncatedTo: Math.floor(size / 2) };
    });
  });

  // Banc OTT (M8a, Tâche 20 : PERF.OTT.OPEN.01, PERF.OTT.SEEK.01), corpus de mesure de
  // `cargo xtask measure` (`MA_MEASURE_OTT_DIR`, `ott_fixtures` de `xtask/src/measure.rs`) servi en
  // local par `test-http-server`. Application relancée avec l'espace de travail à sa borne basse
  // (1 024 Mio) : la variante de `seek/` (500 segments de 6 s à 6 Mb/s) n'y tient pas, et la tête
  // de la variante sort du cache pendant l'indexation et les analyses. Réglages d'origine remis à la
  // fin, même en échec ; serveurs arrêtés de même.
  // 1. `open/` (5 variantes de 1 800 segments) servi avec 1 ms de latence par requête : 5 ouvertures
  //    par « Ouvrir une URL », du clic sur « Ouvrir » à l'arbre des 5 variantes de la nouvelle
  //    session peint ; puis 20 clics sur les variantes de l'arbre (ligne active peinte), pendant le
  //    contrôle de fond du manifeste.
  // 2. `seek/` servi à 1 Gb/s (`rate:125000000`) : variante unique analysée d'office ; après
  //    l'indexation et les analyses, l'état des segments est relu au moteur (`segments`) ; 50 sauts
  //    (« Aller à », milieu du segment) vers des segments hors cache, espacés d'au moins 3 (lecture
  //    anticipée de 2 segments), dans un ordre tiré d'une graine fixe, chacun mesuré à part (un saut
  //    sans image compte en échec) ; puis, dans les segments ainsi mis en cache, 200 pas suivants et
  //    100 sauts. Images sans numéro incrusté (`testsrc2`) : le banc attend l'image annoncée par la
  //    vue (`data-pres`), sans contrôle des pixels.
  it("ott manifest opening and seeks to uncached segments @measure @ott", async function () {
    this.timeout(3_600_000);
    const dir = ottDir(["open", "seek"], "PERF.OTT.OPEN.01");
    await withSmallWorkspace("ottSettings", async () => {
      // 1. Ouverture du gros manifeste.
      const open = await startTestHttpServer(join(dir, "open"), ["*=latency:1"]);
      try {
        await openTreeSeries("ott:open-tree", () => ({ url: open.url("master.m3u8"), first: null }), () => Promise.resolve({ variants: OTT_VARIANTS, segmentsPerVariant: OTT_OPEN_SEGMENTS }));
      } finally {
        await open.stop();
      }
      // 2. Sauts vers des segments hors cache.
      const seek = await startTestHttpServer(join(dir, "seek"), ["*=rate:125000000"]);
      try {
        await seekSeries("ott", seek.url("master.m3u8"));
      } finally {
        await seek.stop();
      }
      results["finishedOtt"] = new Date().toISOString();
      save();
    });
  });

  // Bancs DASH (M8d, Tâche 18 : PERF.DASH.OPEN.01, PERF.DASH.NAV.01), corpus de
  // `xtask/src/measure/dash_bench.rs`, mêmes conditions et mêmes séries que le banc OTT.
  // 1. `dash-open/` (MPD de 3 h, 5 Representations de 1 800 segments) : un MPD par adressage, et celui
  //    dont la `SegmentTimeline` est arrêtée à la borne. Le nombre de segments de chaque série est
  //    celui que dit l'arbre (index d'un `SegmentBase` attendu, après les mesures).
  // 2. `dash-nav/` : la vidéo de `seek/` en `$Number$`, puis en un seul fichier (`SegmentBase`).
  it("dash manifest openings, one per addressing @measure @dash-open", async function () {
    this.timeout(1_800_000);
    const src = join(ottDir(["dash-open"], "PERF.DASH.OPEN.01"), "dash-open");
    // Un MPD par ouverture, aux `@id` de Representation propres (voir `pageOpenTree`).
    const dir = join(session().root, "dash-open");
    mkdirSync(dir);
    for (const f of readdirSync(src).filter((x) => /^(v|base)\d*(\.mp4)?$/.test(x))) symlinkSync(join(src, f), join(dir, f));
    await restartApp();
    const server = await startTestHttpServer(dir, ["*=latency:1"]);
    try {
      for (const a of ["number", "timeline", "list", "base", "capped"]) {
        const text = readFileSync(join(src, `${a}.mpd`), "utf8");
        const opening = (i: number): { url: string; first: string } => {
          writeFileSync(join(dir, `${a}-${i}.mpd`), text.replace(/<Representation id="r/g, `<Representation id="${a}${i}-r`));
          return { url: server.url(`${a}-${i}.mpd`), first: `${a}${i}-r0` };
        };
        await openTreeSeries(`dash:open-${a}`, opening, async () => {
          let counts: number[] = [];
          await browser
            .waitUntil(
              async () => {
                const infos = await browser.execute(() =>
                  [...document.querySelectorAll('[data-testid="tree-row"][data-node^="variant:"] [data-testid="tree-info"]')].map((e) => e.textContent ?? ""),
                );
                counts = infos.map((t) => Number(/([\d\s\u00a0\u202f]+)segments/.exec(t)?.[1]?.replace(/\D/g, "") ?? NaN));
                return counts.length === OTT_VARIANTS && counts.every((n) => n > 0);
              },
              { timeout: 60_000, interval: 200 },
            )
            .catch(() => undefined);
          return { representations: counts.length, segmentsPerRepresentation: counts.length > 0 && counts.every((n) => n > 0) ? Math.min(...counts) : 0 };
        });
      }
    } finally {
      await server.stop();
    }
  });

  it("dash seeks to uncached segments, templated and single file @measure @dash-nav", async function () {
    this.timeout(3_600_000);
    const dir = ottDir(["dash-nav"], "PERF.DASH.NAV.01");
    await withSmallWorkspace("dashSettings", async () => {
      for (const a of ["number", "single"]) {
        const server = await startTestHttpServer(join(dir, "dash-nav", a), ["*=rate:125000000"]);
        try {
          await seekSeries(`dash-${a}`, server.url("manifest.mpd"));
        } finally {
          await server.stop();
        }
      }
    });
  });

  // Affichages DASH hors critère (M8d, Tâche 18 ; `docs/21-mesures-m8d.md`), sans `@measure` : jamais
  // dans une campagne, lancés à la main (`MA_MEASURE_GREP=@dash-views`). MPD d'environ 13 Mo
  // (`SegmentList` de 310 000 `SegmentURL`) : vue Manifeste, début puis fin du texte ; MPD de 100, 1 000
  // et 10 000 Representations de 10 segments : table Variantes (non virtualisée) et fenêtre de copie.
  it("dash big displays @dash-views", async function () {
    this.timeout(3_600_000);
    const src = join(ottDir(["dash-open"], "PERF.DASH.OPEN.01"), "dash-open", "v");
    const dir = join(session().root, "dash-views");
    mkdirSync(dir);
    symlinkSync(src, join(dir, "v"));
    const list = (r: number): string => {
      const urls = Array.from({ length: 62_000 }, (_, k) => `\t\t\t\t\t<SegmentURL media="v/seg-${(k % OTT_OPEN_SEGMENTS) + 1}.m4s" />\n`).join("");
      return repOf(r, `\t\t\t\t<SegmentList duration="6" startNumber="1">\n\t\t\t\t\t<Initialization sourceURL="v/init.m4s" />\n${urls}\t\t\t\t</SegmentList>\n`);
    };
    const big = mpdOf(62_000 * 6, [0, 1, 2, 3, 4].map(list).join(""));
    writeFileSync(join(dir, "big.mpd"), big);
    const template = '\t\t\t\t<SegmentTemplate duration="6" startNumber="1" initialization="v/init.m4s" media="v/seg-$Number$.m4s" />\n';
    for (const n of [100, 1_000, 10_000]) writeFileSync(join(dir, `reps-${n}.mpd`), mpdOf(60, Array.from({ length: n }, (_, r) => repOf(r, template)).join("")));
    await restartApp();
    const server = await startTestHttpServer(dir);
    // 10 000 Representations : seulement à la demande (la table des variantes prend des minutes).
    const wide = process.env["MA_MEASURE_WIDE"] === "1" ? [100, 1_000, 10_000] : [100, 1_000];
    const openAndWait = async (name: string): Promise<number> => {
      await typeUrl(server.url(name));
      const before = await $('[data-testid="session"]').getAttribute("data-session");
      const t0 = Date.now();
      await $('[data-testid="open-url-open"]').click();
      await until(`${name} ouvert`, async () => (await $('[data-testid="session"]').getAttribute("data-session")) !== before && (await $('[data-testid="session"]').getAttribute("data-state")) === "ready", 120_000);
      const ms = Date.now() - t0;
      await $("#tab-manifest").waitForExist({ timeout: 120_000 });
      return ms;
    };
    try {
      // Fenêtre de copie d'abord, sur l'écran d'accueil : aucune table derrière elle.
      for (const n of [100, 1_000, 10_000]) {
        await record(`dash:view-copy-${n}`, async () => {
          await typeUrl(server.url(`reps-${n}.mpd`));
          await $('[data-testid="open-url-download"]').click();
          const shown = await showRows('[data-testid="open-url-open"]', '[data-testid="dash-copy-rep"]', n);
          const estimated = await limited("estimation", 240_000, browser.execute(async () => {
            const t0 = performance.now();
            while (performance.now() - t0 < 60_000) {
              if (document.querySelector('[data-testid="dash-copy-start"]')?.getAttribute("aria-disabled") !== "true") return performance.now() - t0;
              await new Promise((r) => setTimeout(r, 20));
            }
            return null;
          }));
          // Estimation ou cause du refus : dit pourquoi « Copier » reste désactivé (`estimateMs` nul).
          const status = await limited("état de la copie", 60_000, browser.execute(() => ["pending", "failed", "estimate", "reason"].map((k) => document.querySelector(`[data-testid="dash-copy-${k}"]`)?.textContent ?? "").join(" | ")));
          const toggle: (number | null)[] = [];
          for (let i = 0; i < 5; i++) toggle.push(await showRows('[data-testid="dash-copy-rep"] input', '[data-testid="dash-copy-rep"]', n));
          const all = await showRows('[data-testid="dash-copy-all"]', '[data-testid="dash-copy-rep"]', n);
          await browser.keys("Escape");
          await until("fenêtre de copie fermée", async () => !(await $('[data-testid="dash-copy-dialog"]').isExisting()), 60_000);
          // La boîte « Ouvrir une URL » revient, case cochée : décochée, puis fermée.
          if (await $('[data-testid="open-url-dialog"]').isExisting()) {
            await $('[data-testid="open-url-download"]').click();
            await browser.keys("Escape");
            await until("boîte d'URL fermée", async () => !(await $('[data-testid="open-url-dialog"]').isExisting()), 60_000);
          }
          return { representations: n, shownMs: shown, status, estimateMs: estimated, toggleMs: toggle, allMs: all };
        });
      }
      await record("dash:view-manifest", async () => {
        const openMs = await openAndWait("big.mpd");
        const first: (number | null)[] = [];
        const again: (number | null)[] = [];
        for (let i = 0; i < 3; i++) {
          (i === 0 ? first : again).push(await showRows("#tab-manifest", '[data-testid="mf-line"]', 10));
          await showRows("#tab-variants", '[data-testid="vs-variant"]', 5);
        }
        await showRows("#tab-manifest", '[data-testid="mf-line"]', 10);
        const lines = big.trimEnd().split("\n").length;
        const end = await limited("fin du manifeste", 240_000, browser.execute(async (last: number) => {
          const t0 = performance.now();
          const el = document.querySelector('[data-testid="mf-scroller"]');
          el?.scrollTo(0, el.scrollHeight);
          while (performance.now() - t0 < 60_000) {
            await new Promise((r) => requestAnimationFrame(() => r(undefined)));
            if (document.querySelector(`[data-testid="mf-line"][data-line="${last}"]`) !== null) return performance.now() - t0;
          }
          return null;
        }, lines));
        return { bytes: big.length, lines, openMs, firstMs: first, againMs: again, endMs: end };
      });
      for (const n of wide) {
        await record(`dash:view-variants-${n}`, async () => {
          const openMs = await openAndWait(`reps-${n}.mpd`);
          await showRows("#tab-variants", '[data-testid="vs-variant"]', n);
          const again: (number | null)[] = [];
          for (let i = 0; i < 3; i++) {
            await showRows("#tab-manifest", '[data-testid="mf-line"]', 10);
            again.push(await showRows("#tab-variants", '[data-testid="vs-variant"]', n));
          }
          return { representations: n, openMs, shownMs: again };
        });
      }
    } finally {
      await server.stop();
    }
  });

  // PERF.TIMING.01 : boutons de zoom de l'onglet Timing sur le TS long, analyses finies. Application relancée ; l'état se
  // lit dans la page : `isExisting` du pilote WebKit rend parfois faux sans fin sur des graphes affichés.
  it("mpts_long timing windows @measure @timing", async function () {
    this.timeout(1_800_000);
    await record("mpts_long:timing-window", async () => {
      await restartApp();
      await open("mpts_long.ts");
      await indexed();
      await tab("timing");
      const shown = (): Promise<boolean> =>
        browser.execute(
          () =>
            document.querySelectorAll('[data-testid="timing-panel-buffer"] .tm-canvas[data-ready="true"]').length === 3 &&
            document.querySelector('[data-testid="timing-buffers"]') === null,
        );
      await until("graphes des buffers, passe finie", shown, 300_000);
      await waitCalm();
      const zooms = await limited("pageZooms", 300_000, browser.execute(pageZooms, { count: 44 }));
      const round = (v: number[]): number[] => v.filter(Number.isFinite).map((x) => Math.round(x * 10) / 10);
      return { complete: 1, redraw: stats(round(zooms.redraw)), detail: stats(round(zooms.detail)) };
    });
  });

  // Passe en décodage logiciel (Tâche 15a : PERF.SEEK.01, 2e critère ; PERF.JOB.01 en logiciel),
  // dernier test du fichier, après la passe matérielle. Réglage de l'application
  // `video.hw_decode = off` ajouté à `settings.toml`, application relancée (instance neuve, qui le lit
  // au démarrage) ; puis comme dans la passe matérielle : réponse aux pas pendant l'indexation et les
  // analyses de `uhd_big` dès sa 1re image, ouvert à cache froid du fichier (`evict`, taux résident
  // relevé), et 100 sauts de même graine depuis la même image
  // (`jumpSeries`). Décodage relevé (`uhdMode`) : autre que `software`, la passe échoue (critères
  // manquants). Réglages d'origine remis à la fin, même en échec.
  it("uhd_big software decoding, background tasks and jumps @measure @software", async function () {
    this.timeout(3_600_000);
    const uhd = join(session().corpus, "uhd_big.ts");
    const file = settingsFile();
    const saved = readFileSync(file, "utf8");
    if (/^\s*\[video\]/m.test(saved)) throw new Error(`${file} a déjà une section [video] : décodage logiciel non posé`);
    writeFileSync(file, `${saved}[video]\nhw_decode = "off"\n`);
    try {
      await restartApp(soft.results);
      soft.results["settings"] = "video.hw_decode = off";
      soft.results["load"] = readFileSync("/proc/loadavg", "utf8").trim();
      soft.save();
      await soft.record("uhd_big:job-respond", async () => {
        // Cache froid du fichier, comme la 3e ouverture de la passe matérielle (au-delà de 1 %
        // résident, critères manquants).
        const residentPct = evict([uhd]);
        const first = await openFirst(uhd);
        soft.results["uhdMode"] = await decodeMode();
        soft.results["uhdStatusDecode"] = await $('[data-testid="status-decode"]').getText();
        soft.save();
        if (soft.results["uhdMode"] !== "software") throw new Error(`décodage « ${String(soft.results["uhdMode"])} » avec video.hw_decode = off : passe logicielle non mesurée`);
        const responses = await limited(
          "pageRespond",
          900_000,
          browser.execute(pageRespond, { count: CHAIN ? 30 : 600, paceMs: 100, timeoutMs: 30_000, idleMs: 3_000 }),
        );
        const phase = (p: string): number[] => responses.filter((r) => r.phase === p).map((r) => r.ms);
        return {
          residentPct,
          firstImageMs: first.ms,
          indexing: stats(phase("indexing")),
          analysis: stats(phase("analysis")),
          gate: stats(responses.map((r) => r.gateMs)),
          raw: responses.map((r) => ({ ms: Math.round(r.ms * 10) / 10, phase: r.phase })),
        };
      });
      await indexed();
      await analysesDone(true);
      await moveTo(jumpStart(UHD_FRAMES), 1000);
      await jumpSeries(soft, nav, "uhd_big", UHD_FRAMES, 1000, CHAIN ? 5 : 100);
      soft.results["uhdModeEnd"] = await decodeMode();
      soft.results["finished"] = new Date().toISOString();
      soft.save();
    } finally {
      writeFileSync(file, saved);
    }
  });
});
