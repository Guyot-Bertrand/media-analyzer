// Image rendue par le moteur (descripteur + octets de `frame_pixels`) lue côté processeur : valeurs
// Y/U/V d'un pixel, passage des coordonnées d'écran à celles de l'image source, conversion
// Y'CbCr → R'G'B' de référence (matrice et plage de l'image rendue). Règle (report
// `Viewport::normalized`, M1) : tout passe par la région et la taille de sortie **rendues**
// (`descriptor.region`, `out_width`, `out_height`), jamais par la demande.
import type { ColorMatrixName, FrameDescriptor, PixelLayoutName, PlaneDesc } from "@contract";

/** Image rendue : son descripteur et ses plans bout à bout (`frame_pixels`). */
export interface Planes {
  descriptor: FrameDescriptor;
  bytes: ArrayBuffer;
}

/** Niveaux de zoom de la vue : ajusté à la fenêtre, ou pourcentage. */
export type Zoom = "fit" | 50 | 100 | 200 | 400;

/** Options d'affichage : zoom et composantes visibles. */
export interface ViewOptions {
  zoom: Zoom;
  show: { y: boolean; u: boolean; v: boolean };
}

/** Échantillons d'un pixel, dans la profondeur de l'image rendue (8 ou 10 bits). */
export interface Sample {
  y: number;
  u: number;
  v: number;
}

/** Profondeur des échantillons d'une disposition. */
export function bitDepth(layout: PixelLayoutName): 8 | 10 {
  return layout === "planar10" || layout === "semi_planar10" ? 10 : 8;
}

/** Valeur médiane d'une profondeur (composante masquée). */
export function median(depth: 8 | 10): number {
  return 1 << (depth - 1);
}

/** Plans Cb et Cr entrelacés (NV12, P010). */
export function isSemiPlanar(layout: PixelLayoutName): boolean {
  return layout === "semi_planar8" || layout === "semi_planar10";
}

/** Échantillons sur 16 bits. */
export function isWide(layout: PixelLayoutName): boolean {
  return layout === "planar10" || layout === "semi_planar10";
}

/** Lecteur d'échantillons d'un plan : composante `comp` (0, ou 1 pour Cr entrelacé) en (x, y). */
function reader(p: Planes, plane: PlaneDesc, comps: 1 | 2): (x: number, y: number, comp: number) => number {
  const layout = p.descriptor.layout;
  const view = new DataView(p.bytes, plane.offset, plane.len);
  if (!isWide(layout)) {
    return (x, y, comp) => view.getUint8(y * plane.stride + x * comps + comp);
  }
  // P010 : 10 bits de poids fort ; Planar10 : de poids faible.
  const shift = layout === "semi_planar10" ? 6 : 0;
  return (x, y, comp) => view.getUint16(y * plane.stride + 2 * (x * comps + comp), true) >> shift;
}

/** Pixel de sortie qui couvre le pixel source `(x, y)` ; `null` hors de la région rendue. */
function outputPixel(d: FrameDescriptor, x: number, y: number): { ox: number; oy: number } | null {
  const r = d.region;
  if (x < r.x || y < r.y || x >= r.x + r.width || y >= r.y + r.height) return null;
  return {
    ox: Math.min(d.out_width - 1, Math.floor(((x - r.x) * d.out_width) / r.width)),
    oy: Math.min(d.out_height - 1, Math.floor(((y - r.y) * d.out_height) / r.height)),
  };
}

/**
 * Valeurs Y, U, V au pixel `(x, y)` de l'image source (coordonnées de l'image d'affichage) ;
 * chroma 4:2:0 co-située en haut à gauche, comme le rendu. `RangeError` hors de la région rendue.
 */
export function sampleAt(p: Planes, x: number, y: number): Sample {
  const d = p.descriptor;
  const at = outputPixel(d, Math.floor(x), Math.floor(y));
  if (at === null) throw new RangeError(`pixel (${x}, ${y}) hors de la région rendue`);
  const [py, pc, pv] = d.planes;
  if (py === undefined || pc === undefined) throw new RangeError("image sans plans");
  const semi = isSemiPlanar(d.layout);
  const cx = Math.min(pc.width - 1, at.ox >> 1);
  const cy = Math.min(pc.height - 1, at.oy >> 1);
  const luma = reader(p, py, 1)(at.ox, at.oy, 0);
  if (semi) {
    const uv = reader(p, pc, 2);
    return { y: luma, u: uv(cx, cy, 0), v: uv(cx, cy, 1) };
  }
  if (pv === undefined) throw new RangeError("plan Cr absent");
  return { y: luma, u: reader(p, pc, 1)(cx, cy, 0), v: reader(p, pv, 1)(cx, cy, 0) };
}

/**
 * Pixel de l'image source sous le point d'écran `(px, py)`, pour une région rendue dessinée avec son
 * coin haut gauche en `drawn.x, drawn.y` et `drawn.scale` pixels d'écran par pixel source ; `null`
 * hors de la région rendue.
 */
export function screenToSource(
  px: number,
  py: number,
  d: FrameDescriptor,
  drawn: { x: number; y: number; scale: number },
): { x: number; y: number } | null {
  if (drawn.scale <= 0) return null;
  const dx = Math.floor((px - drawn.x) / drawn.scale);
  const dy = Math.floor((py - drawn.y) / drawn.scale);
  const r = d.region;
  if (dx < 0 || dy < 0 || dx >= r.width || dy >= r.height) return null;
  return { x: r.x + dx, y: r.y + dy };
}

/** Coefficients (Kr, Kb) de chaque matrice du contrat. */
const KR_KB: Record<ColorMatrixName, [number, number]> = {
  bt601: [0.299, 0.114],
  bt709: [0.2126, 0.0722],
  bt2020_ncl: [0.2627, 0.0593],
};

/**
 * Passage Y'CbCr → R'G'B' d'une image rendue, sur des échantillons ramenés à l'échelle 8 bits
 * (valeur native / 2^(profondeur − 8), comme le nuanceur) : `range` = (décalage de Y, échelle de Y,
 * décalage de Cb/Cr, échelle de Cb/Cr), `coef` = (Cr → R, Cb → G, Cr → G, Cb → B). Source unique
 * des uniformes du rendu WebGL et de sa référence processeur (`rgbOfYuv`).
 */
export interface ColorTransform {
  range: [number, number, number, number];
  coef: [number, number, number, number];
}

/** Transformation de la matrice `matrix` en plage pleine (`fullRange`) ou limitée, à `depth` bits. */
export function colorTransform(matrix: ColorMatrixName, fullRange: boolean, depth: 8 | 10): ColorTransform {
  const [kr, kb] = KR_KB[matrix];
  const kg = 1 - kr - kb;
  // Plage pleine : 0 à 2^n − 1 (soit 0 à 1023 / 4 à l'échelle 8 bits) ; limitée : 16 à 235 (Y) et
  // 16 à 240 (Cb, Cr), à l'échelle 8 bits quelle que soit la profondeur.
  const full = (1 << (depth - 8)) / ((1 << depth) - 1);
  const range: ColorTransform["range"] = fullRange ? [0, full, 128, full] : [16, 1 / 219, 128, 1 / 224];
  return {
    range,
    coef: [2 * (1 - kr), (-2 * kb * (1 - kb)) / kg, (-2 * kr * (1 - kr)) / kg, 2 * (1 - kb)],
  };
}

/**
 * Conversion de référence du rendu WebGL (même `colorTransform`), en RVB 8 bits : échantillons à
 * `depth` bits, matrice `matrix`, plage pleine (`fullRange`) ou limitée.
 */
export function rgbOfYuv(
  y: number,
  u: number,
  v: number,
  depth: 8 | 10,
  matrix: ColorMatrixName,
  fullRange: boolean,
): [number, number, number] {
  const k = depth === 10 ? 4 : 1;
  const { range, coef } = colorTransform(matrix, fullRange, depth);
  const Y = (y / k - range[0]) * range[1];
  const cb = (u / k - range[2]) * range[3];
  const cr = (v / k - range[2]) * range[3];
  const to8 = (c: number): number => Math.round(Math.min(1, Math.max(0, c)) * 255);
  return [to8(Y + coef[0] * cr), to8(Y + coef[1] * cb + coef[2] * cr), to8(Y + coef[3] * cb)];
}
