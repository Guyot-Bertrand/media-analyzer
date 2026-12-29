// Onglet Timing dans la fenêtre (M8f) sur `ts_cbr25` (H.264, 250 images à 25 i/s), réglages par défaut :
// la passe des buffers part à l'ouverture de l'onglet, pas avant, et va à son résultat ; le curseur est
// l'image courante, un clic sur le graphe et les flèches mènent à une image, vérifiée sur ses pixels.
import { $, $$, browser, expect } from "@wdio/globals";
import type { Analyses, JobInfo } from "@contract";
import { covers } from "../../src/test/covers";
import { manifestFile } from "../bridge/manifest";
import { guardConsole, invoke, session, testLog, until, waitFrame, waitOpened } from "./harness";

const WIDTH = 1920;
const HEIGHT = 1080;
/** Attente bornée d'une analyse (garde, pas un minutage de test). */
const ANALYSIS_TIMEOUT_MS = 60_000;
/** Durée d'une image (ms). */
const PERIOD_MS = 40;

const PLOT = '[data-testid="timing-panel-drift"] .tm-canvas';

/** Texte du premier élément de `selector`, espaces insécables ramenées à l'espace simple, "" sans lui. */
async function textOf(selector: string): Promise<string> {
  const s = await browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
  return s.replace(/[\u00a0\u202f]/g, " ");
}

/** Dernier état de chaque tâche du moteur, d'après les événements relayés à la fenêtre. */
function jobs(): JobInfo[] {
  const last = new Map<number, JobInfo>();
  for (const l of testLog()) {
    const e = l["payload"] as { type?: string; job?: JobInfo } | undefined;
    if (l["event"] === "engine" && e?.type === "job" && e.job !== undefined) last.set(e.job.job, e.job);
  }
  return [...last.values()];
}

/** Passes des buffers demandées, dites par le moteur. */
async function passes(): Promise<number[]> {
  const id = Number(await $('[data-testid="session"]').getAttribute("data-session"));
  const { value } = await invoke<{ value: Analyses }>("engine_call", { method: "analyses", request: { session: id } });
  return (value.buffers ?? []).map((b) => b.job);
}

const openTab = async (id: "timing" | "video"): Promise<void> => {
  await $(`#tab-${id}`).click();
  await until(`onglet ${id} choisi`, async () => (await $(`#tab-${id}`).getAttribute("aria-selected")) === "true");
};

/** Nombre de bandes du graphe des buffers dont la courbe est tracée. */
const drawnBands = async (): Promise<number> => await $$('[data-testid="timing-panel-buffer"] .tm-canvas[data-ready="true"]').length;

/** Courbes de buffer tracées, passe finie : plus de bandeau, remplissage chiffré. */
async function buffersShown(): Promise<void> {
  await until("bandes tracées", async () => (await drawnBands()) > 0, ANALYSIS_TIMEOUT_MS);
  await until("état de la passe retiré", async () => !(await $('[data-testid="timing-buffers"]').isExisting()), ANALYSIS_TIMEOUT_MS);
  await until("étendue du remplissage", async () => /\d.* à .*\d/.test(await textOf('[data-testid="timing-fill"]')));
}

/** Valeurs à l'image courante, lues dans le texte de l'onglet. */
interface Readout {
  ms: number;
  pres: number;
  decode: number;
  margin: string;
}

async function readout(): Promise<Readout | null> {
  const text = await textOf('[data-testid="timing-status"]');
  const m = /^(\d\d):(\d\d):(\d\d)\.(\d{3}) · image (\d+) \(affich[^)]*\), (\d+) \(déc[^)]*\) · marge (\S+) ms/.exec(text);
  if (m === null) return null;
  const [h = 0, min = 0, s = 0, ms = 0, pres = 0, decode = 0] = m.slice(1, 7).map(Number);
  return { ms: ((h * 60 + min) * 60 + s) * 1000 + ms, pres, decode, margin: m[7] ?? "" };
}

/** Attend les valeurs exactes de l'image `pres`, ou d'une autre image que `not`. */
async function readAt(want: { pres: number } | { not: number }): Promise<Readout> {
  let seen: Readout | null = null;
  await until(`valeurs de l'image ${JSON.stringify(want)}`, async () => {
    seen = await readout();
    return seen !== null && ("pres" in want ? seen.pres === want.pres : seen.pres !== want.not);
  });
  if (seen === null) throw new Error("inaccessible");
  return seen;
}

/**
 * Abscisse du curseur dessiné sur le graphe de dérive, et largeur de la zone tracée (px) : colonne du
 * canvas la plus proche de la couleur d'accent sur toute sa hauteur ; `null` si aucune ne l'est.
 */
function drawnCursor(): Promise<{ x: number | null; width: number }> {
  return browser.execute((plot: string) => {
    const canvas = document.querySelector<HTMLCanvasElement>(`${plot} canvas`);
    const over = document.querySelector(`${plot} .u-over`)?.getBoundingClientRect();
    const ctx = canvas?.getContext("2d");
    if (canvas == null || ctx == null || over === undefined) throw new Error("graphe absent");
    const accent = /^#(..)(..)(..)$/.exec(getComputedStyle(document.documentElement).getPropertyValue("--accent").trim());
    if (accent === null) throw new Error("couleur d'accent illisible");
    const rgb = accent.slice(1).map((v) => parseInt(v, 16));
    const box = canvas.getBoundingClientRect();
    const scale = canvas.width / box.width;
    const [left, top] = [Math.round((over.left - box.left) * scale), Math.round((over.top - box.top) * scale)];
    const [w, h] = [Math.round(over.width * scale), Math.round(over.height * scale)];
    const { data } = ctx.getImageData(left, top, w, h);
    let best = { x: -1, off: Infinity };
    for (let x = 0; x < w; x++) {
      let off = 0;
      for (let y = 0; y < h; y++) for (let c = 0; c < 3; c++) off += Math.abs((data[(y * w + x) * 4 + c] ?? 0) - (rgb[c] ?? 0));
      off /= h * 3;
      if (off < best.off) best = { x, off };
    }
    return { x: best.off < 40 ? best.x / scale : null, width: over.width };
  }, PLOT);
}

/** Curseur dessiné à la part `at` (0 à 1) de la largeur du graphe, à 2 px près. */
async function cursorDrawnAt(at: number): Promise<void> {
  let seen: { x: number | null; width: number } = { x: null, width: 0 };
  try {
    await browser.waitUntil(
      async () => {
        seen = await drawnCursor();
        return seen.x !== null && Math.abs(seen.x - at * seen.width) <= 2;
      },
      { timeout: 10_000, interval: 50 },
    );
  } catch {
    throw new Error(`curseur attendu à ${at} de la largeur, vu : ${JSON.stringify(seen)}`);
  }
}

describe("timing", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("timing.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await browser.setWindowSize(WIDTH, HEIGHT);
    await until(`fenêtre de ${WIDTH} px`, async () => (await browser.execute(() => window.innerWidth)) === WIDTH);
    await waitFrame(0);
  });

  it("the buffer pass waits for the timing tab then runs once to its result", async () => {
    covers("BUF.PASS.01");
    // Tout ce qui part seul est fini, l'analyse de timing comprise : la passe aurait eu sa place.
    await until(
      "indexation et analyse de timing finies, plus aucune tâche",
      () => {
        const all = jobs();
        const done = (kind: string): boolean => all.some((j) => j.kind === kind && j.state === "done");
        return Promise.resolve(done("index") && done("timing") && all.every((j) => j.state !== "pending" && j.state !== "running"));
      },
      ANALYSIS_TIMEOUT_MS,
    );
    expect(jobs().filter((j) => j.kind === "buffers")).toEqual([]);
    expect(await passes()).toEqual([]);

    await openTab("timing");
    await buffersShown();
    const [job, ...others] = await passes();
    if (job === undefined) throw new Error("aucune passe des buffers après l'ouverture de l'onglet");
    expect(others).toEqual([]);
    await until("passe finie au journal", () => Promise.resolve(jobs().some((j) => j.job === job && j.kind === "buffers" && j.state === "done")));
    // Un flux de transport : ses trois buffers, chacun tracé.
    await $('[data-testid="timing-model"]').selectByAttribute("value", "tstd");
    await until("trois bandes tracées", async () => (await drawnBands()) === 3);
    await until("étendue du remplissage de EB", async () => /^EB .*\d.* à .*\d/.test(await textOf('[data-testid="timing-fill"]')));

    // Rouvrir l'onglet montre le même résultat, sans autre passe.
    await openTab("video");
    await waitFrame(0);
    await openTab("timing");
    await buffersShown();
    expect(await passes()).toEqual([job]);
    expect(jobs().filter((j) => j.kind === "buffers").map((j) => j.job)).toEqual([job]);
  });

  it("the cursor is the current picture and a click or an arrow leads to a picture", async () => {
    covers("UI.TIMING.02");
    const { frames } = manifestFile("ts_cbr25");
    await openTab("timing");
    await until("courbes lues", async () => (await textOf('[data-testid="timing-stats"]')).includes("pente"), ANALYSIS_TIMEOUT_MS);
    const first = await readAt({ pres: 0 });

    // Clic au milieu du graphe : l'image de cet instant, et le curseur dessiné sous le clic.
    const over = $(`${PLOT} .u-over`);
    await browser.action("pointer").move({ origin: over }).down().up().perform();
    const clicked = await readAt({ not: 0 });
    expect(Math.abs(clicked.decode - frames / 2)).toBeLessThanOrEqual(frames / 50);
    expect(clicked.ms - first.ms).toBe((clicked.decode - first.decode) * PERIOD_MS);
    await cursorDrawnAt(clicked.ms / (frames * PERIOD_MS));

    // Une flèche : l'image d'après, son instant et ses valeurs, celles du panneau Données.
    await browser.keys("ArrowRight");
    const next = await readAt({ pres: clicked.pres + 1 });
    expect(next.ms - clicked.ms).toBe((next.decode - clicked.decode) * PERIOD_MS);
    await $("#data-tab-ts").click();
    await until("marge du panneau Données égale à celle de l'onglet", async () => (await textOf('[data-testid="data-group-timing"] [data-key="data-timing-margin"] [data-testid="kv-text"]')) === `${next.margin} ms`);

    // Image changée ailleurs (vignettes, puis « Aller à ») : le curseur y va.
    const thumb = clicked.pres + 3;
    await $(`[data-testid="thumb"][data-pres="${thumb}"]`).click();
    await readAt({ pres: thumb });
    const far = Math.floor(frames / 5);
    await $('[data-testid="goto-input"]').click();
    await browser.keys(["Control", "a"]);
    for (const key of [...String(far), "Enter"]) await browser.keys(key);
    const moved = await readAt({ pres: far });
    expect(moved.ms - first.ms).toBe((moved.decode - first.decode) * PERIOD_MS);
    await cursorDrawnAt(moved.ms / (frames * PERIOD_MS));

    // L'image du clic est bien celle que la vue Vidéo dessine.
    await browser.action("pointer").move({ origin: over }).down().up().perform();
    await readAt({ pres: clicked.pres });
    await openTab("video");
    await waitFrame(clicked.pres);
  });
});
