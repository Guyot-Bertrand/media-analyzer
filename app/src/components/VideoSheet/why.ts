// Pourquoi une règle n'a pas jugé une ligne de la fiche : texte court (cellule du verdict) et phrase
// entière (infobulle), par raison du contrat. Table exhaustive : une raison ajoutée ne compile pas sans
// ses textes.
import type { RuleFamilyName, SheetRow, UnjudgedReason, UnjudgedRule } from "@contract";

/** Clés Fluent d'une raison. */
interface WhyText {
  short: string;
  long: string;
}

export const WHY_TEXTS = {
  no_limits: { short: "sheet-why-no-limits", long: "sheet-why-no-limits-long" },
  no_rate: { short: "sheet-why-no-rate", long: "sheet-why-no-rate-long" },
  no_clock: { short: "sheet-why-no-clock", long: "sheet-why-no-clock-long" },
  unplaced: { short: "sheet-why-unplaced", long: "sheet-why-unplaced-long" },
  too_short: { short: "sheet-why-too-short", long: "sheet-why-too-short-long" },
  margin: { short: "sheet-why-margin", long: "sheet-why-margin-long" },
  sets_lost: { short: "sheet-why-sets-lost", long: "sheet-why-sets-lost-long" },
  boundaries: { short: "sheet-why-boundaries", long: "sheet-why-boundaries-long" },
  pmt_changed: { short: "sheet-why-pmt-changed", long: "sheet-why-pmt-changed-long" },
  no_descriptor: { short: "sheet-why-no-descriptor", long: "sheet-why-no-descriptor-long" },
  sub_layers: { short: "sheet-why-sub-layers", long: "sheet-why-sub-layers-long" },
  undecided: { short: "sheet-why-undecided", long: "sheet-why-undecided-long" },
  smaller_picture: { short: "sheet-why-smaller-picture", long: "sheet-why-smaller-picture-long" },
  out_of_scope: { short: "sheet-why-out-of-scope", long: "sheet-why-out-of-scope-long" },
  no_access_point: { short: "sheet-why-no-access-point", long: "sheet-why-no-access-point-long" },
  no_indicator: { short: "sheet-why-no-indicator", long: "sheet-why-no-indicator-long" },
  hlg_or_sdr: { short: "sheet-why-hlg-or-sdr", long: "sheet-why-hlg-or-sdr-long" },
  still_pictures: { short: "sheet-why-still-pictures", long: "sheet-why-still-pictures-long" },
  not_compared: { short: "sheet-why-not-compared", long: "sheet-why-not-compared-long" },
  uncomparable: { short: "sheet-why-uncomparable", long: "sheet-why-uncomparable-long" },
  au_skipped: { short: "sheet-why-au-skipped", long: "sheet-why-au-skipped-long" },
  au_cut: { short: "sheet-why-au-cut", long: "sheet-why-au-cut-long" },
  sequences_cut: { short: "sheet-why-sequences-cut", long: "sheet-why-sequences-cut-long" },
  no_facts: { short: "sheet-why-no-facts", long: "sheet-why-no-facts-long" },
  damaged: { short: "sheet-why-damaged", long: "sheet-why-damaged-long" },
  segment_unreachable: { short: "sheet-why-segment-unreachable", long: "sheet-why-segment-unreachable-long" },
  encrypted: { short: "sheet-why-encrypted", long: "sheet-why-encrypted-long" },
  profile_unjudged: { short: "sheet-why-profile-unjudged", long: "sheet-why-profile-unjudged-long" },
  start_lost: { short: "sheet-why-start-lost", long: "sheet-why-start-lost-long" },
  capture_start: { short: "sheet-why-capture-start", long: "sheet-why-capture-start-long" },
  before_pmt: { short: "sheet-why-before-pmt", long: "sheet-why-before-pmt-long" },
  near_pmt: { short: "sheet-why-near-pmt", long: "sheet-why-near-pmt-long" },
  before_access: { short: "sheet-why-before-access", long: "sheet-why-before-access-long" },
  disabled: { short: "sheet-why-disabled", long: "sheet-why-disabled-long" },
  other: { short: "sheet-why-other", long: "sheet-why-other-long" },
} as const satisfies Record<UnjudgedReason, WhyText>;

/** Bords normaux de la capture, dits en toutes lettres dans le résumé, sans effet sur le verdict. */
export const EDGE_TEXTS = {
  capture_start: "sheet-capture-start",
  near_pmt: "sheet-near-pmt",
  before_access: "sheet-before-access",
} as const satisfies Partial<Record<UnjudgedReason, string>>;

/** Sous-familles de conformité, par leur nom dans les réglages. */
export type RuleFamily = RuleFamilyName;

/** Règles d'une sous-famille, dans une phrase. */
export const FAMILY_TEXTS = {
  order: "sheet-rules-order",
  profile: "sheet-rules-profile",
  level: "sheet-rules-level",
  output: "sheet-rules-output",
  systems: "sheet-rules-systems",
  dvb: "sheet-rules-dvb",
  hdr: "sheet-rules-hdr",
} as const satisfies Record<RuleFamily, string>;

/** Début de l'identifiant des règles d'une sous-famille. */
const PREFIXES = {
  "vid-order-": "order",
  "vid-profile-": "profile",
  "vid-level-": "level",
  "vid-output-": "output",
  "vid-sys-": "systems",
  "vid-dvb-": "dvb",
  "vid-hdr-": "hdr",
} as const satisfies Record<string, RuleFamily>;

export type Translate = (id: string, args?: Record<string, string | number>) => string;

/** Sous-famille d'une règle ; `null` : règle de syntaxe, jugée si une sous-famille au moins l'est. */
export function familyOf(rule: string | null): RuleFamily | null {
  return Object.entries(PREFIXES).find(([prefix]) => rule?.startsWith(prefix) === true)?.[1] ?? null;
}

function familyId(rule: string | null): string {
  const family = familyOf(rule);
  return family === null ? "sheet-rules-all" : FAMILY_TEXTS[family];
}

/** Règle DVB coupée dans les réglages, ce qu'elles sont par défaut. */
export function isDvbOff(u: UnjudgedRule): boolean {
  return u.why === "disabled" && familyOf(u.rule) === "dvb";
}

/** Texte d'une raison ; une raison que cette version ne connaît pas a celui d'`other`. */
function textsOf(why: UnjudgedReason): WhyText {
  return Object.hasOwn(WHY_TEXTS, why) ? WHY_TEXTS[why] : WHY_TEXTS.other;
}

/**
 * Raison à montrer dans la cellule : d'abord une règle restée sans aucun jugement, puis une règle
 * jugée sur une partie des images ; à défaut, les règles DVB coupées ou sans rien à comparer, puis le
 * descripteur absent, qui est permis. `null` : aucune règle ne juge la ligne.
 */
export function mainReason(row: SheetRow): UnjudgedRule | null {
  const weight = (u: UnjudgedRule): number => (u.why === "no_descriptor" ? 3 : isDvbOff(u) || u.why === "not_compared" ? 2 : u.partial ? 1 : 0);
  let best: UnjudgedRule | null = null;
  for (const u of row.unjudged) if (best === null || weight(u) < weight(best)) best = u;
  return best;
}

/**
 * La raison retire quelque chose au contrôle : ni descripteur facultatif, ni règle qui n'avait rien à comparer,
 * ni règles coupées par l'utilisateur, ni bord normal de la capture.
 */
export function isRealGap(u: UnjudgedRule): boolean {
  return u.why !== "no_descriptor" && u.why !== "not_compared" && u.why !== "disabled" && !Object.hasOwn(EDGE_TEXTS, u.why);
}

/** Raison en quelques mots. */
export function shortReason(u: UnjudgedRule, t: Translate): string {
  const why = t(textsOf(u.why).short, { rules: t(familyId(u.rule)) });
  return u.partial ? t("sheet-why-partial", { why }) : why;
}

/**
 * Raisons d'une ligne en phrases, sans redite. `since` : règle activée depuis ce contrôle. Une ligne en faute
 * ne dit pas que le reste est sans défaut.
 */
export function longReasons(row: SheetRow, t: Translate, since: (rule: string | null) => boolean): string[] {
  const faulty = row.verdict === "error" || row.verdict === "warning";
  const out = row.unjudged.map((u) => {
    const id = u.why === "disabled" && since(u.rule) ? "sheet-why-disabled-then" : textsOf(u.why).long;
    const why = t(id, { rules: t(familyId(u.rule)) });
    return u.partial && !faulty ? `${why} ${t("sheet-why-partial-long")}` : why;
  });
  return [...new Set(out)];
}

/** Ce qui n'a pas été jugé : le nombre de règles, et une raison ; `null` : rien. */
export function gapsText(list: readonly UnjudgedRule[], t: Translate): string | null {
  const gaps = list.filter(isRealGap);
  // D'abord une règle restée sans aucun jugement.
  const main = gaps.find((u) => u.rule !== null && !u.partial) ?? gaps[0];
  if (main === undefined) return null;
  const n = new Set(gaps.map((u) => u.rule).filter((rule) => rule !== null)).size;
  const why = shortReason({ ...main, partial: false }, t);
  return n === 0 ? t("sheet-gaps-some", { why }) : t("sheet-gaps", { n, why });
}
