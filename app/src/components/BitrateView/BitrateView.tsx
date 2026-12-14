// Vue Débits (BitrateView.dc.html) : graphe empilé du débit par PID dans le temps et courbe du
// débit du multiplex (TS.BR.02, `bitrate_series`), tableau des débits minimal, moyen et maximal de
// chaque PID et de sa part du multiplex (TS.BR.01, `bitrate_stats`). Un clic dans le graphe, ou
// Entrée sur le point actif au clavier, rend courante l'image de cet instant (UI.SYNC.01) : celle
// que le moteur a située pour le point (`SeriesPointView.frame`, image de la piste courante qui
// contient son premier paquet, `timeToFrame`). Rien n'est recalculé ici : parts, débits, tranches
// et total viennent du moteur (l'empilement n'est que la géométrie du dessin) ; une série ramenée
// par le moteur (`MAX_SERIES_POINTS`) est dite. Relue à chaque événement de la tâche `transport`
// de la session, sans abandonner la lecture en vol ; l'analyse se lance, s'interrompt et se relance
// d'ici, jamais quand une passe de transport est déjà en cours (elle serait relancée de zéro).
import { MAX_SERIES_POINTS, type AnalysisRef, type BitrateSeries, type BitrateStats, type JobInfo, type PidRateView, type StructureNode } from "@contract";
import { useEffect, useId, useMemo, useState, type JSX, type KeyboardEvent } from "react";
import { EngineFailure, TransportFailure } from "../../api/errors";
import { formatPid } from "../../format/pid";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import type { QueryState } from "../../hooks/useEngineQuery";
import { formatBytes, formatDecimal, formatInt, formatRate } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { useApp, useAppStore, useClient } from "../../store/context";
import { goToFrame } from "../../store/goto";
import { EmptyState, LoadingState, ViewError, useFailureText, type Failure } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { formatArrival } from "../TransportView/indicators";
import { BitrateChart, type ChartSeries } from "./BitrateChart";
import { pidInfos, type PidInfo } from "./pids";
import { isReduced, sliceSeconds, stacked, timeToFrame } from "./series";
import "./BitrateView.css";

/** Fenêtres glissantes proposées pour les extrêmes (ms) ; 1 s par défaut. */
const WINDOWS = [100, 1000] as const;
/** Ticks de l'horloge d'arrivée par seconde (27 MHz). */
const TICKS_PER_SECOND = 27_000_000;

type L = "fr" | "en";

function asFailure(e: unknown): Failure {
  return e instanceof EngineFailure || e instanceof TransportFailure ? e : new TransportFailure("other", String(e));
}

function percentOf(a: AnalysisRef): number {
  return a.bytes_total > 0 ? Math.floor((a.bytes_done * 100) / a.bytes_total) : 0;
}

/** LED et texte de l'état de l'analyse de débits reflétée. */
function runState(a: AnalysisRef, job: JobInfo | undefined, t: ReturnType<typeof useT>, l: L): { led: LedState; text: string } {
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

/** Débit en Mbit/s à deux décimales (tableau), « — » s'il est inconnu. */
function mbps(bps: number | null, l: L): string {
  return bps === null ? "—" : formatDecimal(bps / 1e6, 2, l);
}

/** Part (0 à 1, du moteur) en pour cent à une décimale. */
function sharePercent(share: number, l: L): string {
  return `${formatDecimal(share * 100, 1, l)}\u202f%`;
}

/** Instant d'arrivée (s) sur l'axe : « mm:ss.s » sous la minute d'étendue, sinon « hh:mm:ss ». */
function clock(s: number, span: number): string {
  const full = formatArrival(Math.round(s * TICKS_PER_SECOND));
  return span < 60 ? full.slice(3, 10) : full.slice(0, 8);
}

export function BitrateView({ root, compact = false }: { root: StructureNode | null; compact?: boolean }): JSX.Element {
  const t = useT();
  const locale = useLocale();
  const l: L = locale === "en" ? "en" : "fr";
  const client = useClient();
  const store = useAppStore();
  const failureText = useFailureText();
  const readoutId = useId();

  const sessionId = useApp((s) => s.sessionId);
  const ready = useApp((s) => s.session?.state === "ready");
  const upper = useApp((s) => s.settings?.ui.hex_uppercase ?? true);
  const jobs = useApp((s) => s.jobs);
  const video = useApp((s) => s.current?.video ?? s.selection.video ?? s.session?.file?.video ?? null);
  const published = useApp((s) => s.published.find((v) => v.video === video)?.published ?? 0);
  const session = ready ? sessionId : null;

  // Événements de la tâche de transport de la session (et relecture de l'état) : relecture.
  const [events, setEvents] = useState<{ session: number | null; n: number }>({ session: null, n: 0 });
  useEffect(() => {
    if (session === null) return undefined;
    return client.onEvent((e) => {
      const hit = e.type === "resync" || (e.type === "job" && e.job.kind === "transport" && e.job.session === session);
      if (hit) setEvents((x) => ({ session, n: x.session === session ? x.n + 1 : 1 }));
    });
  }, [client, session]);
  const wanted = String(events.session === session ? events.n : 0);

  const [windowMs, setWindowMs] = useState<number>(1000);
  const [mode, setMode] = useState<"stacked" | "overlaid">("stacked");
  const [attempt, setAttempt] = useState(0);
  const statsQ = useCoalescedQuery("bitrate_stats", session === null ? null : { session, window_ms: windowMs }, wanted, attempt);
  const seriesQ = useCoalescedQuery(
    "bitrate_series",
    session === null ? null : { session, points: MAX_SERIES_POINTS, ...(video === null ? {} : { video }) },
    wanted,
    attempt,
  );
  const stats: BitrateStats | null = statsQ.status === "ready" ? statsQ.value : statsQ.status === "idle" ? null : statsQ.previous;
  const series: BitrateSeries | null =
    seriesQ.status === "ready" ? seriesQ.value : seriesQ.status === "idle" ? null : seriesQ.previous;
  const analysis = stats?.analysis ?? null;
  const job = analysis?.job === null || analysis?.job === undefined ? undefined : jobs[analysis.job];

  // Une passe de transport en attente ou en cours : un lancement la relancerait de zéro.
  const busy = Object.values(jobs).some(
    (j) => j.session === session && j.kind === "transport" && (j.state === "pending" || j.state === "running"),
  );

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
    if (session !== null && !busy) run(() => client.answer("start_analysis", { session, kinds: ["bitrate"] }));
  };
  const stop = (): void => {
    const j = analysis?.job ?? null;
    if (session !== null && j !== null) run(() => client.call("cancel_job", { session, job: j }));
  };

  const points = useMemo(() => series?.points ?? [], [series]);
  const pids = useMemo(() => (points[0]?.bps ?? []).map((b) => b.pid), [points]);
  const infos = useMemo(
    () => pidInfos(root, [...new Set([...pids, ...(stats?.pids ?? []).map((p) => p.pid)])].sort((a, b) => a - b), t),
    [root, pids, stats, t],
  );

  // Point actif (clavier et survol), propre à la session et à la série affichée.
  const [active, setActive] = useState<{ key: string; index: number | null }>({ key: "", index: null });
  const seriesKey = `${session ?? ""}:${points.length}`;
  const activeIndex = active.key === seriesKey ? active.index : null;
  const [note, setNote] = useState<{ session: number | null; text: string } | null>(null);
  const shownNote = note !== null && note.session === session ? note.text : null;

  const pick = (time: number): void => {
    if (series === null) return;
    const pres = video === null ? -1 : timeToFrame(time, series, published);
    if (pres < 0 || video === null) {
      setNote({ session, text: t("br-no-frame") });
      return;
    }
    setNote(null);
    goToFrame(store.getState(), pres, video);
  };
  const onChartKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    const last = points.length - 1;
    if (last < 0) return;
    const from = activeIndex ?? 0;
    let to: number;
    switch (e.key) {
      case "ArrowRight":
        to = activeIndex === null ? 0 : Math.min(last, from + 1);
        break;
      case "ArrowLeft":
        to = activeIndex === null ? 0 : Math.max(0, from - 1);
        break;
      case "PageDown":
        to = Math.min(last, from + 10);
        break;
      case "PageUp":
        to = Math.max(0, from - 10);
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = last;
        break;
      case "Enter": {
        const p = points[from];
        if (p !== undefined) pick(sliceSeconds(p.slice_from));
        if (activeIndex === null) setActive({ key: seriesKey, index: from });
        e.preventDefault();
        return;
      }
      default:
        return;
    }
    e.preventDefault();
    setActive({ key: seriesKey, index: to });
  };

  // Relecture en échec : l'état de l'analyse n'est plus connu (jamais « en cours » figé).
  const unreadable = statsQ.status === "error";
  const state =
    analysis === null
      ? null
      : unreadable
        ? { led: "warn" as LedState, text: t("br-state-unreadable") }
        : runState(analysis, job, t, l);
  const running = !unreadable && analysis?.state === "running";
  const error = act !== null && act !== "sent" ? failureText(act).message : null;
  const legend = pids.map((pid) => ({ pid, info: infos.get(pid) }));

  const toolbar = (
    <div role="toolbar" aria-label={t("br-toolbar")} className="br-toolbar">
      <div role="radiogroup" aria-label={t("br-mode")} className="br-modes">
        {(["stacked", "overlaid"] as const).map((m) => (
          <Tooltip key={m} content={t(`br-mode-${m}-tip`)}>
            <button
              type="button"
              role="radio"
              aria-checked={mode === m}
              className={mode === m ? "br-mode br-mode-on" : "br-mode"}
              data-testid={`br-mode-${m}`}
              onClick={() => setMode(m)}
            >
              {t(`br-mode-${m}`)}
            </button>
          </Tooltip>
        ))}
      </div>
      <Tooltip content={t("br-window-tip")}>
        <label className="br-window">
          <span>{t("br-window")}</span>
          <select
            className="br-select mono"
            value={String(windowMs)}
            data-testid="br-window"
            disabled={session === null}
            onChange={(e) => setWindowMs(Number(e.target.value))}
          >
            {WINDOWS.map((w) => (
              <option key={w} value={String(w)}>
                {t("br-window-option", { ms: w })}
              </option>
            ))}
          </select>
        </label>
      </Tooltip>
      {state !== null && (
        <span className="br-state" role="status" data-testid="br-state" data-run={unreadable ? "unknown" : (analysis?.state ?? "none")}>
          <Led state={state.led} size={11} label={t(LED_LABEL_IDS[state.led])} />
          <span>{state.text}</span>
        </span>
      )}
      <div className="br-spacer" />
      {error !== null && (
        <span className="br-error" role="alert" data-testid="br-action-error">
          {error}
        </span>
      )}
      {analysis !== null &&
        !unreadable &&
        (running ? (
          <Tooltip content={t("br-stop-tip")}>
            <button type="button" className="br-button" data-testid="br-stop" disabled={act === "sent" || analysis.job === null} onClick={stop}>
              {t("tr-stop")}
            </button>
          </Tooltip>
        ) : (
          <Tooltip content={t(busy ? "br-busy-tip" : "br-rerun-tip")}>
            <button type="button" className="br-button br-button-2" data-testid="br-rerun" disabled={act === "sent" || busy} onClick={launch}>
              {t("tr-rerun")}
            </button>
          </Tooltip>
        ))}
      {legend.length > 0 && (
        <div className="br-legend" data-testid="br-legend">
          {legend.map(({ pid, info }) => (
            <Tooltip key={pid} content={t("br-pid-tip", { pid: formatPid(pid, upper), type: info?.label ?? "" })}>
              <span className="br-legend-item" data-testid="br-legend-item" data-pid={pid}>
                <span className="br-swatch" style={{ background: `var(--series-${info?.slot ?? 5})` }} aria-hidden="true" />
                <span className="mono">{formatPid(pid, upper)}</span>
              </span>
            </Tooltip>
          ))}
          <Tooltip content={t("br-total-tip")}>
            <span className="br-legend-item" data-testid="br-legend-total">
              <span className="br-total-swatch" aria-hidden="true" />
              {t("br-total")}
            </span>
          </Tooltip>
        </div>
      )}
    </div>
  );

  let body: JSX.Element;
  if (session === null) {
    body = <EmptyState led="off" title={t("br-no-file")} />;
  } else if (statsQ.status === "error" && stats === null) {
    body = <ViewError error={statsQ.error} onRetry={() => setAttempt((a) => a + 1)} />;
  } else if (stats === null) {
    body = <LoadingState />;
  } else if (analysis === null) {
    body = (
      <EmptyState led="info" title={t("br-state-none")} body={t("br-none-body")} live="status">
        <Tooltip content={t(busy ? "br-busy-tip" : "br-run-tip")}>
          <button type="button" className="button" data-testid="br-run" disabled={act === "sent" || busy} onClick={launch}>
            {t("br-run")}
          </button>
        </Tooltip>
      </EmptyState>
    );
  } else {
    body = (
      <>
        {statsQ.status === "error" && <ViewError error={statsQ.error} onRetry={() => setAttempt((a) => a + 1)} />}
        <Chart
          session={session}
          series={series}
          query={seriesQ}
          running={running}
          stacked={mode === "stacked"}
          infos={infos}
          upper={upper}
          l={l}
          activeIndex={activeIndex}
          readoutId={readoutId}
          note={shownNote}
          muxBps={stats.mux_bps}
          onRetry={() => setAttempt((a) => a + 1)}
          onKey={onChartKey}
          onHover={(i) => setActive({ key: seriesKey, index: i })}
          onPick={pick}
        />
        <Table stats={stats} infos={infos} upper={upper} l={l} compact={compact} />
      </>
    );
  }

  return (
    <div className={compact ? "br compact" : "br"} data-testid="bitrate-view">
      {toolbar}
      <div className="br-body">{body}</div>
    </div>
  );
}

/** Zone du graphe : graphe, ou ce qui le remplace (lecture en cours, en échec, série vide). */
function Chart({
  session,
  series,
  query,
  running,
  stacked: isStacked,
  infos,
  upper,
  l,
  activeIndex,
  readoutId,
  note,
  muxBps,
  onRetry,
  onKey,
  onHover,
  onPick,
}: {
  session: number;
  series: BitrateSeries | null;
  query: QueryState<BitrateSeries>;
  running: boolean;
  stacked: boolean;
  infos: Map<number, PidInfo>;
  upper: boolean;
  l: L;
  activeIndex: number | null;
  readoutId: string;
  note: string | null;
  muxBps: number | null;
  onRetry: () => void;
  onKey: (e: KeyboardEvent<HTMLDivElement>) => void;
  onHover: (i: number | null) => void;
  onPick: (t: number) => void;
}): JSX.Element {
  const t = useT();
  const points = useMemo(() => series?.points ?? [], [series]);
  const xs = useMemo(() => points.map((p) => sliceSeconds(p.slice_from)), [points]);
  const total = useMemo(() => points.map((p) => p.total_bps), [points]);
  const chartSeries = useMemo((): ChartSeries[] => {
    const tops = isStacked ? stacked(points) : null;
    return (points[0]?.bps ?? []).map((b, k) => ({
      label: formatPid(b.pid, upper),
      slot: infos.get(b.pid)?.slot ?? 5,
      values: tops?.[k] ?? points.map((p) => p.bps[k]?.bps ?? 0),
    }));
  }, [points, isStacked, infos, upper]);

  if (query.status === "error") {
    return (
      <div className="br-chart br-chart-state" data-testid="br-chart-error">
        <ViewError error={query.error} onRetry={onRetry} />
      </div>
    );
  }
  if (series === null) {
    return (
      <div className="br-chart br-chart-state">
        <LoadingState />
      </div>
    );
  }
  if (points.length === 0) {
    return (
      <div className="br-chart br-chart-state" data-testid="br-chart-empty">
        <EmptyState led={running ? "run" : "info"} title={t(running ? "br-series-waiting" : "br-series-empty")} live="status" />
      </div>
    );
  }

  const first = points[0];
  const lastPoint = points[points.length - 1];
  const span = first === undefined || lastPoint === undefined ? 0 : sliceSeconds(lastPoint.slice_to - first.slice_from);
  const widest = Math.max(...points.map((p) => p.slice_to - p.slice_from));
  const reduced = isReduced(points);
  const p = activeIndex === null ? undefined : points[activeIndex];
  const readout =
    p === undefined
      ? null
      : [
          t("br-point", { time: formatArrival(Math.round(sliceSeconds(p.slice_from) * TICKS_PER_SECOND)), total: formatRate(p.total_bps, l) }),
          p.frame?.pres_idx === null || p.frame?.pres_idx === undefined
            ? t("br-point-no-frame")
            : t("br-point-frame", { frame: formatInt(p.frame.pres_idx, l) }),
          ...p.bps.map((b) => t("br-point-pid", { pid: formatPid(b.pid, upper), rate: formatRate(b.bps, l) })),
        ].join(" · ");

  return (
    <div className="br-chart" data-session={session}>
      {(reduced || muxBps !== null) && (
        <div className="br-chart-head">
          {reduced && (
            <Tooltip content={t("br-reduced-tip", { max: formatInt(MAX_SERIES_POINTS, l) })}>
              <span className="br-reduced" data-testid="br-reduced" tabIndex={0}>
                {t("br-reduced", { points: formatInt(points.length, l), slices: formatInt(widest, l) })}
              </span>
            </Tooltip>
          )}
          <span className="br-spacer" />
          {muxBps !== null && (
            <Tooltip content={t("br-mean-rate-tip")}>
              <span className="br-mean mono" data-testid="br-mean">
                {formatRate(muxBps, l)}
              </span>
            </Tooltip>
          )}
        </div>
      )}
      <Tooltip content={t("br-chart-tip")} hover={false}>
        <div
          className="br-canvas"
          role="group"
          tabIndex={0}
          aria-label={t(isStacked ? "br-chart-stacked" : "br-chart-overlaid")}
          aria-describedby={readout === null ? undefined : readoutId}
          data-testid="br-chart"
          data-points={points.length}
          data-series={chartSeries.length}
          data-active={activeIndex ?? undefined}
          onKeyDown={onKey}
        >
          <BitrateChart
            xs={xs}
            xRange={[sliceSeconds(first?.slice_from ?? 0), sliceSeconds(lastPoint?.slice_to ?? 0)]}
            series={chartSeries}
            total={total}
            stacked={isStacked}
            active={activeIndex}
            formatTime={(s) => clock(s, span)}
            formatMbps={(v) => formatDecimal(v / 1e6, v % 1e6 === 0 ? 0 : 1, l)}
            onHover={onHover}
            onPick={onPick}
          />
          {readout !== null && (
            <span id={readoutId} className="br-readout mono" data-testid="br-readout" aria-live="polite">
              {readout}
            </span>
          )}
        </div>
      </Tooltip>
      {note !== null && (
        <span className="br-note" role="status" data-testid="br-note">
          {note}
        </span>
      )}
    </div>
  );
}

/** Tableau des débits par PID, puis le total du multiplex. */
function Table({
  stats,
  infos,
  upper,
  l,
  compact,
}: {
  stats: BitrateStats;
  infos: Map<number, PidInfo>;
  upper: boolean;
  l: L;
  compact: boolean;
}): JSX.Element {
  const t = useT();
  const row = (p: PidRateView): JSX.Element => {
    const info = infos.get(p.pid);
    return (
      <div role="row" key={p.pid} className="br-row" data-testid="br-row" data-pid={p.pid} data-share={p.share}>
        <span role="cell" className="br-c-pid mono">
          <span className="br-swatch br-swatch-small" style={{ background: `var(--series-${info?.slot ?? 5})` }} aria-hidden="true" />
          {formatPid(p.pid, upper)}
        </span>
        <span role="cell" className="br-c-type" data-testid="br-type">
          {info?.label ?? ""}
        </span>
        <span role="cell" className="br-c-num br-dim mono" data-testid="br-min">
          {mbps(p.min_bps, l)}
        </span>
        <span role="cell" className="br-c-num mono" data-testid="br-mean-cell">
          {mbps(p.mean_bps, l)}
        </span>
        <span role="cell" className="br-c-num br-dim mono" data-testid="br-max">
          {mbps(p.max_bps, l)}
        </span>
        <span role="cell" className="br-c-share">
          <span className="br-bar" aria-hidden="true">
            <span style={{ width: `${Math.min(100, Math.max(0, p.share * 100))}%`, background: `var(--series-${info?.slot ?? 5})` }} />
          </span>
          <span className="br-share mono" data-testid="br-share">
            {sharePercent(p.share, l)}
          </span>
        </span>
      </div>
    );
  };
  return (
    <div className={compact ? "br-table compact" : "br-table"}>
      {stats.mux_bps === null && stats.pids.length > 0 && (
        <div className="br-no-time" role="status" data-testid="br-no-time">
          {t("br-no-time")}
        </div>
      )}
      <div role="table" aria-label={t("br-table")} data-testid="br-table">
        <div role="row" className="br-head">
          <span role="columnheader" className="br-c-pid">
            {t("br-col-pid")}
          </span>
          <span role="columnheader" className="br-c-type">
            {t("br-col-type")}
          </span>
          <Tooltip content={t("br-col-min-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-min")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-avg-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-avg")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-max-tip")}>
            <span role="columnheader" className="br-c-num">
              {t("br-col-max")}
            </span>
          </Tooltip>
          <Tooltip content={t("br-col-share-tip")}>
            <span role="columnheader" className="br-c-share">
              {t("br-col-share")}
            </span>
          </Tooltip>
        </div>
        {stats.pids.map(row)}
        <div role="row" className="br-row br-total-row" data-testid="br-total-row">
          <span role="cell" className="br-c-pid" />
          <span role="cell" className="br-c-type">
            {t("br-total-row")}
          </span>
          <span role="cell" className="br-c-num br-dim mono">
            —
          </span>
          <span role="cell" className="br-c-num mono" data-testid="br-total-mean">
            {mbps(stats.mux_bps, l)}
          </span>
          <span role="cell" className="br-c-num br-dim mono">
            —
          </span>
          <span role="cell" className="br-c-share" />
        </div>
      </div>
    </div>
  );
}
