// Fenêtre des réglages (Reglages.dc.html, SET.PANEL.01) : sections Affichage, Journaux,
// TS / TR 101 290, Vidéo, Conformité vidéo, Réseau, Espace de travail, OTT et MP4 (un fichier chacune), ouverte sur la
// section de la vue courante ; « Tout cocher » par section qui a des cases à cocher en bloc
// (ni Réseau, où « Ignorer les erreurs de certificat » se coche seul, ni Espace de travail, ni MP4) ; Annuler (Échap), Appliquer, OK (Entrée). Dialogue modal : focus
// piégé, rendu à l'élément d'origine à la fermeture. Les réglages sont relus à l'ouverture (le
// moteur a pu les changer : extension mémorisée, langue de la barre d'état) ; à l'application,
// seuls les champs modifiés dans le dialogue s'écrivent, sur les réglages relus juste avant
// (`mergeEdits`, `saveSettings` conditionnel) ; une valeur que le moteur a changée entre-temps et
// que le dialogue remplace est dite. Les préférences propres à l'interface (thème « système »,
// densité, base de la vue Syntaxe) vont au stockage local, une fois l'écriture du moteur faite :
// un échec n'applique rien. Une valeur ramenée aux bornes par le moteur est montrée (message
// `settings-clamped`) et laisse le dialogue ouvert ; un échec est dit sur place. Pendant
// l'enregistrement, les champs restent modifiables : ce qui y est saisi est gardé sur les
// réglages appliqués (fusion), pas écrasé.
import type { Settings } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { useMsg, useT } from "../../i18n/I18nProvider";
import { mergeEdits, sameValue } from "../../settings/edits";
import { useApp, useAppStore } from "../../store/context";
import { ViewError, LoadingState, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { Tooltip } from "../Tooltip/Tooltip";
import { ConformanceSection } from "./ConformanceSection";
import { DisplaySection } from "./DisplaySection";
import { LogsSection } from "./LogsSection";
import { Mp4Section } from "./Mp4Section";
import { NetworkSection } from "./NetworkSection";
import { OttSection } from "./OttSection";
import { overriddenLabel } from "./overridden";
import {
  SETTINGS_SECTIONS,
  activeNumbers,
  asFailure,
  buildSettings,
  checksOf,
  draftOf,
  mergeExtRows,
  parseNumber,
  type Draft,
  type NumField,
  type SectionProps,
  type SettingsSection,
} from "./model";
import { TimingSection } from "./TimingSection";
import { TrSection } from "./TrSection";
import { VideoSection } from "./VideoSection";
import { WorkspaceSection } from "./WorkspaceSection";
import "./SettingsDialog.css";

export type { SettingsSection } from "./model";

const SECTIONS: Record<SettingsSection, (p: SectionProps) => JSX.Element> = {
  display: DisplaySection,
  logs: LogsSection,
  tr101290: TrSection,
  video: VideoSection,
  conformance: ConformanceSection,
  timing: TimingSection,
  network: NetworkSection,
  workspace: WorkspaceSection,
  ott: OttSection,
  mp4: Mp4Section,
};

/** Note du pied de la fenêtre, selon la section. */
const FOOT_NOTES: Partial<Record<SettingsSection, string>> = { tr101290: "set-tr-note", conformance: "set-conf-note", timing: "set-timing-note", network: "set-net-note" };

type Status =
  | { kind: "idle" }
  | { kind: "saving"; mark: number }
  | { kind: "saved"; mark: number; clamped: boolean; overridden: string[]; unapplied: boolean }
  | { kind: "failed"; failure: Failure }
  | { kind: "invalid" };

export function SettingsDialog({
  initialSection = "display",
  onClose,
}: {
  initialSection?: SettingsSection;
  onClose: () => void;
}): JSX.Element {
  useModal();
  const t = useT();
  const msg = useMsg();
  const failureText = useFailureText();
  const store = useAppStore();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const lifecycle = useApp((s) => s.lifecycle);
  const [section, setSection] = useState<SettingsSection>(initialSection);
  /** Réglages relus (base des modifications) et ce que le dialogue en a fait. */
  const [loaded, setLoaded] = useState<{ base: Settings; draft: Draft } | null>(null);
  const [loadFailure, setLoadFailure] = useState<Failure | null>(null);
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const live = useRef(true);
  /** Dernier état rendu : lu à la fin d'un enregistrement (saisie faite pendant). */
  const latest = useRef(loaded);
  useEffect(() => {
    latest.current = loaded;
  });

  const load = (): void => {
    store
      .getState()
      .reloadSettings()
      .then(
        () => {
          const s = store.getState();
          if (!live.current || s.settings === null) return;
          const { density, themeFollowsSystem, syntaxHex, forgetUrlCredentials } = s.prefs;
          setLoaded({ base: s.settings, draft: draftOf(s.settings, { density, themeFollowsSystem, syntaxHex, forgetUrlCredentials }) });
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
      restoreFocus(before);
    };
    // Une fois, à l'ouverture.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const draft = loaded?.draft ?? null;
  const edit = (f: (d: Draft) => Draft): void => {
    setLoaded((l) => (l === null ? l : { ...l, draft: f(l.draft) }));
    if (status.kind !== "saving" && status.kind !== "idle") setStatus({ kind: "idle" });
  };
  const invalid = (k: NumField): boolean => draft !== null && activeNumbers(draft).includes(k) && parseNumber(k, draft.numbers[k]) === null;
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
    if (sameValue(edited, base)) {
      store.getState().updatePrefs(d.prefs);
      setStatus({ kind: "idle" });
      return true;
    }
    const mark = store.getState().lifecycle.at(-1)?.seq ?? -1;
    setStatus({ kind: "saving", mark });
    // Dernier envoi (après une éventuelle relecture) et valeurs du moteur qu'il remplace.
    const sent: { value: Settings | null; overridden: string[] } = { value: null, overridden: [] };
    try {
      await store.getState().saveSettings((fresh) => {
        const merged = mergeEdits(base, edited, fresh);
        sent.value = merged.value;
        sent.overridden = merged.overridden;
        return merged.value;
      });
    } catch (e) {
      // Rien d'appliqué, préférences comprises ; la saisie reste dans le dialogue.
      if (live.current) setStatus({ kind: "failed", failure: asFailure(e) });
      return false;
    }
    // Écriture faite : les préférences de l'interface suivent.
    store.getState().updatePrefs(d.prefs);
    const applied = store.getState().settings;
    if (!live.current || applied === null) return false;
    // Valeur gardée différente de l'envoyée : ramenée aux bornes par le moteur.
    const clamped = sent.value !== null && !sameValue(sent.value, applied);
    // Réglages appliqués, avec ce qui a été saisi pendant l'enregistrement (lignes d'extension
    // fusionnées une à une) : cette saisie n'est pas appliquée, c'est dit, et OK ne ferme pas.
    const now = latest.current?.draft ?? d;
    const unapplied = !sameValue(d, now);
    const fresh = draftOf(applied, d.prefs, now.extensions);
    setLoaded({
      base: applied,
      draft: { ...mergeEdits(d, now, fresh).value, extensions: mergeExtRows(d.extensions, now.extensions, fresh.extensions) },
    });
    setStatus({ kind: "saved", mark, clamped, overridden: sent.overridden, unapplied });
    return !clamped && !unapplied;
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

  const Section = SECTIONS[section];
  const footNote = FOOT_NOTES[section];
  const checks = draft === null ? null : checksOf(section, draft);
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
        {status.overridden.length > 0 && (
          <span className="set-overridden" data-testid="settings-overridden">
            {" — "}
            {t("set-overridden", { fields: status.overridden.map((p) => overriddenLabel(p, t)).join(", "), count: status.overridden.length })}
          </span>
        )}
        {status.unapplied && (
          <span className="set-unapplied" data-testid="settings-unapplied">
            {" — "}
            {t("set-unapplied")}
          </span>
        )}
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
                  {checks.on.length > 0 && (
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
                  )}
                </div>
                <p className="set-desc">{t(`set-sec-${section}-desc`)}</p>
                <Section draft={draft} edit={edit} invalid={invalid} />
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
          {footNote !== undefined && <span className="set-foot-note">{t(footNote)}</span>}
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
