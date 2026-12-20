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

test("at 100 percent the values under the pointer are the engine's native samples", async ({ app }) => {
  await app.openFile("ts_ref.ts");
  const { page } = app;
  const canvas = page.getByTestId("video-canvas");
  await expect(canvas).toBeVisible();
  // Ajusté (image réduite) : valeurs masquées.
  await canvas.hover({ position: { x: 20, y: 20 } });
  await expect(page.getByTestId("video-values")).toHaveText("Y – U – V –");
  // Hauteur de la scène choisie pour que la première rangée visible à 100 % soit impaire
  // (360 − h / 2 arrondi vers le bas) : le moteur l'aligne sur le pair, la vue doit en faire autant.
  const size = page.viewportSize();
  if (size === null) throw new Error("fenêtre sans taille");
  const stage = page.getByTestId("video-stage");
  for (let d = 0; d < 4; d++) {
    await page.setViewportSize({ width: size.width, height: size.height + d });
    const h = (await stage.boundingBox())?.height ?? 0;
    if (Math.floor(360 - h / 2) % 2 === 1) break;
  }
  const h = (await stage.boundingBox())?.height ?? 0;
  expect(Math.floor(360 - h / 2) % 2, `scène de ${h} px`).toBe(1);
  // 100 % : région visible alignée par la vue comme par le moteur, sortie native.
  await page.getByRole("combobox", { name: "Niveau de zoom" }).selectOption("100");
  await expect(page.getByRole("combobox", { name: "Niveau de zoom" })).toHaveValue("100");
  await expect
    .poll(async () => {
      const box = await canvas.boundingBox();
      if (box === null) return "";
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      return (await page.getByTestId("video-values").textContent()) ?? "";
    })
    .toMatch(/^Y\s+\d+\s+U\s+\d+\s+V\s+\d+$/);
  // Sortie native de ts_ref (10 bits) : profondeur conservée.
  await expect(page.getByTestId("video-values")).toHaveAttribute("data-tip", /10 bits/);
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
  // Positions exactes (question 14, 2026-12-20), d'après FFmpeg `trace_headers` (source
  // indépendante du moteur) : SPS 1920 × 1080, CTB de 64 (log2_min_luma_coding_block_size_minus3
  // = 0, log2_diff_max_min_luma_coding_block_size = 3) ; PPS 0 de l'image 0, column_width_minus1 =
  // 3, 9, 4, 5 et row_height_minus1 = 7, 2, 1, 2 : colonnes aux CTB 4, 14, 19, 25, lignes aux CTB
  // 8, 11, 13, 16.
  expect(d).toBe("M256 0V1080M896 0V1080M1216 0V1080M1600 0V1080M0 512H1920M0 704H1920M0 832H1920M0 1024H1920");
  // Nombre exact de tranches de l'image 0 (`trace_headers` : 19 en-têtes de segment, aucun
  // dépendant, slice_segment_address 0, 4, 14, 19, 240…) : S0 à S18.
  await expect(slices).toHaveText(Array.from({ length: 19 }, (_, i) => `S${i}`));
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

test("slice grid of a multi slice h264 conformance stream", async ({ app }) => {
  covers("IMG.GRID.01");
  // SVA_FM1_E (corpus public, H.264 Baseline, trois tranches par image). FFmpeg `trace_headers`
  // (source indépendante du moteur) : 11 × 9 macroblocs (pic_width_in_mbs_minus1 = 10,
  // pic_height_in_map_units_minus1 = 8, frame_mbs_only_flag = 1) ; image 0 : first_mb_in_slice 0,
  // 33 et 66, soit des tranches qui commencent aux lignes de macroblocs 0, 3 et 6.
  await app.openPath(publicCorpusFile("SVA_FM1_E", "264"));
  const { page } = app;
  await expect(page.getByTestId("video-canvas")).toBeVisible();
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0");
  const grid = page.getByTestId("video-grids");
  await expect(grid.locator(".video-grid-label-slice")).toHaveText(["S0", "S1", "S2"]);
  // Pas de tiles en H.264.
  await expect(grid.locator(".video-grid-label-tile")).toHaveCount(0);
  // Frontières : bord haut des lignes de macroblocs 3 et 6 (y = 48 et 96), sur les 11 colonnes.
  const edge = (row: number): string => Array.from({ length: 11 }, (_, x) => `M${x * 16} ${row * 16}h16`).join("");
  await expect(grid.locator(".video-grid-slices")).toHaveAttribute("d", edge(3) + edge(6));
  // Étiquettes au premier macrobloc de chaque tranche, à gauche, lignes 0, 3 et 6.
  const tops = await grid
    .locator(".video-grid-label-slice")
    .evaluateAll((els) => els.map((e) => (e as HTMLElement).style.top));
  expect(new Set(tops).size).toBe(3);
});
