// Vue Vidéo dans la fenêtre, comme au spike : l'image affichée est l'image demandée, vérifiée sur
// les pixels du canvas WebGL2 (numéro incrusté de `ts_cbr25`, H.264, 250 images) après un saut par
// « Aller à », 20 pas avant, 5 sauts répartis dans le fichier et 20 pas arrière. Même parcours en
// HEVC : `video-hevc.e2e.ts`.
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { type Call, pageCalls, pageInstrument } from "./calls";
import { goTo, guardConsole, session, shownCode, steps, until, waitFrame, waitOpened } from "./harness";

/** Image du saut : loin de l'image 0, 20 pas restent dans le fichier. */
const JUMP = 137;
/** Sauts répartis (début, fin, dernière image, retours en arrière) ; le dernier laisse 20 pas arrière. */
const JUMPS = [31, 212, 249, 4, 180];

/** Demandes d'image (`request_frame`) relevées depuis le dernier relevé. */
async function frameRequests(): Promise<Call[]> {
  return (await browser.execute(pageCalls)).filter((c) => c.m === "request_frame");
}

/** Bords (haut, bas) d'un élément, au dixième de pixel. */
async function edges(selector: string): Promise<[number, number]> {
  const [top, bottom] = await browser.execute((q: string): [number, number] => {
    const r = document.querySelector(q)?.getBoundingClientRect();
    if (r === undefined) throw new Error(`élément absent : ${q}`);
    return [Math.round(r.top * 10) / 10, Math.round(r.bottom * 10) / 10];
  }, selector);
  return [top, bottom];
}

describe("video", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("video.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await waitFrame(0);
  });

  it("goto shows the requested frame on the canvas", async () => {
    covers("NAV.GOTO.01", "NAV.ORACLE.01");
    await goTo(JUMP);
  });

  it("twenty steps forward show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    await steps("ArrowRight", JUMP, 20);
  });

  it("five jumps across the file show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    for (const to of JUMPS) await goTo(to);
  });

  it("twenty steps backward show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    await steps("ArrowLeft", JUMPS[JUMPS.length - 1] ?? 0, 20);
  });

  it("twenty steps send twenty frame requests", async () => {
    await goTo(40);
    expect(await browser.execute(pageInstrument)).toBe(true);
    await browser.execute(pageCalls);
    await steps("ArrowRight", 40, 20);
    const asked = (await frameRequests()).map((c) => (c.request as { request: { pres_idx: number } }).request.pres_idx);
    expect(asked).toEqual(Array.from({ length: 20 }, (_, i) => 41 + i));
  });

  it("the data panel content never resizes the video", async () => {
    // Fenêtre où l'onglet « Séquence / Image » est plus haut que la rangée centrale, et « Transport »
    // plus court : WebKitGTK donnait à la rangée la hauteur du plus haut des deux.
    const { width, height } = await browser.getWindowSize();
    await browser.setWindowSize(1920, 1080);
    try {
      await until("panneau Données affiché", () => $("#data-tab-seq").isDisplayed());
      await browser.execute(pageInstrument);
      const seen: { stage: [number, number]; panel: [number, number] }[] = [];
      for (const tab of ["seq", "ts", "seq"]) {
        await $(`#data-tab-${tab}`).click();
        await until(`onglet ${tab} choisi`, async () => (await $(`#data-tab-${tab}`).getAttribute("aria-selected")) === "true");
        // Une image peinte, puis les observateurs de taille : une demande due au changement est partie.
        await browser.execute(() => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));
        if (seen.length === 0) await browser.execute(pageCalls);
        seen.push({ stage: await edges('[data-testid="video-stage"]'), panel: await edges('[data-testid="data-panel"]') });
      }
      const [thumbsTop] = await edges("[data-testid=\"thumbbar\"]");
      for (const s of seen) {
        expect(s).toEqual(seen[0]);
        // Rien sous la barre des vignettes.
        expect(s.panel[1]).toBeLessThanOrEqual(thumbsTop);
        expect(s.stage[1]).toBeLessThanOrEqual(thumbsTop);
      }
      expect(await frameRequests()).toEqual([]);
    } finally {
      await browser.setWindowSize(width, height);
    }
  });

  it("a cleared canvas is not read as a frame", async () => {
    // Garde de l'oracle : un canvas noir lirait le code 0 (celui de l'image 0) sans ce refus.
    const cleared = await browser.execute(() => {
      const c = document.querySelector('[data-testid="video-canvas"]');
      const gl = c instanceof HTMLCanvasElement ? c.getContext("webgl2") : null;
      if (gl === null) return false;
      gl.clearColor(0, 0, 0, 1);
      gl.clear(gl.COLOR_BUFFER_BIT);
      return true;
    });
    expect(cleared).toBe(true);
    expect(await shownCode()).toBeNull();
  });
});
