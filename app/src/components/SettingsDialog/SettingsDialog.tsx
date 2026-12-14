// Fenêtre des réglages (Reglages.dc.html, SET.PANEL.01) : sections Affichage, Journaux,
// TS / TR 101 290 et Vidéo, ouverte sur la section de la vue courante ; « Tout cocher » par
// section ; Annuler (Échap), Appliquer, OK (Entrée). Dialogue modal : focus piégé, rendu à
// l'élément d'origine à la fermeture. Les réglages sont relus à l'ouverture (le moteur a pu les
// changer : extension mémorisée, langue de la barre d'état) ; à l'application, seuls les champs
// modifiés dans le dialogue s'écrivent, sur les réglages relus juste avant (`applyEdits`,
// `saveSettings` conditionnel). Les préférences propres à l'interface (thème « système », densité,
// base de la vue Syntaxe) vont au stockage local. Une valeur ramenée aux bornes par le moteur est
// montrée (message `settings-clamped`) et laisse le dialogue ouvert ; un échec est dit sur place.
// Bornes des champs : celles du contrat (`JUMP_GOPS_MIN/MAX`, `MEAN_RATE_WINDOW_S_MIN/MAX`).
import {
  JUMP_GOPS_MAX,
  JUMP_GOPS_MIN,
  MEAN_RATE_WINDOW_S_MAX,
  MEAN_RATE_WINDOW_S_MIN,
  type ExportFormat,
  type FormatChoice,
  type HwDecode,
  type Language,
  type LaunchPolicy,
  type Settings,
  type Theme,
  type TrIndicatorCode,
} from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { formatInt } from "../../i18n/format";
import { useLocale, useMsg, useT } from "../../i18n/I18nProvider";
import { applyEdits, sameValue } from "../../settings/edits";
import { normalizeExtension, normalizeExtensions } from "../../settings/extensions";
import { useApp, useAppStore, useHost } from "../../store/context";
import type { UiPrefs } from "../../store/prefs";
import { ViewError, LoadingState, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { dirOf } from "../ExportDialog/ExportDialog";
import { FORMAT_CHOICES } from "../FormatChoiceDialog/FormatChoiceDialog";
import { trapTab } from "../OpenDialog/trap";
import { Tooltip } from "../Tooltip/Tooltip";
import { INDICATOR_NAMES } from "../TransportView/indicators";
import "./SettingsDialog.css";

/** Section des réglages. */
export type SettingsSection = "display" | "logs" | "tr101290" | "video";

const SETTINGS_SECTIONS: readonly SettingsSection[] = ["display", "logs", "tr101290", "video"];

/** Format d'export quand la section `[logs]` est absente (`ExportFormat::default()` du moteur). */
const DEFAULT_EXPORT_FORMAT: ExportFormat = "csv";

/** Champs numériques du dialogue. */
type NumField =
  | "jump_gops"
  | "mute_after"
  | "mean_rate_window_s"
  | "pat_interval_ms"
  | "pmt_interval_ms"
  | "pid_missing_ms"
  | "pcr_interval_ms"
  | "pcr_discontinuity_ms"
  | "pcr_accuracy_ns"
  | "pts_interval_ms";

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
};

type TrNumber = Exclude<NumField, "jump_gops" | "mute_after">;

function tr(k: TrNumber): { get: (s: Settings) => number; set: (s: Settings, v: number) => Settings; max: number } {
  return {
    get: (s) => s.tr101290[k],
    set: (s, v) => ({ ...s, tr101290: { ...s.tr101290, [k]: v } }),
    max: U32_MAX,
  };
}

/** Seuil réglable d'un indicateur : champ, libellé (`set-thr-*`) et unité (`set-unit-*`). */
const THRESHOLDS: Partial<Record<TrIndicatorCode, { field: TrNumber; label: string; unit: string }>> = {
  "1.3": { field: "pat_interval_ms", label: "interval", unit: "ms" },
  "1.5": { field: "pmt_interval_ms", label: "interval", unit: "ms" },
  "1.6": { field: "pid_missing_ms", label: "delay", unit: "ms" },
  "2.3a": { field: "pcr_interval_ms", label: "interval", unit: "ms" },
  "2.3b": { field: "pcr_discontinuity_ms", label: "jump", unit: "ms" },
  "2.4": { field: "pcr_accuracy_ns", label: "tolerance", unit: "ns" },
  "2.5": { field: "pts_interval_ms", label: "interval", unit: "ms" },
};

const INDICATORS = Object.keys(INDICATOR_NAMES) as TrIndicatorCode[];
const P1 = INDICATORS.filter((c) => c.startsWith("1."));
const P2 = INDICATORS.filter((c) => c.startsWith("2."));

/** Association saisie d'une extension (`key` : identité de la ligne). */
interface ExtRow {
  key: number;
  ext: string;
  format: FormatChoice;
}

/** Préférences de l'interface réglées ici. */
type DialogPrefs = Pick<UiPrefs, "density" | "themeFollowsSystem" | "syntaxHex">;

/** Ce que le dialogue montre et modifie. */
interface Draft {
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

function draftOf(s: Settings, prefs: DialogPrefs): Draft {
  const numbers = {} as Record<NumField, string>;
  for (const k of Object.keys(NUMBERS) as NumField[]) numbers[k] = String(NUMBERS[k].get(s));
  if (s.report.mute_after === 0) numbers.mute_after = "";
  return {
    settings: s,
    numbers,
    muteOn: s.report.mute_after > 0,
    workDir: s.logs?.work_dir ?? "",
    exportFormat: s.logs?.export_format ?? DEFAULT_EXPORT_FORMAT,
    extensions: Object.entries(s.formats.extensions).map(([ext, format]) => ({ key: ++extKey, ext, format })),
    prefs,
  };
}

/** Valeur d'un champ numérique saisi ; `null` si ce n'est pas un entier admis par le contrat. */
function parseNumber(field: NumField, text: string): number | null {
  const v = text.trim();
  if (!/^\d+$/.test(v)) return null;
  const n = Number(v);
  return n <= NUMBERS[field].max ? n : null;
}

/** Champs numériques en vigueur (la sourdine décochée n'a pas de seuil). */
function activeNumbers(d: Draft): NumField[] {
  return (Object.keys(NUMBERS) as NumField[]).filter((k) => k !== "mute_after" || d.muteOn);
}

/** Réglages du dialogue ; `null` si un champ est invalide. */
function buildSettings(d: Draft, base: Settings): Settings | null {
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
  return s;
}

/** Erreurs des extensions saisies, par ligne. */
function extensionErrors(rows: ExtRow[]): Map<number, { kind: "empty" | "collision"; ext: string }> {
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

function asFailure(e: unknown): Failure {
  if (e instanceof EngineFailure || e instanceof TransportFailure) return e;
  console.error("settings failed", e);
  return new TransportFailure("other", String(e));
}

/** Choix exclusif : boutons radio natifs (un seul arrêt de tabulation, flèches). */
function Choice<T extends string>({
  label,
  tip,
  value,
  options,
  onChange,
}: {
  label: string;
  tip: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (v: T) => void;
}): JSX.Element {
  const name = useId();
  return (
    <div className="set-row">
      <span className="set-row-label" aria-hidden="true">
        {label}
      </span>
      <div role="radiogroup" aria-label={label} className="set-choice">
        {options.map((o) => (
          <label key={o.value} className={o.value === value ? "set-choice-b is-on" : "set-choice-b"}>
            <Tooltip content={tip}>
              <input
                type="radio"
                name={name}
                value={o.value}
                checked={o.value === value}
                onChange={() => onChange(o.value)}
              />
            </Tooltip>
            {o.label}
          </label>
        ))}
      </div>
    </div>
  );
}

/** Case à cocher, avec un numéro d'indicateur et un champ éventuels. */
function Check({
  label,
  tip,
  checked,
  onChange,
  num,
  term = false,
  testId,
  children,
}: {
  label: string;
  tip: string;
  checked: boolean;
  onChange: (v: boolean) => void;
  num?: string;
  /** Libellé normatif, jamais traduit. */
  term?: boolean;
  testId?: string;
  children?: ReactNode;
}): JSX.Element {
  return (
    <div className="set-row">
      <label className={checked ? "set-check" : "set-check is-off"}>
        <Tooltip content={tip}>
          <input type="checkbox" checked={checked} data-testid={testId} onChange={(e) => onChange(e.currentTarget.checked)} />
        </Tooltip>
        {num !== undefined && <span className="set-num mono">{num}</span>}
        {term ? (
          <span lang="en" translate="no">
            {label}
          </span>
        ) : (
          <span>{label}</span>
        )}
      </label>
      {children}
    </div>
  );
}

/** Champ numérique (libellé court, unité), invalide signalé. */
function NumberInput({
  rowLabel,
  label,
  unit,
  tip,
  value,
  invalid,
  disabled = false,
  onChange,
}: {
  rowLabel: string;
  label: string;
  unit: string;
  tip: string;
  value: string;
  invalid: boolean;
  disabled?: boolean;
  onChange: (v: string) => void;
}): JSX.Element {
  const t = useT();
  return (
    <span className="set-field">
      {label !== "" && <span aria-hidden="true">{label}</span>}
      <Tooltip content={invalid ? `${tip} — ${t("set-num-invalid")}` : tip}>
        <input
          type="text"
          inputMode="numeric"
          className="set-input mono"
          aria-label={label === "" ? rowLabel : `${rowLabel} — ${label}`}
          aria-invalid={invalid || undefined}
          disabled={disabled}
          spellCheck={false}
          value={value}
          onChange={(e) => onChange(e.currentTarget.value)}
        />
      </Tooltip>
      <span className="set-unit mono">{unit}</span>
    </span>
  );
}

/** Dossier de travail : saisie d'un chemin, dossiers proposés par l'hôte (`Host.complete`). */
function WorkDirField({ value, onChange }: { value: string; onChange: (v: string) => void }): JSX.Element {
  const t = useT();
  const host = useHost();
  const id = useId();
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const [expanded, setExpanded] = useState(false);
  const [active, setActive] = useState(-1);
  const [failed, setFailed] = useState(false);
  /** Numéro de la dernière saisie : une complétion antérieure est périmée. */
  const asked = useRef(0);
  useEffect(
    () => () => {
      asked.current += 1;
    },
    [],
  );
  const edit = (v: string): void => {
    onChange(v);
    const n = ++asked.current;
    setSuggestions([]);
    setExpanded(false);
    setActive(-1);
    setFailed(false);
    if (v.trim() === "") return;
    host.complete(v).then(
      (entries) => {
        if (n !== asked.current) return;
        const dir = dirOf(v);
        const dirs = entries.filter((e) => e.isDir).map((e) => `${dir}${e.name}/`);
        setSuggestions(dirs);
        setExpanded(dirs.length > 0);
      },
      (e: unknown) => {
        if (n !== asked.current) return;
        console.error("work dir completion failed", e);
        setFailed(true);
      },
    );
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>): void => {
    const n = suggestions.length;
    if (e.key === "ArrowDown" && n > 0) {
      e.preventDefault();
      setExpanded(true);
      setActive((a) => (a + 1) % n);
    } else if (e.key === "ArrowUp" && n > 0) {
      e.preventDefault();
      setExpanded(true);
      setActive((a) => (a <= 0 ? n - 1 : a - 1));
    } else if (e.key === "Enter" && expanded && active >= 0) {
      // Dossier proposé retenu ; Entrée ne valide pas le dialogue.
      e.preventDefault();
      e.stopPropagation();
      const s = suggestions[active];
      if (s !== undefined) edit(s);
    } else if (e.key === "Escape" && expanded) {
      e.preventDefault();
      e.stopPropagation();
      setExpanded(false);
      setActive(-1);
    }
  };
  const shown = expanded && suggestions.length > 0;
  const listId = `${id}-list`;
  return (
    <div className="set-path">
      <Tooltip content={t("set-work-dir-tip")}>
        <input
          type="text"
          role="combobox"
          className="set-input set-path-input mono"
          aria-label={t("set-work-dir")}
          aria-autocomplete="list"
          aria-expanded={shown}
          aria-controls={listId}
          aria-activedescendant={shown && active >= 0 ? `${id}-opt-${active}` : undefined}
          placeholder={t("set-work-dir-placeholder")}
          spellCheck={false}
          autoComplete="off"
          value={value}
          onChange={(e) => edit(e.currentTarget.value)}
          onKeyDown={onKey}
        />
      </Tooltip>
      <ul id={listId} role="listbox" aria-label={t("set-work-dir-suggestions")} className="set-path-list" hidden={!shown}>
        {suggestions.map((s, i) => (
          <li
            key={s}
            id={`${id}-opt-${i}`}
            role="option"
            aria-selected={i === active}
            className="set-path-option mono"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => edit(s)}
          >
            {s}
          </li>
        ))}
      </ul>
      {failed && (
        <span className="set-path-failed" role="status">
          {t("set-completion-failed")}
        </span>
      )}
    </div>
  );
}

function Group({ title, children }: { title: string; children: ReactNode }): JSX.Element {
  return (
    <div className="set-group" role="group" aria-label={title}>
      <div className="set-group-title" aria-hidden="true">
        {title}
      </div>
      {children}
    </div>
  );
}

type Status =
  | { kind: "idle" }
  | { kind: "saving"; mark: number }
  | { kind: "saved"; mark: number; clamped: boolean }
  | { kind: "failed"; failure: Failure }
  | { kind: "invalid" };

export function SettingsDialog({
  initialSection = "display",
  onClose,
}: {
  initialSection?: SettingsSection;
  onClose: () => void;
}): JSX.Element {
  const t = useT();
  const msg = useMsg();
  const locale = useLocale();
  const n = (v: number): string => formatInt(v, locale === "en" ? "en" : "fr");
  const failureText = useFailureText();
  const store = useAppStore();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const extRefs = useRef(new Map<number, HTMLInputElement>());
  const focusExt = useRef<number | null>(null);
  const lifecycle = useApp((s) => s.lifecycle);
  const [section, setSection] = useState<SettingsSection>(initialSection);
  /** Réglages relus (base des modifications) et ce que le dialogue en a fait. */
  const [loaded, setLoaded] = useState<{ base: Settings; draft: Draft } | null>(null);
  const [loadFailure, setLoadFailure] = useState<Failure | null>(null);
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const live = useRef(true);

  const load = (): void => {
    store
      .getState()
      .reloadSettings()
      .then(
        () => {
          const s = store.getState();
          if (!live.current || s.settings === null) return;
          const { density, themeFollowsSystem, syntaxHex } = s.prefs;
          setLoaded({ base: s.settings, draft: draftOf(s.settings, { density, themeFollowsSystem, syntaxHex }) });
        },
        (e: unknown) => {
          if (live.current) setLoadFailure(asFailure(e));
        },
      );
  };

  // Relecture à l'ouverture ; focus sur la section, rendu à l'élément d'origine à la fermeture.
  useEffect(() => {
    live.current = true;
    const before = document.activeElement;
    tabRefs.current[SETTINGS_SECTIONS.indexOf(initialSection)]?.focus();
    load();
    return () => {
      live.current = false;
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
    // Une fois, à l'ouverture.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Extension ajoutée : son champ prend le focus une fois rendu.
  useEffect(() => {
    if (focusExt.current === null) return;
    extRefs.current.get(focusExt.current)?.focus();
    focusExt.current = null;
  });

  const draft = loaded?.draft ?? null;
  const edit = (f: (d: Draft) => Draft): void => {
    setLoaded((l) => (l === null ? l : { ...l, draft: f(l.draft) }));
    if (status.kind !== "saving" && status.kind !== "idle") setStatus({ kind: "idle" });
  };
  const editSettings = (f: (s: Settings) => Settings): void => edit((d) => ({ ...d, settings: f(d.settings) }));
  const setNumber = (k: NumField, v: string): void => edit((d) => ({ ...d, numbers: { ...d.numbers, [k]: v } }));
  const invalid = (k: NumField): boolean => draft !== null && activeNumbers(draft).includes(k) && parseNumber(k, draft.numbers[k]) === null;
  const extErrors = draft === null ? new Map<number, { kind: "empty" | "collision"; ext: string }>() : extensionErrors(draft.extensions);
  const saving = status.kind === "saving";

  /** Applique ; rend vrai si tout est appliqué tel quel (rien de ramené par le moteur). */
  const apply = async (): Promise<boolean> => {
    if (loaded === null || saving) return false;
    const { base, draft: d } = loaded;
    const edited = buildSettings(d, base);
    if (edited === null) {
      setStatus({ kind: "invalid" });
      return false;
    }
    store.getState().updatePrefs(d.prefs);
    if (sameValue(edited, base)) {
      setStatus({ kind: "idle" });
      return true;
    }
    const mark = store.getState().lifecycle.at(-1)?.seq ?? -1;
    setStatus({ kind: "saving", mark });
    const sent: { value: Settings | null } = { value: null };
    try {
      await store.getState().saveSettings((fresh) => {
        sent.value = applyEdits(base, edited, fresh);
        return sent.value;
      });
    } catch (e) {
      if (live.current) setStatus({ kind: "failed", failure: asFailure(e) });
      return false;
    }
    const applied = store.getState().settings;
    if (!live.current || applied === null) return false;
    // Valeur gardée différente de l'envoyée : ramenée aux bornes par le moteur.
    const clamped = sent.value !== null && !sameValue(sent.value, applied);
    setLoaded({ base: applied, draft: draftOf(applied, d.prefs) });
    setStatus({ kind: "saved", mark, clamped });
    return !clamped;
  };

  const ok = (): void => {
    void apply().then((done) => {
      if (done && live.current) onClose();
    });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Enter" && !e.defaultPrevented) {
      const target = e.target as HTMLElement;
      // Entrée sur un bouton ou une liste l'active elle-même.
      if (target instanceof HTMLButtonElement || target instanceof HTMLSelectElement || target.getAttribute("role") === "tab") return;
      e.preventDefault();
      ok();
      return;
    }
    trapTab(e, dialog.current);
  };

  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>, i: number): void => {
    const last = SETTINGS_SECTIONS.length - 1;
    const next =
      e.key === "ArrowDown" ? (i + 1) % (last + 1) : e.key === "ArrowUp" ? (i === 0 ? last : i - 1) : e.key === "Home" ? 0 : e.key === "End" ? last : null;
    if (next === null) return;
    e.preventDefault();
    const s = SETTINGS_SECTIONS[next];
    if (s === undefined) return;
    setSection(s);
    tabRefs.current[next]?.focus();
  };

  // Cases de la section, pour « Tout cocher ».
  const sectionChecks = (d: Draft): { on: boolean[]; set: (v: boolean) => (d: Draft) => Draft } => {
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
    }
  };

  const toggleIndicator = (code: TrIndicatorCode, on: boolean): void =>
    editSettings((s) => {
      const set = new Set(s.tr101290.enabled);
      if (on) set.add(code);
      else set.delete(code);
      // Ordre des indicateurs de la norme.
      return { ...s, tr101290: { ...s.tr101290, enabled: INDICATORS.filter((c) => set.has(c)) } };
    });

  const unit = (u: string): string => t(`set-unit-${u}`);

  const renderSection = (d: Draft): ReactNode => {
    const s = d.settings;
    switch (section) {
      case "display": {
        const theme: Theme | "system" = d.prefs.themeFollowsSystem ? "system" : s.ui.theme;
        return (
          <>
            <Group title={t("set-grp-interface")}>
              <Choice<Language>
                label={t("set-language")}
                tip={t("set-language-tip")}
                value={s.ui.language}
                options={[
                  { value: "system", label: t("set-lang-system") },
                  { value: "fr", label: t("lang-fr") },
                  { value: "en", label: t("lang-en") },
                ]}
                onChange={(language) => editSettings((x) => ({ ...x, ui: { ...x.ui, language } }))}
              />
              <Choice<Theme | "system">
                label={t("set-theme")}
                tip={t("set-theme-tip")}
                value={theme}
                options={[
                  { value: "dark", label: t("set-theme-dark") },
                  { value: "light", label: t("set-theme-light") },
                  { value: "system", label: t("set-theme-system") },
                ]}
                onChange={(v) =>
                  edit((x) =>
                    v === "system"
                      ? { ...x, prefs: { ...x.prefs, themeFollowsSystem: true } }
                      : { ...x, prefs: { ...x.prefs, themeFollowsSystem: false }, settings: { ...x.settings, ui: { ...x.settings.ui, theme: v } } },
                  )
                }
              />
              <Choice<UiPrefs["density"]>
                label={t("set-density")}
                tip={t("set-density-tip")}
                value={d.prefs.density}
                options={[
                  { value: "compact", label: t("set-density-compact") },
                  { value: "comfortable", label: t("set-density-comfortable") },
                ]}
                onChange={(density) => edit((x) => ({ ...x, prefs: { ...x.prefs, density } }))}
              />
            </Group>
            <Group title={t("set-grp-values")}>
              <Check
                label={t("set-syntax-hex")}
                tip={t("set-syntax-hex-tip")}
                checked={d.prefs.syntaxHex}
                onChange={(syntaxHex) => edit((x) => ({ ...x, prefs: { ...x.prefs, syntaxHex } }))}
              />
              <Check
                label={t("set-hex-upper")}
                tip={t("set-hex-upper-tip")}
                checked={s.ui.hex_uppercase}
                onChange={(hex_uppercase) => editSettings((x) => ({ ...x, ui: { ...x.ui, hex_uppercase } }))}
              />
            </Group>
          </>
        );
      }
      case "logs":
        return (
          <>
            <Group title={t("set-grp-folders")}>
              <div className="set-row set-row-wide">
                <span className="set-row-label" aria-hidden="true">
                  {t("set-work-dir")}
                </span>
                <WorkDirField value={d.workDir} onChange={(workDir) => edit((x) => ({ ...x, workDir }))} />
              </div>
              <p className="set-note">{t("set-work-dir-note")}</p>
            </Group>
            <Group title={t("set-grp-volume")}>
              <Check label={t("set-mute")} tip={t("set-mute-tip")} checked={d.muteOn} onChange={(muteOn) => edit((x) => ({ ...x, muteOn }))}>
                <NumberInput
                  rowLabel={t("set-mute")}
                  label={t("set-mute-n")}
                  unit=""
                  tip={t("set-mute-tip")}
                  value={d.numbers.mute_after}
                  invalid={invalid("mute_after")}
                  disabled={!d.muteOn}
                  onChange={(v) => setNumber("mute_after", v)}
                />
              </Check>
            </Group>
            <Group title={t("set-grp-export")}>
              <Choice<ExportFormat>
                label={t("set-export-format")}
                tip={t("set-export-format-tip")}
                value={d.exportFormat}
                options={[
                  { value: "csv", label: t("export-dlg-format-csv") },
                  { value: "text", label: t("export-dlg-format-text") },
                ]}
                onChange={(exportFormat) => edit((x) => ({ ...x, exportFormat }))}
              />
            </Group>
          </>
        );
      case "tr101290": {
        const indicator = (code: TrIndicatorCode): JSX.Element => {
          const name = INDICATOR_NAMES[code];
          const thr = THRESHOLDS[code];
          const on = s.tr101290.enabled.includes(code);
          return (
            <Check
              key={code}
              label={name}
              term
              num={code}
              tip={t(`term-${name}`)}
              checked={on}
              testId={`set-ind-${code}`}
              onChange={(v) => toggleIndicator(code, v)}
            >
              {thr !== undefined && (
                <NumberInput
                  rowLabel={`${code} ${name}`}
                  label={t(`set-thr-${thr.label}`)}
                  unit={unit(thr.unit)}
                  tip={t("set-thr-tip")}
                  value={d.numbers[thr.field]}
                  invalid={invalid(thr.field)}
                  disabled={!on}
                  onChange={(v) => setNumber(thr.field, v)}
                />
              )}
            </Check>
          );
        };
        return (
          <>
            <Group title={t("set-grp-general")}>
              <Choice<LaunchPolicy>
                label={t("set-launch")}
                tip={t("set-launch-tip")}
                value={s.analysis.launch}
                options={[
                  { value: "auto", label: t("set-launch-auto") },
                  { value: "on_demand", label: t("set-launch-on-demand") },
                  { value: "always", label: t("set-launch-always") },
                ]}
                onChange={(launch) => editSettings((x) => ({ ...x, analysis: { ...x.analysis, launch } }))}
              />
              <Check
                label={t("set-tei")}
                tip={t("set-tei-tip")}
                checked={s.tr101290.ignore_tei}
                onChange={(ignore_tei) => editSettings((x) => ({ ...x, tr101290: { ...x.tr101290, ignore_tei } }))}
              />
              <div className="set-row">
                <span className="set-row-label">{t("set-rate-window")}</span>
                <NumberInput
                  rowLabel={t("set-rate-window")}
                  label=""
                  unit={unit("s")}
                  tip={t("set-rate-window-tip", { min: n(MEAN_RATE_WINDOW_S_MIN), max: n(MEAN_RATE_WINDOW_S_MAX) })}
                  value={d.numbers.mean_rate_window_s}
                  invalid={invalid("mean_rate_window_s")}
                  onChange={(v) => setNumber("mean_rate_window_s", v)}
                />
              </div>
            </Group>
            <Group title={t("tr-p1")}>
              {P1.map(indicator)}
              <Check
                label={t("set-pid-all")}
                tip={t("set-pid-all-tip")}
                checked={s.tr101290.pid_missing_all_streams}
                onChange={(v) => editSettings((x) => ({ ...x, tr101290: { ...x.tr101290, pid_missing_all_streams: v } }))}
              />
            </Group>
            <Group title={t("tr-p2")}>{P2.map(indicator)}</Group>
          </>
        );
      }
      case "video":
        return (
          <>
            <Group title={t("set-grp-decoding")}>
              <Check
                label={t("set-hw")}
                tip={t("set-hw-tip")}
                checked={s.video.hw_decode === "auto"}
                onChange={(v) => editSettings((x) => ({ ...x, video: { ...x.video, hw_decode: (v ? "auto" : "off") satisfies HwDecode } }))}
              />
              <div className="set-row">
                <span className="set-row-label">{t("set-gops")}</span>
                <NumberInput
                  rowLabel={t("set-gops")}
                  label=""
                  unit={t("set-gops-unit")}
                  tip={t("set-gops-tip", { min: n(JUMP_GOPS_MIN), max: n(JUMP_GOPS_MAX) })}
                  value={d.numbers.jump_gops}
                  invalid={invalid("jump_gops")}
                  onChange={(v) => setNumber("jump_gops", v)}
                />
              </div>
            </Group>
            <Group title={t("set-grp-formats")}>
              {d.extensions.length === 0 && <p className="set-note">{t("set-ext-none")}</p>}
              {d.extensions.map((r) => {
                const err = extErrors.get(r.key);
                const errId = `${id}-ext-${r.key}`;
                return (
                  <div key={r.key} className="set-row set-ext-row">
                    <Tooltip content={t("set-ext-tip")}>
                      <input
                        ref={(el) => {
                          if (el === null) extRefs.current.delete(r.key);
                          else extRefs.current.set(r.key, el);
                        }}
                        type="text"
                        className="set-input set-ext mono"
                        aria-label={t("set-ext")}
                        aria-invalid={err !== undefined || undefined}
                        aria-describedby={err === undefined ? undefined : errId}
                        spellCheck={false}
                        value={r.ext}
                        onChange={(e) => {
                          const ext = e.currentTarget.value;
                          edit((x) => ({ ...x, extensions: x.extensions.map((y) => (y.key === r.key ? { ...y, ext } : y)) }));
                        }}
                      />
                    </Tooltip>
                    <Tooltip content={t("set-ext-format-tip")}>
                      <select
                        className="set-select"
                        aria-label={t("set-ext-format")}
                        value={r.format}
                        onChange={(e) => {
                          const format = e.currentTarget.value as FormatChoice;
                          edit((x) => ({ ...x, extensions: x.extensions.map((y) => (y.key === r.key ? { ...y, format } : y)) }));
                        }}
                      >
                        {FORMAT_CHOICES.map((f) => (
                          <option key={f} value={f}>
                            {t(`fmt-${f}`)}
                          </option>
                        ))}
                      </select>
                    </Tooltip>
                    <Tooltip content={t("set-ext-remove-tip")}>
                      <button
                        type="button"
                        className="set-button"
                        onClick={() => edit((x) => ({ ...x, extensions: x.extensions.filter((y) => y.key !== r.key) }))}
                      >
                        {t("set-ext-remove")}
                      </button>
                    </Tooltip>
                    {err !== undefined && (
                      <span id={errId} className="set-error">
                        {err.kind === "empty" ? t("set-ext-empty") : t("set-ext-collision", { ext: err.ext })}
                      </span>
                    )}
                  </div>
                );
              })}
              <div className="set-row">
                <Tooltip content={t("set-ext-add-tip")}>
                  <button
                    type="button"
                    className="set-button"
                    onClick={() => {
                      const key = ++extKey;
                      edit((x) => ({ ...x, extensions: [...x.extensions, { key, ext: "", format: "ts" }] }));
                      focusExt.current = key;
                    }}
                  >
                    {t("set-ext-add")}
                  </button>
                </Tooltip>
              </div>
            </Group>
          </>
        );
    }
  };

  const checks = draft === null ? null : sectionChecks(draft);
  const allOn = checks !== null && checks.on.every(Boolean);
  const clampedMessages =
    status.kind === "saved" || status.kind === "saving"
      ? lifecycle.filter((m) => m.seq > status.mark && m.message.id === "settings-clamped")
      : [];
  const sectionTitle = (s: SettingsSection): string => t(`set-sec-${s}`);
  const tabId = (s: SettingsSection): string => `${id}-tab-${s}`;
  const panelId = `${id}-panel`;
  const disabled = loaded === null || saving;

  let footStatus: ReactNode = null;
  if (status.kind === "saving") {
    footStatus = (
      <span role="status" className="set-status">
        {t("set-saving")}
      </span>
    );
  } else if (status.kind === "failed") {
    const { message, detail } = failureText(status.failure);
    footStatus = (
      <span role="alert" className="set-status set-status-err">
        {t("set-save-failed", { reason: message })}
        {detail !== null && ` — ${detail}`}
      </span>
    );
  } else if (status.kind === "invalid") {
    footStatus = (
      <span role="alert" className="set-status set-status-err">
        {t("set-invalid")}
      </span>
    );
  } else if (status.kind === "saved") {
    footStatus = (
      <span role="status" className="set-status">
        {t("set-saved")}
      </span>
    );
  }

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="settings-dialog"
        data-testid="settings-dialog"
        onKeyDown={onKeyDown}
      >
        <div className="set-head">
          <h1 id={`${id}-title`} className="set-title">
            {t("set-title")}
          </h1>
          <div className="set-spacer" />
          <Tooltip content={t("set-close-tip")}>
            <button type="button" className="set-close" aria-label={t("set-close")} onClick={onClose}>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
                <path d="M6 6l12 12M18 6L6 18" />
              </svg>
            </button>
          </Tooltip>
        </div>
        <div className="set-body">
          <nav className="set-nav" aria-label={t("set-sections")}>
            <div role="tablist" aria-orientation="vertical" aria-label={t("set-sections")} className="set-tabs">
              {SETTINGS_SECTIONS.map((s, i) => (
                <Tooltip key={s} content={t("set-sections-tip")}>
                  <button
                    ref={(el) => {
                      tabRefs.current[i] = el;
                    }}
                    type="button"
                    role="tab"
                    id={tabId(s)}
                    aria-selected={s === section}
                    aria-controls={panelId}
                    tabIndex={s === section ? 0 : -1}
                    className={s === section ? "set-tab is-on" : "set-tab"}
                    onClick={() => setSection(s)}
                    onKeyDown={(e) => onTabKey(e, i)}
                  >
                    {sectionTitle(s)}
                  </button>
                </Tooltip>
              ))}
            </div>
            <div className="set-spacer" />
            <p className="set-nav-note">{t("set-nav-note")}</p>
          </nav>
          <div className="set-main">
            {loadFailure !== null ? (
              <ViewError
                error={loadFailure}
                onRetry={() => {
                  setLoadFailure(null);
                  load();
                }}
              />
            ) : draft === null || checks === null ? (
              <LoadingState label={t("set-loading")} />
            ) : (
              <section role="tabpanel" id={panelId} aria-labelledby={tabId(section)} className="set-panel">
                <div className="set-panel-head">
                  <h2 className="set-panel-title">{sectionTitle(section)}</h2>
                  <div className="set-spacer" />
                  <Tooltip content={t("set-check-all-tip")}>
                    <label className="set-all">
                      <input
                        type="checkbox"
                        checked={allOn}
                        data-testid="settings-check-all"
                        onChange={() => edit(checks.set(!allOn))}
                      />
                      {t("set-check-all")}
                    </label>
                  </Tooltip>
                </div>
                <p className="set-desc">{t(`set-sec-${section}-desc`)}</p>
                {renderSection(draft)}
              </section>
            )}
          </div>
        </div>
        {clampedMessages.length > 0 && (
          <ul className="set-clamped" data-testid="settings-clamped" aria-label={t("set-clamped-title")} aria-live="polite">
            {clampedMessages.map((m) => (
              <li key={m.seq}>{msg(m.message)}</li>
            ))}
          </ul>
        )}
        <div className="set-foot">
          {section === "tr101290" && <span className="set-foot-note">{t("set-tr-note")}</span>}
          {footStatus}
          <div className="set-spacer" />
          <Tooltip content={t("set-cancel-tip")}>
            <button type="button" className="button button-secondary" onClick={onClose}>
              {t("action-cancel")}
            </button>
          </Tooltip>
          <Tooltip content={t("set-apply-tip")}>
            <button
              type="button"
              className="button button-secondary set-apply"
              aria-disabled={disabled || undefined}
              onClick={() => {
                if (!disabled) void apply();
              }}
            >
              {t("set-apply")}
            </button>
          </Tooltip>
          <Tooltip content={t("set-ok-tip")}>
            <button
              type="button"
              className="button button-primary"
              aria-disabled={disabled || undefined}
              onClick={() => {
                if (!disabled) ok();
              }}
            >
              {t("set-ok")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
