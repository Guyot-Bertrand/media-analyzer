// Écritures de la vue Débits : débits du tableau en Mbit/s, parts du moteur en pour cent,
// instants d'arrivée de l'axe et de l'étiquette du point actif.
import { formatDecimal } from "../../i18n/format";
import { formatArrival } from "../TransportView/indicators";

export type L = "fr" | "en";

/** Ticks de l'horloge d'arrivée par seconde (27 MHz). */
export const TICKS_PER_SECOND = 27_000_000;

/** Débit en Mbit/s à deux décimales (tableau), « — » s'il est inconnu. */
export function mbps(bps: number | null, l: L): string {
  return bps === null ? "—" : formatDecimal(bps / 1e6, 2, l);
}

/** Part (0 à 1, du moteur) en pour cent à une décimale. */
export function sharePercent(share: number, l: L): string {
  return `${formatDecimal(share * 100, 1, l)}\u202f%`;
}

/** Instant d'arrivée (s) sur l'axe : « mm:ss.s » sous la minute d'étendue, sinon « hh:mm:ss ». */
export function clock(s: number, span: number): string {
  const full = formatArrival(Math.round(s * TICKS_PER_SECOND));
  return span < 60 ? full.slice(3, 10) : full.slice(0, 8);
}


/** Instant d'arrivée (s) écrit « hh:mm:ss.mmm ». */
export function arrivalText(s: number): string {
  return formatArrival(Math.round(s * TICKS_PER_SECOND));
}
