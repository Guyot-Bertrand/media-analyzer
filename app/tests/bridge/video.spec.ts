// Vue Vidéo sur le pont (vrai moteur, corpus généré ; corpus public pour la grille des tiles) :
// image dessinée en WebGL2 et mode de décodage, image non décodable d'un fichier coupé, grille d'un
// flux de conformité à tiles. Le fichier tronqué pendant la navigation attend la navigation
// (vignettes et boutons, Tâche 12) : le moteur ne revalide le fichier que toutes les 32 lectures
// d'AU et ses blocs de cache de 1 Mio contiennent les petits fichiers du corpus en entier.
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, publicCorpusFile, test } from "./fixtures";

bridgePerFile();

/** Nombre de teintes distinctes sur une ligne du milieu du canvas de la vue (image dessinée). */
function distinctColours(page: Page): Promise<number> {
  return page.getByTestId("video-canvas").evaluate((c: HTMLCanvasElement) => {
    const gl = c.getContext("webgl2");
    if (gl === null) return 0;
    const row = new Uint8Array(gl.drawingBufferWidth * 4);
    gl.readPixels(0, gl.drawingBufferHeight >> 1, gl.drawingBufferWidth, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
    const seen = new Set<string>();
    for (let i = 0; i < row.length; i += 4) seen.add(`${row[i]},${row[i + 1]},${row[i + 2]}`);
    return seen.size;
  });
}

test("first frame of ts_ref is drawn and the decode mode is shown", async ({ app }) => {
  await app.openFile("ts_ref.ts");
  const { page } = app;
  const canvas = page.getByTestId("video-canvas");
  await expect(canvas).toBeVisible();
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  // Image entière ajustée (1280 × 720) : rapport largeur / hauteur gardé.
  const box = await canvas.boundingBox();
  if (box === null) throw new Error("canvas sans boîte");
  expect(Math.abs(box.width / box.height - 16 / 9)).toBeLessThan(0.02);
  expect(await distinctColours(page)).toBeGreaterThan(1);
  const mode = page.getByTestId("video-mode");
  await expect(mode).toHaveAttribute("data-mode", /^(hardware|software)$/);
  await expect(mode).toHaveText(/^(GPU|Logiciel)$/);
  // Image I : badge du type, tiré de frame_data.
  await expect(page.locator(".video-type")).toHaveText("I");
});

test("undecodable frame of hevc_720p_cut leads to the next decodable i frame", async ({ app }) => {
  covers("NAV.ORACLE.04", "IMG.STATE.01");
  await app.openFile("hevc_720p_cut.ts");
  const { page } = app;
  // Image 0 : avant le premier point d'accès aléatoire, non décodable.
  const alert = page.getByRole("alert");
  await expect(alert).toContainText("Image non décodable : 0");
  await expect(alert).toContainText("précède le premier point d’accès aléatoire");
  await expect(page.getByTestId("video-canvas")).toBeHidden();
  const next = alert.getByRole("button", { name: "Aller à l’image I suivante" });
  await expect(next).not.toHaveAttribute("aria-disabled", "true");
  await next.click();
  // Image I suivante : dessinée, de type I, au-delà de l'image 0.
  await expect(page.getByTestId("video-canvas")).toBeVisible();
  await expect(alert).toHaveCount(0);
  await expect(page.locator(".video-type")).toHaveText("I");
  const info = (await page.getByTestId("video-info").textContent()) ?? "";
  const pres = Number(/Prés\. (\d+)/.exec(info)?.[1] ?? "0");
  expect(pres).toBeGreaterThan(0);
  expect(await distinctColours(page)).toBeGreaterThan(1);
});

test("grid of a tiles conformance stream", async ({ app }) => {
  covers("IMG.GRID.01");
  await app.openPath(publicCorpusFile("TILES_B_Cisco_1", "265"));
  const { page } = app;
  await expect(page.getByTestId("video-canvas")).toBeVisible();
  const grid = page.getByTestId("video-grids");
  // 5 × 5 tiles d'espacement explicite (T0–T24) et plusieurs tranches (S0, S1…).
  const tiles = grid.locator(".video-grid-label-tile");
  await expect(tiles).toHaveCount(25);
  await expect(tiles).toHaveText(Array.from({ length: 25 }, (_, i) => `T${i}`));
  const slices = grid.locator(".video-grid-label-slice");
  expect(await slices.count()).toBeGreaterThan(1);
  await expect(slices.first()).toHaveText("S0");
  // Étiquettes des tiles sur 5 colonnes et 5 lignes, en balayage.
  const boxes = await tiles.evaluateAll((els) =>
    els.map((e) => ({ right: (e as HTMLElement).style.right, top: (e as HTMLElement).style.top })),
  );
  expect(new Set(boxes.map((b) => b.right)).size).toBe(5);
  expect(new Set(boxes.map((b) => b.top)).size).toBe(5);
  expect(boxes.slice(0, 5).every((b) => b.top === boxes[0]?.top)).toBe(true);
  // Frontières des tiles : 4 verticales et 4 horizontales.
  const d = (await grid.locator(".video-grid-tiles").getAttribute("d")) ?? "";
  expect(d.match(/V/g)?.length).toBe(4);
  expect(d.match(/H/g)?.length).toBe(4);
  // Transparence : 0 à 100 %.
  const slider = page.getByRole("slider", { name: "Transparence" });
  await slider.fill("0");
  await expect(grid).toHaveCSS("opacity", "0");
  await slider.fill("100");
  await expect(grid).toHaveCSS("opacity", "1");
  // Survol : bloc, tranche et tile sous le pointeur.
  await page.getByTestId("video-canvas").hover({ position: { x: 2, y: 2 } });
  await expect(page.getByTestId("video-where")).toHaveText("CTB 0,0 · slice 0 · tile 0");
});
