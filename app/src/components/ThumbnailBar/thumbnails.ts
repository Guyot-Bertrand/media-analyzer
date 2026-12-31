// Barre de vignettes (Thumbnails.dc.html) : nombre de vignettes selon la largeur, fenêtre centrée
// sur l'image courante, étiquettes des unités de paramètres, taille des vignettes demandées.
import type { ParamSetName } from "@contract";
import { NARROW_WIDTH } from "../AppShell/layout";

/**
 * Attente sans navigation (pas, saut, cran de molette) avant de demander les vignettes : constante
 * partagée de NAV.THUMB.04 (spec 2026-12-15 §2).
 */
export const NAV_IDLE_MS = 150;

/** Attente la plus longue de l'image courante avant de compter `NAV_IDLE_MS` : jamais peinte ni refusée. */
export const NAV_PAINT_MAX_MS = 2_000;
/** Vignettes au plus (NAV.THUMB.01 : 7 à 11 autour de l'image courante). */
export const MAX_THUMBNAILS_SHOWN = 11;
/** Largeur minimale d'une vignette et écart entre deux (maquette : `flex: 1 1 0`, écart 6 px). */
const CARD_MIN = 128;
const CARD_GAP = 6;
/** Bord de la barre (10 px de chaque côté), groupes de boutons (3 × 30 px + 2 × 2 px), écarts (8 px). */
const BAR_PADDING = 20;
const NAV_GROUP = 3 * 30 + 2 * 2;
const GROUP_GAP = 8;
/** Colonne « Aller à » et modes : 196 px, 150 px sur un écran étroit (maquette Portable). */
export function sideWidth(widthPx: number): number {
  return widthPx < NARROW_WIDTH ? 150 : 196;
}
/** Hauteur de l'image d'une vignette : 56 px, 40 px sur un écran étroit. */
export function imageHeight(widthPx: number): number {
  return widthPx < NARROW_WIDTH ? 40 : 56;
}

/** Nombre de vignettes qui tiennent dans une barre de `widthPx` px (1920 ⇒ 11, 1366 ⇒ 7). */
export function thumbnailCount(widthPx: number): number {
  const room = widthPx - BAR_PADDING - 2 * NAV_GROUP - sideWidth(widthPx) - 3 * GROUP_GAP;
  const n = Math.floor((room + CARD_GAP) / (CARD_MIN + CARD_GAP));
  return Math.min(MAX_THUMBNAILS_SHOWN, Math.max(1, n));
}

/** Première image (mode « toutes ») d'une fenêtre de `count` images centrée sur `current`. */
export function windowStart(current: number, count: number, published: number): number {
  const start = current - Math.floor(count / 2);
  return Math.max(0, Math.min(start, published - count));
}

/** Étiquettes normatives des unités de paramètres (NAV.THUMB.02) ; AUD et extension omis. */
const TAGS: Partial<Record<ParamSetName, string>> = {
  vps: "VPS",
  sps: "SPS",
  pps: "PPS",
  sei: "SEI",
  seq_header: "SH",
  gop_header: "GH",
};

export function paramTags(sets: readonly ParamSetName[]): string[] {
  return sets.flatMap((s) => {
    const tag = TAGS[s];
    return tag === undefined ? [] : [tag];
  });
}

/** Taille demandée au moteur pour une vignette de `height` px (largeur et hauteur paires). */
export function thumbnailOut(height: number, aspect: number): { width: number; height: number } {
  const even = (v: number): number => Math.max(2, 2 * Math.round(v / 2));
  return { width: even(height * aspect), height: even(height) };
}
