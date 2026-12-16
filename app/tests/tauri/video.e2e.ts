// Vue Vidéo dans la fenêtre, comme au spike : l'image affichée est l'image demandée, vérifiée sur
// les pixels du canvas WebGL2 (numéro incrusté de `ts_cbr25`, H.264, 250 images) après un saut par
// « Aller à », 20 pas avant, 5 sauts répartis dans le fichier et 20 pas arrière. Même parcours en
// HEVC : `video-hevc.e2e.ts`.
import { browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { goTo, guardConsole, session, shownCode, steps, waitFrame, waitOpened } from "./harness";

/** Image du saut : loin de l'image 0, 20 pas restent dans le fichier. */
const JUMP = 137;
/** Sauts répartis (début, fin, dernière image, retours en arrière) ; le dernier laisse 20 pas arrière. */
const JUMPS = [31, 212, 249, 4, 180];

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
