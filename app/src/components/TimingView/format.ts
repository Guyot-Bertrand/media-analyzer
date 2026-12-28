// Écritures de l'onglet Timing : instants, durées, écarts en ms, et textes de chaque code du contrat. Tables
// exhaustives : un code ajouté au contrat ne compile pas sans son texte.
import type { AnalysisWait, BreakCauseName, CadenceSourceName, CadenceView, CurveName, EpisodeView, TimingReason, TimingUnjudged } from "@contract";
import { formatDecimal, formatInt, formatTrimmed } from "../../i18n/format";
import type { UiLocale } from "../../i18n/locale";
import { formatArrival } from "../TransportView/indicators";
import { TICKS_PER_MS, TICKS_PER_S } from "./axis";

export type Translate = (id: string, args?: Record<string, string | number>) => string;

/** Signe moins typographique : `Intl` écrit un trait d'union en français. */
const minus = (s: string): string => s.replace("-", "−");

/** Ticks en ms, une décimale ; trois sous 0,1 ms, pour ne jamais écrire 0 d'un retard réel. */
export function msText(ticks: number, l: UiLocale, sign = false): string {
  const ms = ticks / TICKS_PER_MS;
  const small = ms !== 0 && Math.abs(ms) < 0.1;
  // Sous la microseconde : arrondi de calcul.
  const value = Math.abs(ms) < 0.0005 ? 0 : ms;
  const text = minus(formatDecimal(value, small && value !== 0 ? 3 : 1, l));
  return sign && value > 0 ? `+${text}` : text;
}

/** Écart d'horodatages, à 0,1 ms près : leur pas (11 µs à 90 kHz) n'est pas un écart. */
export function gapText(ticks: number, l: UiLocale): string {
  const tenth = Math.round(ticks / TICKS_PER_MS * 10) / 10;
  return msText((tenth === 0 ? 0 : tenth) * TICKS_PER_MS, l, true);
}

/** Instant de l'axe : « 00:56:33.200 ». */
export const timeText = (t: number): string => formatArrival(Math.max(0, t));

/** Durée en secondes, une décimale ; en ms sous une seconde. */
export function lengthText(ticks: number, l: UiLocale, t: Translate): string {
  if (ticks < TICKS_PER_S) return t("timing-ms", { v: formatInt(Math.round(ticks / TICKS_PER_MS), l) });
  return t("timing-s", { v: formatDecimal(ticks / TICKS_PER_S, 1, l) });
}

/** Graduations des valeurs : de 1 ms à 100 s. */
export const MS_INCREMENTS: readonly number[] = [1, 10, 100, 1000, 10_000].flatMap((n) => [n, 2 * n, 5 * n]).concat(100_000).map((ms) => ms * TICKS_PER_MS);

export const axisText = (ticks: number, l: UiLocale): string => minus(formatInt(Math.round(ticks / TICKS_PER_MS), l));

export const WHY_TEXTS = {
  no_arrival: "timing-why-no-arrival",
  no_timestamps: "timing-why-no-timestamps",
  too_few_pictures: "timing-why-too-few-pictures",
  variable_rate: "timing-why-variable-rate",
  no_audio: "timing-why-no-audio",
  unknown_level: "timing-why-unknown-level",
  unknown_rate: "timing-why-unknown-rate",
  encrypted: "timing-why-encrypted",
  loss: "timing-why-loss",
  damaged: "timing-why-damaged",
  before_access: "timing-why-before-access",
  access_late: "timing-why-access-late",
  before_pcr: "timing-why-before-pcr",
  after_last_pcr: "timing-why-after-last-pcr",
  pcr_absent: "timing-why-pcr-absent",
  clock_break: "timing-why-clock-break",
  too_many_segments: "timing-why-too-many-segments",
  no_stamp: "timing-why-no-stamp",
  unknown_duration: "timing-why-unknown-duration",
  unknown_byte: "timing-why-unknown-byte",
  second_field: "timing-why-second-field",
  picture24h: "timing-why-picture-24h",
  low_delay: "timing-why-low-delay",
  trick_mode: "timing-why-trick-mode",
  other: "timing-why-other",
} as const satisfies Record<TimingReason, string>;

/** Raison en une proposition ; une raison que cette version ne connaît pas a le texte d'`other`. */
export const whyText = (why: TimingReason, t: Translate): string => t(Object.hasOwn(WHY_TEXTS, why) ? WHY_TEXTS[why] : WHY_TEXTS.other);

const BREAK_TEXTS = {
  pcr_discontinuity: "timing-break-pcr-discontinuity",
  pcr_pid: "timing-break-pcr-pid",
  pcr_anomaly: "timing-break-pcr-anomaly",
  pts_discontinuity: "timing-break-pts-discontinuity",
  loss: "timing-break-loss",
  period: "timing-break-period",
  init: "timing-break-init",
  other: "timing-break-other",
} as const satisfies Record<BreakCauseName, string>;

export const breakText = (cause: BreakCauseName, t: Translate): string => t(Object.hasOwn(BREAK_TEXTS, cause) ? BREAK_TEXTS[cause] : BREAK_TEXTS.other);

const SOURCE_TEXTS = {
  declared: "timing-cadence-declared",
  recognised: "timing-cadence-recognised",
  measured: "timing-cadence-measured",
} as const satisfies Record<CadenceSourceName, string>;

export const rateText = (c: CadenceView, l: UiLocale): string => (c.den === 0 ? "—" : formatTrimmed(c.num / c.den, l));

/** Cadence de référence en une phrase : sa valeur, d'où elle vient, ce qu'elle laisse de côté. */
export function cadenceText(c: CadenceView, l: UiLocale, t: Translate): string {
  const out = [t(SOURCE_TEXTS[c.source], { rate: rateText(c, l) })];
  if (c.varies) out.push(t("timing-cadence-varies"));
  return out.join(" ");
}

/** Raison d'une analyse pas lancée, et si une demande la lance. */
export const WAIT_TEXTS = {
  remote_media: { id: "timing-wait-remote-media", launch: true },
  on_demand: { id: "timing-wait-on-demand", launch: true },
  software_decoding: { id: "timing-wait-other", launch: true },
  conformance_off: { id: "timing-wait-other", launch: true },
  no_rule: { id: "timing-wait-other", launch: true },
  index_incomplete: { id: "timing-wait-index-incomplete", launch: false },
} as const satisfies Record<AnalysisWait, { id: string; launch: boolean }>;

export const waitText = (wait: AnalysisWait | null | undefined): { id: string; launch: boolean } =>
  wait != null && Object.hasOwn(WAIT_TEXTS, wait) ? WAIT_TEXTS[wait] : { id: "timing-wait-other", launch: true };

/** Titre court d'un défaut, et si sa pire valeur est un écart en ms qui se lit. */
const EPISODES: Readonly<Record<string, { title: string; value: "margin" | "gap" | null }>> = {
  "tim-margin-low": { title: "timing-ep-margin-low", value: "margin" },
  "tim-pts-before-dts": { title: "timing-ep-pts-before-dts", value: "gap" },
  "tim-dts-not-increasing": { title: "timing-ep-dts-not-increasing", value: "gap" },
  "tim-dts-without-pts": { title: "timing-ep-dts-without-pts", value: null },
  "tim-dts-redundant": { title: "timing-ep-dts-redundant", value: null },
  "tim-pts-missing": { title: "timing-ep-pts-missing", value: null },
  "tim-cadence-drift": { title: "timing-ep-cadence-drift", value: "gap" },
  "tim-cadence-step": { title: "timing-ep-cadence-step", value: "gap" },
  "tim-av-drift": { title: "timing-ep-av-drift", value: "gap" },
  "buf-late": { title: "timing-ep-late", value: "margin" },
};

export function episodeTitle(e: Pick<EpisodeView, "id">, threshold: number, t: Translate): string {
  const known = EPISODES[e.id];
  return known === undefined ? t("timing-ep-other", { id: e.id }) : t(known.title, { threshold: String(threshold) });
}

/** Durée, nombre d'images et pire valeur d'un défaut. */
export function episodeMeta(e: EpisodeView, l: UiLocale, t: Translate): string {
  const value = EPISODES[e.id]?.value ?? null;
  return [
    ...(e.end > e.start ? [lengthText(e.end - e.start, l, t)] : []),
    t("timing-pictures", { n: e.count, count: formatInt(e.count, l) }),
    ...(value === null ? [] : [t("timing-worst", { v: msText(e.worst, l, value === "gap") })]),
  ].join(" · ");
}

/** Règles restées sans jugement, ou jugées en partie, hors des bords normaux d'une capture et des cas sans objet. */
export function gapsOf(list: readonly TimingUnjudged[]): TimingUnjudged[] {
  return list.filter((u) => !u.exempt && !(u.edge && (u.partial || u.rule === "tim-pts-missing")));
}

/** « 2 règles non jugées en entier : des paquets sont perdus » ; `null` : tout l'a été. */
export function gapsText(list: readonly TimingUnjudged[], t: Translate): string | null {
  const gaps = gapsOf(list);
  // D'abord une règle restée sans aucun jugement, puis la raison qui touche le plus d'images.
  const main = [...gaps].sort((a, b) => Number(a.partial) - Number(b.partial) || b.count - a.count)[0];
  if (main === undefined) return null;
  return t("timing-gaps", { n: new Set(gaps.map((u) => u.rule)).size, why: whyText(main.why, t) });
}

export const CURVES: readonly CurveName[] = ["margin", "cadence", "av"];
