// Vue Transport (TransportView.dc.html) : tableau de bord TR 101 290 (TS.TR.VIEW.01) — les 13
// indicateurs en deux sections (priorités 1 et 2), chacun avec la LED de l'état rendu par le
// moteur, le nombre d'occurrences, la première et la dernière occurrence (cliquables : leur image
// devient l'image courante) et un mini-histogramme sur la durée du fichier ; filtre par PID ;
// synthèse des priorités et de l'avancement ; informations PCR. Résultats progressifs
// (TS.TR.PARTIAL.01) : le tableau de bord est relu à chaque événement de la tâche `transport` de
// la session (aucune minuterie), sans abandonner la lecture en vol, et montre la progression et
// l'état partiel (indicateurs « en cours »). L'analyse se lance, s'interrompt et se relance d'ici
// (`start_analysis`, `cancel_job`). Tout vient de `tr_dashboard` (`indicators`), `tr_histogram`
// et `pcr_info` : aucun état n'est déduit ici ; noms des indicateurs normatifs jamais traduits.
import type { AnalysisRef, IndicatorView, JobInfo, OccurrenceRef, StructureNode, TrDashboard } from "@contract";
import { useEffect, useId, useMemo, useState, type JSX, type KeyboardEvent } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { formatPid } from "../../format/pid";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { goToFrame } from "../../store/goto";
import { EmptyState, LoadingState, ViewError, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { Histogram } from "./Histogram";
import { INDICATOR_NAMES, formatArrival, pidsOf, stateLabelId, stateLed } from "./indicators";
import { PcrPanel } from "./PcrPanel";
import "./TransportView.css";

/** Genres lancés par la vue : TR 101 290 et débits, une seule passe sur le fichier. */
const TRANSPORT_KINDS = ["tr101290", "bitrate"] as const;

function asFailure(e: unknown): Failure {
  return e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
}

/** Part lue du fichier, en pour cent entiers (arrondi inférieur). */
function percentOf(a: AnalysisRef): number {
  return a.bytes_total > 0 ? Math.floor((a.bytes_done * 100) / a.bytes_total) : 0;
}

/** LED et texte de l'état de l'analyse reflétée. */
function runState(
  a: AnalysisRef | null,
  job: JobInfo | undefined,
  t: ReturnType<typeof useT>,
  l: "fr" | "en",
): { led: LedState; text: string } {
  if (a === null) return { led: "off", text: t("tr-state-none") };
  const percent = formatInt(percentOf(a), l);
  switch (a.state) {
    case "running":
      if (a.run === 0 || job?.step === "waiting_for_index" || job?.step === "waiting_for_slot") {
        return { led: "run", text: t("tr-state-waiting") };
      }
      return { led: "run", text: t("tr-state-running", { percent }) };
    case "complete":
      return { led: "ok", text: t("tr-state-complete", { size: formatBytes(a.bytes_total, l) }) };
    case "cancelled":
      return { led: "warn", text: t("tr-state-cancelled", { percent }) };
    case "failed":
      return { led: "err", text: t("tr-state-failed", { percent }) };
  }
}

export function TransportView({ root, compact = false }: { root: StructureNode | null; compact?: boolean }): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const n = (v: number): string => formatInt(v, l);
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const gridId = useId();

  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const jobs = useApp((s) => s.jobs);
  const session = ready ? sessionId : null;

  // Événements de la tâche de transport de la session (et relecture de l'état) : chacun demande
  // une relecture du tableau de bord.
  const [events, setEvents] = useState<{ session: number | null; n: number }>({ session: null, n: 0 });
  useEffect(() => {
    if (session === null) return undefined;
    return client.onEvent((e) => {
      const hit = e.type === "resync" || (e.type === "job" && e.job.kind === "transport" && e.job.session === session);
      if (hit) setEvents((x) => ({ session, n: x.session === session ? x.n + 1 : 1 }));
    });
  }, [client, session]);
  const wanted = String(events.session === session ? events.n : 0);

  // Filtre par PID, propre à la session.
  const [filter, setFilter] = useState<{ session: number | null; pid: number | null }>({ session: null, pid: null });
  const pid = filter.session === session ? filter.pid : null;
  const { pids: allPids, pcrPids } = useMemo(() => pidsOf(root), [root]);

  const [attempt, setAttempt] = useState(0);
  const q = useCoalescedQuery(
    "tr_dashboard",
    session === null ? null : { session, pids: pid === null ? [] : [pid] },
    wanted,
    attempt,
  );
  // Réponse, sinon la précédente de la même session (pendant une relecture, et après un échec pour
  // l'état de l'analyse de la barre d'outils ; la vue montre alors l'échec).
  const dash: TrDashboard | null = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  const analysis = dash?.analysis ?? null;
  const job = analysis?.job === null || analysis?.job === undefined ? undefined : jobs[analysis.job];

  // Lancement, interruption.
  const [action, setAction] = useState<{ session: number; state: "sent" | Failure } | null>(null);
  const act = action !== null && action.session === session ? action.state : null;
  const run = (send: () => Promise<unknown>): void => {
    if (session === null) return;
    setAction({ session, state: "sent" });
    send().then(
      () => setAction((x) => (x !== null && x.session === session ? null : x)),
      (e: unknown) => setAction((x) => (x !== null && x.session === session ? { session, state: asFailure(e) } : x)),
    );
  };
  const launch = (): void => {
    if (session !== null) run(() => client.answer("start_analysis", { session, kinds: [...TRANSPORT_KINDS] }));
  };
  const stop = (): void => {
    const j = analysis?.job ?? null;
    if (session !== null && j !== null) run(() => client.call("cancel_job", { session, job: j }));
  };

  // Ligne active de la grille (une seule tabulation).
  const [active, setActive] = useState<{ session: number | null; index: number }>({ session: null, index: 0 });
  const indicators = dash?.indicators ?? [];
  const activeIndex = active.session === session ? Math.min(active.index, Math.max(0, indicators.length - 1)) : 0;

  const jump = (o: OccurrenceRef | null): void => {
    const f = o?.frame ?? null;
    if (f === null || f.pres_idx === null) return;
    goToFrame(store.getState(), f.pres_idx, f.video);
  };
  const onGridKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const last = indicators.length - 1;
    if (last < 0) return;
    let to: number;
    switch (e.key) {
      case "ArrowDown":
        to = Math.min(last, activeIndex + 1);
        break;
      case "ArrowUp":
        to = Math.max(0, activeIndex - 1);
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = last;
        break;
      case "Enter": {
        const v = indicators[activeIndex];
        if (v !== undefined) jump(e.shiftKey ? v.last : v.first);
        e.preventDefault();
        return;
      }
      default:
        return;
    }
    e.preventDefault();
    setActive({ session, index: to });
  };

  const state = runState(analysis, job, t, l);
  const running = analysis?.state === "running";
  const error = act !== null && act !== "sent" ? failureText(act).message : null;

  const toolbar = (
    <div role="toolbar" aria-label={t("tr-toolbar")} className="tr-toolbar">
      <Tooltip content={t("tr-pid-tip")}>
        <label className="tr-filter">
          <span>{t("tr-pid")}</span>
          <select
            className="tr-select mono"
            value={pid === null ? "" : String(pid)}
            data-testid="tr-filter-pid"
            disabled={session === null}
            onChange={(e) => setFilter({ session, pid: e.target.value === "" ? null : Number(e.target.value) })}
          >
            <option value="">{t("tr-all")}</option>
            {allPids.map((p) => (
              <option key={p} value={String(p)}>
                {formatPid(p, upper)}
              </option>
            ))}
          </select>
        </label>
      </Tooltip>
      <div className="tr-sep" aria-hidden="true" />
      <span className="tr-state" role="status" data-testid="tr-state" data-run={analysis?.state ?? "none"}>
        <Led state={state.led} size={11} label={t(LED_LABEL_IDS[state.led])} />
        <span>{state.text}</span>
      </span>
      <div className="tr-spacer" />
      {error !== null && (
        <span className="tr-error" role="alert" data-testid="tr-action-error">
          {error}
        </span>
      )}
      {analysis !== null &&
        (running ? (
          <Tooltip content={t("tr-stop-tip")}>
            <button type="button" className="tr-button" data-testid="tr-stop" disabled={act === "sent" || analysis.job === null} onClick={stop}>
              {t("tr-stop")}
            </button>
          </Tooltip>
        ) : (
          <Tooltip content={t("tr-rerun-tip")}>
            <button type="button" className="tr-button tr-button-2" data-testid="tr-rerun" disabled={act === "sent"} onClick={launch}>
              {t("tr-rerun")}
            </button>
          </Tooltip>
        ))}
    </div>
  );

  let body: JSX.Element;
  if (session === null) {
    body = <EmptyState led="off" title={t("tr-no-file")} />;
  } else if (q.status === "error") {
    body = <ViewError error={q.error} onRetry={() => setAttempt((a) => a + 1)} />;
  } else if (dash === null) {
    body = <LoadingState />;
  } else if (analysis === null) {
    body = (
      <EmptyState led="info" title={t("tr-state-none")} body={t("tr-none-body")} live="status">
        <Tooltip content={t("tr-run-tip")}>
          <button type="button" className="button" data-testid="tr-run" disabled={act === "sent"} onClick={launch}>
            {t("tr-run")}
          </button>
        </Tooltip>
      </EmptyState>
    );
  } else {
    body = (
      <>
        <Kpis indicators={indicators} analysis={analysis} />
        <Tooltip content={t("tr-grid-tip")} hover={false}>
          <div
            role="grid"
            tabIndex={0}
            aria-label={t("tr-grid")}
            aria-activedescendant={indicators[activeIndex] === undefined ? undefined : `${gridId}-${activeIndex}`}
            className="tr-grid"
            data-testid="tr-grid"
            onKeyDown={onGridKey}
          >
            {(["p1", "p2"] as const).map((p) => (
              <div role="rowgroup" key={p}>
                <div role="row" className="tr-head">
                  <span role="columnheader" className="tr-c-name tr-head-title">
                    {t(`tr-${p}`)}
                  </span>
                  <span role="columnheader" className="tr-c-occ">
                    {t("tr-col-occ")}
                  </span>
                  <Tooltip content={t("tr-col-first-tip")}>
                    <span role="columnheader" className="tr-c-at">
                      {t("tr-col-first")}
                    </span>
                  </Tooltip>
                  <span role="columnheader" className="tr-c-at">
                    {t("tr-col-last")}
                  </span>
                  <Tooltip content={t("tr-col-dist-tip")}>
                    <span role="columnheader" className="tr-c-dist">
                      {t("tr-col-dist")}
                    </span>
                  </Tooltip>
                </div>
                {indicators.map((v, i) =>
                  v.priority !== p ? null : (
                    <Row
                      key={v.indicator}
                      v={v}
                      domId={`${gridId}-${i}`}
                      active={i === activeIndex}
                      session={session}
                      pid={pid}
                      analysis={analysis}
                      n={n}
                      onPick={() => setActive({ session, index: i })}
                      onJump={jump}
                    />
                  ),
                )}
              </div>
            ))}
          </div>
        </Tooltip>
        <PcrPanel session={session} pcrPids={pcrPids} analysis={analysis} />
      </>
    );
  }

  return (
    <div className={compact ? "tr compact" : "tr"} data-testid="transport-view">
      {toolbar}
      <div className="tr-body">{body}</div>
    </div>
  );
}

/** Synthèse : priorités 1 et 2 (indicateurs en erreur, en avertissement), avancement. */
function Kpis({ indicators, analysis }: { indicators: IndicatorView[]; analysis: AnalysisRef }): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l = locale === "en" ? "en" : "fr";
  const running = analysis.state === "running";
  const tile = (p: "p1" | "p2"): JSX.Element => {
    const bad = p === "p1" ? "error" : "warning";
    const hits = indicators.filter((v) => v.priority === p && v.state === bad);
    // Sans faute : en cours pendant l'analyse, conforme si elle est finie, avertissement si elle
    // s'est arrêtée avant la fin (résultats partiels).
    const led: LedState =
      hits.length > 0 ? (p === "p1" ? "err" : "warn") : running ? "run" : analysis.state === "complete" ? "ok" : "warn";
    const first = hits[0];
    const sub =
      first === undefined
        ? t("tr-kpi-none")
        : t("tr-kpi-sub", { name: INDICATOR_NAMES[first.indicator], count: first.total, total: formatInt(first.total, l) });
    return (
      <Tooltip content={t(`tr-kpi-${p}-tip`)}>
        <div className={`tr-kpi${hits.length > 0 ? ` tr-kpi-${led}` : ""}`} data-testid={`tr-kpi-${p}`} tabIndex={0}>
          <span className="tr-kpi-label">
            <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
            {t(`tr-${p}`)}
          </span>
          <span className="tr-kpi-value">{t(`tr-kpi-${p}-value`, { count: hits.length })}</span>
          <span className="tr-kpi-sub" translate="no">
            {sub}
          </span>
        </div>
      </Tooltip>
    );
  };
  const progressLed: LedState = running ? "run" : analysis.state === "complete" ? "ok" : "warn";
  return (
    <div className="tr-kpis">
      {tile("p1")}
      {tile("p2")}
      <Tooltip content={t("tr-kpi-progress-tip")}>
        <div className="tr-kpi" data-testid="tr-kpi-progress" tabIndex={0}>
          <span className="tr-kpi-label">
            <Led state={progressLed} size={11} label={t(LED_LABEL_IDS[progressLed])} />
            {t("tr-kpi-progress")}
          </span>
          <span className="tr-kpi-value">{`${formatInt(percentOf(analysis), l)}\u202f%`}</span>
          <span className="tr-kpi-sub">
            {t("tr-kpi-progress-sub", { done: formatBytes(analysis.bytes_done, l), total: formatBytes(analysis.bytes_total, l) })}
          </span>
        </div>
      </Tooltip>
    </div>
  );
}

/** Ligne d'un indicateur. */
function Row({
  v,
  domId,
  active,
  session,
  pid,
  analysis,
  n,
  onPick,
  onJump,
}: {
  v: IndicatorView;
  domId: string;
  active: boolean;
  session: number;
  pid: number | null;
  analysis: AnalysisRef;
  n: (v: number) => string;
  onPick: () => void;
  onJump: (o: OccurrenceRef | null) => void;
}): JSX.Element {
  const t = useT();
  const name = INDICATOR_NAMES[v.indicator];
  const led = stateLed(v.state);
  const stateLabel = t(stateLabelId(v.state));
  const tip = t(`term-${name}`);
  const hasOcc = v.total > 0;
  const at = (o: OccurrenceRef | null, test: string): JSX.Element => {
    if (o === null) {
      return (
        <span role="gridcell" className="tr-c-at tr-dim">
          —
        </span>
      );
    }
    const f = o.frame;
    const located = f !== null && f.pres_idx !== null;
    const where = { packet: n(o.packet), offset: n(o.offset) };
    const label = o.arrival === null ? t("tr-at-packet", where) : formatArrival(o.arrival);
    return (
      <span role="gridcell" className="tr-c-at">
        <Tooltip content={located ? t("tr-jump-tip", { ...where, frame: n(f.pres_idx ?? 0) }) : t("tr-jump-none-tip", where)}>
          <button
            type="button"
            className="tr-jump mono"
            tabIndex={-1}
            disabled={!located}
            data-testid={test}
            data-pres={located ? f.pres_idx : undefined}
            onClick={() => {
              onPick();
              onJump(o);
            }}
          >
            {label}
          </button>
        </Tooltip>
      </span>
    );
  };
  const tone = v.state === "error" ? " tr-row-err" : v.state === "warning" ? " tr-row-warn" : "";
  return (
    <Tooltip content={tip}>
      <div
        id={domId}
        role="row"
        aria-selected={active}
        aria-describedby={`${domId}-desc`}
        className={`tr-row${tone}${active ? " tr-active" : ""}`}
        data-testid="tr-row"
        data-code={v.indicator}
        data-led={led}
        onClick={onPick}
      >
        <span role="gridcell" className="tr-c-name">
          <Led state={led} size={12} label={stateLabel} />
          <span className="tr-code mono">{v.indicator}</span>
          <span className="tr-name" lang="en" translate="no" data-testid="tr-name">
            {name}
          </span>
          <span id={`${domId}-desc`} className="tr-desc">
            {`${stateLabel}. ${tip}`}
          </span>
        </span>
        <span role="gridcell" className={`tr-c-occ mono${hasOcc ? " tr-occ-hit" : ""}`} data-testid="tr-occ">
          {v.state === null && !hasOcc ? "—" : n(v.total)}
        </span>
        {at(v.first, "tr-first")}
        {at(v.last, "tr-last")}
        <Histogram session={session} code={v.indicator} pid={pid} total={v.total} state={v.state} analysis={analysis} />
      </div>
    </Tooltip>
  );
}
