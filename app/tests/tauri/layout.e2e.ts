// Écran principal dans la fenêtre sur `ts_ref` (fichier passé à la commande, `wdio.conf.ts`) :
// première vidéo choisie à l'ouverture et son image 0 dessinée (numéro incrusté lu sur les
// pixels) ; les huit zones de la disposition visibles, à leur place et sans recouvrement en
// 1920 × 1080 ; langue de l'interface tirée de `LANG` (application relancée par `relaunch`),
// textes attendus lus dans les catalogues (`locales/<langue>/ui.ftl`).
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { catalogue, guardConsole, langEnv, relaunch, session, until, waitFrame, waitOpened } from "./harness";

/** PID de la première vidéo de `ts_ref`, choisie à l'ouverture (critère de STRUCT.TREE.06). */
const FIRST_VIDEO_PID = 0x0100;

/** Fenêtre de la disposition de référence (UI.LAYOUT.01). */
const WIDTH = 1920;
const HEIGHT = 1080;

/** Les huit zones de la disposition (UI.LAYOUT.01), dans l'ordre de lecture. */
const ZONES = {
  "menu-bar": ".titlebar-top",
  toolbar: '.titlebar [role="toolbar"]',
  structure: '[data-testid="panel-structure"]',
  view: '[data-testid="view"]',
  data: '[data-testid="panel-data"]',
  thumbnails: '[data-testid="thumbnails"]',
  report: '[data-testid="panel-report"]',
  "status-bar": '[data-testid="statusbar"]',
} as const;

type Zone = keyof typeof ZONES;

interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
  /** Visible (`checkVisibility`) et de surface non nulle. */
  shown: boolean;
}

/** Rectangles des zones et taille de la fenêtre, relevés d'un coup. */
function layout(): Promise<{ zones: Record<Zone, Rect | null>; width: number; height: number }> {
  return browser.execute((zones: Record<string, string>) => {
    const out: Record<string, Rect | null> = {};
    for (const [name, selector] of Object.entries(zones)) {
      const el = document.querySelector(selector);
      if (el === null) {
        out[name] = null;
        continue;
      }
      const r = el.getBoundingClientRect();
      out[name] = { left: r.left, top: r.top, right: r.right, bottom: r.bottom, shown: el.checkVisibility() && r.width > 0 && r.height > 0 };
    }
    return { zones: out, width: window.innerWidth, height: window.innerHeight };
  }, ZONES);
}

/** Langue du document et noms accessibles des boutons de la barre d'outils. */
function shownLanguage(): Promise<{ lang: string; labels: string[] }> {
  return browser.execute(() => ({
    lang: document.documentElement.lang,
    labels: [...document.querySelectorAll('.titlebar [role="toolbar"] [aria-label]')].map((e) => e.getAttribute("aria-label") ?? ""),
  }));
}

describe("layout", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("layout.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
  });

  it("ts_ref opens on its first video with frame 0 shown", async () => {
    covers("STRUCT.TREE.06");
    // Flux 0x0100 sélectionné sans action de l'utilisateur, seul ; image 0 dessinée et vignette 0 choisie.
    await until("flux 0x0100 sélectionné", async () => (await $(`[data-testid="tree-row"][data-node="pid:${FIRST_VIDEO_PID}"]`).getAttribute("aria-selected")) === "true");
    expect(await $$('[data-testid="tree-row"][aria-selected="true"]').length).toBe(1);
    await waitFrame(0);
    expect(await $('[data-testid="thumb"][aria-selected="true"]').getAttribute("data-pres")).toBe("0");
  });

  it("main screen shows its eight zones in place without overlap at 1920 by 1080", async () => {
    covers("UI.LAYOUT.01");
    await browser.setWindowSize(WIDTH, HEIGHT);
    // Sous Xvfb (1920 × 1200, sans gestionnaire de fenêtres) : taille extérieure = intérieure.
    await until(`fenêtre de ${WIDTH} × ${HEIGHT}`, async () => {
      const { width, height } = await layout();
      return width === WIDTH && height === HEIGHT;
    });
    await waitFrame(0);
    const { zones } = await layout();
    const rects = Object.entries(zones) as [Zone, Rect | null][];
    // Chaque zone présente, visible et dans la fenêtre.
    for (const [name, r] of rects) {
      expect({ name, shown: r?.shown ?? false }).toEqual({ name, shown: true });
      if (r === null) continue;
      expect({ name, inside: r.left >= 0 && r.top >= 0 && r.right <= WIDTH && r.bottom <= HEIGHT }).toEqual({ name, inside: true });
    }
    const z = (name: Zone): Rect => {
      const r = zones[name];
      if (r === null) throw new Error(`zone ${name} absente`);
      return r;
    };
    // Barre de menus puis barre d'outils en haut, sur toute la largeur.
    expect(z("menu-bar").top).toBe(0);
    expect(z("toolbar").top).toBeGreaterThanOrEqual(z("menu-bar").bottom);
    // Structure à gauche, vue au centre, données à droite, sur la même bande, sous la barre d'outils.
    for (const name of ["structure", "view", "data"] as const) expect(z(name).top).toBeGreaterThanOrEqual(z("toolbar").bottom);
    expect(z("structure").left).toBe(0);
    expect(z("view").left).toBeGreaterThanOrEqual(z("structure").right);
    expect(z("data").left).toBeGreaterThanOrEqual(z("view").right);
    expect(z("data").right).toBe(WIDTH);
    // Vignettes sous les trois panneaux, puis rapport, puis barre d'état en bas.
    const band = Math.max(z("structure").bottom, z("view").bottom, z("data").bottom);
    expect(z("thumbnails").top).toBeGreaterThanOrEqual(band);
    expect(z("report").top).toBeGreaterThanOrEqual(z("thumbnails").bottom);
    expect(z("status-bar").top).toBeGreaterThanOrEqual(z("report").bottom);
    expect(z("status-bar").bottom).toBe(HEIGHT);
    // Aucun recouvrement entre deux zones.
    const overlaps: string[] = [];
    for (const [i, [a, ra]] of rects.entries()) {
      for (const [b, rb] of rects.slice(i + 1)) {
        if (ra === null || rb === null) continue;
        const w = Math.min(ra.right, rb.right) - Math.max(ra.left, rb.left);
        const h = Math.min(ra.bottom, rb.bottom) - Math.max(ra.top, rb.top);
        if (w > 0 && h > 0) overlaps.push(`${a} × ${b} : ${w} × ${h}`);
      }
    }
    expect(overlaps).toEqual([]);
  });

  /** Relance l'application avec `env` et rend la langue affichée (document et barre d'outils). */
  async function startedIn(env: Record<string, string>, lang: "fr" | "en"): Promise<void> {
    await relaunch(env);
    await waitOpened(session().file ?? "");
    const shown = await shownLanguage();
    expect({ env, lang: shown.lang }).toEqual({ env, lang });
    expect(shown.labels).toContain(catalogue(lang, "tb-next-error"));
  }

  it("system language en_US starts the interface in english", async () => {
    covers("I18N.LANG.01");
    await startedIn(langEnv("en_US.UTF-8"), "en");
  });

  it("system language de_DE starts the interface in french even without its locale installed", async () => {
    covers("I18N.LANG.01");
    // Aucune locale compilée : sur cette machine, de_DE peut manquer (WebKitGTK annoncerait alors en-US).
    await startedIn(langEnv("de_DE.UTF-8"), "fr");
  });

  it("c and empty system languages start the interface in french", async () => {
    covers("I18N.LANG.01");
    await startedIn(langEnv("C"), "fr");
    await startedIn(langEnv("POSIX"), "fr");
    await startedIn(langEnv(""), "fr");
  });

  it("messages language decides over the character type language", async () => {
    covers("I18N.LANG.01");
    // LC_MESSAGES anglais, LANG français : WebKitGTK (LC_CTYPE) dirait français ; la langue des
    // messages du système, lue par l'application, est l'anglais.
    await startedIn(langEnv("fr_FR.UTF-8", { LC_MESSAGES: "en_US.UTF-8" }), "en");
    await startedIn(langEnv("en_US.UTF-8", { LC_ALL: "fr_FR.UTF-8" }), "fr");
  });
});
