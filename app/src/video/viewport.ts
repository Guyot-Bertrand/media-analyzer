// Géométrie de la vue Vidéo : échelle d'un zoom, centre de la vue dans l'image, demande d'image
// au moteur et rectangle où l'image rendue se dessine. Les pixels sont ceux de la page (CSS).
//
// Zoom ≥ 100 % : la région visible est demandée à sa taille native (le moteur n'agrandit jamais,
// `Viewport::normalized`) et agrandie au plus proche voisin par le rendu ; en deçà, le moteur la
// réduit. Le rectangle dessiné se déduit de la région **rendue** (alignée sur le pair par le
// moteur), jamais de celle demandée.
import type { FrameDescriptor, ViewRect } from "@contract";
import type { Zoom } from "./pixels";

export interface Size {
  width: number;
  height: number;
}

export interface Point {
  x: number;
  y: number;
}

/** Niveaux proposés, dans l'ordre de la barre d'outils. */
export const ZOOMS: readonly Zoom[] = ["fit", 50, 100, 200, 400];

/** Paliers en pourcentage (zoom avant / arrière). */
const STEPS = [50, 100, 200, 400] as const;

/** Pixels de la page par pixel source pour `zoom` (ajusté : l'image entière tient dans la vue). */
export function zoomScale(zoom: Zoom, full: Size | null, view: Size): number {
  if (zoom !== "fit") return zoom / 100;
  if (full === null || full.width === 0 || full.height === 0) return 1;
  return Math.min(view.width / full.width, view.height / full.height);
}

/** Palier suivant (`dir` = 1) ou précédent (-1) à partir du zoom courant. */
export function nextZoom(zoom: Zoom, fitScale: number, dir: 1 | -1): Zoom {
  const pct = zoom === "fit" ? fitScale * 100 : zoom;
  if (dir > 0) return STEPS.find((s) => s > pct + 1e-9) ?? 400;
  return [...STEPS].reverse().find((s) => s < pct - 1e-9) ?? 50;
}

/** Centre sur un axe : milieu de l'image si elle tient dans la vue, sinon gardé dans l'image. */
function clampAxis(c: number | undefined, full: number, view: number, scale: number): number {
  if (full * scale <= view || c === undefined) return full / 2;
  const half = view / (2 * scale);
  return Math.min(full - half, Math.max(half, c));
}

/** Centre de la vue en coordonnées source, ramené pour que la vue reste dans l'image. */
export function clampCenter(center: Point | null, full: Size, view: Size, scale: number): Point {
  return {
    x: clampAxis(center?.x, full.width, view.width, scale),
    y: clampAxis(center?.y, full.height, view.height, scale),
  };
}

/** Bornes visibles sur un axe, en pixels source entiers. */
function span(c: number, full: number, view: number, scale: number): [number, number] {
  if (full * scale <= view) return [0, full];
  const half = view / (2 * scale);
  return [Math.max(0, Math.floor(c - half)), Math.min(full, Math.ceil(c + half))];
}

/** Borne paire comme le moteur (`Viewport::normalized`) : origine vers le bas, fin vers le haut. */
function evenSpan([a, b]: [number, number], full: number): [number, number] {
  return [a & ~1, Math.min(full, b + (b & 1))];
}

/**
 * Demande au moteur pour la vue : région visible (`null` : l'image entière) et taille de sortie.
 * La région est alignée sur des coordonnées paires comme le moteur l'aligne ; à 100 % et plus, la
 * sortie est la région alignée elle-même (sortie native, profondeur conservée, valeurs exactes).
 * Taille de l'image inconnue (première image) : l'image entière à la taille de la vue.
 */
export function viewRequest(
  full: Size | null,
  view: Size,
  scale: number,
  center: Point,
): { region: ViewRect | null; out_width: number; out_height: number } {
  const w = Math.max(1, Math.floor(view.width));
  const h = Math.max(1, Math.floor(view.height));
  if (full === null) return { region: null, out_width: w, out_height: h };
  const [x0, x1] = evenSpan(span(center.x, full.width, view.width, scale), full.width);
  const [y0, y1] = evenSpan(span(center.y, full.height, view.height, scale), full.height);
  const whole = x0 === 0 && y0 === 0 && x1 === full.width && y1 === full.height;
  const region = whole ? null : { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
  const out = (n: number): number => (scale >= 1 ? n : Math.max(1, Math.round(n * scale)));
  return { region, out_width: out(x1 - x0), out_height: out(y1 - y0) };
}

/**
 * Rectangle de la page où se dessine l'image rendue `d`, la vue (`view`) centrée sur `center` au
 * zoom `scale` ; `scale` : pixels de la page par pixel source.
 */
export function drawnRect(
  d: FrameDescriptor,
  view: Size,
  scale: number,
  center: Point,
): { x: number; y: number; width: number; height: number; scale: number } {
  const r = d.region;
  return {
    x: Math.round(view.width / 2 - (center.x - r.x) * scale),
    y: Math.round(view.height / 2 - (center.y - r.y) * scale),
    width: Math.max(1, Math.round(r.width * scale)),
    height: Math.max(1, Math.round(r.height * scale)),
    scale,
  };
}
