// Vue Vidéo dans la fenêtre, comme au spike : l'image affichée est l'image demandée, vérifiée sur
// les pixels du canvas WebGL2 (numéro incrusté de `ts_cbr25`, H.264, 250 images) après un saut par
// « Aller à », 20 pas avant, 5 sauts répartis dans le fichier et 20 pas arrière. Même parcours en
// HEVC : `video-hevc.e2e.ts`.
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { type Call, pageCalls, pageInFlight, pageInstrument } from "./calls";
import { VIDEO_CANVAS } from "../bridge/views";
import { clearedCode, goTo, guardConsole, session, shownPres, steps, until, waitFrame, waitOpened } from "./harness";

/** Image du saut : loin de l'image 0, 20 pas restent dans le fichier. */
const JUMP = 137;
/** Sauts répartis (début, fin, dernière image, retours en arrière) ; le dernier laisse 20 pas arrière. */
const JUMPS = [31, 212, 249, 4, 180];

/**
 * Demandes d'image (`request_frame`) envoyées depuis le dernier relevé : une demande due au dernier
 * rendu part avant la 2e image peinte ; puis plus aucune requête en vol (10 s au plus), car un appel
 * n'est relevé qu'à sa réponse.
 */
async function frameRequests(): Promise<Call[]> {
  await browser.execute(() => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));
  await until("requêtes de la page toutes répondues", async () => (await browser.execute(pageInFlight)) === 0, 10_000);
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

  it("goto refuses out of range and non numeric input and keeps the frame", async () => {
    covers("NAV.GOTO.01");
    // Saisie touche par touche (voir `goTo`), sans attendre d'image : l'image affichée ne doit pas bouger.
    for (const [text, message] of [
      ["abc", "n’est pas un index d’image"],
      ["9999", "est au-delà de la dernière image du fichier"],
    ] as const) {
      await $('[data-testid="goto-input"]').click();
      await browser.keys(["Control", "a"]);
      for (const key of [...text, "Enter"]) await browser.keys(key);
      const notice = $('[data-testid="nav-notice"]');
      await until(`message de refus de « ${text} »`, () => notice.isDisplayed());
      expect(await notice.getProperty("textContent")).toContain(message);
      expect(await shownPres()).toBe(JUMP);
      await waitFrame(JUMP);
    }
    // Un saut valide efface le message et rend le focus à la vue (les pas suivants en dépendent).
    await goTo(JUMP);
    expect(await $('[data-testid="nav-notice"]').isExisting()).toBe(false);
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

  // WebKitGTK donnait à la rangée des panneaux la hauteur du contenu du panneau Données quand il la
  // dépasse un peu : onglet « Séquence / Image » dans la grande fenêtre, « Transport » dans la petite
  // avec le rapport. Rapport masqué : garde (le défaut n'y a pas été vu). Dans les petites fenêtres,
  // les panneaux masqués d'office sont rouverts par leur rail (un choix gardé d'un cas au suivant).
  for (const [name, w, h, shownByRail] of [
    ["with every panel", 1920, 1080, []],
    ["in a small window without the report", 1366, 700, ["data"]],
    ["in a small window with the report", 1280, 640, ["report"]],
  ] as const) {
    it(`the data panel content never resizes the video ${name}`, async () => {
      const { width, height } = await browser.getWindowSize();
      await browser.setWindowSize(w, h);
      try {
        await until(`largeur de ${w}`, async () => (await browser.execute(() => window.innerWidth)) === w);
        for (const id of shownByRail) {
          const rail = $(`[data-testid="rail-${id}"] button`);
          await until(`rail ${id}`, () => rail.isDisplayed());
          await rail.click();
        }
        await until("panneau Données affiché", () => $("#data-tab-seq").isDisplayed());
        await browser.execute(pageInstrument);
        const seen: { stage: [number, number]; panel: [number, number] }[] = [];
        for (const tab of ["seq", "ts", "seq"]) {
          await $(`#data-tab-${tab}`).click();
          await until(`onglet ${tab} choisi`, async () => (await $(`#data-tab-${tab}`).getAttribute("aria-selected")) === "true");
          const asked = await frameRequests();
          // Le premier relevé comprend les demandes dues à la taille de la fenêtre.
          if (seen.length > 0) expect(asked).toEqual([]);
          seen.push({ stage: await edges('[data-testid="video-stage"]'), panel: await edges('[data-testid="data-panel"]') });
        }
        const content = await browser.execute(() => document.querySelector(".dp-body")?.scrollHeight ?? 0);
        const [first] = seen;
        if (first === undefined) throw new Error("aucun relevé");
        // Condition du défaut : un contenu plus haut que sa place.
        expect(content).toBeGreaterThan(first.panel[1] - first.panel[0] - 62);
        const [thumbsTop] = await edges('[data-testid="thumbbar"]');
        for (const s of seen) {
          expect(s).toEqual(first);
          // Rien sous la barre des vignettes.
          expect(s.panel[1]).toBeLessThanOrEqual(thumbsTop);
          expect(s.stage[1]).toBeLessThanOrEqual(thumbsTop);
        }
      } finally {
        await browser.setWindowSize(width, height);
      }
    });
  }

  it("a cleared canvas is not read as a frame", async () => {
    // Garde de l'oracle : un canvas noir lirait le code 0 (celui de l'image 0) sans ce refus.
    // Effacé et lu dans le même script (Tâche 17c) : effacé par un premier script, le canvas était
    // redessiné avant la lecture par le second (fenêtre remise à sa taille par le test d'avant,
    // redessin en retard sous charge : 60 lu au lieu de null).
    // Canvas WebGL2 présent : sinon `frameCode` rendrait `null` sans rien prouver.
    const webgl = await browser.execute((sel: string) => {
      const c = document.querySelector(sel);
      return c instanceof HTMLCanvasElement && c.getContext("webgl2") !== null;
    }, VIDEO_CANVAS);
    expect(webgl).toBe(true);
    expect(await clearedCode()).toBeNull();
  });
});
