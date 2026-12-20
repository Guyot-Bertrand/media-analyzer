// Rendu WebGL2 réel de la vue Vidéo dans Chromium, sur le banc `harness/gl.html` (mire synthétique
// de valeurs connues, sans moteur) : zoom au plus proche voisin, composantes Y/U/V masquées,
// valeurs sous le pointeur. Attente d'états (image dessinée, pixels relus), jamais de délai.
import { expect, test, type Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import {
  syntheticAtDepth,
  syntheticMireU,
  syntheticMireV,
  syntheticMireY,
} from "../../src/test/fixtures/syntheticFrames";
import { bitDepth, median, rgbOfYuv } from "../../src/video/pixels";

type Layout = "planar8" | "planar10" | "semi_planar8" | "semi_planar10";
type Rgb = [number, number, number];

/**
 * Banc sur la mire 160 × 90 dans la disposition `layout` (couleurs du descripteur : `colors`, par
 * défaut BT.709 en plage limitée), puis zoom 400 % (canvas 640 × 360).
 */
async function openAt400(page: Page, layout: Layout, colors = ""): Promise<void> {
  await page.goto(`tests/mock/harness/gl.html?layout=${layout}${colors}`);
  await expect(page.locator("#root")).toHaveAttribute("data-drawn", /\d+/);
  await page.getByTestId("video-zoom-presets").getByRole("button", { name: "400 %" }).click();
  await expect(page.getByTestId("video-canvas")).toHaveJSProperty("width", 640);
  await expect(page.getByTestId("video-canvas")).toHaveJSProperty("height", 360);
}

function readRgba(page: Page, x: number, y: number): Promise<Rgb> {
  return page.evaluate(([px, py]) => window.readRgba(px, py), [x, y] as const);
}

/** Valeurs de la mire au pixel source `(x, y)`, dans la profondeur de `layout`. */
function mire(layout: Layout, x: number, y: number): { y: number; u: number; v: number } {
  return {
    y: syntheticAtDepth(syntheticMireY(x, y), layout),
    u: syntheticAtDepth(syntheticMireU(x >> 1, y >> 1), layout),
    v: syntheticAtDepth(syntheticMireV(x >> 1, y >> 1), layout),
  };
}

function near(a: Rgb, b: Rgb, tolerance: number): boolean {
  return a.every((c, i) => Math.abs(c - (b[i] ?? 0)) <= tolerance);
}

/** Pixels source relus (au centre de leur bloc de 4 × 4). */
const PROBES: [number, number][] = [
  [0, 0],
  [7, 3],
  [40, 21],
  [159, 89],
];

test("at 400 percent one source pixel covers 4 by 4 screen pixels", async ({ page }) => {
  covers("IMG.ZOOM.01");
  await openAt400(page, "planar10");
  // Canvas affiché à sa taille (pas de mise à l'échelle CSS) : pixels du canvas = pixels d'écran.
  const box = await page.getByTestId("video-canvas").boundingBox();
  expect(box?.width).toBe(640);
  expect(box?.height).toBe(360);
  for (const [sx, sy] of PROBES) {
    const block: Rgb[] = [];
    for (let dy = 0; dy < 4; dy++) {
      for (let dx = 0; dx < 4; dx++) block.push(await readRgba(page, 4 * sx + dx, 4 * sy + dy));
    }
    // Les 16 pixels du bloc sont identiques, et de la couleur de la mire (BT.709, plage limitée).
    expect(new Set(block.map((c) => c.join(","))).size, `bloc (${sx}, ${sy})`).toBe(1);
    const m = mire("planar10", sx, sy);
    expect(near(block[0] ?? [0, 0, 0], rgbOfYuv(m.y, m.u, m.v, 10, "bt709", false), 2), `couleur (${sx}, ${sy})`).toBe(true);
    // Le bloc voisin (luma différente) a une autre couleur : pas de lissage entre les blocs.
    if (sx + 1 < 160) {
      expect(await readRgba(page, 4 * (sx + 1), 4 * sy)).not.toEqual(block[0]);
    }
  }
});

test("hiding u and v shows the luma in grey and hiding y shows the median", async ({ page }) => {
  covers("IMG.YUV.01");
  for (const layout of ["planar10", "semi_planar8", "semi_planar10", "planar8"] as const) {
    const depth = bitDepth(layout);
    await openAt400(page, layout);
    // U et V masqués : gris, égal à la luma.
    await page.getByRole("button", { name: "U", exact: true }).click();
    await page.getByRole("button", { name: "V", exact: true }).click();
    for (const [sx, sy] of PROBES) {
      const m = mire(layout, sx, sy);
      const grey = rgbOfYuv(m.y, median(depth), median(depth), depth, "bt709", false);
      await expect
        .poll(
          async () => {
            const c = await readRgba(page, 4 * sx + 1, 4 * sy + 1);
            return c[0] === c[1] && c[1] === c[2] && near(c, grey, 1);
          },
          { message: `${layout} gris (${sx}, ${sy}) : ${grey.join(",")}` },
        )
        .toBe(true);
    }
    // U et V rétablis, Y masqué : luma médiane, chroma de la mire.
    await page.getByRole("button", { name: "U", exact: true }).click();
    await page.getByRole("button", { name: "V", exact: true }).click();
    await page.getByRole("button", { name: "Y", exact: true }).click();
    for (const [sx, sy] of PROBES) {
      const m = mire(layout, sx, sy);
      const want = rgbOfYuv(median(depth), m.u, m.v, depth, "bt709", false);
      await expect
        .poll(async () => near(await readRgba(page, 4 * sx + 1, 4 * sy + 1), want, 2), {
          message: `${layout} Y masqué (${sx}, ${sy}) : ${want.join(",")}`,
        })
        .toBe(true);
    }
  }
});

test("each matrix and range of the descriptor is rendered like rgbOfYuv", async ({ page }) => {
  // Six combinaisons (BT.601, BT.709, BT.2020 NCL ; plage limitée ou pleine), en 10 et 8 bits : le
  // nuanceur applique les uniformes de `colorTransform`, comme la référence `rgbOfYuv`.
  for (const matrix of ["bt601", "bt709", "bt2020_ncl"] as const) {
    for (const full of [false, true]) {
      for (const layout of ["planar10", "semi_planar8"] as const) {
        const depth = bitDepth(layout);
        await openAt400(page, layout, `&matrix=${matrix}${full ? "&full=1" : ""}`);
        for (const [sx, sy] of PROBES) {
          const m = mire(layout, sx, sy);
          const want = rgbOfYuv(m.y, m.u, m.v, depth, matrix, full);
          const got = await readRgba(page, 4 * sx + 1, 4 * sy + 1);
          const what = `${matrix} ${full ? "pleine" : "limitée"} ${layout} (${sx}, ${sy})`;
          expect(near(got, want, 2), `${what} : ${got.join(",")} au lieu de ${want.join(",")}`).toBe(true);
        }
        // Composante masquée : valeur médiane, quelle que soit la plage.
        await page.getByRole("button", { name: "U", exact: true }).click();
        await page.getByRole("button", { name: "V", exact: true }).click();
        const m = mire(layout, 7, 3);
        const grey = rgbOfYuv(m.y, median(depth), median(depth), depth, matrix, full);
        await expect
          .poll(async () => near(await readRgba(page, 4 * 7 + 1, 4 * 3 + 1), grey, 1), {
            message: `${matrix} ${full ? "pleine" : "limitée"} ${layout} gris : ${grey.join(",")}`,
          })
          .toBe(true);
      }
    }
  }
});

test("hover on pixel 0 0 shows its yuv values", async ({ page }) => {
  covers("IMG.PIX.01");
  await openAt400(page, "planar10");
  const canvas = page.getByTestId("video-canvas");
  await canvas.hover({ position: { x: 1, y: 1 } });
  await expect(page.getByTestId("video-cursor")).toHaveText("x 0  y 0");
  const m = mire("planar10", 0, 0);
  await expect(page.getByTestId("video-values")).toHaveText(`Y ${m.y}  U ${m.u}  V ${m.v}`);
  // Pixel (7, 3) : bloc de 4 × 4 à partir de (28, 12).
  await canvas.hover({ position: { x: 30, y: 14 } });
  await expect(page.getByTestId("video-cursor")).toHaveText("x 7  y 3");
  const m2 = mire("planar10", 7, 3);
  await expect(page.getByTestId("video-values")).toHaveText(`Y ${m2.y}  U ${m2.u}  V ${m2.v}`);
});

test("a lost webgl context shows a message and the picture comes back once restored", async ({ page }) => {
  await openAt400(page, "planar10");
  await page.evaluate(() => window.viewContext("lose"));
  await expect(page.getByRole("alert")).toContainText("Affichage graphique interrompu");
  await expect(page.getByTestId("video-canvas")).toBeHidden();
  await page.evaluate(() => window.viewContext("restore"));
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(page.getByTestId("video-canvas")).toBeVisible();
  const m = mire("planar10", 7, 3);
  await expect
    .poll(async () => near(await readRgba(page, 4 * 7 + 1, 4 * 3 + 1), rgbOfYuv(m.y, m.u, m.v, 10, "bt709", false), 2))
    .toBe(true);
});

test("the shared renderer draws a thumbnail into a 2d canvas", async ({ page }) => {
  await page.goto("tests/mock/harness/gl.html?layout=semi_planar10");
  await expect(page.locator("#root")).toHaveAttribute("data-drawn", /\d+/);
  // Mire 160 × 90 réduite à 32 × 18 au plus proche voisin : coins = pixels (0, 0) et (155, 85).
  const [first, last] = await page.evaluate(() => window.sharedThumb(32, 18));
  const a = mire("semi_planar10", 0, 0);
  const b = mire("semi_planar10", 155, 85);
  expect(near(first, rgbOfYuv(a.y, a.u, a.v, 10, "bt709", false), 2), first.join(",")).toBe(true);
  expect(near(last, rgbOfYuv(b.y, b.u, b.v, 10, "bt709", false), 2), last.join(",")).toBe(true);
});
