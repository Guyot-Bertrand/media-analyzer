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
// L'image courante est repérée par une ligne verticale à son instant d'arrivée (TS.BR.02) : le
// début de la tranche du point qui contient son paquet, masquée hors de la série.
// Un point dont l'image n'est pas encore connue (`frame_pending`, index en cours) le dit au lieu
// de mener à une autre image ; la série est relue quand l'index avance.
import { useFrameItem } from "../../hooks/useFrameItem";
import { useSessionAction } from "../../hooks/useSessionAction";
import { MAX_SERIES_POINTS, type AnalysisRef, type BitrateSeries, type BitrateStats, type JobInfo, type StructureNode } from "@contract";
import { useEffect, useId, useMemo, useState, type JSX, type KeyboardEvent } from "react";
import { formatPid } from "../../format/pid";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { publishedOf } from "../../store/app";
import { useApp, useAppStore, useClient } from "../../store/context";
import { goToFrame } from "../../store/goto";
import { EmptyState, LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { BitrateTable } from "./BitrateTable";
import { ChartArea } from "./ChartArea";
import type { L } from "./format";
import { pidInfos } from "./pids";
import { packetArrival, pointAt, sliceSeconds, timeToFrame } from "./series";
import "./BitrateView.css";

/** Fenêtres glissantes proposées pour les extrêmes (ms) ; 1 s par défaut. */
const WINDOWS = [100, 1000] as const;


function percentOf(a: AnalysisRef): number {
  return a.bytes_total > 0 ? Math.floor((a.bytes_done * 100) / a.bytes_total) : 0;
}

/**
 * Infobulle d'« Interrompre » : `cancel_job` arrête toute la passe de transport, donc aussi
 * l'analyse TR 101 290 si la tâche la fait (`JobInfo.runs`) ; tant que la tâche n'a pas dit ses
 * analyses, les deux cas sont dits.
 */
function stopTipId(job: JobInfo | undefined): string {
  const runs = job?.runs ?? [];
  if (runs.length === 0) return "br-stop-unknown-tip";
  return runs.some((r) => r.kind === "tr101290") ? "br-stop-both-tip" : "br-stop-tip";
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
  const publishedList = useApp((s) => s.published);
  const published = publishedOf(publishedList, video) ?? 0;
  // Index en cours : des points peuvent attendre leur image ; la série est relue quand il avance.
  const indexing = useApp((s) => (s.index === null || s.index.complete ? "" : String(s.index.bytes_done)));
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

  // Fenêtre des statistiques gardée dans le store, que l'export de la vue relit.
  const windowMs = useApp((s) => s.bitrateWindowMs);
  const setWindowMs = (ms: number): void => store.getState().setBitrateWindow(ms);
  const [mode, setMode] = useState<"stacked" | "overlaid">("stacked");
  const [attempt, setAttempt] = useState(0);
  const statsQ = useCoalescedQuery("bitrate_stats", session === null ? null : { session, window_ms: windowMs }, wanted, attempt);
  const seriesQ = useCoalescedQuery(
    "bitrate_series",
    session === null ? null : { session, points: MAX_SERIES_POINTS, ...(video === null ? {} : { video }) },
    `${wanted}:${indexing}`,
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
  const action = useSessionAction(session);
  const act = action.state;
  const launch = (): void => {
    if (session !== null && !busy) action.run((s) => client.answer("start_analysis", { session: s, kinds: ["bitrate"] }));
  };
  const stop = (): void => {
    const j = analysis?.job ?? null;
    if (j !== null) action.run((s) => client.call("cancel_job", { session: s, job: j }));
  };


  // Image courante (suivie sans attendre) : son paquet donne son instant d'arrivée sur le graphe.
  const presIdx = useApp((s) => s.current?.presIdx ?? null);
  const { item: currentItem } = useFrameItem(session !== null && video !== null ? { session, video } : null, presIdx);
  const marker =
    series === null || currentItem === null || currentItem.packet === null ? null : packetArrival(currentItem.packet, series);

  const points = useMemo(() => series?.points ?? [], [series]);
  const pids = useMemo(() => (points[0]?.bps ?? []).map((b) => b.pid), [points]);
  const infos = useMemo(
    () => pidInfos(root, [...new Set([...pids, ...(stats?.pids ?? []).map((p) => p.pid)])].sort((a, b) => a - b), t),
    [root, pids, stats, t],
  );

  // Point actif (clavier et survol), propre à la session et à la série affichée.
  const [active, setActive] = useState<{ key: string; index: number | null; byKey: boolean }>({
    key: "",
    index: null,
    byKey: false,
  });
  const seriesKey = `${session ?? ""}:${points.length}`;
  const activeIndex = active.key === seriesKey ? active.index : null;
  const announced = active.key === seriesKey && active.byKey ? active.index : null;
  const [note, setNote] = useState<{ session: number | null; text: string } | null>(null);
  const shownNote = note !== null && note.session === session ? note.text : null;

  const pick = (time: number): void => {
    if (series === null) return;
    // Point sous l'instant en attente de son image : dit, jamais une autre image à sa place.
    if (series.points[pointAt(time, series.points)]?.frame_pending === true) {
      setNote({ session, text: t("br-frame-pending") });
      return;
    }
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
        // Sans point actif, rien.
        const p = activeIndex === null ? undefined : points[activeIndex];
        if (p !== undefined) {
          pick(sliceSeconds(p.slice_from));
          e.preventDefault();
        }
        return;
      }
      default:
        return;
    }
    e.preventDefault();
    setActive({ key: seriesKey, index: to, byKey: true });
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
          <Tooltip content={t(stopTipId(job))}>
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
        <ChartArea
          session={session}
          series={series}
          query={seriesQ}
          running={running}
          stacked={mode === "stacked"}
          infos={infos}
          upper={upper}
          l={l}
          activeIndex={activeIndex}
          announced={announced}
          readoutId={readoutId}
          note={shownNote}
          muxBps={stats.mux_bps}
          marker={marker}
          onRetry={() => setAttempt((a) => a + 1)}
          onKey={onChartKey}
          onHover={(i) => setActive({ key: seriesKey, index: i, byKey: false })}
          onPick={pick}
        />
        <BitrateTable stats={stats} infos={infos} upper={upper} l={l} compact={compact} />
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

