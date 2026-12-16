// Vue Vidéo dans la fenêtre, comme au spike : l'image affichée est l'image demandée, vérifiée sur
// les pixels du canvas WebGL2 (numéro incrusté de `ts_cbr25`, 250 images) après un saut par
// « Aller à » puis 20 pas avec la flèche droite.
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, session, shownCode, waitFrame, waitOpened } from "./harness";

/** Image du saut : loin de l'image 0, 20 pas restent dans le fichier. */
const JUMP = 137;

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
    await $('[data-testid="goto-input"]').setValue(String(JUMP));
    await browser.keys("Enter");
    await waitFrame(JUMP);
  });

  it("twenty steps forward show each frame on the canvas", async () => {
    covers("NAV.ORACLE.01");
    // Raccourcis de l'écran principal : le focus quitte le champ « Aller à ».
    await browser.execute(() => {
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    });
    for (let pres = JUMP + 1; pres <= JUMP + 20; pres++) {
      await browser.keys("ArrowRight");
      await waitFrame(pres);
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
