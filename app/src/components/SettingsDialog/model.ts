// Modèle du dialogue des réglages : sections, champs numériques et leurs bornes de type, brouillon
// (`Draft`) tiré des réglages relus, réglages rebâtis depuis le brouillon, cases de « Tout cocher »
// par section. Bornes des champs : celles du contrat (`JUMP_GOPS_MIN/MAX`,
// `MEAN_RATE_WINDOW_S_MIN/MAX`, `CONNECT_TIMEOUT_MS_MIN/MAX`…, dites dans les infobulles) ; au-delà
// du type, refusé à la saisie. Sections facultatives `network`, `workspace`, `ott` (ajouts M8a),
// `mp4` (ajout M8c), `conformance` (ajout M8e) et `timing` (ajout M8f) : absentes, elles valent les défauts du moteur (`…_DEFAULT` du contrat) ; laissées absentes à
// l'écriture tant que le dialogue n'y change rien.
import {
  BITRATE_TOLERANCE_PCT_DEFAULT,
  CONNECT_TIMEOUT_MS_DEFAULT,
  DRIFT_THRESHOLD_MS_DEFAULT,
  MAX_SIZE_MIB_DEFAULT,
  READ_TIMEOUT_MS_DEFAULT,
  RETRIES_DEFAULT,
  type ConformanceSettings,
  type ExportFormat,
  type FormatChoice,
  type Mp4Settings,
  type NetworkSettings,
  type OttSettings,
  type Settings,
  type TimingSettings,
  type TrIndicatorCode,
  type WorkspaceSettings,
} from "@contract";
import { EngineFailure, TransportFailure, asFailure as toFailure } from "../../api/errors";
import { normalizeExtension, normalizeExtensions } from "../../settings/extensions";
import type { UiPrefs } from "../../store/prefs";
import type { Failure } from "../EmptyState/EmptyState";
import { INDICATOR_NAMES } from "../TransportView/indicators";
import { CONFORMANCE_DEFAULTS, RULES, conformanceOf } from "../VideoSheet/check";

/** Section des réglages. */
export type SettingsSection = "display" | "logs" | "tr101290" | "video" | "conformance" | "timing" | "network" | "workspace" | "ott" | "mp4";

/** Ordre des sections (Reglages.dc.html ; MP4, ajout M8c sans maquette, en dernier). */
export const SETTINGS_SECTIONS: readonly SettingsSection[] = ["display", "logs", "tr101290", "video", "conformance", "timing", "network", "workspace", "ott", "mp4"];

/**
 * Réseau quand la section est absente : `NetworkSettings::default()` du moteur (nombres tirés du
 * contrat) ; certificats toujours vérifiés par défaut (NET.TLS.02).
 */
export const NETWORK_DEFAULTS: NetworkSettings = {
  connect_timeout_ms: CONNECT_TIMEOUT_MS_DEFAULT,
  read_timeout_ms: READ_TIMEOUT_MS_DEFAULT,
  retries: RETRIES_DEFAULT,
  ca_file: null,
  insecure_tls: false,
};

/** Espace de travail quand la section est absente (`WorkspaceSettings::default()`). */
export const WORKSPACE_DEFAULTS: WorkspaceSettings = { max_size_mib: MAX_SIZE_MIB_DEFAULT };

/**
 * OTT quand la section est absente (`OttSettings::default()`) : reconstitution cochée
 * (HLS.RECON.04), tolérance automatique (0).
 */
export const OTT_DEFAULTS: OttSettings = { reconstruct: true, align_tolerance_ms: 0 };

/** MP4 quand la section est absente (`Mp4Settings::default()`) : tolérance des débits de 10 %. */
export const MP4_DEFAULTS: Mp4Settings = { bitrate_tolerance_pct: BITRATE_TOLERANCE_PCT_DEFAULT };

/** Timing et buffers quand la section est absente (`TimingSettings::default()`). */
export const TIMING_DEFAULTS: TimingSettings = { drift_threshold_ms: DRIFT_THRESHOLD_MS_DEFAULT, buffers: "on_open", timing: true, buffer: true };

/** Réseau en vigueur (défauts si la section est absente). */
export const networkOf = (s: Settings): NetworkSettings => s.network ?? NETWORK_DEFAULTS;
/** Espace de travail en vigueur. */
export const workspaceOf = (s: Settings): WorkspaceSettings => s.workspace ?? WORKSPACE_DEFAULTS;
/** OTT en vigueur. */
export const ottOf = (s: Settings): OttSettings => s.ott ?? OTT_DEFAULTS;
/** MP4 en vigueur. */
export const mp4Of = (s: Settings): Mp4Settings => s.mp4 ?? MP4_DEFAULTS;
/** Timing et buffers en vigueur. */
export const timingSettingsOf = (s: Settings): TimingSettings => s.timing ?? TIMING_DEFAULTS;

/** Format d'export quand la section `[logs]` est absente (`ExportFormat::default()` du moteur). */
const DEFAULT_EXPORT_FORMAT: ExportFormat = "csv";

/** Champs numériques du dialogue. */
export type NumField =
  | "jump_gops"
  | "mute_after"
  | "mean_rate_window_s"
  | "pat_interval_ms"
  | "pmt_interval_ms"
  | "pid_missing_ms"
  | "pcr_interval_ms"
  | "pcr_discontinuity_ms"
  | "pcr_accuracy_ns"
  | "pts_interval_ms"
  | "connect_timeout_ms"
  | "read_timeout_ms"
  | "retries"
  | "max_size_mib"
  | "align_tolerance_ms"
  | "bitrate_tolerance_pct"
  | "drift_threshold_ms";

/** Plus grande valeur que le type du contrat accepte (u8 ou u32) : au-delà, refusée à la saisie. */
const U8_MAX = 255;
const U32_MAX = 4_294_967_295;

const NUMBERS: Record<NumField, { get: (s: Settings) => number; set: (s: Settings, v: number) => Settings; max: number }> = {
  jump_gops: { get: (s) => s.video.jump_gops, set: (s, v) => ({ ...s, video: { ...s.video, jump_gops: v } }), max: U8_MAX },
  mute_after: { get: (s) => s.report.mute_after, set: (s, v) => ({ ...s, report: { ...s.report, mute_after: v } }), max: U32_MAX },
  mean_rate_window_s: tr("mean_rate_window_s"),
  pat_interval_ms: tr("pat_interval_ms"),
  pmt_interval_ms: tr("pmt_interval_ms"),
  pid_missing_ms: tr("pid_missing_ms"),
  pcr_interval_ms: tr("pcr_interval_ms"),
  pcr_discontinuity_ms: tr("pcr_discontinuity_ms"),
  pcr_accuracy_ns: tr("pcr_accuracy_ns"),
  pts_interval_ms: tr("pts_interval_ms"),
  connect_timeout_ms: {
    get: (s) => networkOf(s).connect_timeout_ms,
    set: (s, v) => ({ ...s, network: { ...networkOf(s), connect_timeout_ms: v } }),
    max: U32_MAX,
  },
  read_timeout_ms: {
    get: (s) => networkOf(s).read_timeout_ms,
    set: (s, v) => ({ ...s, network: { ...networkOf(s), read_timeout_ms: v } }),
    max: U32_MAX,
  },
  retries: { get: (s) => networkOf(s).retries, set: (s, v) => ({ ...s, network: { ...networkOf(s), retries: v } }), max: U8_MAX },
  max_size_mib: {
    get: (s) => workspaceOf(s).max_size_mib,
    set: (s, v) => ({ ...s, workspace: { ...workspaceOf(s), max_size_mib: v } }),
    max: U32_MAX,
  },
  align_tolerance_ms: {
    get: (s) => ottOf(s).align_tolerance_ms,
    set: (s, v) => ({ ...s, ott: { ...ottOf(s), align_tolerance_ms: v } }),
    max: U32_MAX,
  },
  bitrate_tolerance_pct: {
    get: (s) => mp4Of(s).bitrate_tolerance_pct,
    set: (s, v) => ({ ...s, mp4: { ...mp4Of(s), bitrate_tolerance_pct: v } }),
    max: U8_MAX,
  },
  drift_threshold_ms: {
    get: (s) => timingSettingsOf(s).drift_threshold_ms,
    set: (s, v) => ({ ...s, timing: { ...timingSettingsOf(s), drift_threshold_ms: v } }),
    max: U32_MAX,
  },
};

type TrNumber = Exclude<
  NumField,
  "jump_gops" | "mute_after" | "connect_timeout_ms" | "read_timeout_ms" | "retries" | "max_size_mib" | "align_tolerance_ms" | "bitrate_tolerance_pct" | "drift_threshold_ms"
>;

function tr(k: TrNumber): { get: (s: Settings) => number; set: (s: Settings, v: number) => Settings; max: number } {
  return {
    get: (s) => s.tr101290[k],
    set: (s, v) => ({ ...s, tr101290: { ...s.tr101290, [k]: v } }),
    max: U32_MAX,
  };
}

/** Seuil réglable d'un indicateur : champ, libellé (`set-thr-*`) et unité (`set-unit-*`). */
export const THRESHOLDS: Partial<Record<TrIndicatorCode, { field: TrNumber; label: string; unit: string }>> = {
  "1.3": { field: "pat_interval_ms", label: "interval", unit: "ms" },
  "1.5": { field: "pmt_interval_ms", label: "interval", unit: "ms" },
  "1.6": { field: "pid_missing_ms", label: "delay", unit: "ms" },
  "2.3a": { field: "pcr_interval_ms", label: "interval", unit: "ms" },
  "2.3b": { field: "pcr_discontinuity_ms", label: "jump", unit: "ms" },
  "2.4": { field: "pcr_accuracy_ns", label: "tolerance", unit: "ns" },
  "2.5": { field: "pts_interval_ms", label: "interval", unit: "ms" },
};

export const INDICATORS = Object.keys(INDICATOR_NAMES) as TrIndicatorCode[];
export const P1 = INDICATORS.filter((c) => c.startsWith("1."));
export const P2 = INDICATORS.filter((c) => c.startsWith("2."));

/** Association saisie d'une extension (`key` : identité de la ligne). */
export interface ExtRow {
  key: number;
  ext: string;
  format: FormatChoice;
}

/** Préférences de l'interface réglées ici. */
export type DialogPrefs = Pick<UiPrefs, "density" | "themeFollowsSystem" | "syntaxHex" | "forgetUrlCredentials">;

/** Ce que le dialogue montre et modifie. */
export interface Draft {
  settings: Settings;
  /** Texte saisi de chaque champ numérique. */
  numbers: Record<NumField, string>;
  muteOn: boolean;
  workDir: string;
  exportFormat: ExportFormat;
  extensions: ExtRow[];
  prefs: DialogPrefs;
}

let extKey = 0;

/** Identité d'une nouvelle ligne d'extension. */
export function newExtKey(): number {
  return ++extKey;
}

/**
 * Brouillon des réglages `s`. Les lignes d'extension de `prev` (brouillon précédent) gardent leur
 * identité quand elles portent la même extension : un champ en cours de saisie n'est pas recréé.
 */
export function draftOf(s: Settings, prefs: DialogPrefs, prev: ExtRow[] = []): Draft {
  const numbers = {} as Record<NumField, string>;
  for (const k of Object.keys(NUMBERS) as NumField[]) numbers[k] = String(NUMBERS[k].get(s));
  if (s.report.mute_after === 0) numbers.mute_after = "";
  const keyOf = new Map(prev.map((r) => [normalizeExtension(r.ext), r.key]));
  return {
    settings: s,
    numbers,
    muteOn: s.report.mute_after > 0,
    workDir: s.logs?.work_dir ?? "",
    exportFormat: s.logs?.export_format ?? DEFAULT_EXPORT_FORMAT,
    extensions: Object.entries(s.formats.extensions).map(([ext, format]) => ({ key: keyOf.get(ext) ?? newExtKey(), ext, format })),
    prefs,
  };
}

/** Valeur d'un champ numérique saisi ; `null` si ce n'est pas un entier admis par le contrat. */
export function parseNumber(field: NumField, text: string): number | null {
  const v = text.trim();
  if (!/^\d+$/.test(v)) return null;
  const n = Number(v);
  return n <= NUMBERS[field].max ? n : null;
}

/** Champs numériques en vigueur (la sourdine décochée n'a pas de seuil). */
export function activeNumbers(d: Draft): NumField[] {
  return (Object.keys(NUMBERS) as NumField[]).filter((k) => k !== "mute_after" || d.muteOn);
}

/** Réglages du dialogue ; `null` si un champ est invalide. */
export function buildSettings(d: Draft, base: Settings): Settings | null {
  let s = d.settings;
  for (const k of activeNumbers(d)) {
    const v = parseNumber(k, d.numbers[k]);
    if (v === null) return null;
    s = NUMBERS[k].set(s, v);
  }
  if (!d.muteOn) s = NUMBERS.mute_after.set(s, 0);
  const ext = normalizeExtensions(d.extensions.map(({ ext, format }) => ({ ext, format })));
  if (ext.errors.length > 0) return null;
  s = { ...s, formats: { ...s.formats, extensions: ext.value } };
  const work = d.workDir.trim();
  const logs = { work_dir: work === "" ? null : work, export_format: d.exportFormat };
  // Section `[logs]` absente et rien saisi : laissée absente.
  const untouched = base.logs == null && logs.work_dir === null && logs.export_format === DEFAULT_EXPORT_FORMAT;
  if (!untouched) s = { ...s, logs };
  // Réseau : fichier de CA saisi sans blancs autour ; vide ⇒ aucun.
  const net = s.network;
  if (net != null && typeof net.ca_file === "string") {
    const ca = net.ca_file.trim();
    if (ca !== net.ca_file || ca === "") s = { ...s, network: { ...net, ca_file: ca === "" ? null : ca } };
  }
  for (const k of OPTIONAL_SECTIONS) s = keepAbsent(s, base, k);
  return s;
}

/** Sections facultatives des réglages, valant leurs défauts quand elles sont absentes. */
const OPTIONAL_SECTIONS = ["network", "workspace", "ott", "mp4", "conformance", "timing"] as const;
const SECTION_DEFAULTS = { network: NETWORK_DEFAULTS, workspace: WORKSPACE_DEFAULTS, ott: OTT_DEFAULTS, mp4: MP4_DEFAULTS, conformance: CONFORMANCE_DEFAULTS, timing: TIMING_DEFAULTS } as const;

/**
 * Section `k` absente des réglages relus et laissée à ses défauts dans le dialogue : rendue telle
 * qu'elle était (absente ou `null`), pour ne rien écrire que le dialogue n'a pas changé.
 */
function keepAbsent(s: Settings, base: Settings, k: (typeof OPTIONAL_SECTIONS)[number]): Settings {
  if (base[k] != null || !sameSection(s[k], SECTION_DEFAULTS[k])) return s;
  const out: Settings = { ...s };
  if (Object.hasOwn(base, k)) out[k] = null;
  else delete out[k];
  return out;
}

function sameSection(a: object | null | undefined, b: object): boolean {
  if (a == null) return true;
  const x = a as Record<string, unknown>;
  const y = b as Record<string, unknown>;
  return Object.keys({ ...x, ...y }).every((k) => (x[k] ?? null) === (y[k] ?? null));
}

/** Erreurs des extensions saisies, par ligne. */
export function extensionErrors(rows: ExtRow[]): Map<number, { kind: "empty" | "collision"; ext: string }> {
  const out = new Map<number, { kind: "empty" | "collision"; ext: string }>();
  const { errors } = normalizeExtensions(rows.map(({ ext, format }) => ({ ext, format })));
  const collided = new Set(errors.filter((e) => e.kind === "collision").map((e) => e.ext));
  for (const r of rows) {
    const k = normalizeExtension(r.ext);
    if (k === "") out.set(r.key, { kind: "empty", ext: r.ext });
    else if (collided.has(k)) out.set(r.key, { kind: "collision", ext: k });
  }
  return out;
}

/** Échec de lecture ou d'écriture des réglages, dit dans le dialogue. */
export function asFailure(e: unknown): Failure {
  // Exception inattendue (ni moteur ni transport) : journalisée avant d'être montrée.
  if (!(e instanceof EngineFailure || e instanceof TransportFailure)) console.error("settings failed", e);
  return toFailure(e);
}

/** Cases de la section, pour « Tout cocher » : état de chacune, et brouillon toutes cochées ou non. */
export function checksOf(section: SettingsSection, d: Draft): { on: boolean[]; set: (v: boolean) => (d: Draft) => Draft } {
  switch (section) {
    case "display":
      return {
        on: [d.prefs.syntaxHex, d.settings.ui.hex_uppercase],
        set: (v) => (x) => ({ ...x, prefs: { ...x.prefs, syntaxHex: v }, settings: { ...x.settings, ui: { ...x.settings.ui, hex_uppercase: v } } }),
      };
    case "logs":
      return { on: [d.muteOn], set: (v) => (x) => ({ ...x, muteOn: v }) };
    case "tr101290":
      return {
        on: INDICATORS.map((c) => d.settings.tr101290.enabled.includes(c)),
        set: (v) => (x) => ({ ...x, settings: { ...x.settings, tr101290: { ...x.settings.tr101290, enabled: v ? [...INDICATORS] : [] } } }),
      };
    case "video":
      return {
        on: [d.settings.video.hw_decode === "auto"],
        set: (v) => (x) => ({ ...x, settings: { ...x.settings, video: { ...x.settings.video, hw_decode: v ? "auto" : "off" } } }),
      };
    case "conformance": {
      const c = conformanceOf(d.settings);
      return {
        on: [c.auto, ...RULES.map((f) => c[f])],
        set: (v) => (x) => ({ ...x, settings: { ...x.settings, conformance: { auto: v, order: v, profile: v, level: v, output: v, systems: v, dvb: v, hdr: v } } }),
      };
    }
    case "timing": {
      const c = timingSettingsOf(d.settings);
      return { on: [c.timing, c.buffer], set: (v) => (x) => ({ ...x, settings: { ...x.settings, timing: { ...timingSettingsOf(x.settings), timing: v, buffer: v } } }) };
    }
    // Réseau : « Ignorer les erreurs de certificat » ne se coche jamais en bloc (NET.TLS.02), ni
    // « Ne pas mémoriser les identifiants dans les récents » (choix de confidentialité).
    case "network":
    case "workspace":
    case "mp4":
      return { on: [], set: () => (x) => x };
    case "ott":
      return {
        on: [ottOf(d.settings).reconstruct],
        set: (v) => (x) => ({ ...x, settings: { ...x.settings, ott: { ...ottOf(x.settings), reconstruct: v } } }),
      };
  }
}

/** Ce que reçoit une section : brouillon, modification, champ numérique invalide. */
export interface SectionProps {
  draft: Draft;
  edit: (f: (d: Draft) => Draft) => void;
  invalid: (k: NumField) => boolean;
}

/** Modification des réglages du brouillon. */
export function editSettings(edit: SectionProps["edit"], f: (s: Settings) => Settings): void {
  edit((d) => ({ ...d, settings: f(d.settings) }));
}

/** Modification de la section Réseau du brouillon (défauts si elle est absente). */
export function editNetwork(edit: SectionProps["edit"], f: (n: NetworkSettings) => NetworkSettings): void {
  editSettings(edit, (s) => ({ ...s, network: f(networkOf(s)) }));
}

/** Modification de la section OTT du brouillon (défauts si elle est absente). */
export function editOtt(edit: SectionProps["edit"], f: (o: OttSettings) => OttSettings): void {
  editSettings(edit, (s) => ({ ...s, ott: f(ottOf(s)) }));
}

/** Modification de la section Conformité vidéo du brouillon (défauts si elle est absente). */
export function editConformance(edit: SectionProps["edit"], change: Partial<ConformanceSettings>): void {
  editSettings(edit, (s) => ({ ...s, conformance: { ...conformanceOf(s), ...change } }));
}

/** Modification de la section Timing et buffers du brouillon (défauts si elle est absente). */
export function editTiming(edit: SectionProps["edit"], change: Partial<TimingSettings>): void {
  editSettings(edit, (s) => ({ ...s, timing: { ...timingSettingsOf(s), ...change } }));
}

/** Modification d'un champ numérique saisi. */
export function setNumber(edit: SectionProps["edit"], k: NumField, v: string): void {
  edit((d) => ({ ...d, numbers: { ...d.numbers, [k]: v } }));
}

/**
 * Lignes d'extension après un enregistrement : `snap` (lignes envoyées), `now` (lignes du dialogue
 * à la fin de l'enregistrement, retouchées entre-temps ou non), `applied` (lignes des réglages
 * appliqués). Ligne par ligne : une ligne retouchée ou ajoutée pendant l'enregistrement garde la
 * saisie ; une ligne non retouchée prend la valeur appliquée (ou disparaît si elle n'y est plus) ;
 * une ligne retirée pendant l'enregistrement reste retirée ; une extension apparue dans les
 * réglages appliqués (mémorisée par le moteur entre la lecture du dialogue et l'écriture) est
 * ajoutée, jamais prise pour un retrait de l'utilisateur.
 */
export function mergeExtRows(snap: ExtRow[], now: ExtRow[], applied: ExtRow[]): ExtRow[] {
  const before = new Map(snap.map((r) => [r.key, r]));
  const appliedByExt = new Map(applied.map((r) => [normalizeExtension(r.ext), r]));
  const out: ExtRow[] = [];
  for (const r of now) {
    const b = before.get(r.key);
    if (b !== undefined && b.ext === r.ext && b.format === r.format) {
      const a = appliedByExt.get(normalizeExtension(r.ext));
      if (a !== undefined) out.push({ key: r.key, ext: a.ext, format: a.format });
    } else {
      out.push(r);
    }
  }
  const known = new Set([...snap, ...now].map((r) => normalizeExtension(r.ext)));
  for (const a of applied) if (!known.has(normalizeExtension(a.ext))) out.push(a);
  return out;
}
