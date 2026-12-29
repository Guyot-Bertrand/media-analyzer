// Calculs du rapport virtualisé (RPT.SCALE.01) : pages de `MAX_PAGE` lignes alignées, fenêtre des
// lignes visibles d'après la position de défilement, et disposition des groupes (RPT.GROUP.01).
//
// La hauteur défilable est plafonnée (`MAX_SCROLL_PX`) : 5 millions de lignes de 22 px dépassent la
// hauteur qu'un navigateur sait donner à un élément (environ 17 millions de px pour Firefox). Au-delà
// du plafond, la position de défilement est mise à l'échelle : la barre parcourt toute la liste, et
// la dernière position montre la dernière ligne. Aucune mesure par ligne n'est gardée (le coût ne
// dépend pas du nombre de lignes).
import { MAX_PAGE, type ReportGroup } from "@contract";

/** Hauteur défilable au plus (px), sous la limite des navigateurs. */
export const MAX_SCROLL_PX = 8_000_000;

/** Pages de `MAX_PAGE` lignes, alignées, qui couvrent les rangs `firstRow` à `lastRow` (inclus). */
export function pagesFor(firstRow: number, lastRow: number): { from: number; limit: number }[] {
  const out: { from: number; limit: number }[] = [];
  if (lastRow < firstRow) return out;
  for (let from = Math.floor(firstRow / MAX_PAGE) * MAX_PAGE; from <= lastRow; from += MAX_PAGE) {
    out.push({ from, limit: MAX_PAGE });
  }
  return out;
}

/** Lignes à rendre : rangs `first` à `last` (inclus), la première posée à `top` px du contenu. */
export interface RowWindow {
  first: number;
  last: number;
  top: number;
  /** Hauteur du contenu défilable (px). */
  height: number;
}

interface Scale {
  height: number;
  maxScroll: number;
  maxVirtual: number;
}

function scaleOf(count: number, rowH: number, viewport: number): Scale {
  const full = count * rowH;
  const height = Math.min(full, MAX_SCROLL_PX);
  return { height, maxScroll: Math.max(0, height - viewport), maxVirtual: Math.max(0, full - viewport) };
}

/** Position « virtuelle » (sans plafond) d'une position de défilement. */
function virtualOf(s: Scale, scrollTop: number): { st: number; vt: number } {
  const st = Math.min(Math.max(0, scrollTop), s.maxScroll);
  return { st, vt: s.maxScroll > 0 ? (st * s.maxVirtual) / s.maxScroll : 0 };
}

/** Détail déplié sous la ligne `row` : les lignes d'après descendent de sa hauteur (px). */
export interface RowDetail {
  row: number;
  height: number;
}

/**
 * Fenêtre des lignes visibles d'une liste de `count` lignes de `rowH` px. `detail` : le contenu a sa hauteur en plus
 * (`height` ne la compte pas), et les lignes d'après elle sont à descendre d'autant.
 */
export function windowFor(count: number, rowH: number, scrollTop: number, viewport: number, detail: RowDetail | null = null): RowWindow {
  const s = scaleOf(count, rowH, viewport);
  if (count === 0) return { first: 0, last: -1, top: 0, height: 0 };
  const { st, vt } = virtualOf(s, scrollTop);
  // Fin de la liste : le défilement va plus loin de la hauteur du détail, au pixel près.
  const seen = detail === null ? vt : vt + Math.min(Math.max(0, scrollTop - s.maxScroll), detail.height);
  const past = detail === null ? 0 : Math.min(Math.max(0, seen - (detail.row + 1) * rowH), detail.height);
  const partly = detail !== null && past > 0 && past < detail.height;
  // Détail entamé par le haut de la vue : sa ligne reste rendue, c'est elle qui le porte.
  const first = partly ? detail.row : Math.min(count - 1, Math.floor((seen - past) / rowH));
  const shown = Math.ceil(viewport / rowH) + (partly ? 2 : 1);
  return { first, last: Math.min(count - 1, first + shown - 1), top: st - (vt - first * rowH), height: s.height };
}

/**
 * Position de défilement qui montre en entier le détail (haut de `height` px) de la ligne `row`, sans en faire sortir
 * la ligne ; inchangée s'il est déjà visible.
 */
export function scrollTopForDetail(row: number, count: number, rowH: number, scrollTop: number, viewport: number, height: number): number {
  const s = scaleOf(count, rowH, viewport);
  const { st, vt } = virtualOf(s, scrollTop);
  const seen = vt + Math.max(0, scrollTop - s.maxScroll);
  const target = Math.min((row + 1) * rowH + height - viewport, row * rowH);
  if (target <= seen) return scrollTop;
  if (target > s.maxVirtual) return Math.ceil(s.maxScroll + target - s.maxVirtual);
  return Math.max(st, Math.ceil((target * s.maxScroll) / s.maxVirtual));
}

/** Position de défilement qui montre la ligne `row` (inchangée si elle est déjà visible). */
export function scrollTopFor(row: number, count: number, rowH: number, scrollTop: number, viewport: number): number {
  const s = scaleOf(count, rowH, viewport);
  const { st, vt } = virtualOf(s, scrollTop);
  let target: number;
  if (row * rowH < vt) target = row * rowH;
  else if ((row + 1) * rowH > vt + viewport) target = (row + 1) * rowH - viewport;
  else return st;
  target = Math.min(Math.max(0, target), s.maxVirtual);
  return s.maxVirtual > 0 ? (target * s.maxScroll) / s.maxVirtual : 0;
}

/**
 * Position de défilement qui garde une ligne à sa hauteur dans la vue quand la liste passe de `count`
 * à `next.count` lignes et la ligne du rang `row` à `next.row`.
 */
export function scrollTopKeeping(row: number, count: number, next: { row: number; count: number }, rowH: number, scrollTop: number, viewport: number): number {
  const { vt } = virtualOf(scaleOf(count, rowH, viewport), scrollTop);
  const s = scaleOf(next.count, rowH, viewport);
  const target = Math.min(Math.max(0, vt + (next.row - row) * rowH), s.maxVirtual);
  return s.maxVirtual > 0 ? (target * s.maxScroll) / s.maxVirtual : 0;
}

/** La ligne `row` recoupe la vue, même coupée par un bord. */
export function rowTouches(row: number, count: number, rowH: number, scrollTop: number, viewport: number): boolean {
  const { vt } = virtualOf(scaleOf(count, rowH, viewport), scrollTop);
  return row * rowH < vt + viewport && (row + 1) * rowH > vt;
}

/** Clé d'un groupe `(id, pid)`. */
export function groupKey(g: Pick<ReportGroup, "id" | "pid">): string {
  return `${g.id}|${g.pid ?? "none"}`;
}

/** Un groupe se déplie s'il a plus d'un message enregistré. */
export function expandable(g: ReportGroup): boolean {
  return g.stored > 1;
}

/** Ligne de la liste groupée : en-tête du groupe, ou son message de rang `row`. */
export type GroupItem = { kind: "head"; group: number } | { kind: "member"; group: number; row: number };

/** Liste groupée : nombre de lignes et ligne de chaque rang. */
export interface GroupLayout {
  count: number;
  at(i: number): GroupItem;
}

/** Disposition des groupes : un en-tête chacun, suivi de ses messages s'il est déplié. */
export function layoutOf(groups: readonly ReportGroup[], expanded: ReadonlySet<string>): GroupLayout {
  // starts[k] : rang de l'en-tête du groupe k (au plus MAX_GROUPS groupes).
  const starts: number[] = [];
  let count = 0;
  for (const g of groups) {
    starts.push(count);
    count += 1 + (expandable(g) && expanded.has(groupKey(g)) ? g.stored : 0);
  }
  return {
    count,
    at(i) {
      let lo = 0;
      let hi = starts.length - 1;
      while (lo < hi) {
        const mid = (lo + hi + 1) >> 1;
        if ((starts[mid] ?? 0) <= i) lo = mid;
        else hi = mid - 1;
      }
      const offset = i - (starts[lo] ?? 0);
      return offset === 0 ? { kind: "head", group: lo } : { kind: "member", group: lo, row: offset - 1 };
    },
  };
}
