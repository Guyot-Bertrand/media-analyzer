// Dialogue d'export du rapport (RPT.EXPORT.01) : chemin du fichier saisi (autocomplétion par
// `Host.complete` : en M6a, pas de dialogue natif), format CSV (machine : point décimal, identique en
// toute langue) ou texte lisible (dans la langue de l'interface), messages du rapport filtré tel
// qu'à l'écran. Format proposé et dossier tirés des réglages (`logs.export_format`, `logs.work_dir`,
// à défaut le dossier du fichier ouvert). L'export est une tâche du moteur (`export_report`) : sa
// progression et son issue viennent de ses événements ; « Annuler » l'arrête (`cancel_job`), et le
// moteur ne touche alors pas au fichier.
import type { ExportFormat, JobId, ReportFilter, SessionId } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useClient, useHost } from "../../store/context";
import { failureLed, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import "./ExportDialog.css";

const EXTENSION: Record<ExportFormat, string> = { csv: "csv", text: "txt" };

/** Dossier d'un chemin, `/` final compris (vide sans `/`). */
export function dirOf(path: string): string {
  return path.slice(0, path.lastIndexOf("/") + 1);
}

/** Nom d'un fichier sans son extension. */
function stemOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

/** Chemin `path` dont l'extension d'export (`.csv`, `.txt`) suit le format. */
export function withExtension(path: string, format: ExportFormat): string {
  const m = /\.(csv|txt)$/i.exec(path);
  return m === null ? path : `${path.slice(0, m.index)}.${EXTENSION[format]}`;
}

type Phase =
  | { kind: "idle" }
  | { kind: "starting" }
  | { kind: "running"; job: JobId; path: string }
  | { kind: "refused"; error: Failure };

function asFailure(e: unknown): Failure {
  return e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
}

export function ExportDialog({
  session,
  filter,
  count,
  running = false,
  onClose,
}: {
  session: SessionId;
  /** Filtre du rapport à l'écran. */
  filter: ReportFilter;
  /** Messages sous ce filtre. */
  count: number;
  /** Une analyse tourne : l'export ne contiendra que les messages déjà enregistrés. */
  running?: boolean;
  onClose: () => void;
}): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const lang = locale === "en" ? "en" : "fr";
  const failureText = useFailureText();
  const client = useClient();
  const host = useHost();
  const id = useId();
  const dialog = useRef<HTMLDivElement>(null);
  const startButton = useRef<HTMLButtonElement>(null);

  const logs = useApp((s) => s.settings?.logs ?? null);
  const file = useApp((s) => s.session?.file ?? null);
  const current = useApp((s) => s.sessionId === session);
  const [format, setFormat] = useState<ExportFormat>(() => logs?.export_format ?? "csv");
  const [path, setPath] = useState(() => {
    const work = logs?.work_dir?.trim() ?? "";
    const dir = work !== "" ? `${work.replace(/\/+$/, "")}/` : file === null ? "/" : dirOf(file.path);
    const stem = file === null ? "media" : stemOf(file.name);
    return `${dir}${t("export-dlg-default-name", { stem })}.${EXTENSION[format]}`;
  });
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const completion = useRef(0);
  /** Annulation demandée pendant le lancement : la tâche est annulée dès que le moteur la nomme. */
  const cancelAsked = useRef(false);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [invalid, setInvalid] = useState<string | null>(null);
  const job = useApp((s) => (phase.kind === "running" ? (s.jobs[phase.job] ?? null) : null));

  // Focus sur l'action principale à l'ouverture (comme les dialogues d'erreur) ; rendu à l'élément
  // d'origine à la fermeture.
  useEffect(() => {
    const before = document.activeElement;
    startButton.current?.focus();
    return () => {
      if (before instanceof HTMLElement) before.focus();
    };
  }, []);

  const complete = (prefix: string): void => {
    const asked = ++completion.current;
    host.complete(prefix).then(
      (entries) => {
        if (asked !== completion.current) return;
        const dir = dirOf(prefix);
        setSuggestions(entries.map((e) => `${dir}${e.name}${e.isDir ? "/" : ""}`));
      },
      () => {
        // Complétion indisponible : la saisie reste libre.
        if (asked === completion.current) setSuggestions([]);
      },
    );
  };

  // État de l'export : tâche du moteur une fois lancée.
  let state: "idle" | "starting" | "running" | "done" | "failed" | "cancelled" = "idle";
  let failure: Failure | null = null;
  if (phase.kind === "starting") state = "starting";
  else if (phase.kind === "refused") {
    state = "failed";
    failure = phase.error;
  } else if (phase.kind === "running") {
    switch (job?.state) {
      case "done":
        state = "done";
        break;
      case "cancelled":
        state = "cancelled";
        break;
      case "failed":
        state = "failed";
        failure =
          job.error !== null ? new EngineFailure(job.error) : new TransportFailure("other", "export job failed without error");
        break;
      default:
        state = "running";
    }
  }
  if (!current && (state === "running" || state === "starting")) {
    state = "failed";
    failure = new EngineFailure({ type: "session_closed", session });
  }
  const busy = state === "running" || state === "starting";
  // Autre fichier ouvert pendant que le dialogue attend : il se ferme (un export en cours, lui,
  // finit sur « fichier fermé »).
  const idleElsewhere = !current && phase.kind === "idle";
  useEffect(() => {
    if (idleElsewhere) onClose();
  }, [idleElsewhere, onClose]);

  const start = (): void => {
    // Rien à exporter : ce refus prime sur un chemin invalide.
    if (count === 0) return;
    const p = path.trim();
    if (p === "") {
      setInvalid(t("export-dlg-path-empty"));
      return;
    }
    if (!p.startsWith("/")) {
      setInvalid(t("export-dlg-path-relative"));
      return;
    }
    setInvalid(null);
    cancelAsked.current = false;
    setPhase({ kind: "starting" });
    client.answer("export_report", { session, export: { path: p, format, filter, lang } }).then(
      ({ job: j }) => {
        setPhase({ kind: "running", job: j, path: p });
        // Annulé pendant le lancement : la tâche est annulée dès qu'elle est connue (hors de la
        // mise à jour d'état, qui peut être rejouée).
        if (cancelAsked.current) client.call("cancel_job", { session, job: j }).catch(() => undefined);
      },
      (e: unknown) => setPhase({ kind: "refused", error: asFailure(e) }),
    );
  };
  const cancel = (): void => {
    if (phase.kind === "starting") cancelAsked.current = true;
    if (phase.kind !== "running") return;
    client.call("cancel_job", { session, job: phase.job }).catch(() => undefined);
  };

  /** Échap : annule l'export en cours, sinon ferme ; la tabulation reste dans le dialogue. */
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      if (busy) cancel();
      else onClose();
      return;
    }
    if (e.key !== "Tab" || dialog.current === null) return;
    const focusable = [
      ...dialog.current.querySelectorAll<HTMLElement>("input:not([disabled]), button:not([disabled])"),
    ].filter((el) => !(el instanceof HTMLInputElement && el.type === "radio" && !el.checked));
    const first = focusable[0];
    const last = focusable.at(-1);
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last?.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first?.focus();
    }
  };

  const percent = job?.progress === null || job?.progress === undefined ? null : Math.round(job.progress * 100);
  let message: string | null = null;
  if (state === "done" && phase.kind === "running") message = t("export-dlg-done", { path: phase.path });
  else if (state === "cancelled") message = t("export-dlg-cancelled");
  else if (failure !== null) message = t("export-dlg-failed", { reason: failureText(failure).message });

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="export-dialog"
        data-testid="export-dialog"
        data-state={state}
        onKeyDown={onKeyDown}
      >
        <span id={`${id}-title`} className="export-title">
          {t("export-dlg-title")}
        </span>
        <span className="export-scope" data-testid="export-scope">
          {count === 0 ? t("export-dlg-nothing") : t("export-dlg-scope", { n: count, count: formatInt(count, lang) })}
        </span>
        {running && count > 0 && (
          <span className="export-partial" role="status" data-testid="export-partial">
            <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
            {t("export-dlg-partial")}
          </span>
        )}
        <label className="export-label" htmlFor={`${id}-path`}>
          {t("export-dlg-path")}
        </label>
        <Tooltip content={t("export-dlg-path-tip")}>
          <input
            id={`${id}-path`}
            className="export-path mono"
            data-testid="export-path"
            list={`${id}-paths`}
            value={path}
            spellCheck={false}
            disabled={busy}
            aria-invalid={invalid !== null}
            onChange={(e) => {
              const v = e.currentTarget.value;
              setPath(v);
              setInvalid(null);
              complete(v);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !busy) {
                e.preventDefault();
                start();
              }
            }}
          />
        </Tooltip>
        <datalist id={`${id}-paths`}>
          {suggestions.map((s) => (
            <option key={s} value={s} />
          ))}
        </datalist>
        {invalid !== null && (
          <span className="export-invalid" role="alert" data-testid="export-invalid">
            {invalid}
          </span>
        )}
        <div role="radiogroup" aria-label={t("export-dlg-format")} className="export-formats">
          {(["csv", "text"] as const).map((f) => (
            <label key={f} className="export-format">
              <Tooltip content={t(`export-dlg-format-${f}-tip`)}>
                <input
                  type="radio"
                  name={`${id}-format`}
                  value={f}
                  data-testid={`export-format-${f}`}
                  checked={format === f}
                  disabled={busy}
                  onChange={() => {
                    setFormat(f);
                    setPath((p) => withExtension(p, f));
                  }}
                />
              </Tooltip>
              {t(`export-dlg-format-${f}`)}
            </label>
          ))}
        </div>
        {state === "running" && (
          <div className="export-progress" data-testid="export-progress">
            <progress max={1} value={job?.progress ?? undefined} aria-label={t("export-dlg-running")} />
            <span className="mono">{percent === null ? t("export-dlg-running") : t("export-dlg-percent", { percent: formatInt(percent, lang) })}</span>
          </div>
        )}
        {message !== null && (
          <div className="export-message" role={failure !== null ? "alert" : "status"} data-testid="export-message">
            {failure !== null && <Led state={failureLed(failure)} size={14} label={t(LED_LABEL_IDS[failureLed(failure)])} />}
            {state === "done" && <Led state="ok" size={14} label={t(LED_LABEL_IDS.ok)} />}
            <span>{message}</span>
          </div>
        )}
        <div className="export-actions">
          {busy ? (
            <Tooltip content={t("export-dlg-cancel-tip")}>
              <button type="button" className="button button-secondary" data-testid="export-cancel" onClick={cancel}>
                {t("action-cancel")}
              </button>
            </Tooltip>
          ) : (
            <Tooltip content={t("export-dlg-close-tip")}>
              <button type="button" className="button button-secondary" data-testid="export-close" onClick={onClose}>
                {t("action-close")}
              </button>
            </Tooltip>
          )}
          <Tooltip content={t(count === 0 ? "export-dlg-nothing" : "export-dlg-start-tip")}>
            <button
              ref={startButton}
              type="button"
              className="button button-primary"
              data-testid="export-start"
              disabled={busy}
              aria-disabled={count === 0}
              onClick={start}
            >
              {t("export-dlg-start")}
            </button>
          </Tooltip>
        </div>
      </div>
    </div>,
    document.body,
  );
}
