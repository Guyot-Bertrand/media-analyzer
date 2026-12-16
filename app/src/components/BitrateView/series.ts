// Série du graphe des débits (`bitrate_series`) vue par l'interface : instants des tranches,
// point sous un instant, série ramenée par le moteur, empilement des débits pour le dessin et
// image d'un instant du graphe. Rien n'est analysé ici : les débits, les tranches et l'image de
// chaque point (`SeriesPointView.frame`, image qui contient son premier paquet) sont ceux du
// moteur ; l'empilement n'est que la géométrie du graphe (la courbe du total reste `total_bps`).
import type { FramesWindow, BitrateSeries, SeriesPointView } from "@contract";

/** Durée d'une tranche de la série (contrat : tranches de 100 ms d'arrivée). */
const SLICE_S = 0.1;

/** Instant d'arrivée (s) du début de la tranche `slice`. */
export function sliceSeconds(slice: number): number {
  return slice * SLICE_S;
}

/**
 * Indice du point le plus proche de l'instant `t` (s d'arrivée), mesuré au début de ses tranches
 * (là où le graphe le place) ; `-1` sans point.
 */
export function pointAt(t: number, points: readonly SeriesPointView[]): number {
  let best = -1;
  let gap = Number.POSITIVE_INFINITY;
  for (const [i, p] of points.entries()) {
    const d = Math.abs(t - sliceSeconds(p.slice_from));
    if (d < gap) {
      gap = d;
      best = i;
    }
  }
  return best;
}

/**
 * Image (`pres_idx`) la plus proche de l'instant `t` du graphe (s d'arrivée) : celle que le moteur
 * a située pour le point sous `t` (image qui contient son premier paquet) ; à défaut (point avant
 * la première image), celle du point le plus proche qui en a une ; ramenée aux images publiées de
 * la piste (`frames` : sa fenêtre, ou le nombre d'images publiées). `-1` : aucune image (aucun
 * point situé, piste sans image publiée, ou point sous `t` dont l'image n'est pas encore connue,
 * `frame_pending` : jamais une autre image à sa place).
 */
export function timeToFrame(t: number, series: BitrateSeries, frames: FramesWindow | number): number {
  const published = typeof frames === "number" ? frames : frames.published;
  const points = series.points;
  const at = pointAt(t, points);
  if (at < 0 || published <= 0 || points[at]?.frame_pending === true) return -1;
  for (let d = 0; d < points.length; d++) {
    for (const i of d === 0 ? [at] : [at - d, at + d]) {
      const pres = points[i]?.frame?.pres_idx;
      if (pres !== undefined && pres !== null) return Math.min(pres, published - 1);
    }
  }
  return -1;
}

/** Série ramenée par le moteur (`MAX_SERIES_POINTS`) : un point au moins couvre plusieurs tranches. */
export function isReduced(points: readonly SeriesPointView[]): boolean {
  return points.some((p) => p.slice_to - p.slice_from > 1);
}

/**
 * Bornes hautes des bandes empilées, une par PID dans l'ordre du moteur : la bande `k` va de la
 * borne `k − 1` (0 pour la première) à la borne `k`. Géométrie du dessin seulement.
 */
export function stacked(points: readonly SeriesPointView[]): number[][] {
  const count = points[0]?.bps.length ?? 0;
  const bands: number[][] = Array.from({ length: count }, () => []);
  for (const p of points) {
    let top = 0;
    for (const [k, b] of p.bps.entries()) {
      top += b.bps;
      bands[k]?.push(top);
    }
  }
  return bands;
}

/**
 * Instant d'arrivée (s) d'un paquet sur le graphe : début de la tranche du point qui le contient
 * (dernier point dont le premier paquet n'est pas après lui), là où le graphe place ce point.
 * Un paquet avant le premier point (paquets sans date, début de fichier) est ramené au bord
 * gauche. `null` : série vide, ou paquet après le dernier point alors que l'analyse n'est pas
 * finie et que la série s'arrête plus tôt.
 */
export function packetArrival(packet: number, series: BitrateSeries): number | null {
  const points = series.points;
  const first = points[0];
  const last = points[points.length - 1];
  if (first === undefined || last === undefined) return null;
  if (packet < first.packet) return sliceSeconds(first.slice_from);
  if (packet > last.packet && series.analysis?.state !== "complete") return null;
  let lo = 0;
  let hi = points.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if ((points[mid]?.packet ?? 0) <= packet) lo = mid;
    else hi = mid - 1;
  }
  const at = points[lo];
  return at === undefined ? null : sliceSeconds(at.slice_from);
}
