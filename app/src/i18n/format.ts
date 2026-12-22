// Formats de nombres, débits, tailles et dates selon la langue de l'interface (I18N.FORMAT.01) :
// virgule décimale et espace fine des milliers en français. Les exports restent au format machine
// (ils ne passent pas par ces fonctions).
import type { UiLocale } from "./locale";

const cache = new Map<string, Intl.NumberFormat>();

/** Format de nombre à `digits` décimales fixes (mis en cache par langue et précision). */
function numberFormat(l: UiLocale, digits: number): Intl.NumberFormat {
  const key = `${l}:${digits}`;
  let f = cache.get(key);
  if (f === undefined) {
    f = new Intl.NumberFormat(l, { minimumFractionDigits: digits, maximumFractionDigits: digits });
    cache.set(key, f);
  }
  return f;
}

/** Entier avec séparateur des milliers : « 4 016 901 624 » (fr), « 4,016,901,624 » (en). */
export function formatInt(n: number, l: UiLocale): string {
  return numberFormat(l, 0).format(n);
}

/** Nombre à `digits` décimales fixes : « 25,00 » (fr), « 25.00 » (en). */
export function formatDecimal(n: number, digits: number, l: UiLocale): string {
  return numberFormat(l, digits).format(n);
}

/** Nombre à 2 décimales au plus, sans zéros inutiles : « 25 », « 29,97 » (fr), « 29.97 » (en). */
export function formatTrimmed(n: number, l: UiLocale): string {
  const key = `${l}:trim2`;
  let f = cache.get(key);
  if (f === undefined) {
    f = new Intl.NumberFormat(l, { minimumFractionDigits: 0, maximumFractionDigits: 2 });
    cache.set(key, f);
  }
  return f.format(n);
}

/** `v` arrondi à `digits` décimales (comme l'affichera `Intl.NumberFormat`). */
function rounded(v: number, digits: number): number {
  const f = 10 ** digits;
  return Math.round(Math.abs(v) * f) / f;
}

/**
 * Valeur et rang d'unité de `n` en multiples de `base`, l'unité étant choisie après arrondi (pas
 * de « 1 024 Ko » ni de « 1 000,0 kbit/s ») ; `digitsFor` donne les décimales d'une valeur.
 */
function scaled(
  n: number,
  base: number,
  units: number,
  digitsFor: (v: number, unit: number) => number,
): { v: number; unit: number; digits: number } {
  let v = n;
  let unit = 0;
  for (;;) {
    let digits = digitsFor(Math.abs(v), unit);
    // L'arrondi peut faire passer un seuil de précision (99,996 ⇒ 100,0) : on recalcule.
    digits = Math.min(digits, digitsFor(rounded(v, digits), unit));
    if (rounded(v, digits) < base || unit === units - 1) return { v, unit, digits };
    v /= base;
    unit += 1;
  }
}

const RATE_UNITS = ["bit/s", "kbit/s", "Mbit/s", "Gbit/s"] as const;

/** Débit en unités décimales (bit/s, kbit/s, Mbit/s, Gbit/s), une décimale au-delà du bit/s. */
export function formatRate(bitsPerSecond: number, l: UiLocale): string {
  const s = scaled(bitsPerSecond, 1000, RATE_UNITS.length, (_, unit) => (unit === 0 ? 0 : 1));
  return `${formatDecimal(s.v, s.digits, l)} ${RATE_UNITS[s.unit] ?? ""}`;
}

const BYTE_UNITS: Record<UiLocale, readonly string[]> = {
  fr: ["o", "Ko", "Mo", "Go", "To"],
  en: ["B", "KB", "MB", "GB", "TB"],
};

/**
 * Taille en multiples de 1024 à trois chiffres significatifs, unités de la langue :
 * « 4,02 Go » (fr), « 4.02 GB » (en), « 612 Mo », « 188 o ».
 */
export function formatBytes(n: number, l: UiLocale): string {
  const units = BYTE_UNITS[l];
  const s = scaled(n, 1024, units.length, (v, unit) =>
    unit === 0 || v >= 100 ? 0 : v >= 10 ? 1 : 2,
  );
  return `${formatDecimal(s.v, s.digits, l)} ${units[s.unit] ?? ""}`;
}

const IEC_UNITS: Record<UiLocale, readonly [string, string]> = {
  fr: ["Mio", "Gio"],
  en: ["MiB", "GiB"],
};

const MIB = 1024 * 1024;

/**
 * Taille en mébioctets ou gibioctets (place de l'espace de travail, WORK.MAX.01), trois chiffres
 * significatifs au plus, sans zéros inutiles, espace insécable avant l'unité : « 3,8 Gio »,
 * « 20 Gio », « 612 Mio », « 0,25 Mio » (fr) ; « 3.8 GiB » (en). Gio dès que la valeur arrondie
 * atteint 1 024 Mio.
 */
export function formatIec(n: number, l: UiLocale): string {
  const [mib, gib] = IEC_UNITS[l];
  const s = scaled(n / MIB, 1024, 2, (v) => (v >= 100 ? 0 : v >= 10 ? 1 : 2));
  const key = `${l}:upto${s.digits}`;
  let f = cache.get(key);
  if (f === undefined) {
    f = new Intl.NumberFormat(l, { minimumFractionDigits: 0, maximumFractionDigits: s.digits });
    cache.set(key, f);
  }
  return `${f.format(s.v)}\u00a0${s.unit === 0 ? mib : gib}`;
}

const dateFormats = new Map<UiLocale, Intl.DateTimeFormat>();

/** Date et heure locales (24 h) : « 13/12/2026 14:05 » (fr), « 12/13/2026, 14:05 » (en). */
export function formatDate(ms: number, l: UiLocale): string {
  let f = dateFormats.get(l);
  if (f === undefined) {
    f = new Intl.DateTimeFormat(l === "fr" ? "fr-FR" : "en-US", {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    dateFormats.set(l, f);
  }
  return f.format(ms);
}
