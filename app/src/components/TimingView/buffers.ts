// Modèles de buffer de l'onglet Timing : ceux que la passe a pu simuler, les bandes de chacun, les défauts qui s'y
// voient, et l'écriture des remplissages.
import type { CurveInfo, CurveName, EpisodeView, SeriesPoint, TimingUnjudged, TimingView } from "@contract";
import { formatInt } from "../../i18n/format";
import type { UiLocale } from "../../i18n/locale";
import type { DriftCurve, Translate } from "./format";
import { whyText } from "./format";

export type BufferCurve = Exclude<CurveName, DriftCurve>;
export type FillUnit = "bits" | "pct";

/** Courbe d'un buffer, telle que la vue la décrit. */
export interface Band {
  id: BufferCurve;
  info: CurveInfo;
}

export interface BufferModel {
  /** Clé stable : `tstd`, `cpb:nal:0`, `cpb_estimated`, `dpb` ou `vbv`. */
  key: string;
  /** Bandes qui ont une courbe ; vide : le modèle ne s'applique pas, `missing` dit pourquoi. */
  bands: Band[];
  missing: CurveInfo["reason"];
  estimated: boolean;
  /** Taille des images connue à peu près : remplissage estimé, défauts compris, sans être une hypothèse de débit. */
  sizes: boolean;
}

/** Le remplissage de cette courbe est estimé, d'une façon ou de l'autre. */
export const guessed = (c: CurveInfo): boolean => c.estimated || c.sizes_estimated === true;

const isBuffer = (id: CurveName): id is BufferCurve => id !== "margin" && id !== "cadence" && id !== "av";
const TSTD: readonly CurveName[] = ["tb", "mb", "eb"];

const keyOf = (c: CurveInfo): string => {
  if (TSTD.includes(c.id)) return "tstd";
  return c.id === "cpb" ? `cpb:${c.cpb?.vcl === true ? "vcl" : "nal"}:${c.cpb?.index ?? 0}` : c.id;
};

/** Tous les modèles de la vue, dans son ordre. */
export function modelsOf(view: TimingView): BufferModel[] {
  const out = new Map<string, BufferModel>();
  for (const info of view.curves) {
    if (!isBuffer(info.id)) continue;
    const key = keyOf(info);
    const m = out.get(key) ?? { key, bands: [], missing: null, estimated: info.estimated, sizes: info.sizes_estimated === true };
    if (info.available) m.bands.push({ id: info.id, info });
    else m.missing ??= info.reason;
    out.set(key, m);
  }
  return [...out.values()];
}

export const applies = (m: BufferModel): boolean => m.bands.length > 0;

const CURVE_NAMES = { tb: "TB", mb: "MB", eb: "EB", cpb: "CPB", dpb: "DPB", vbv: "VBV" } as const satisfies Record<Exclude<BufferCurve, "cpb_estimated">, string>;
/** Nom d'une bande : le sigle de la norme ; une estimation le dit. */
export const bandName = (id: BufferCurve, t: Translate, sizes = false): string => {
  if (id === "cpb_estimated") return t("timing-model-cpb-estimated");
  return sizes ? t("timing-band-sizes", { name: CURVE_NAMES[id] }) : CURVE_NAMES[id];
};

export function modelName(m: BufferModel, t: Translate): string {
  if (m.key === "tstd") return "T-STD";
  const [id, hrd, index] = m.key.split(":");
  if (id === "cpb") {
    const name = t("timing-model-cpb", { hrd: hrd ?? "nal", index: index ?? "0" });
    return m.sizes ? t("timing-model-sizes", { name }) : name;
  }
  return bandName(id as BufferCurve, t);
}

export const BAND_TIPS = {
  tb: "timing-tb-tip",
  mb: "timing-mb-tip",
  eb: "timing-eb-tip",
  cpb: "timing-cpb-tip",
  cpb_estimated: "timing-cpb-estimated-tip",
  dpb: "timing-dpb-tip",
  vbv: "timing-vbv-tip",
} as const satisfies Record<BufferCurve, string>;

export const modelTip = (m: BufferModel, t: Translate): string => [t(m.key === "tstd" ? "timing-tstd-tip" : BAND_TIPS[m.key.split(":")[0] as BufferCurve]), ...(m.sizes ? [t("timing-sizes-estimated")] : [])].join(" ");

/** « T-STD (raison), CPB NAL · test 0 (raison) » : modèles sans courbe. */
export const missingText = (models: readonly BufferModel[], t: Translate): string =>
  models.flatMap((m) => (applies(m) || m.missing === null ? [] : [`${modelName(m, t)} (${whyText(m.missing, t)})`])).join(", ");

/** Bande où se voit une règle ; `all` : toutes celles du T-STD. */
const RULE_BANDS: Readonly<Record<string, BufferCurve | "all">> = {
  "buf-late": "eb",
  "buf-tb-overflow": "tb",
  "buf-tb-not-empty": "tb",
  "buf-mb-overflow": "mb",
  "buf-mb-underflow": "mb",
  "buf-mb-not-empty": "mb",
  "buf-eb-overflow": "eb",
  "buf-eb-underflow": "eb",
  "buf-au-too-large": "eb",
  "buf-delay": "all",
  "buf-cpb-overflow": "cpb",
  "buf-cpb-underflow": "cpb",
  "buf-cpb-initial-delay": "cpb",
  "buf-cpb-initial-range": "cpb",
  "buf-cpb-initial-alt-range": "cpb",
  "buf-estimated-underflow": "cpb_estimated",
  "buf-dpb-overflow": "dpb",
  "buf-vbv-overflow": "vbv",
  "buf-vbv-underflow": "vbv",
  "buf-vbv-rate": "vbv",
};

const ruleBand = (rule: string): BufferCurve | "all" | null => (Object.hasOwn(RULE_BANDS, rule) ? (RULE_BANDS[rule] ?? null) : null);

/**
 * Le défaut se voit-il dans cette bande ? Le séjour, qui compte les trois buffers, se marque sur EB ; un défaut de
 * CPB, seulement dans ceux qui en ont.
 */
export const isIn = (e: Pick<EpisodeView, "id">, { id, info }: Band): boolean => {
  const at = ruleBand(e.id);
  return (at === id && info.faults !== 0) || (at === "all" && id === "eb");
};
export const isOf = (e: Pick<EpisodeView, "id">, m: BufferModel): boolean => m.bands.some((b) => isIn(e, b));

/** Modèles, autres que `shown`, qui ont des erreurs ou des avertissements. */
export const faultyModels = (models: readonly BufferModel[], shown: BufferModel, episodes: readonly EpisodeView[]): BufferModel[] =>
  models.filter((m) => m.key !== shown.key && episodes.some((e) => e.severity !== "info" && isOf(e, m)));

/** Un défaut de CPB peut venir de plusieurs : la vue ne dit pas duquel. */
export const cpbUnsure = (models: readonly BufferModel[]): boolean => models.filter((m) => m.bands.some((b) => b.id === "cpb" && b.info.faults !== 0)).length > 1;

/**
 * Règles vues sur le T-STD, dont les images laissées de côté ne rendent pas ses courbes partielles : jugées à part, ou
 * par l'analyse de timing (`buf-late`).
 */
const ASIDE: readonly string[] = ["buf-late", "buf-delay", "buf-eb-underflow", "buf-mb-underflow"];
/** Ce qui rend partielles les courbes de `m`, et jamais la cause d'un autre modèle. */
export const modelGaps = (list: readonly TimingUnjudged[], m: BufferModel): TimingUnjudged[] =>
  list.filter((u) => !ASIDE.includes(u.rule) && m.bands.some((b) => ruleBand(u.rule) === b.id));

/** Règles de buffer que la passe juge ; l'image en retard, elle, vient de l'analyse de timing. */
export const bufferGaps = (list: readonly TimingUnjudged[]): TimingUnjudged[] => list.filter((u) => u.rule.startsWith("buf-") && u.rule !== "buf-late");

/**
 * Modèle montré : celui que l'utilisateur a choisi ; sinon le premier en erreur, puis en avertissement, puis le
 * premier. `null` : aucun ne s'applique.
 */
export function shownModel(models: readonly BufferModel[], chosen: string | null, episodes: readonly EpisodeView[]): BufferModel | null {
  const usable = models.filter(applies);
  const faulty = (s: EpisodeView["severity"]): BufferModel | undefined => {
    const found = episodes.filter((e) => e.severity === s);
    return usable.find((m) => found.some((e) => isOf(e, m)));
  };
  return usable.find((m) => m.key === chosen) ?? faulty("error") ?? faulty("warning") ?? usable[0] ?? null;
}

/** Modèle à montrer pour voir `e` ; `null` : celui de l'écran convient, ou aucun ne le montre. */
export function modelFor(e: EpisodeView, models: readonly BufferModel[], now: BufferModel | null): string | null {
  if (now !== null && isOf(e, now)) return null;
  return models.find((m) => isOf(e, m))?.key ?? null;
}

const UNITS = ["bits", "kbit", "Mbit", "Gbit"] as const;

/** Taille ou remplissage en bits, d'un nombre d'octets : « 37,5 Mbit ». */
export function bitsText(bytes: number, l: UiLocale, short = false): string {
  const digits = short ? 1 : 2;
  let v = Math.abs(bytes) * 8;
  let unit = 0;
  const f = 10 ** digits;
  while (Math.round(v * f) / f >= 1000 && unit < UNITS.length - 1) {
    v /= 1000;
    unit++;
  }
  const n = new Intl.NumberFormat(l, { maximumFractionDigits: unit === 0 || (short && v >= 100) ? 0 : digits }).format(v);
  return `${n}\u00a0${UNITS[unit] ?? ""}`;
}

/** Part de la taille : au-dessus de la taille, jamais « 100 % » ; ni 0 ni 100 d'un buffer presque vide ou presque plein. */
export function pctText(v: number, max: number, l: UiLocale, t: Translate): string {
  const pct = (v * 100) / max;
  if (v > 0 && pct < 0.5) return t("timing-pct-low");
  const n = v > max ? Math.max(101, Math.round(pct)) : v < max ? Math.min(99, Math.round(pct)) : 100;
  return t("timing-pct", { n: formatInt(n, l) });
}

/** Écrit un remplissage de la bande ; `short` : graduation, trois chiffres environ : elle doit tenir dans l'axe. */
export function fillText({ info }: Band, v: number, unit: FillUnit, l: UiLocale, t: Translate, short = false): string {
  if (v === 0 && short) return "0";
  if (unit === "pct" && info.max !== null && info.max > 0) return pctText(v, info.max, l, t);
  return info.unit === "pictures" ? formatInt(v, l) : bitsText(v, l, short);
}

/** « taille max : 12 Mbit » ; sa taille peut changer, ou n'être connue qu'à la fin. */
export function sizeText({ info }: Band, l: UiLocale, t: Translate): string {
  const write = (v: number): string => (info.unit === "pictures" ? t("timing-pictures", { n: v, count: formatInt(v, l) }) : bitsText(v, l));
  if (info.max === null) return t("timing-size-pending");
  return info.max_least == null ? t("timing-size", { v: write(info.max) }) : t("timing-size-varies", { min: write(info.max_least), max: write(info.max) });
}

/**
 * Remplissage à l'instant `at` : juste avant le retrait qui a lieu à cet instant, sinon sur le trait entre deux
 * points exacts ; étendue de la tranche s'ils ne le sont pas. `null` : inconnu, ou de part et d'autre d'une rupture.
 */
export function fillAt(points: readonly SeriesPoint[], exact: boolean, at: number): [number, number] | null {
  const same = exact ? points.find((p) => p.t === at) : undefined;
  const i = points.reduce((found, p, n) => (p.t <= at ? n : found), -1);
  const p = same ?? points[i];
  if (p === undefined || p.min === null || p.max === null || p.broken === true) return null;
  const next = points[i + 1];
  if (!exact || same !== undefined || next === undefined || next.max === null) return [p.min, p.max];
  const v = Math.round(p.max + ((next.max - p.max) * (at - p.t)) / (next.t - p.t));
  return [v, v];
}

/** Défauts d'une bande, ceux trop proches pour se distinguer réunis sous le pire. */
export interface Mark {
  at: number;
  /** Rang du pire dans la liste des défauts. */
  worst: number;
  count: number;
}

const RANK = { error: 0, warning: 1, info: 2 } as const;

/** Repères de `list` (rangs croissants dans le temps) dans la fenêtre, à `gap` au moins l'un de l'autre. */
export function marksOf(list: readonly { e: EpisodeView; at: number }[], [from, to]: readonly [number, number], gap: number): Mark[] {
  const out: (Mark & { rank: number })[] = [];
  for (const { e, at } of list) {
    if (e.end < from || e.start >= to) continue;
    const t = Math.max(from, e.start);
    const last = out.at(-1);
    if (last !== undefined && t - last.at < gap) {
      last.count++;
      if (RANK[e.severity] < last.rank) [last.rank, last.worst] = [RANK[e.severity], at];
    } else out.push({ at: t, worst: at, count: 1, rank: RANK[e.severity] });
  }
  return out;
}
