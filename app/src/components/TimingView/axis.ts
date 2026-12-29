// Axe de l'onglet Timing : temps de décodage écoulé, en ticks de 27 MHz, commun à tous les graphes.
// Fenêtre (zoom, défilement), passage d'une image à son instant et retour, valeurs mises en colonnes.
import type { BreakView, CurveName, EpisodeView, Series, SeriesPoint } from "@contract";

export type Span = readonly [number, number];

export const TICKS_PER_MS = 27_000;
export const TICKS_PER_S = 27_000_000;

/** Plus petite fenêtre : 200 ms, deux tranches du moteur. */
export const MIN_SPAN = 200 * TICKS_PER_MS;

/** Fenêtre large de `length`, ramenée dans le fichier. */
function fit(from: number, length: number, duration: number): Span {
  const size = Math.min(duration, Math.max(length, MIN_SPAN));
  const start = Math.min(Math.max(0, from), duration - size);
  return [start, start + size];
}

/** Zoom de `factor` (moins de 1 : plus près), l'instant `at` gardant sa place. */
export function zoomSpan([from, to]: Span, factor: number, at: number, duration: number): Span {
  const length = Math.min(duration, Math.max((to - from) * factor, MIN_SPAN));
  const ratio = to > from ? (at - from) / (to - from) : 0.5;
  return fit(at - ratio * length, length, duration);
}

export function panSpan([from, to]: Span, delta: number, duration: number): Span {
  return fit(from + delta, to - from, duration);
}

/** Même zoom, `at` au milieu. */
export function centreSpan([from, to]: Span, at: number, duration: number): Span {
  return fit(at - (to - from) / 2, to - from, duration);
}

/** Fenêtre d'un défaut : lui, et un quart de sa durée de part et d'autre, 2 s au moins. */
export function episodeSpan(e: Pick<EpisodeView, "start" | "end">, duration: number): Span {
  const room = Math.max((e.end - e.start) / 4, 2 * TICKS_PER_S);
  return fit(e.start - room, e.end - e.start + 2 * room, duration);
}

export const overlaps = (e: Pick<EpisodeView, "start" | "end">, [from, to]: Span): boolean => e.end >= from && e.start <= to;

/** Valeurs d'une courbe aux instants communs ; `null` : coupure ; `undefined` : rien à cet instant. */
export interface Column {
  min: (number | null | undefined)[];
  max: (number | null | undefined)[];
}

/** Trous à leur place : une rupture au début même d'une tranche se met entre les deux points qu'elle sépare. */
function placeGaps(points: readonly SeriesPoint[]): SeriesPoint[] {
  return points.map((p, i) => {
    if (p.min !== null) return p;
    const [before, after] = [points[i - 1]?.t, points[i + 1]?.t];
    if (before !== undefined && after !== undefined && (p.t <= before || p.t >= after)) return { ...p, t: (before + after) / 2 };
    return p;
  });
}

/**
 * Une seule courbe, tous ses points gardés dans leur ordre : deux au même instant font une marche (le retrait d'une
 * image). Ruptures comme `mergeSeries`.
 */
export function columnOf(points: readonly SeriesPoint[]): { xs: number[]; column: Column } {
  const placed = placeGaps(points.map((p) => (p.broken === true ? { ...p, min: null, max: null } : p)));
  return { xs: placed.map((p) => p.t), column: { min: placed.map((p) => p.min), max: placed.map((p) => p.max) } };
}

/**
 * Courbes sur un même axe d'instants croissants. Un point nul garde son instant à lui : la coupure reste. Un point
 * qui contient une rupture en est une aussi : sa plage relierait les deux côtés.
 */
export function mergeSeries(series: readonly Series[]): { xs: number[]; columns: Map<CurveName, Column> } {
  const kept = series.map((s) => ({ curve: s.curve, points: s.points.map((p) => (p.broken === true ? { ...p, min: null, max: null } : p)) }));
  const placed = kept.map((s) => ({ curve: s.curve, points: placeGaps(s.points) }));
  const xs = [...new Set(placed.flatMap((s) => s.points.map((p) => p.t)))].sort((a, b) => a - b);
  const rank = new Map(xs.map((t, i) => [t, i]));
  const columns = new Map<CurveName, Column>();
  for (const s of placed) {
    const column: Column = { min: new Array<undefined>(xs.length).fill(undefined), max: new Array<undefined>(xs.length).fill(undefined) };
    for (const p of s.points) {
      const i = rank.get(p.t) ?? 0;
      column.min[i] = p.min;
      column.max[i] = p.max;
    }
    columns.set(s.curve, column);
  }
  return { xs, columns };
}

/**
 * Suites de points à relier dans la fenêtre : un nul coupe, l'instant d'une autre courbe (`undefined`) non. Les
 * segments qui sortent de la fenêtre sont coupés à son bord.
 */
export function runsOf(xs: readonly number[], values: readonly (number | null | undefined)[], [from, to]: Span): Span[][] {
  const out: Span[][] = [];
  let run: Span[] = [];
  let last: Span | null = null;
  const end = (): void => {
    if (run.length > 0) out.push(run);
    run = [];
  };
  const at = (a: Span, b: Span, t: number): Span => [t, a[1] + ((t - a[0]) * (b[1] - a[1])) / (b[0] - a[0])];
  for (let i = 0; i < xs.length; i++) {
    const [t, v] = [xs[i] as number, values[i]];
    if (v === undefined) continue;
    if (v === null) {
      end();
      last = null;
      if (t > to) break;
      continue;
    }
    const p: Span = [t, v];
    if (last !== null && last[0] < from && t > from) run.push(at(last, p, from));
    if (t >= from && t <= to) run.push(p);
    if (t > to) {
      if (last !== null && last[0] < to) run.push(at(last, p, to));
      break;
    }
    last = p;
  }
  end();
  return out;
}

/** Image (ordre de décodage) dont l'instant est connu. */
export interface Knot {
  idx: number;
  t: number;
}

/** Repères de l'axe : première image de chaque point, et de chaque tronçon. Croissants en rang et en instant. */
export function knotsOf(series: readonly Series[], breaks: readonly Pick<BreakView, "at" | "first_idx">[]): Knot[] {
  const all: Knot[] = breaks.map((b) => ({ idx: b.first_idx, t: b.at }));
  for (const s of series) for (const p of s.points) if (p.idx !== null) all.push({ idx: p.idx, t: p.t });
  all.sort((a, b) => a.idx - b.idx || a.t - b.t);
  const out: Knot[] = [];
  for (const k of all) {
    const last = out.at(-1);
    if (last === undefined || (k.idx > last.idx && k.t > last.t)) out.push(k);
  }
  return out;
}

/** Rang du dernier élément de `list` qui vérifie `ok` (vrai puis faux) ; −1 : aucun. */
function lastWhere<T>(list: readonly T[], ok: (x: T) => boolean): number {
  let [lo, hi] = [0, list.length];
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (ok(list[mid] as T)) lo = mid + 1;
    else hi = mid;
  }
  return lo - 1;
}

/** Deux repères voisins autour du rang `i` ; les derniers au-delà. */
function around(knots: readonly Knot[], i: number): [Knot, Knot] | null {
  const at = Math.min(Math.max(i, 0), knots.length - 2);
  const [a, b] = [knots[at], knots[at + 1]];
  return a === undefined || b === undefined ? null : [a, b];
}

/** Instant de l'image `idx`, à une tranche près ; `null` : aucun repère. */
export function timeOf(knots: readonly Knot[], idx: number, duration: number): number | null {
  const pair = around(knots, lastWhere(knots, (k) => k.idx <= idx));
  if (pair === null) return knots[0]?.t ?? null;
  const [a, b] = pair;
  return Math.min(Math.max(0, a.t + ((idx - a.idx) * (b.t - a.t)) / (b.idx - a.idx)), duration);
}

/** Image la plus proche de l'instant `t` ; `null` : aucun repère. */
export function pictureAt(knots: readonly Knot[], t: number): number | null {
  const pair = around(knots, lastWhere(knots, (k) => k.t <= t));
  if (pair === null) return knots[0]?.idx ?? null;
  const [a, b] = pair;
  return Math.max(0, Math.round(a.idx + ((t - a.t) * (b.idx - a.idx)) / (b.t - a.t)));
}

/** Temps entre deux images voisines autour de l'image `idx` ; `null` : inconnu. */
export function periodAt(knots: readonly Knot[], idx: number): number | null {
  const pair = around(knots, lastWhere(knots, (k) => k.idx <= idx));
  return pair === null ? null : (pair[1].t - pair[0].t) / (pair[1].idx - pair[0].idx);
}

/**
 * Valeurs extrêmes du point qui contient l'image `idx`, d'instant `t` ; `"broken"` : une rupture tombe dans ce point,
 * dont les valeurs ne disent rien de l'image ; `null` : aucune valeur.
 */
export function valueAt(points: readonly SeriesPoint[], idx: number, t: number): [number, number] | "broken" | null {
  const at = points.reduce((found, p, i) => (p.idx !== null && p.idx <= idx ? i : found), -1);
  const [p, next] = [points[at], points[at + 1]];
  if (p === undefined || p.min === null || p.max === null) return null;
  if (p.broken === true) return "broken";
  return next !== undefined && next.min === null && t >= next.t ? null : [p.min, p.max];
}

/** Points de la fenêtre qui se tracent, et s'il n'y en a aucun à cause des seules ruptures. */
export function drawnIn(points: readonly SeriesPoint[], [from, to]: Span): { spans: Span[]; broken: boolean } {
  const spans: Span[] = [];
  let broken = false;
  points.forEach((p, i) => {
    if (p.min === null || p.max === null || p.t >= to || (points[i + 1]?.t ?? Infinity) < from) return;
    if (p.broken === true) broken = true;
    else spans.push([p.min, p.max]);
  });
  return { spans, broken: broken && spans.length === 0 };
}

/** Échelle des valeurs : la ligne 0, chaque plage et le seuil, avec un peu d'air. */
export function valueRange(ranges: readonly Span[], threshold: number | null): [number, number] {
  const all = [0, ...(threshold === null ? [] : [threshold]), ...ranges.flat()];
  const [low, high] = [Math.min(...all), Math.max(...all)];
  const air = Math.max((high - low) * 0.08, TICKS_PER_MS);
  return [low < 0 || high === 0 ? low - air : low - air / 2, high + air];
}

/** `n` instants, d'un bout à l'autre de la fenêtre. */
export const ticksOf = ([from, to]: Span, n: number): number[] => Array.from({ length: n }, (_, i) => from + ((to - from) * i) / (n - 1));
