// Dialogue d'export (RPT.EXPORT.01) du rapport ou du contenu d'une vue : chemin du fichier saisi
// (autocomplétion par `Host.complete` : en M6a, pas de dialogue natif), format CSV (machine : point
// décimal, identique en toute langue) ou texte lisible (dans la langue de l'interface). Rapport :
// messages du rapport filtré tel qu'à l'écran (`export_report`). Vue : contenu figé au choix de
// l'export (`export_view` ; l'image d'une vue d'image est celle que le dialogue nomme, même si l'image
// courante change pendant qu'il attend). Format proposé et dossier tirés des réglages
// (`logs.export_format`, `logs.work_dir`, à défaut le dossier du fichier ouvert). L'export est une
// tâche du moteur : sa progression et son issue viennent de ses événements ; « Annuler » l'arrête
// (`cancel_job`), et le moteur ne touche alors pas au fichier.
// Diagnostic (DIAG.EXPORT.01, `export_diagnostic`) : texte seulement, donc sans choix de format ; le
// dialogue dit ce que le fichier contient, ce qu'il ne contient pas et que rien n'est envoyé. Le nom
// proposé est fixe, jamais celui du fichier ouvert (`diagnosticName.ts`).
import type { ExportedView, ExportFormat, JobId, ReportFilter, SessionId } from "@contract";
import { useEffect, useId, useRef, useState, type JSX, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { restoreFocus, trapTab, useModal } from "../Dialog/modal";
import { asFailure, EngineFailure, TransportFailure } from "../../api/errors";
import { formatPid } from "../../format/pid";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useClient, useHost } from "../../store/context";
import { failureLed, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { useAnalyses } from "../../hooks/useAnalyses";
import { timeText, waitText } from "../TimingView/format";
import { useTimingView } from "../TimingView/useTiming";
import { Tooltip } from "../Tooltip/Tooltip";
import { localFolder, proposeDiagnostic, type DiagnosticName } from "./diagnosticName";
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

/**
 * Ce que le dialogue exporte : le rapport sous un filtre (avec le nombre de messages), ou le contenu
 * d'une vue, figé au choix de l'export. `presIdx` : rang de présentation de l'image d'une vue
 * d'image (`syntax_tree`, `frame_data`), nommé dans le dialogue. Diagnostic : `presIdx` de la vidéo
 * `video` est l'image choisie, figée à l'ouverture du dialogue ; sans elle, le début du fichier.
 */
export type ExportSource =
  | { kind: "report"; filter: ReportFilter; count: number }
  | { kind: "view"; view: ExportedView; presIdx?: number }
  | { kind: "diagnostic"; presIdx?: number; video?: number }
  | FrameWait;

/**
 * Vue d'image dont le rang de décodage se lit encore (`problem` : `null`), ou n'a pas pu se lire
 * (échec de la lecture, image absente de l'index) : l'image est nommée, l'export reste inactif.
 */
export interface FrameWait {
  kind: "frame";
  type: "syntax_tree" | "frame_data";
  presIdx: number;
  problem: Failure | "missing" | null;
}

/** Nom de fichier proposé pour chaque vue (`{ $stem }` : nom du fichier ouvert). */
const VIEW_NAME_IDS: Record<ExportedView["type"], string> = {
  structure: "export-dlg-name-structure",
  syntax_tree: "export-dlg-name-syntax",
  frame_data: "export-dlg-name-frame",
  tr_summary: "export-dlg-name-transport",
  bitrates: "export-dlg-name-bitrates",
  timing: "export-dlg-name-timing",
};

const TITLE_IDS: Record<ExportSource["kind"], string> = {
  report: "export-dlg-title",
  view: "export-dlg-view-title",
  frame: "export-dlg-view-title",
  diagnostic: "export-dlg-diag-title",
};

const DONE_IDS: Record<ExportSource["kind"], string> = {
  report: "export-dlg-done",
  view: "export-dlg-view-done",
  frame: "export-dlg-view-done",
  diagnostic: "export-dlg-diag-done",
};

/** Textes d'un diagnostic selon ce que le moteur peut décrire de la source. */
const DIAG_IDS = {
  ts: { frame: "export-dlg-diag-frame-ts", start: "export-dlg-diag-start-ts", content: "export-dlg-diag-content-ts" },
  index: { frame: "export-dlg-diag-frame-index", start: "export-dlg-diag-start-index", content: "export-dlg-diag-content-index" },
  unopened: { frame: "export-dlg-diag-unopened", start: "export-dlg-diag-unopened", content: "export-dlg-diag-content-unopened" },
} as const;

const NAME_NOTES = {
  home: { led: "info", id: "export-dlg-diag-name-home" },
  unchecked: { led: "warn", id: "export-dlg-diag-name-unchecked" },
} as const;

type Phase =
  | { kind: "idle" }
  | { kind: "starting" }
  | { kind: "running"; job: JobId; path: string }
  | { kind: "refused"; error: Failure };


/** Ce que vaudront les colonnes des buffers, si leur contrôle n'est pas fini. */
function TimingNote({ session, video }: { session: SessionId; video: number }): JSX.Element | null {
  const t = useT();
  const { view } = useTimingView(session, video);
  const analyses = useAnalyses(session);
  if (view === null) return null;
  // Avant tout état de passe : relancer un contrôle sur un fichier réécrit échouerait.
  if (view.stale) {
    return (
      <span className="export-partial" role="status" data-testid="export-timing-note">
        <Led state="warn" size={12} label={t(LED_LABEL_IDS.warn)} />
        {t("export-dlg-timing-stale")}
      </span>
    );
  }
  const { buffers } = view;
  if (buffers.type === "done") return null;
  const wait = buffers.type === "waiting" || buffers.type === "running";
  const state = wait ? "run" : "info";
  // Un contrôle impossible ne se conseille pas.
  const possible = analyses?.analyses.find((a) => a.kind === "buffers")?.available !== false;
  const text = !possible
    ? t("export-dlg-timing-impossible")
    : buffers.type === "off" && !waitText(view.buffers_wait).launch
      ? t("export-dlg-timing-index")
      : buffers.type === "cancelled" || buffers.type === "failed"
        ? t("export-dlg-timing-part", { percent: buffers.percent })
        : t(wait ? "export-dlg-timing-wait" : "export-dlg-timing-none");
  return (
    <span className="export-partial" role="status" data-testid="export-timing-note">
      <Led state={state} size={12} label={t(LED_LABEL_IDS[state])} />
      {text}
    </span>
  );
}

export function ExportDialog({
  session,
  source,
  running = false,
  folder = null,
  onClose,
}: {
  session: SessionId;
  /** Rapport (filtre à l'écran, messages sous ce filtre) ou contenu d'une vue. */
  source: ExportSource;
  /**
   * Une analyse tourne : l'export du rapport ne contiendra que les messages déjà enregistrés ; celui
   * d'une vue remplie par l'analyse du transport (Transport, Débits), que ce qui est déjà mesuré.
   */
  running?: boolean;
  /** Diagnostic : dossier du fichier ouvert, même en échec (`null` : inconnu, ou une URL). */
  folder?: string | null;
  onClose: () => void;
}): JSX.Element {
  useModal();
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
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  // Rien à exporter : seul le rapport sous un filtre sans message est vide.
  const count = source.kind === "report" ? source.count : null;
  const empty = count === 0;
  // Vue d'image sans rang de décodage (en lecture ou illisible) : rien à lancer.
  const frameWait = source.kind === "frame" ? source : null;
  const file = useApp((s) => s.session?.file ?? null);
  const currentSession = useApp((s) => s.sessionId);
  const current = currentSession === session;
  const [format, setFormat] = useState<ExportFormat>(() => logs?.export_format ?? "csv");
  const diagnostic = source.kind === "diagnostic";
  /** Dossier du diagnostic : celui des réglages, à défaut celui du fichier ouvert (figé à l'ouverture). */
  const [diagFolder] = useState(() => {
    const work = logs?.work_dir?.trim() ?? "";
    return work === "" ? folder : localFolder(`${work.replace(/\/+$/, "")}/`) ?? folder;
  });
  /** Diagnostic : le premier nom libre se cherche encore (rien n'est lancé sans lui, ou sans saisie). */
  const [naming, setNaming] = useState(diagnostic);
  const typed = useRef(false);
  const [proposed, setProposed] = useState<DiagnosticName | null>(null);
  const blocked = empty || frameWait !== null || naming;
  const [path, setPath] = useState(() => {
    if (diagnostic) return `${diagFolder ?? "/"}diagnostic.txt`;
    const work = logs?.work_dir?.trim() ?? "";
    const dir = work !== "" ? `${work.replace(/\/+$/, "")}/` : file === null ? "/" : dirOf(file.path);
    const stem = file === null ? "media" : stemOf(file.name);
    const viewType = source.kind === "view" ? source.view.type : source.kind === "frame" ? source.type : null;
    const name = viewType === null ? t("export-dlg-default-name", { stem }) : t(VIEW_NAME_IDS[viewType], { stem });
    return `${dir}${name}.${EXTENSION[format]}`;
  });
  const [suggestions, setSuggestions] = useState<string[]>([]);
  const completion = useRef(0);
  /** Annulation demandée pendant le lancement : la tâche est annulée dès que le moteur la nomme. */
  const cancelAsked = useRef(false);
  const lastJob = useRef<JobId | null>(null);
  /** Annulation demandée : le dialogue peut se fermer, même si la tâche tarde à s'arrêter (partage muet). */
  const [cancelling, setCancelling] = useState(false);
  /** Annulation refusée ou restée sans réponse : elle peut être redemandée. */
  const [cancelFailure, setCancelFailure] = useState<Failure | null>(null);
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [invalid, setInvalid] = useState<string | null>(null);
  // Sélecteur sans état local (revue finale V-I1) : un sélecteur qui lirait `phase` pourrait manquer
  // l'événement `done` arrivé entre le rendu et l'effet d'abonnement ; la tâche se tire au rendu.
  const jobs = useApp((s) => s.jobs);
  const job = phase.kind === "running" ? (jobs[phase.job] ?? null) : null;

  // Focus sur l'action principale à l'ouverture (comme les dialogues d'erreur) ; rendu à l'élément
  // d'origine à la fermeture.
  useEffect(() => {
    const before = document.activeElement;
    startButton.current?.focus();
    return () => restoreFocus(before);
  }, []);

  useEffect(() => {
    if (!diagnostic) return;
    let gone = false;
    void proposeDiagnostic(host, diagFolder).then((free) => {
      if (gone) return;
      if (!typed.current) {
        setPath(free.path);
        setProposed(free);
      }
      setNaming(false);
    });
    return () => {
      gone = true;
    };
  }, [diagnostic, host, diagFolder]);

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
  // Rang de décodage de l'image illisible : dit dans le dialogue (aucun export lancé).
  const frameProblem = frameWait?.problem ?? null;
  if (frameProblem !== null && phase.kind === "idle") {
    state = "failed";
    if (frameProblem !== "missing") failure = frameProblem;
  }
  const busy = state === "running" || state === "starting";
  // Autre fichier ouvert pendant que le dialogue attend : il se ferme (un export en cours, lui,
  // finit sur « fichier fermé »).
  const idleElsewhere = !current && phase.kind === "idle";
  useEffect(() => {
    if (idleElsewhere) onClose();
  }, [idleElsewhere, onClose]);

  /** Annule la tâche `job` ; un refus rend « Annuler » et se dit. */
  const cancelJob = (job: JobId): void => {
    client.call("cancel_job", { session, job }).catch((e: unknown) => {
      // Tâche finie entre-temps, et une autre lancée : ce refus n'est pas le sien.
      if (lastJob.current !== job) return;
      setCancelling(false);
      setCancelFailure(asFailure(e));
    });
  };

  const start = (): void => {
    // Rien à exporter (ou rang de l'image pas encore lu) : ce refus prime sur un chemin invalide.
    if (blocked) return;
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
    lastJob.current = null;
    setCancelling(false);
    setCancelFailure(null);
    setPhase({ kind: "starting" });
    if (source.kind === "frame") return;
    const asked =
      source.kind === "report"
        ? client.answer("export_report", { session, export: { path: p, format, filter: source.filter, lang } })
        : source.kind === "view"
          ? client.answer("export_view", { session, export: { path: p, format, view: source.view, lang } })
          : client.answer("export_diagnostic", {
              session,
              export: {
                path: p,
                ...(source.video === undefined || source.presIdx === undefined ? {} : { picture: { video: source.video, pres_idx: source.presIdx } }),
                lang,
              },
            });
    asked.then(
      ({ job: j }) => {
        lastJob.current = j;
        setPhase({ kind: "running", job: j, path: p });
        // Annulé pendant le lancement : la tâche est annulée dès qu'elle est connue (hors de la
        // mise à jour d'état, qui peut être rejouée).
        if (cancelAsked.current) cancelJob(j);
      },
      (e: unknown) => setPhase({ kind: "refused", error: asFailure(e) }),
    );
  };
  const cancel = (): void => {
    setCancelling(true);
    setCancelFailure(null);
    if (phase.kind === "starting") cancelAsked.current = true;
    if (phase.kind !== "running") return;
    cancelJob(phase.job);
  };

  const stopping = busy && cancelling;
  /** Raison d'une annulation qui n'est pas passée, tant que l'export dure. */
  const notCancelled = busy ? cancelFailure : null;
  // « Exporter » se désactive au lancement, « Annuler » disparaît une fois actionné ou l'export fini :
  // le focus perdu va au dialogue (à aucun bouton, une 2e Entrée annulerait), sinon Échap n'annulerait
  // et ne fermerait plus rien, et Tab sortirait du dialogue.
  useEffect(() => {
    const active = document.activeElement;
    if (active === null || active === document.body || active.matches(":disabled")) dialog.current?.focus();
  }, [busy, stopping]);

  /** Échap : annule l'export en cours, sinon (ou annulation déjà demandée, même en vain) ferme ; la tabulation reste dans le dialogue. */
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (e.key === "Escape") {
      e.preventDefault();
      if (busy && !stopping && notCancelled === null) cancel();
      else onClose();
      return;
    }
    trapTab(e, dialog.current);
  };

  // Ce que le moteur peut décrire : les paquets d'un TS seulement ; ni piste ni index sans source ouverte.
  const root = current ? (file?.root.type ?? null) : null;
  const diagIds = DIAG_IDS[root === null ? "unopened" : root === "transport_stream" ? "ts" : "index"];
  /** Portée d'un diagnostic, selon l'image choisie (`undefined` : aucune) et la source. */
  const diagnosticScope = (pres: number | undefined): string => {
    if (pres !== undefined) return t(diagIds.frame, { pres: formatInt(pres, lang) });
    // Autre source (manifeste seul) : rien ne dit qu'elle a des images.
    return t(root === "other" ? "export-dlg-diag-none" : diagIds.start);
  };

  /** Ce que la vue exporte, dit dans le dialogue (l'image d'une vue d'image par ses deux rangs). */
  const viewScope = (v: Extract<ExportSource, { kind: "view" }> | null): string => {
    if (v === null) return "";
    const view = v.view;
    switch (view.type) {
      case "structure":
        return t("export-dlg-view-structure");
      case "syntax_tree":
      case "frame_data":
        return t(view.type === "syntax_tree" ? "export-dlg-view-syntax" : "export-dlg-view-frame", {
          pres: v.presIdx === undefined ? "—" : formatInt(v.presIdx, lang),
          decode: formatInt(view.decode_idx, lang),
        });
      case "tr_summary": {
        const pids = view.pids ?? [];
        return pids.length === 0
          ? t("export-dlg-view-transport-all")
          : t("export-dlg-view-transport", { pids: pids.map((p) => formatPid(p, upper)).join(", ") });
      }
      case "bitrates":
        return t("export-dlg-view-bitrates", { ms: formatInt(view.window_ms, lang) });
      case "timing":
        // Le texte est la liste des défauts, le CSV une ligne par image : la fenêtre ne vaut que pour lui.
        if (format === "text") return t("export-dlg-view-timing-text");
        return view.from == null || view.to == null
          ? t("export-dlg-view-timing-all")
          : t("export-dlg-view-timing", { from: timeText(view.from), to: timeText(view.to) });
    }
  };

  const percent = job?.progress === null || job?.progress === undefined ? null : Math.round(job.progress * 100);
  let message: string | null = null;
  if (state === "done" && phase.kind === "running") {
    message = t(DONE_IDS[source.kind], { path: phase.path });
  }
  else if (stopping) message = t("export-dlg-cancelling");
  else if (notCancelled !== null) message = t("export-dlg-cancel-failed", { reason: failureText(notCancelled).message });
  else if (state === "cancelled") message = t("export-dlg-cancelled");
  else if (frameProblem !== null && phase.kind === "idle") {
    const pres = formatInt(frameWait?.presIdx ?? 0, lang);
    message =
      frameProblem === "missing"
        ? t("export-dlg-frame-missing", { pres })
        : t("export-dlg-frame-failed", { pres, reason: failureText(frameProblem).message });
  } else if (failure !== null) message = t("export-dlg-failed", { reason: failureText(failure).message });

  return createPortal(
    <div className="dialog-backdrop">
      <div
        ref={dialog}
        role="dialog"
        aria-modal="true"
        aria-labelledby={`${id}-title`}
        className="export-dialog"
        tabIndex={-1}
        data-testid="export-dialog"
        data-state={state}
        onKeyDown={onKeyDown}
      >
        <span id={`${id}-title`} className="export-title">
          {t(TITLE_IDS[source.kind])}
        </span>
        <span className="export-scope" data-testid="export-scope">
          {frameWait !== null
            ? t(frameWait.type === "syntax_tree" ? "export-dlg-view-syntax-wait" : "export-dlg-view-frame-wait", {
                pres: formatInt(frameWait.presIdx, lang),
              })
            : source.kind === "diagnostic"
            ? diagnosticScope(source.presIdx)
            : count === null
            ? viewScope(source.kind === "view" ? source : null)
            : count === 0
              ? t("export-dlg-nothing")
              : t("export-dlg-scope", { n: count, count: formatInt(count, lang) })}
        </span>
        {running && !empty && (source.kind === "report" || source.kind === "view") && (
          <span className="export-partial" role="status" data-testid="export-partial">
            <Led state="run" size={12} label={t(LED_LABEL_IDS.run)} />
            {t(source.kind === "report" ? "export-dlg-partial" : "export-dlg-partial-view")}
          </span>
        )}
        {source.kind === "view" && source.view.type === "timing" && format === "csv" && <TimingNote session={session} video={source.view.video} />}
        {diagnostic && (
          <ul className="export-diagnostic" data-testid="export-diagnostic">
            <li>{t(diagIds.content)}</li>
            <li>{t("export-dlg-diag-absent")}</li>
            <li>{t("export-dlg-diag-sent")}</li>
          </ul>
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
              typed.current = true;
              setNaming(false);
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
        {proposed !== null && proposed.note !== null && path === proposed.path && (
          <span className="export-partial" role="status" data-testid="export-name-note">
            <Led state={NAME_NOTES[proposed.note].led} size={12} label={t(LED_LABEL_IDS[NAME_NOTES[proposed.note].led])} />
            {t(NAME_NOTES[proposed.note].id)}
          </span>
        )}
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
        {!diagnostic && (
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
        )}
        {state === "running" && (
          <div className="export-progress" data-testid="export-progress">
            <progress max={1} value={job?.progress ?? undefined} aria-label={t("export-dlg-running")} />
            <span className="mono">{percent === null ? t("export-dlg-running") : t("export-dlg-percent", { percent: formatInt(percent, lang) })}</span>
          </div>
        )}
        {message !== null && (
          <div className="export-message" role={state === "failed" || notCancelled !== null ? "alert" : "status"} data-testid="export-message">
            {failure !== null && <Led state={failureLed(failure)} size={14} label={t(LED_LABEL_IDS[failureLed(failure)])} />}
            {notCancelled !== null && <Led state={failureLed(notCancelled)} size={14} label={t(LED_LABEL_IDS[failureLed(notCancelled)])} />}
            {state === "done" && <Led state="ok" size={14} label={t(LED_LABEL_IDS.ok)} />}
            <span>{message}</span>
          </div>
        )}
        <div className="export-actions">
          {busy && !stopping && (
            <Tooltip content={t("export-dlg-cancel-tip")}>
              <button type="button" className="button button-secondary" data-testid="export-cancel" onClick={cancel}>
                {t("action-cancel")}
              </button>
            </Tooltip>
          )}
          {(!busy || stopping || notCancelled !== null) && (
            <Tooltip content={t("export-dlg-close-tip")}>
              <button type="button" className="button button-secondary" data-testid="export-close" onClick={onClose}>
                {t("action-close")}
              </button>
            </Tooltip>
          )}
          <Tooltip
            content={t(empty ? "export-dlg-nothing" : frameWait !== null ? "export-dlg-frame-wait-tip" : naming ? "export-dlg-diag-naming-tip" : "export-dlg-start-tip")}
          >
            <button
              ref={startButton}
              type="button"
              className="button button-primary"
              data-testid="export-start"
              disabled={busy}
              aria-disabled={blocked}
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
