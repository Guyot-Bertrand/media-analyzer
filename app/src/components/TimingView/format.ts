// Écritures de l'onglet Timing : instants, durées, écarts en ms, et textes de chaque code du contrat. Tables
// exhaustives : un code ajouté au contrat ne compile pas sans son texte.
import type { AnalysisWait, BreakCauseName, CadenceSourceName, CadenceView, CurveName, EpisodeView, JobKind, NoSlope, PassState, TimingReason, TimingUnjudged } from "@contract";
import { formatDecimal, formatInt, formatTrimmed } from "../../i18n/format";
import type { UiLocale } from "../../i18n/locale";
import { formatArrival } from "../TransportView/indicators";
import { TICKS_PER_MS, TICKS_PER_S } from "./axis";

export type Translate = (id: string, args?: Record<string, string | number>) => string;

/** Signe moins typographique : `Intl` écrit un trait d'union en français. */
const minus = (s: string): string => s.replace("-", "−");

/**
 * Marge en ms : une décimale, vers zéro comme dans son message (39,97 ms, sous un seuil de 40, ne s'écrit pas
 * 40,0) ; trois sous 0,1 ms, pour ne jamais écrire 0 d'un retard réel.
 */
export function msText(ticks: number, l: UiLocale): string {
  const ms = ticks / TICKS_PER_MS;
  // Sous la microseconde : arrondi de calcul.
  if (Math.abs(ms) < 0.0005) return formatDecimal(0, 1, l);
  if (Math.abs(ms) < 0.1) return minus(formatDecimal(ms, 3, l));
  return minus(formatDecimal(Math.trunc((ticks * 10) / TICKS_PER_MS) / 10, 1, l));
}

/** Écart d'horodatages, à 0,1 ms près : leur pas (11 µs à 90 kHz) n'est pas un écart. */
export function gapText(ticks: number, l: UiLocale): string {
  const tenth = Math.round(ticks / TICKS_PER_MS * 10) / 10;
  const text = minus(formatDecimal(tenth === 0 ? 0 : tenth, 1, l));
  return tenth > 0 ? `+${text}` : text;
}

/** Instant de l'axe : « 00:56:33.200 ». */
export const timeText = (t: number): string => formatArrival(Math.max(0, t));

/** Instant approché, au dixième de seconde : « ≈ 00:56:33.2 ». */
export const aboutText = (t: number): string => `≈ ${timeText(t).slice(0, -2)}`;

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
  not_copied: "timing-why-not-copied",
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
  backlog: "timing-why-backlog",
  no_schedule: "timing-why-no-schedule",
  before_buffering: "timing-why-before-buffering",
  buffering_late: "timing-why-buffering-late",
  hrd_delay: "timing-why-hrd-delay",
  decoding_unit: "timing-why-decoding-unit",
  unknown_size: "timing-why-unknown-size",
  stream_edge: "timing-why-stream-edge",
  sequence_edge: "timing-why-sequence-edge",
  unreadable: "timing-why-unreadable",
  unknown_refs: "timing-why-unknown-refs",
  mixed_delays: "timing-why-mixed-delays",
  removal_late: "timing-why-removal-late",
  level_limit: "timing-why-level-limit",
  nothing_declared: "timing-why-nothing-declared",
  rate_too_high: "timing-why-rate-too-high",
  buffer_too_large: "timing-why-buffer-too-large",
  unknown_schedule: "timing-why-unknown-schedule",
  several_cpbs: "timing-why-several-cpbs",
  no_clock: "timing-why-no-clock",
  extreme: "timing-why-extreme",
  dpb_too_large: "timing-why-dpb-too-large",
  no_rate: "timing-why-no-rate",
  unknown_profile: "timing-why-unknown-profile",
  mpeg1: "timing-why-mpeg1",
  maybe_still: "timing-why-maybe-still",
  no_hrd: "timing-why-no-hrd",
  no_sei: "timing-why-no-sei",
  unknown_fill: "timing-why-unknown-fill",
  start_lost: "timing-why-start-lost",
  capture_start: "timing-why-capture-start",
  before_pmt: "timing-why-before-pmt",
  near_pmt: "timing-why-near-pmt",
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
  decode_mode: { id: "timing-buffers-decode-mode", launch: true },
} as const satisfies Record<AnalysisWait, { id: string; launch: boolean }>;

export const waitText = (wait: AnalysisWait | null | undefined): { id: string; launch: boolean } =>
  wait != null && Object.hasOwn(WAIT_TEXTS, wait) ? WAIT_TEXTS[wait] : { id: "timing-wait-other", launch: true };

const JOB_TEXTS: Partial<Record<JobKind, string>> = {
  transport: "status-job-transport",
  syntax_check: "status-job-syntax_check",
  timing: "status-job-timing",
  buffers: "status-job-buffers",
};

/** Ce qu'attend la passe des buffers ; `null` : la place, dès qu'il y en a. */
export function behindText(kind: JobKind | null | undefined, t: Translate): string {
  if (kind === "index") return t("timing-buffers-behind-index");
  const job = kind == null ? undefined : JOB_TEXTS[kind];
  return job === undefined ? t("timing-buffers-waiting") : t("timing-buffers-behind", { job: t(job) });
}

/** Titre court d'un défaut, et ce que sa pire valeur mesure, si elle se lit seule. */
const EPISODES: Readonly<Record<string, { title: string; value: "margin" | "gap" | "bytes" | "bits" | null }>> = {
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
  "buf-tb-overflow": { title: "timing-ep-tb-overflow", value: "bytes" },
  "buf-mb-overflow": { title: "timing-ep-mb-overflow", value: "bytes" },
  "buf-eb-overflow": { title: "timing-ep-eb-overflow", value: "bytes" },
  "buf-eb-underflow": { title: "timing-ep-eb-underflow", value: "margin" },
  "buf-mb-underflow": { title: "timing-ep-mb-underflow", value: "margin" },
  "buf-tb-not-empty": { title: "timing-ep-tb-not-empty", value: "margin" },
  "buf-mb-not-empty": { title: "timing-ep-mb-not-empty", value: "margin" },
  "buf-delay": { title: "timing-ep-delay", value: "margin" },
  "buf-au-too-large": { title: "timing-ep-au-too-large", value: "bytes" },
  "buf-cpb-overflow": { title: "timing-ep-cpb-overflow", value: "bits" },
  "buf-cpb-underflow": { title: "timing-ep-cpb-underflow", value: "margin" },
  "buf-cpb-initial-delay": { title: "timing-ep-cpb-initial-delay", value: null },
  "buf-cpb-initial-range": { title: "timing-ep-cpb-initial-range", value: null },
  "buf-cpb-initial-alt-range": { title: "timing-ep-cpb-initial-alt-range", value: null },
  "tim-hrd-dts": { title: "timing-ep-hrd-dts", value: "gap" },
  "tim-hrd-pts": { title: "timing-ep-hrd-pts", value: "gap" },
  "tim-hrd-output": { title: "timing-ep-hrd-output", value: "gap" },
  "buf-estimated-underflow": { title: "timing-ep-estimated-underflow", value: "margin" },
  "buf-dpb-overflow": { title: "timing-ep-dpb-overflow", value: null },
  "buf-vbv-overflow": { title: "timing-ep-vbv-overflow", value: "bits" },
  "buf-vbv-underflow": { title: "timing-ep-vbv-underflow", value: "margin" },
  "buf-vbv-rate": { title: "timing-ep-vbv-rate", value: null },
};

export function episodeTitle(e: Pick<EpisodeView, "id">, threshold: number, t: Translate): string {
  const known = EPISODES[e.id];
  return known === undefined ? t("timing-ep-other", { id: e.id }) : t(known.title, { threshold: String(threshold) });
}

/** Pire écart : sous 0,1 ms, ses trois décimales, jamais 0. */
const worstGap = (ticks: number, l: UiLocale): string =>
  Math.abs(ticks) < TICKS_PER_MS / 10 ? `${ticks > 0 ? "+" : ""}${msText(ticks, l)}` : gapText(ticks, l);

function worstText(e: EpisodeView, l: UiLocale, t: Translate): string | null {
  const value = EPISODES[e.id]?.value ?? null;
  switch (value) {
    case null:
      return null;
    case "bytes":
      return t("timing-worst-bytes", { v: formatInt(e.worst, l) });
    case "bits":
      return t("timing-worst-bits", { v: formatInt(e.worst, l) });
    default:
      return t("timing-worst", { v: value === "gap" ? worstGap(e.worst, l) : msText(e.worst, l) });
  }
}

/** Durée, nombre d'images et pire valeur d'un défaut. */
export function episodeMeta(e: EpisodeView, l: UiLocale, t: Translate): string {
  const worst = worstText(e, l, t);
  return [
    ...(e.end > e.start ? [lengthText(e.end - e.start, l, t)] : []),
    t("timing-pictures", { n: e.count, count: formatInt(e.count, l) }),
    ...(worst === null ? [] : [worst]),
  ].join(" · ");
}

/** Règles restées sans jugement, ou jugées en partie, hors des bords normaux d'une capture et des cas sans objet. */
export function gapsOf(list: readonly TimingUnjudged[]): TimingUnjudged[] {
  return list.filter((u) => !u.exempt && !(u.edge && (u.partial || u.rule === "tim-pts-missing")));
}

/** Raison principale, et « surtout » s'il y en a d'autres ; `list` : la principale d'abord. */
function mainWhy(list: readonly TimingUnjudged[], t: Translate): string | null {
  const [main] = list;
  if (main === undefined) return null;
  const why = whyText(main.why, t);
  return list.some((u) => u.why !== main.why) ? t("timing-mainly", { why }) : why;
}

/**
 * Ce qui n'est pas jugé sans rien changer au verdict : images au bord d'une capture, avec leur nombre, et règles sans
 * objet. Une phrase par raison.
 */
export function notesOf(list: readonly TimingUnjudged[], l: UiLocale, t: Translate): string[] {
  const gaps = new Set(gapsOf(list));
  const quiet = list.filter((u) => !gaps.has(u));
  const by = (exempt: boolean): TimingUnjudged[][] => {
    const all = quiet.filter((u) => u.exempt === exempt);
    return [...new Set(all.map((u) => u.why))].map((why) => all.filter((u) => u.why === why));
  };
  return [
    // Plusieurs règles laissent les mêmes images : le plus grand nombre, pas la somme.
    ...by(false).map((us) => {
      const n = Math.max(...us.map((u) => u.count));
      return { n, text: "timing-note-edge", why: us[0]?.why ?? "other" } as const;
    }),
    ...by(true).map((us) => ({ n: new Set(us.map((u) => u.rule)).size, text: "timing-note-exempt", why: us[0]?.why ?? "other" }) as const),
  ].map(({ n, text, why }) => t(text, { n, count: formatInt(n, l), why: whyText(why, t) }));
}

/** Courbes du panneau Dérive ; les autres sont des buffers. */
export type DriftCurve = Extract<CurveName, "margin" | "cadence" | "av">;

/** Défaut qui se voit au panneau Dérive. */
export const isDrift = (e: Pick<EpisodeView, "id">): boolean => e.id.startsWith("tim-") || e.id === "buf-late";

/** Règles qui jugent chaque courbe. */
const RULES_OF: Record<DriftCurve, readonly string[]> = {
  margin: ["tim-margin-low", "buf-late"],
  cadence: ["tim-cadence-drift", "tim-cadence-step"],
  av: ["tim-av-drift"],
};

/** « valeurs incomplètes : raison », d'après les images que ces règles ne jugent pas. */
export function partialWhy(list: readonly TimingUnjudged[], t: Translate): string {
  const why = mainWhy([...list].sort((a, b) => b.count - a.count), t);
  return why === null ? t("timing-partial") : t("timing-partial-why", { why });
}

/** De même, d'une courbe de la dérive. */
export const partialText = (id: DriftCurve, list: readonly TimingUnjudged[], t: Translate): string =>
  partialWhy(list.filter((u) => RULES_OF[id].includes(u.rule)), t);

const NO_SLOPE = {
  unfinished: "timing-slope-stopped",
  unjudged: "timing-slope-unjudged",
  measured: "timing-slope-measured",
  short: "timing-slope-short",
} as const satisfies Record<NoSlope, string>;

/** Pourquoi une courbe n'a pas de pente. */
export function noSlopeText(why: NoSlope | undefined, pass: PassState, t: Translate): string {
  if (pass.type === "running" || pass.type === "waiting") return t("timing-slope-running");
  return t(why !== undefined && Object.hasOwn(NO_SLOPE, why) ? NO_SLOPE[why] : "timing-slope-none");
}

/** « 2 règles non jugées en entier : le contenu est chiffré » ; `null` : tout l'a été. */
export function gapsText(list: readonly TimingUnjudged[], t: Translate): string | null {
  // D'abord la copie incomplète, d'où viennent les pertes autour de ce qui manque, puis une règle restée sans aucun
  // jugement, puis la raison qui touche le plus d'images.
  const copy = (u: TimingUnjudged): number => Number(u.why !== "not_copied");
  const gaps = gapsOf(list).sort((a, b) => copy(a) - copy(b) || Number(a.partial) - Number(b.partial) || b.count - a.count);
  const why = mainWhy(gaps, t);
  return why === null ? null : t("timing-gaps", { n: new Set(gaps.map((u) => u.rule)).size, why });
}

export const CURVES: readonly DriftCurve[] = ["margin", "cadence", "av"];
