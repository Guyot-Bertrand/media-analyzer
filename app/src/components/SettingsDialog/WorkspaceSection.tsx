// Section Espace de travail des réglages (Reglages.dc.html, WORK.MAX.01, WORK.EMPTY.01) : dossier de
// travail (`logs.work_dir`, venu de la section Journaux), taille maximale (`workspace.max_size_mib`,
// appliquée aussitôt par le moteur), place occupée (`workspace_usage`, en Mio ou Gio, relue à
// l'ouverture de la section, quand la taille maximale appliquée change et après un vidage),
// « Vider l'espace de travail » (`empty_workspace`) : refusé tant qu'un contenu est ouvert
// (`can_empty` faux : bouton `aria-disabled`, raison dite et liée au bouton), sinon confirmation
// en ligne (focus sur « Annuler », Échap annule sans fermer les réglages) ; le focus revient au
// bouton à la fin. Numéros de demande propres au module : jamais remis à zéro, une réponse
// périmée (section refermée et rouverte comprise) est ignorée.
import { MAX_SIZE_MIB_MAX, MAX_SIZE_MIB_MIN, type CleanupSummary, type WorkspaceUsageView } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { formatIec, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useClient } from "../../store/context";
import { useFailureText, type Failure } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { Group, NumberInput } from "./controls";
import { asFailure, parseNumber, setNumber, type SectionProps } from "./model";
import { WorkDirField } from "./WorkDirField";

type Usage = { kind: "loading" } | { kind: "ready"; value: WorkspaceUsageView } | { kind: "failed"; failure: Failure };

type Emptying =
  | { kind: "idle" }
  | { kind: "confirm" }
  | { kind: "running" }
  | { kind: "done"; summary: CleanupSummary }
  | { kind: "failed"; failure: Failure };

const MIB = 1024 * 1024;

/** Dernière lecture de la place occupée demandée (toutes sections confondues). */
let usageAsked = 0;
/** Dernier vidage demandé. */
let emptyAsked = 0;

export function WorkspaceSection({ draft: d, edit, invalid }: SectionProps): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const client = useClient();
  const id = useId();
  const [usage, setUsage] = useState<Usage>({ kind: "loading" });
  const [emptying, setEmptying] = useState<Emptying>({ kind: "idle" });
  const emptyButton = useRef<HTMLButtonElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const live = useRef(true);
  /** Taille maximale appliquée par le moteur : changée, la place occupée est relue (borne). */
  const appliedMax = useApp((s) => s.settings?.workspace?.max_size_mib ?? null);

  const readUsage = (): void => {
    const n = ++usageAsked;
    client.call("workspace_usage", {}).then(
      (value) => {
        if (live.current && n === usageAsked) setUsage({ kind: "ready", value });
      },
      (e: unknown) => {
        if (live.current && n === usageAsked) setUsage({ kind: "failed", failure: asFailure(e) });
      },
    );
  };

  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  useEffect(() => {
    readUsage();
    // Relue à l'ouverture et quand la borne appliquée change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [appliedMax]);

  // Confirmation affichée : le focus va sur « Annuler » (choix sans effet).
  useEffect(() => {
    if (emptying.kind === "confirm") cancelButton.current?.focus();
  }, [emptying.kind]);

  const value = usage.kind === "ready" ? usage.value : null;
  const busy = value !== null && !value.can_empty;
  const running = emptying.kind === "running";
  const off = value === null || busy || running;
  const busyId = `${id}-busy`;
  /** Taille maximale saisie, en Mio (conversion montrée en Gio) ; `null` si invalide. */
  const maxMib = parseNumber("max_size_mib", d.numbers.max_size_mib);
  const confirmId = `${id}-confirm`;

  const closeConfirm = (): void => {
    // Focus rendu au bouton avant que la confirmation disparaisse : jamais perdu.
    emptyButton.current?.focus();
    setEmptying({ kind: "idle" });
  };

  const empty = (): void => {
    emptyButton.current?.focus();
    setEmptying({ kind: "running" });
    const n = ++emptyAsked;
    const settle = (next: Emptying): void => {
      if (!live.current || n !== emptyAsked) return;
      setEmptying(next);
      // Place occupée relue après le vidage, réussi ou non.
      readUsage();
    };
    client.call("empty_workspace", {}).then(
      (summary) => settle({ kind: "done", summary }),
      (e: unknown) => settle({ kind: "failed", failure: asFailure(e) }),
    );
  };

  const onConfirmKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key !== "Escape") return;
    // Échap annule le vidage, pas les réglages.
    e.preventDefault();
    e.stopPropagation();
    closeConfirm();
  };

  let meter: JSX.Element;
  if (usage.kind === "loading") {
    meter = (
      <span className="set-ws-usage" role="status">
        {t("set-ws-used-loading")}
      </span>
    );
  } else if (usage.kind === "failed") {
    const { message } = failureText(usage.failure);
    meter = (
      <span className="set-ws-usage set-error" role="status">
        {t("set-ws-used-failed", { reason: message })}
      </span>
    );
  } else {
    const u = usage.value;
    const used = formatIec(u.used_bytes, l);
    const max = u.max_bytes;
    const pct = max === null || max <= 0 ? null : Math.min(100, Math.round((u.used_bytes / max) * 100));
    const text = max === null ? used : t("set-ws-used-of", { used, max: formatIec(max, l) });
    meter = (
      <span className="set-ws-usage" data-testid="set-ws-usage">
        {pct !== null && (
          <span
            role="meter"
            aria-label={t("set-ws-used")}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={pct}
            aria-valuetext={text}
            className="set-meter"
          >
            <span className="set-meter-fill" style={{ width: `${pct}%` }} />
          </span>
        )}
        <span className="mono" data-testid="set-ws-used">
          {text}
        </span>
        {u.free_disk_bytes !== null && <span className="set-ws-free">{t("set-ws-free", { free: formatIec(u.free_disk_bytes, l) })}</span>}
      </span>
    );
  }

  let outcome: JSX.Element | null = null;
  if (emptying.kind === "running") {
    outcome = (
      <p className="set-note" role="status">
        {t("set-ws-emptying")}
      </p>
    );
  } else if (emptying.kind === "done") {
    outcome = (
      <p className="set-note" role="status" data-testid="set-ws-emptied">
        {t("set-ws-emptied", { count: emptying.summary.removed_files, size: formatIec(emptying.summary.freed_bytes, l) })}
      </p>
    );
  } else if (emptying.kind === "failed") {
    const { message, detail } = failureText(emptying.failure);
    outcome = (
      <p className="set-note set-error" role="alert" data-testid="set-ws-empty-failed">
        {t("set-ws-empty-failed", { reason: detail ?? message })}
      </p>
    );
  }

  return (
    <>
      <Group title={t("set-ws-grp-folder")}>
        <div className="set-row set-row-wide">
          <span className="set-row-label" aria-hidden="true">
            {t("set-work-dir")}
          </span>
          <WorkDirField value={d.workDir} onChange={(workDir) => edit((x) => ({ ...x, workDir }))} />
        </div>
        <p className="set-note">{t("set-work-dir-note")}</p>
        <div className="set-row">
          <span className="set-row-label">{t("set-ws-max")}</span>
          <NumberInput
            rowLabel={t("set-ws-max")}
            label=""
            unit={t("set-unit-mib")}
            tip={t("set-ws-max-tip", { min: formatInt(MAX_SIZE_MIB_MIN, l), max: formatInt(MAX_SIZE_MIB_MAX, l) })}
            value={d.numbers.max_size_mib}
            invalid={invalid("max_size_mib")}
            onChange={(v) => setNumber(edit, "max_size_mib", v)}
          />
          {maxMib !== null && (
            <span className="set-unit mono" data-testid="set-ws-max-hint">
              {t("set-ws-max-hint", { size: formatIec(maxMib * MIB, l) })}
            </span>
          )}
        </div>
        <div className="set-row">
          <span className="set-row-label">{t("set-ws-used")}</span>
          {meter}
        </div>
      </Group>
      <Group title={t("set-ws-grp-cleanup")}>
        <div className="set-row">
          <span className="set-row-label" aria-hidden="true">
            {t("set-ws-empty")}
          </span>
          <Tooltip content={busy ? t("set-ws-empty-busy") : t("set-ws-empty-tip")}>
            <button
              ref={emptyButton}
              type="button"
              className="set-button"
              data-testid="set-ws-empty"
              aria-disabled={off || undefined}
              aria-describedby={busy ? busyId : undefined}
              aria-expanded={emptying.kind === "confirm"}
              aria-controls={emptying.kind === "confirm" ? confirmId : undefined}
              onClick={() => {
                if (!off) setEmptying({ kind: "confirm" });
              }}
            >
              {t("set-ws-empty")}
            </button>
          </Tooltip>
        </div>
        {busy && (
          <p id={busyId} className="set-note" data-testid="set-ws-empty-busy">
            {t("set-ws-empty-busy")}
          </p>
        )}
        {emptying.kind === "confirm" && value !== null && (
          <div
            id={confirmId}
            role="group"
            aria-label={t("set-ws-empty-confirm-label")}
            aria-describedby={`${confirmId}-text`}
            className="set-confirm"
            data-testid="set-ws-confirm"
            onKeyDown={onConfirmKey}
          >
            <span id={`${confirmId}-text`}>{t("set-ws-empty-confirm", { size: formatIec(value.used_bytes, l) })}</span>
            <span className="set-spacer" />
            <Tooltip content={t("set-ws-empty-no-tip")}>
              <button ref={cancelButton} type="button" className="set-button" onClick={closeConfirm}>
                {t("action-cancel")}
              </button>
            </Tooltip>
            <Tooltip content={t("set-ws-empty-yes-tip")}>
              <button type="button" className="set-button set-button-danger" data-testid="set-ws-confirm-yes" onClick={empty}>
                {t("set-ws-empty-yes")}
              </button>
            </Tooltip>
          </div>
        )}
        {outcome}
      </Group>
    </>
  );
}
