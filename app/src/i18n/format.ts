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

/** Débit en unités décimales (bit/s, kbit/s, Mbit/s, Gbit/s), une décimale au-delà du bit/s. */
export function formatRate(bitsPerSecond: number, l: UiLocale): string {
  const units = ["bit/s", "kbit/s", "Mbit/s", "Gbit/s"] as const;
  let v = bitsPerSecond;
  let i = 0;
  while (Math.abs(v) >= 1000 && i < units.length - 1) {
    v /= 1000;
    i += 1;
  }
  return `${formatDecimal(v, i === 0 ? 0 : 1, l)} ${units[i] ?? ""}`;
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
  let v = n;
  let i = 0;
  while (Math.abs(v) >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  const digits = i === 0 || Math.abs(v) >= 100 ? 0 : Math.abs(v) >= 10 ? 1 : 2;
  return `${formatDecimal(v, digits, l)} ${units[i] ?? ""}`;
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
