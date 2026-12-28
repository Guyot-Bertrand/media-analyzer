// Ce que l'interface conclut de l'état du contrôle (`pass`, `wait`) et des réglages du moment : la raison
// d'un contrôle pas fait, s'il peut se lancer, s'il date d'avant les réglages, et ce que valent ses comptes.
import type { AnalysisWait, ConformanceSettings, JobInfo, Settings, SheetRow, UnjudgedRule, VideoCheck, VideoSheet } from "@contract";
import { type RuleFamily, familyOf, isRealGap } from "./why";

/** État d'un contrôle ; sans `rules` : celui d'une vidéo sans fiche, ou qui n'a rien contrôlé. */
export type CheckView = Pick<VideoSheet, "pass" | "wait" | "rules">;

/** Raison d'un contrôle qui n'est pas parti seul, et si une demande le lance. */
export const WAIT_TEXTS = {
  remote_media: { id: "sheet-wait-remote-media", launch: true },
  on_demand: { id: "sheet-wait-on-demand", launch: true },
  software_decoding: { id: "sheet-wait-software-decoding", launch: true },
  conformance_off: { id: "sheet-wait-conformance-off", launch: true },
  no_rule: { id: "sheet-wait-no-rule", launch: false },
  index_incomplete: { id: "sheet-wait-index-incomplete", launch: false },
  // Des buffers seulement ; le moteur ne le rend pas ici.
  decode_mode: { id: "sheet-wait-unknown", launch: true },
} as const satisfies Record<AnalysisWait, { id: string; launch: boolean }>;

/** Réglages de conformité quand leur section est absente (`ConformanceSettings::default()` du moteur). */
export const CONFORMANCE_DEFAULTS: ConformanceSettings = { auto: true, order: true, profile: true, level: true, output: true, systems: true, dvb: false, hdr: true };

/** Sous-familles, dans l'ordre du rapport et des réglages. */
export const RULES: readonly RuleFamily[] = ["order", "profile", "level", "output", "systems", "dvb", "hdr"];

/** Réglages de conformité en vigueur. */
export const conformanceOf = (settings: Settings | null): ConformanceSettings => settings?.conformance ?? CONFORMANCE_DEFAULTS;

/**
 * Raison donnée à l'ouverture du contenu que les réglages du moment démentent : le contrôle n'est pas parti,
 * mais plus pour elle.
 */
export function isOutdated(wait: AnalysisWait | null | undefined, settings: Settings | null): boolean {
  if (settings === null) return false;
  const c = conformanceOf(settings);
  switch (wait) {
    case "on_demand":
      return settings.analysis.launch !== "on_demand";
    case "software_decoding":
      return settings.analysis.launch === "always";
    case "conformance_off":
      return c.auto;
    case "no_rule":
      return RULES.some((f) => c[f]);
    default:
      return false;
  }
}

/** Texte de la raison ; sans raison connue : pas lancé, sans plus. */
export function waitOf(wait: AnalysisWait | null | undefined, settings: Settings | null): { id: string; launch: boolean } {
  if (isOutdated(wait, settings)) return { id: "sheet-wait-settings-changed", launch: true };
  return wait != null && Object.hasOwn(WAIT_TEXTS, wait) ? WAIT_TEXTS[wait] : { id: "sheet-wait-unknown", launch: true };
}

/** Règle coupée lors du contrôle montré, et activée depuis dans les réglages. */
export function turnedOnSince(rule: string | null, settings: Settings | null): boolean {
  const family = familyOf(rule);
  return settings !== null && family !== null && conformanceOf(settings)[family];
}

/**
 * Sous-familles activées (`on`) ou coupées (`off`) depuis le départ du contrôle, fini ou non, parmi celles qui
 * valent pour ce contenu : il ne juge pas les premières, les secondes comptent encore dans ses verdicts.
 */
export function changedRules(check: CheckView, settings: Settings | null): { on: RuleFamily[]; off: RuleFamily[] } {
  const now = conformanceOf(settings);
  const changed = settings === null ? [] : (check.rules ?? []).filter((r) => now[r.family] !== r.on);
  return { on: changed.filter((r) => !r.on).map((r) => r.family), off: changed.filter((r) => r.on).map((r) => r.family) };
}

/** Règles DVB : ce qu'en a fait le contrôle montré ; sans contrôle commencé, ce qu'en disent les réglages. */
export const isDvbOn = (check: CheckView, settings: Settings | null): boolean =>
  check.rules == null ? conformanceOf(settings).dvb : check.rules.some((r) => r.family === "dvb" && r.on);

/** Contrôle fait, ou parti, avec d'autres règles que celles des réglages : le refaire les appliquerait. */
export function isStale(check: CheckView, settings: Settings | null): boolean {
  const { on, off } = changedRules(check, settings);
  return on.length + off.length > 0;
}

/** Le fichier a été réécrit depuis son ouverture : toute relecture échouera, il faut le rouvrir. */
export const isRewritten = (job: JobInfo | null): boolean => job?.state === "failed" && job.error?.type === "io" && job.error.kind === "modified";

/** Une demande lance (ou relance) le contrôle, et le ferait avancer. `job` : la dernière tâche de contrôle. */
export function canLaunch(check: CheckView, settings: Settings | null, job: JobInfo | null): boolean {
  switch (check.pass.type) {
    case "off":
      return waitOf(check.wait, settings).launch;
    case "cancelled":
      return true;
    case "failed":
      return !isRewritten(job);
    case "done":
      return isStale(check, settings);
    default:
      return false;
  }
}

/** Le contrôle est à venir, en cours ou à demander : ce qu'il mesure est attendu. */
export function isExpected(check: CheckView, settings: Settings | null): boolean {
  return check.pass.type !== "done" && (check.pass.type !== "off" || waitOf(check.wait, settings).launch);
}

/** Contrôle d'une vidéo sans fiche : ce qu'en disent sa tâche et les réglages. */
export function checkOfJob(job: JobInfo | null, settings: Settings | null): CheckView {
  const percent = Math.min(99, Math.floor((job?.progress ?? 0) * 100));
  switch (job?.state) {
    case "pending":
      return { pass: { type: "waiting" } };
    case "running":
      return { pass: { type: "running", percent } };
    case "cancelled":
      return { pass: { type: "cancelled", percent } };
    case "failed":
      return { pass: { type: "failed", percent } };
    case "done":
      return { pass: { type: "done" } };
    default: {
      const c = conformanceOf(settings);
      const wait = !RULES.some((f) => c[f]) ? "no_rule" : settings?.analysis.launch === "on_demand" ? "on_demand" : c.auto ? null : "conformance_off";
      return { pass: { type: "off" }, wait };
    }
  }
}

/** Faute d'une ligne par un message de la famille Syntaxe, que les comptes (famille Vidéo) ne disent pas. */
export function uncountedFault(sheet: VideoSheet): "error" | "warning" | null {
  if (sheet.errors === 0 && sheet.rows.some((r) => r.verdict === "error")) return "error";
  if (sheet.warnings === 0 && sheet.rows.some((r) => r.verdict === "warning")) return "warning";
  return null;
}

/** Ligne que le contrôle aurait dû juger et n'a pas pu. */
export const isLeftUnjudged = (r: SheetRow): boolean => r.verdict === "not_applicable" && r.unjudged.some(isRealGap);

/** Ce qu'un contrôle fini n'a pas pu juger, dans toute la vidéo ; à défaut, dans la séquence montrée. */
export function gapsOf(sheet: VideoSheet): readonly UnjudgedRule[] {
  if (sheet.pass.type !== "done") return [];
  const video = (sheet.unjudged ?? []).filter(isRealGap);
  return video.length > 0 ? video : sheet.rows.filter(isLeftUnjudged).flatMap((r) => r.unjudged.filter(isRealGap));
}

/** Contrôle fini, lu et jugé en entier : l'absence de message dit alors que la vidéo est saine. */
export function isJudged(sheet: VideoSheet): boolean {
  return sheet.pass.type === "done" && noCountsId(sheet) === null && uncountedFault(sheet) === null && gapsOf(sheet).length === 0;
}

/** Même question pour une vidéo dont la fiche n'est pas lue. */
export const isCheckJudged = (c: VideoCheck): boolean => c.pass.type === "done" && c.unjudged != null && !c.unjudged.some(isRealGap);

/** Toutes les vidéos du fichier sont jugées en entier ; faux sans vidéo, ou sans état connu. */
export const allJudged = (checks: readonly VideoCheck[] | null | undefined): boolean => checks != null && checks.length > 0 && checks.every(isCheckJudged);

/** Texte qui remplace « 0 erreur » quand ce zéro ne dit pas que la vidéo est saine ; `null` : montrer les comptes. */
export function noCountsId(sheet: VideoSheet): string | null {
  if (sheet.errors > 0 || sheet.warnings > 0) return null;
  const { pass } = sheet;
  switch (pass.type) {
    case "off":
    case "waiting":
      return "sheet-unchecked";
    case "running":
    case "cancelled":
    case "failed":
      return pass.percent === 0 ? "sheet-unchecked" : "sheet-nothing-yet";
    case "done":
      if (sheet.facts === "unread") return "status-conformance-no-params";
      return sheet.rows.some((r) => r.verdict === "ok" || r.verdict === "warning" || r.verdict === "error") ? null : "sheet-not-judged";
  }
}
