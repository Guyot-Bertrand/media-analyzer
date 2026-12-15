// Grilles de tranches et de tiles d'une image (IMG.GRID.01), tirées de `frame_data` : frontières
// en pixels source, étiquettes S0…, T0… et recherche du bloc, de la tranche et de la tile sous un
// pixel (IMG.PIX.01). Une grille de champ (une ligne de blocs couvre 2 × `block` lignes de l'image)
// est étirée sur l'image entière.
import type { FrameData, SliceGridView, TileGridView } from "@contract";
import { useMemo } from "react";

export interface Label {
  text: string;
  x: number;
  y: number;
}

export interface SliceLayout {
  /** Taille d'un bloc en pixels source : largeur, hauteur (doublée pour un champ). */
  bw: number;
  bh: number;
  /** Tranche de chaque bloc (rang dans `slices`), -1 si aucune. */
  cells: Int32Array;
  width: number;
  height: number;
  /** Chemin SVG des frontières entre tranches (pixels source). */
  path: string;
  labels: Label[];
  /** `index` (S0…) de chaque tranche, par rang. */
  indices: number[];
}

export interface TileLayout {
  /** Bornes en pixels source. */
  xs: number[];
  ys: number[];
  path: string;
  labels: Label[];
}

function isField(g: SliceGridView): boolean {
  return g.structure === "top_field" || g.structure === "bottom_field";
}

/** Disposition des tranches d'une grille. */
export function sliceLayout(g: SliceGridView): SliceLayout {
  const { width_blocks: w, height_blocks: h } = g;
  const bw = g.block;
  const bh = isField(g) ? 2 * g.block : g.block;
  const cells = new Int32Array(w * h).fill(-1);
  const labels: Label[] = [];
  g.slices.forEach((s, rank) => {
    for (const run of s.runs) {
      if (run.y >= h) continue;
      for (let x = run.x0; x < Math.min(run.x1, w); x++) cells[run.y * w + x] = rank;
    }
    const first = s.runs[0];
    if (first !== undefined) labels.push({ text: `S${s.index}`, x: first.x0 * bw, y: first.y * bh });
  });
  const parts: string[] = [];
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const c = cells[y * w + x];
      if (x > 0 && cells[y * w + x - 1] !== c) parts.push(`M${x * bw} ${y * bh}v${bh}`);
      if (y > 0 && cells[(y - 1) * w + x] !== c) parts.push(`M${x * bw} ${y * bh}h${bw}`);
    }
  }
  return {
    bw,
    bh,
    cells,
    width: w,
    height: h,
    path: parts.join(""),
    labels,
    indices: g.slices.map((s) => s.index),
  };
}

/** Disposition des tiles : bornes intérieures et étiquettes en haut à droite, en balayage. */
export function tileLayout(t: TileGridView): TileLayout {
  const xs = t.col_bd.map((b) => Math.min(t.width, b * t.ctb_size));
  const ys = t.row_bd.map((b) => Math.min(t.height, b * t.ctb_size));
  const parts: string[] = [];
  for (const x of xs.slice(1, -1)) parts.push(`M${x} 0V${t.height}`);
  for (const y of ys.slice(1, -1)) parts.push(`M0 ${y}H${t.width}`);
  const labels: Label[] = [];
  let n = 0;
  for (let r = 0; r + 1 < ys.length; r++) {
    for (let c = 0; c + 1 < xs.length; c++) {
      labels.push({ text: `T${n}`, x: xs[c + 1] ?? 0, y: ys[r] ?? 0 });
      n += 1;
    }
  }
  return { xs, ys, path: parts.join(""), labels };
}

/** Bloc (colonne, ligne), tranche (`index`) et tile sous le pixel source `(x, y)`. */
export function locate(
  x: number,
  y: number,
  slices: SliceLayout | null,
  tiles: TileLayout | null,
): { block: [number, number] | null; slice: number | null; tile: number | null } {
  let block: [number, number] | null = null;
  let slice: number | null = null;
  if (slices !== null) {
    const bx = Math.floor(x / slices.bw);
    const by = Math.floor(y / slices.bh);
    if (bx < slices.width && by < slices.height) {
      block = [bx, by];
      const rank = slices.cells[by * slices.width + bx] ?? -1;
      slice = rank < 0 ? null : (slices.indices[rank] ?? null);
    }
  }
  let tile: number | null = null;
  if (tiles !== null && tiles.xs.length > 1 && tiles.ys.length > 1) {
    const col = tiles.xs.findIndex((b, i) => i > 0 && x < b) - 1;
    const row = tiles.ys.findIndex((b, i) => i > 0 && y < b) - 1;
    if (col >= 0 && row >= 0) tile = row * (tiles.xs.length - 1) + col;
  }
  return { block, slice, tile };
}

/** Dispositions de la première grille de tranches et des tiles de `data`, gardées entre rendus. */
export function useGridLayouts(data: FrameData | null): {
  slices: SliceLayout | null;
  tiles: TileLayout | null;
} {
  const grid = data?.grids[0] ?? null;
  const t = data?.tiles ?? null;
  const slices = useMemo(() => (grid === null ? null : sliceLayout(grid)), [grid]);
  const tiles = useMemo(() => (t === null ? null : tileLayout(t)), [t]);
  return { slices, tiles };
}
