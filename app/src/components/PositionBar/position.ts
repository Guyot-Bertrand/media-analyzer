// Géométrie de la barre de position (Thumbnails.dc.html, Indexation.dc.html) : la barre représente
// le fichier entier ; sa partie indexée (`bytes_done / bytes_total`, toute la barre une fois l'index
// complet) porte les images publiées, réparties régulièrement ; le reste est hachuré et non
// cliquable (NAV.BAR.02). Les repères des messages se placent à leur octet dans le fichier
// (NAV.BAR.01), regroupés quand ils tombent au même endroit.
import type { Severity } from "@contract";

/**
 * Image la plus proche du point `x` d'une barre de `width` px dont la part `indexedFraction` porte
 * `total` images publiées ; `null` dans la partie hachurée (non indexée) ou sans image.
 */
export function positionToFrame(
  x: number,
  width: number,
  indexedFraction: number,
  total: number,
): number | null {
  if (width <= 0 || total <= 0 || indexedFraction <= 0) return null;
  const f = Math.max(0, x / width);
  if (f > indexedFraction) return null;
  const pres = Math.round((Math.min(f, indexedFraction) / indexedFraction) * (total - 1));
  return Math.min(total - 1, Math.max(0, pres));
}

/** Position (fraction de la barre) de l'image `presIdx` : inverse de `positionToFrame`. */
export function frameToPosition(presIdx: number, indexedFraction: number, total: number): number {
  if (total <= 1) return 0;
  return (Math.min(presIdx, total - 1) / (total - 1)) * indexedFraction;
}

/** Message d'erreur ou d'avertissement à placer sur la barre. */
export interface MarkerSource {
  seq: number;
  severity: Severity;
  offset: number | null;
}

/** Repère : messages tombés au même endroit, leur gravité la plus haute et le premier d'entre eux. */
export interface MarkerBucket {
  /** Position dans le fichier, de 0 à 1. */
  fraction: number;
  severity: "error" | "warning";
  /** Messages du repère, dont les erreurs. */
  count: number;
  errors: number;
  /** Message où mène le repère : le plus ancien de sa gravité. */
  seq: number;
}

/** Repères par 1/2000 de la barre (moins d'un pixel en 1920 px) : un par endroit. */
const BUCKETS = 2000;

/** Cases des marques OTT demandées au moteur (`ott_marks`) : celles des repères des messages. */
export const MARK_BUCKETS = BUCKETS;

/** Repères des messages d'un fichier de `size` octets, par position croissante. */
export function markerBuckets(rows: readonly MarkerSource[], size: number): MarkerBucket[] {
  if (size <= 0) return [];
  const byKey = new Map<number, MarkerBucket>();
  for (const r of rows) {
    if (r.offset === null || (r.severity !== "error" && r.severity !== "warning")) continue;
    const fraction = Math.min(1, Math.max(0, r.offset / size));
    const key = Math.round(fraction * BUCKETS);
    const b = byKey.get(key);
    if (b === undefined) {
      byKey.set(key, { fraction: key / BUCKETS, severity: r.severity, count: 1, errors: r.severity === "error" ? 1 : 0, seq: r.seq });
      continue;
    }
    b.count += 1;
    if (r.severity === "error") b.errors += 1;
    if (r.severity === "error" && b.severity === "warning") {
      b.severity = "error";
      b.seq = r.seq;
    } else if (r.severity === b.severity && r.seq < b.seq) {
      b.seq = r.seq;
    }
  }
  return [...byKey.values()].sort((a, b) => a.fraction - b.fraction);
}

/**
 * Texte de chaque repère (clé : `MarkerBucket.seq`), construit une fois par repère : `label` est
 * appelée avec le message du repère et le nombre de messages qu'il regroupe. Message absent de
 * `rows` : texte vide.
 */
export function markerLabels<R extends { seq: number }>(
  markers: readonly MarkerBucket[],
  rows: readonly R[],
  label: (row: R, count: number) => string,
): ReadonlyMap<number, string> {
  const wanted = new Set(markers.map((m) => m.seq));
  const bySeq = new Map<number, R>();
  for (const r of rows) {
    if (wanted.has(r.seq) && !bySeq.has(r.seq)) bySeq.set(r.seq, r);
  }
  const out = new Map<number, string>();
  for (const m of markers) {
    const row = bySeq.get(m.seq);
    out.set(m.seq, row === undefined ? "" : label(row, m.count));
  }
  return out;
}

/**
 * Cases (sur `MARK_BUCKETS`) des limites de segment à dessiner, sans doublon et croissantes : le
 * dessin reste borné quel que soit le nombre de segments (deux limites dans la même case n'en font
 * qu'un trait).
 */
export function boundaryCases(boundaries: readonly number[]): number[] {
  const out: number[] = [];
  for (const b of boundaries) {
    const key = Math.round(Math.min(1, Math.max(0, b)) * BUCKETS);
    if (out.at(-1) !== key) out.push(key);
  }
  return out;
}

/**
 * Limite la plus proche de la position `f` (fraction de la barre) dans `boundaries` (croissantes),
 * par dichotomie ; `null` sans limite. Rend son rang dans la liste et sa position.
 */
export function nearestBoundary(boundaries: readonly number[], f: number): { index: number; fraction: number } | null {
  if (boundaries.length === 0) return null;
  let lo = 0;
  let hi = boundaries.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if ((boundaries[mid] ?? 0) < f) lo = mid + 1;
    else hi = mid;
  }
  const after = boundaries[lo] ?? 0;
  const before = lo > 0 ? (boundaries[lo - 1] ?? 0) : null;
  if (before !== null && Math.abs(f - before) <= Math.abs(after - f)) return { index: lo - 1, fraction: before };
  return { index: lo, fraction: after };
}
