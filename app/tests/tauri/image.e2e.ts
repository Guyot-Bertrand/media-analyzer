// Image dans la fenêtre, sur la mire de barres du corpus (`bars_8bit` passé à la commande, puis
// `bars_10bit` déposé : même mire en 10 bits, HEVC sans perte, BT.709 en plage limitée déclarée).
// Valeurs attendues lues au manifeste (`[[file.zone]]`, valeurs exactes de l'image 0), couleurs
// attendues calculées par `rgbOfYuv` (référence processeur du rendu) et comparées aussi à la couleur
// nominale de chaque barre. Pixels lus dans le tampon du canvas WebGL2 de la vue Vidéo.
import { join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import type { ChainablePromiseElement } from "webdriverio";
import { covers } from "../../src/test/covers";
import { rgbOfYuv } from "../../src/video/pixels";
import { VIDEO_CANVAS } from "../bridge/views";
import { manifest } from "../bridge/manifest";
import { guardConsole, invoke, session, until, waitFrame, waitOpened } from "./harness";

const WIDTH = 1920;
const HEIGHT = 1080;
/** Écart admis par canal (IMG.VIEW.01) : 2 % de 255. */
const TOLERANCE = 0.02 * 255;

/** Zone de référence du manifeste. */
interface Zone {
  name: string;
  rect: [number, number, number, number];
  yuv: [number, number, number];
  yuvOdd: [number, number, number] | null;
  rgb: [number, number, number] | null;
}

/** Mire `name` du manifeste : taille et zones. */
function bars(name: string): { width: number; height: number; zones: Zone[] } {
  const f = manifest().get(name);
  if (f === undefined) throw new Error(`${name} absent du manifeste`);
  const [width, height] = String(f.keys["size"]).split("x").map(Number);
  if (width === undefined || height === undefined) throw new Error(`${name} : taille illisible`);
  const triple = (v: unknown): [number, number, number] => {
    if (!Array.isArray(v) || v.length !== 3) throw new Error(`${name} : triplet attendu, lu ${JSON.stringify(v)}`);
    return v as [number, number, number];
  };
  const zones = (f.lists["zone"] ?? []).map((z) => ({
    name: String(z["name"]),
    rect: z["rect"] as [number, number, number, number],
    yuv: triple(z["yuv"]),
    yuvOdd: z["yuv_odd"] === undefined ? null : triple(z["yuv_odd"]),
    rgb: z["rgb"] === undefined ? null : triple(z["rgb"]),
  }));
  if (zones.length === 0) throw new Error(`${name} : aucune zone au manifeste`);
  return { width, height, zones };
}

function zone(name: string, zoneName: string): Zone {
  const z = bars(name).zones.find((x) => x.name === zoneName);
  if (z === undefined) throw new Error(`${name} : zone ${zoneName} absente du manifeste`);
  return z;
}

/** Tampon du canvas et ses bords dans la page (CSS), scène de la vue Vidéo. */
interface Box {
  bufW: number;
  bufH: number;
  left: number;
  top: number;
  width: number;
  height: number;
  stageCx: number;
  stageCy: number;
}

/** Page : taille du tampon du canvas `sel`, son rectangle et le centre de la scène. */
function canvasBox(sel: string): Box | null {
  const c = document.querySelector(sel);
  const stage = document.querySelector('[data-testid="video-stage"]');
  if (!(c instanceof HTMLCanvasElement) || stage === null) return null;
  const r = c.getBoundingClientRect();
  const s = stage.getBoundingClientRect();
  return {
    bufW: c.width,
    bufH: c.height,
    left: r.left,
    top: r.top,
    width: r.width,
    height: r.height,
    stageCx: s.left + s.width / 2,
    stageCy: s.top + s.height / 2,
  };
}

/**
 * Page : pixels RVB du tampon du canvas, rectangle (`x`, `y`, `w`, `h`) compté depuis le haut ;
 * rendus ligne par ligne depuis le haut, 3 valeurs par pixel. Chaîne JSON en argument (une seule
 * chaîne, comme les sondes du pont).
 */
function canvasPixels(arg: string): number[] | null {
  const { sel, x, y, w, h } = JSON.parse(arg) as { sel: string; x: number; y: number; w: number; h: number };
  const c = document.querySelector(sel);
  const gl = c instanceof HTMLCanvasElement ? c.getContext("webgl2") : null;
  if (gl === null) return null;
  const buf = new Uint8Array(w * h * 4);
  gl.readPixels(x, gl.drawingBufferHeight - y - h, w, h, gl.RGBA, gl.UNSIGNED_BYTE, buf);
  const out: number[] = [];
  for (let row = h - 1; row >= 0; row--) {
    for (let col = 0; col < w; col++) {
      const i = (row * w + col) * 4;
      out.push(buf[i] ?? 0, buf[i + 1] ?? 0, buf[i + 2] ?? 0);
    }
  }
  return out;
}

/** Page : pixels RVB du tampon du canvas aux points `pts` (`[x, y]` comptés depuis le haut). */
function canvasPoints(arg: string): number[][] | null {
  const { sel, pts } = JSON.parse(arg) as { sel: string; pts: [number, number][] };
  const c = document.querySelector(sel);
  const gl = c instanceof HTMLCanvasElement ? c.getContext("webgl2") : null;
  if (gl === null) return null;
  const buf = new Uint8Array(4);
  return pts.map(([x, y]) => {
    gl.readPixels(x, gl.drawingBufferHeight - 1 - y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, buf);
    return [buf[0] ?? -1, buf[1] ?? -1, buf[2] ?? -1];
  });
}

async function box(): Promise<Box> {
  const b = await browser.execute(canvasBox, VIDEO_CANVAS);
  if (b === null) throw new Error("canvas de la vue Vidéo absent");
  return b;
}

async function pixels(x: number, y: number, w: number, h: number): Promise<number[]> {
  const p = await browser.execute(canvasPixels, JSON.stringify({ sel: VIDEO_CANVAS, x, y, w, h }));
  if (p === null) throw new Error("canvas WebGL2 illisible");
  return p;
}

/** Texte d'un élément, sans isolants bidi de Fluent, espaces insécables ramenées à l'espace. */
async function text(selector: string): Promise<string> {
  const t = await $(selector).getText();
  return t.replace(/[\u2068\u2069]/g, "").replace(/[\s\u00a0\u202f]+/g, " ").trim();
}

/** Textes des éléments `sel`, sans isolants bidi de Fluent, espaces ramenées à l'espace simple. */
async function labels(sel: string): Promise<string[]> {
  const raw = await browser.execute((q: string) => [...document.querySelectorAll(q)].map((e) => e.textContent ?? ""), sel);
  return raw.map((t) => t.replace(/[\u2068\u2069]/g, "").replace(/[\s\u00a0\u202f]+/g, " ").trim());
}

/** Élément des éléments `sel` dont le texte est `label` (voir `labels`). */
async function byLabel(sel: string, label: string): Promise<ChainablePromiseElement> {
  const i = (await labels(sel)).indexOf(label);
  if (i < 0) throw new Error(`${sel} « ${label} » absent`);
  return $$(sel)[i] as ChainablePromiseElement;
}

/** Choisit le palier de zoom `label` (bouton de la barre d'outils). */
async function zoomTo(label: string): Promise<void> {
  const b = await byLabel('[data-testid="video-zoom-presets"] button', label);
  await b.click();
  await until(`palier ${label} choisi`, async () => (await b.getAttribute("aria-pressed")) === "true");
}

/** Bouton de la composante `k` (Y, U ou V). */
function compButton(k: "Y" | "U" | "V"): Promise<ChainablePromiseElement> {
  return byLabel(".video-comp", k);
}

/** Affiche (`on`) ou masque la composante `k`. */
async function showComp(k: "Y" | "U" | "V", on: boolean): Promise<void> {
  const b = await compButton(k);
  if (((await b.getAttribute("aria-pressed")) === "true") !== on) await b.click();
  await until(`composante ${k} ${on ? "affichée" : "masquée"}`, async () => ((await b.getAttribute("aria-pressed")) === "true") === on);
}

/**
 * Couleurs affichées au zoom Ajusté (le canvas couvre l'image entière) : 5 × 5 points répartis dans
 * la moitié centrale de chaque zone plate (damier exclu), mêmes pixels source que le nuanceur
 * (`p = c × taille / tampon`). Rend, par zone, la liste des RVB lus.
 */
async function zoneColors(name: string): Promise<Map<string, [number, number, number][]>> {
  const { width, height, zones } = bars(name);
  const b = await box();
  expect([b.bufW, b.bufH]).toEqual([Math.round(b.width), Math.round(b.height)]);
  const flat = zones.filter((x) => x.yuvOdd === null);
  const pts: [number, number][] = [];
  for (const z of flat) {
    const [zx, zy, zw, zh] = z.rect;
    for (let i = 0; i < 5; i++) {
      for (let j = 0; j < 5; j++) {
        const sx = zx + zw / 4 + ((i + 0.5) * zw) / 10;
        const sy = zy + zh / 4 + ((j + 0.5) * zh) / 10;
        pts.push([Math.floor((sx * b.bufW) / width), Math.floor((sy * b.bufH) / height)]);
      }
    }
  }
  const got = await browser.execute(canvasPoints, JSON.stringify({ sel: VIDEO_CANVAS, pts }));
  if (got === null) throw new Error("canvas WebGL2 illisible");
  const out = new Map<string, [number, number, number][]>();
  flat.forEach((z, k) => out.set(z.name, got.slice(25 * k, 25 * (k + 1)) as [number, number, number][]));
  return out;
}

/** Échoue si un canal de `got` s'écarte de `want` de plus de 2 %. */
function near(got: [number, number, number], want: [number, number, number], what: string): void {
  const off = got.map((v, i) => Math.abs(v - (want[i] ?? 0)));
  if (off.some((d) => d > TOLERANCE)) throw new Error(`${what} : affiché ${JSON.stringify(got)}, attendu ${JSON.stringify(want)} (écart > 2 %)`);
}

/** Vérifie les couleurs affichées des zones de `name` ; rend les couleurs lues. */
async function checkColors(name: string, depth: 8 | 10): Promise<Map<string, [number, number, number][]>> {
  const seen = await zoneColors(name);
  for (const z of bars(name).zones.filter((x) => x.yuvOdd === null)) {
    const want = rgbOfYuv(z.yuv[0], z.yuv[1], z.yuv[2], depth, "bt709", false);
    for (const got of seen.get(z.name) ?? []) {
      near(got, want, `${name}, zone ${z.name} (rgbOfYuv)`);
      if (z.rgb !== null) near(got, z.rgb, `${name}, barre ${z.name} (couleur nominale)`);
    }
  }
  return seen;
}

/** Masques de composantes : U et V masqués ⇒ gris égal à la luma ; Y masqué ⇒ luma médiane. */
async function checkMasks(name: string, depth: 8 | 10): Promise<void> {
  const k = depth === 10 ? 4 : 1;
  const mid = 128 * k;
  const flat = bars(name).zones.filter((x) => x.yuvOdd === null);
  try {
    await showComp("U", false);
    await showComp("V", false);
    await until("image redessinée en niveaux de gris", async () => {
      const s = await zoneColors(name);
      return [...s.values()].flat().every(([r, g, b]) => r === g && g === b);
    });
    for (const [zname, list] of await zoneColors(name)) {
      const z = flat.find((x) => x.name === zname);
      if (z === undefined) throw new Error(`zone ${zname}`);
      const want = rgbOfYuv(z.yuv[0], mid, mid, depth, "bt709", false);
      for (const got of list) {
        expect(got[0]).toBe(got[1]);
        expect(got[1]).toBe(got[2]);
        near(got, want, `${name}, zone ${zname}, U et V masqués`);
      }
    }
    await showComp("U", true);
    await showComp("V", true);
    await showComp("Y", false);
    // Y masqué : la luma de chaque zone est remplacée par la médiane (128 à l'échelle 8 bits).
    const want = (z: Zone): [number, number, number] => rgbOfYuv(mid, z.yuv[1], z.yuv[2], depth, "bt709", false);
    let last: Map<string, [number, number, number][]> = new Map();
    await until("image redessinée avec la luma médiane", async () => {
      last = await zoneColors(name);
      return flat.every((z) => (last.get(z.name) ?? []).every((got) => got.every((v, i) => Math.abs(v - (want(z)[i] ?? 0)) <= TOLERANCE)));
    }).catch((e: unknown) => {
      throw new Error(`${String(e)} ; lu : ${JSON.stringify([...last])}`);
    });
    // Barre blanche et barre noire : même couleur affichée une fois la luma remplacée (chroma neutre).
    const white = last.get("blanc") ?? [];
    const black = last.get("noir") ?? [];
    expect(white.length).toBeGreaterThan(0);
    expect(black.length).toBeGreaterThan(0);
    for (const got of [...white, ...black]) expect(got).toEqual(white[0]);
  } finally {
    for (const c of ["Y", "U", "V"] as const) await showComp(c, true);
  }
}

/** Amène le pointeur sur le pixel source (`x`, `y`) au zoom Ajusté et rend la barre du curseur. */
async function hover(name: string, x: number, y: number): Promise<{ cursor: string; values: string }> {
  const { width } = bars(name);
  const b = await box();
  const scale = b.width / width;
  // Pixel source (x, y) : [left + x × échelle, left + (x + 1) × échelle) ; point entier de la page dedans.
  const px = Math.ceil(b.left + x * scale + 0.01);
  const py = Math.ceil(b.top + y * scale + 0.01);
  if (px >= b.left + (x + 1) * scale || py >= b.top + (y + 1) * scale) {
    throw new Error(`pixel (${x}, ${y}) plus petit qu'un pixel de la page (échelle ${scale})`);
  }
  await browser.action("pointer").move({ x: px, y: py, origin: "viewport" }).perform();
  const want = `x ${x} y ${y}`;
  await until(`curseur sur (${x}, ${y})`, async () => (await text('[data-testid="video-cursor"]')) === want);
  return { cursor: await text('[data-testid="video-cursor"]'), values: await text('[data-testid="video-values"]') };
}

/** Survol de (0, 0) et du centre de la barre jaune : position et valeurs du manifeste. */
async function checkHover(name: string): Promise<void> {
  const origin = zone(name, "code");
  const at0 = await hover(name, 0, 0);
  expect(at0).toEqual({ cursor: "x 0 y 0", values: `Y ${origin.yuv[0]} U ${origin.yuv[1]} V ${origin.yuv[2]}` });
  const yellow = zone(name, "jaune");
  const [zx, zy, zw, zh] = yellow.rect;
  const [cx, cy] = [zx + zw / 2, zy + zh / 2];
  const atYellow = await hover(name, cx, cy);
  expect(atYellow.values).toBe(`Y ${yellow.yuv[0]} U ${yellow.yuv[1]} V ${yellow.yuv[2]}`);
}

describe("image", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("image.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await browser.setWindowSize(WIDTH, HEIGHT);
    // Sous Xvfb (sans gestionnaire de fenêtres) : taille extérieure = intérieure.
    await until(`fenêtre de ${WIDTH} px`, async () => (await browser.execute(() => window.innerWidth)) === WIDTH);
    await waitFrame(0);
  });

  it("zoom offers fit 50 100 200 and 400 percent", async () => {
    covers("IMG.ZOOM.01");
    expect(await labels('[data-testid="video-zoom-presets"] button')).toEqual(["Ajusté", "50 %", "100 %", "200 %", "400 %"]);
    const options = await labels(".video-zoom-select option");
    expect(options.slice(1)).toEqual(["50 %", "100 %", "200 %", "400 %"]);
    // Option courante : « Ajusté · n % ».
    expect(options[0]).toMatch(/^Ajusté · \d+ %$/);
  });

  it("at 400 percent one source pixel covers exactly 4 by 4 screen pixels of one colour", async () => {
    covers("IMG.ZOOM.01");
    await zoomTo("400 %");
    try {
      const { width, height } = bars("bars_8bit");
      // Vue centrée sur le centre de l'image, dans le damier d'un pixel de côté (manifeste).
      const checker = zone("bars_8bit", "damier");
      const [zx, zy, zw, zh] = checker.rect;
      expect(zx <= width / 2 - 20 && zx + zw >= width / 2 + 20 && zy <= height / 2 - 20 && zy + zh >= height / 2 + 20).toBe(true);
      let b = await box();
      await until("image agrandie 4 fois", async () => {
        b = await box();
        return b.bufW > width && b.bufW % 4 === 0;
      });
      // 1 pixel du tampon = 1 pixel de la page.
      expect([b.bufW, b.bufH]).toEqual([Math.round(b.width), Math.round(b.height)]);
      const N = 160;
      const x0 = Math.round(b.stageCx - b.left) - N / 2;
      const y0 = Math.round(b.stageCy - b.top) - N / 2;
      const px = await pixels(x0, y0, N, N);
      const at = (i: number, j: number): string => px.slice((j * N + i) * 3, (j * N + i) * 3 + 3).join(",");
      const colours = new Set<string>();
      for (let j = 0; j < N; j++) for (let i = 0; i < N; i++) colours.add(at(i, j));
      expect(colours.size).toBe(2);
      // Phase des blocs : premier changement de couleur sur la 1re ligne et la 1re colonne.
      const first = (d: "x" | "y"): number => {
        for (let k = 1; k < N; k++) if ((d === "x" ? at(k, 0) : at(0, k)) !== at(0, 0)) return k % 4;
        throw new Error("aucun changement de couleur");
      };
      const [ox, oy] = [first("x"), first("y")];
      const anchor = at(ox, oy);
      const other = [...colours].find((c) => c !== anchor);
      for (let j = 0; j < N; j++) {
        for (let i = 0; i < N; i++) {
          const parity = (Math.floor((i - ox) / 4) + Math.floor((j - oy) / 4)) & 1;
          const want = parity === 0 ? anchor : other;
          if (at(i, j) !== want) throw new Error(`pixel (${i}, ${j}) du bloc lu : ${at(i, j)}, attendu ${want} (blocs de 4 × 4 depuis ${ox}, ${oy})`);
        }
      }
    } finally {
      await zoomTo("Ajusté");
    }
  });

  it("the 8 bit bars show the expected colours", async () => {
    covers("IMG.VIEW.01");
    await checkColors("bars_8bit", 8);
  });

  it("hiding U and V shows the luma in grey and hiding Y shows the median luma on 8 bits", async () => {
    covers("IMG.YUV.01");
    await checkMasks("bars_8bit", 8);
  });

  it("hovering pixel 0 0 shows x 0 y 0 and the manifest values on 8 bits", async () => {
    covers("IMG.PIX.01");
    await checkHover("bars_8bit");
  });

  describe("10 bits", () => {
    let colours8: Map<string, [number, number, number][]>;

    before(async () => {
      colours8 = await zoneColors("bars_8bit");
      const path = join(session().corpus, "bars_10bit.ts");
      await invoke("test_drop", { paths: [path] });
      await waitOpened(path);
      await waitFrame(0);
    });

    it("hovering pixel 0 0 shows x 0 y 0 and the manifest values on 10 bits", async () => {
      covers("IMG.PIX.01");
      // Valeurs 10 bits lues : l'image dessinée est bien celle du fichier 10 bits.
      await checkHover("bars_10bit");
    });

    it("the 10 bit bars show the expected colours and look like the 8 bit bars", async () => {
      covers("IMG.VIEW.01");
      const colours10 = await checkColors("bars_10bit", 10);
      for (const [name, list] of colours10) {
        const ref = colours8.get(name) ?? [];
        expect(list.length).toBe(ref.length);
        list.forEach((got, i) => near(got, ref[i] ?? [-1, -1, -1], `zone ${name} : 10 bits contre 8 bits`));
      }
    });

    it("hiding U and V shows the luma in grey and hiding Y shows the median luma on 10 bits", async () => {
      covers("IMG.YUV.01");
      await checkMasks("bars_10bit", 10);
    });
  });
});
