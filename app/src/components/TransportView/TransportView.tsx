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
import { useSessionAction } from "../../hooks/useSessionAction";
import type { AnalysisRef, IndicatorView, JobInfo, OccurrenceRef, StructureNode, TrDashboard } from "@contract";
import { useEffect, useId, useMemo, useState, type JSX, type KeyboardEvent } from "react";
import { formatPid } from "../../format/pid";
import { useCoalescedQuery } from "../../hooks/useCoalescedQuery";
import { formatBytes, formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import type { TrFilter } from "../../store/app";
import { useApp, useAppStore, useClient } from "../../store/context";
import { goToFrame } from "../../store/goto";
import { EmptyState, LoadingState, ViewError, useFailureText } from "../EmptyState/EmptyState";
import { LED_LABEL_IDS, Led, type LedState } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { TtsNotice } from "../StructureTree/TtsNotice";
import { bmffSource, isTts } from "../StructureTree/tree";
import { Histogram } from "./Histogram";
import { Mp4Summary } from "./Mp4Summary";
import { INDICATOR_NAMES, formatArrival, pidsOf, stateLabelId, stateLed, trFilterPids } from "./indicators";
import { PcrPanel } from "./PcrPanel";
import { SegmentBanner } from "./SegmentBanner";
import "./TransportView.css";

/** Genres lancés par la vue : TR 101 290 et débits, une seule passe sur le fichier. */
const TRANSPORT_KINDS = ["tr101290", "bitrate"] as const;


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

/**
 * Vue Transport : tableau de bord TR 101 290 d'un TS ; pour un MP4 (fichier, fragment seul ou
 * variante fMP4), l'état « sans objet » et le résumé des pistes ([`Mp4Summary`]).
 */
export function TransportView({ root, compact = false }: { root: StructureNode | null; compact?: boolean }): JSX.Element {
  const source = bmffSource(root);
  if (source !== null) return <Mp4Summary variant={source === "cmaf"} compact={compact} />;
  return <TsTransportView root={root} compact={compact} />;
}

function TsTransportView({ root, compact }: { root: StructureNode | null; compact: boolean }): JSX.Element {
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
  // Le moteur situe sur la vidéo choisie les occurrences qui ne sont à aucune (RPT.VIDEO.01).
  const taken = useApp((s) => s.videoTaken);
  // Réglages changés : les résultats gardés peuvent devenir ceux d'anciens réglages (`outdated`).
  const thresholds = useApp((s) => JSON.stringify(s.settings?.tr101290 ?? null));
  const wanted = `${events.session === session ? events.n : 0}:${taken}:${thresholds}`;

  // Filtre par PID ou par programme (l'un ou l'autre), propre à la session (remis à zéro par une
  // nouvelle session) ; gardé dans le store, que l'export de la vue relit. Les PID d'un programme
  // sont ceux que l'arbre du moteur range sous lui (PMT, flux, PCR).
  const filter = useApp((s) => s.trFilter);
  const setFilter = (f: TrFilter): void => store.getState().setTrFilter(f);
  const { pids: allPids, pcrPids, programs } = useMemo(() => pidsOf(root), [root]);
  const { pid, program, pids: filterPids } = trFilterPids(session === null ? { by: null, value: 0 } : filter, programs);
  const filtered = filterPids.length > 0;

  const [attempt, setAttempt] = useState(0);
  const q = useCoalescedQuery("tr_dashboard", session === null ? null : { session, pids: filterPids }, wanted, attempt);
  // Réponse, sinon la précédente de la même session (pendant une relecture, et après un échec pour
  // l'état de l'analyse de la barre d'outils ; la vue montre alors l'échec).
  const dash: TrDashboard | null = q.status === "ready" ? q.value : q.status === "idle" ? null : q.previous;
  const analysis = dash?.analysis ?? null;
  const job = analysis?.job === null || analysis?.job === undefined ? undefined : jobs[analysis.job];

  // Lancement, interruption.
  const action = useSessionAction(session);
  const act = action.state;
  const launch = (): void => {
    if (session !== null) action.run((s) => client.answer("start_analysis", { session: s, kinds: [...TRANSPORT_KINDS] }));
  };
  const stop = (): void => {
    const j = analysis?.job ?? null;
    if (j !== null) action.run((s) => client.call("cancel_job", { session: s, job: j }));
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

  // Relecture en échec : l'état de l'analyse n'est plus connu (jamais « en cours » figé).
  const unreadable = q.status === "error";
  const state = unreadable ? { led: "warn" as LedState, text: t("tr-state-unreadable") } : runState(analysis, job, t, l);
  const running = !unreadable && analysis?.state === "running";
  const error = act !== null && act !== "sent" ? failureText(act).message : null;

  const toolbar = (
    <div role="toolbar" aria-label={t("tr-toolbar")} className="tr-toolbar">
      <Tooltip content={t("tr-program-tip")}>
        <label className="tr-filter">
          <span>{t("tr-program")}</span>
          <select
            className="tr-select"
            value={program === null ? "" : String(program.program)}
            data-testid="tr-filter-program"
            disabled={session === null}
            onChange={(e) =>
              setFilter({ by: e.target.value === "" ? null : "program", value: Number(e.target.value) })
            }
          >
            <option value="">{t("tr-all")}</option>
            {programs.map((p) => (
              <option key={p.program} value={String(p.program)}>
                {t("tr-program-option", { program: p.program })}
              </option>
            ))}
          </select>
        </label>
      </Tooltip>
      <Tooltip content={t("tr-pid-tip")}>
        <label className="tr-filter">
          <span>{t("tr-pid")}</span>
          <select
            className="tr-select mono"
            value={pid === null ? "" : String(pid)}
            data-testid="tr-filter-pid"
            disabled={session === null}
            onChange={(e) => setFilter({ by: e.target.value === "" ? null : "pid", value: Number(e.target.value) })}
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
        !unreadable &&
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
                  <Tooltip content={t(`tr-${p}-tip`)}>
                    <span role="columnheader" className="tr-c-name tr-head-title">
                      {t(`tr-${p}`)}
                    </span>
                  </Tooltip>
                  <Tooltip content={t("tr-col-occ-tip")}>
                    <span role="columnheader" className="tr-c-occ">
                      {t("tr-col-occ")}
                    </span>
                  </Tooltip>
                  <Tooltip content={t("tr-col-first-tip")}>
                    <span role="columnheader" className="tr-c-at">
                      {t("tr-col-first")}
                    </span>
                  </Tooltip>
                  <Tooltip content={t("tr-col-last-tip")}>
                    <span role="columnheader" className="tr-c-at">
                      {t("tr-col-last")}
                    </span>
                  </Tooltip>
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
                      pids={filterPids}
                      filtered={filtered}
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
      {session !== null && <SegmentBanner session={session} />}
      {isTts(root) && <TtsNotice />}
      {session !== null && !unreadable && dash?.outdated === true && (
        <p className="tr-outdated" role="status" data-testid="tr-outdated">
          <Led state="warn" size={11} label={t(LED_LABEL_IDS.warn)} />
          <span>{t(running ? "tr-outdated-running" : "tr-outdated")}</span>
        </p>
      )}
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
    // Erreurs et avertissements comptés tels que le moteur les rend, quelle que soit la priorité.
    const mine = indicators.filter((v) => v.priority === p);
    const errors = mine.filter((v) => v.state === "error");
    const warnings = mine.filter((v) => v.state === "warning");
    // Sans faute relevée : aucune conformité déduite (indicateurs non évaluables, désactivés, sans
    // objet ou pas encore évalués possibles) ; LED neutre, « en cours » pendant l'analyse.
    const led: LedState = errors.length > 0 ? "err" : warnings.length > 0 ? "warn" : running ? "run" : "info";
    const first = errors[0] ?? warnings[0];
    const tone = errors.length > 0 ? " tr-kpi-err" : warnings.length > 0 ? " tr-kpi-warn" : "";
    return (
      <Tooltip content={t(`tr-kpi-${p}-tip`)}>
        <div className={`tr-kpi${tone}`} data-testid={`tr-kpi-${p}`} data-led={led} tabIndex={0}>
          <span className="tr-kpi-label">
            <Led state={led} size={11} label={t(LED_LABEL_IDS[led])} />
            {t(`tr-${p}`)}
          </span>
          <span className="tr-kpi-value">
            {errors.length + warnings.length === 0
              ? t("tr-kpi-clean")
              : `${t("tr-kpi-errors", { count: errors.length })} · ${t("tr-kpi-warnings", { count: warnings.length })}`}
          </span>
          <span className="tr-kpi-sub">
            {first === undefined ? (
              t("tr-kpi-none")
            ) : (
              <>
                <span lang="en" translate="no">
                  {INDICATOR_NAMES[first.indicator]}
                </span>
                {` · ${t("tr-kpi-occ", { count: first.total, total: formatInt(first.total, l) })}`}
              </>
            )}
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
  pids,
  filtered,
  analysis,
  n,
  onPick,
  onJump,
}: {
  v: IndicatorView;
  domId: string;
  active: boolean;
  session: number;
  /** PID du filtre (vide : tous). */
  pids: number[];
  filtered: boolean;
  analysis: AnalysisRef;
  n: (v: number) => string;
  onPick: () => void;
  onJump: (o: OccurrenceRef | null) => void;
}): JSX.Element {
  const t = useT();
  // Source des heures d'arrivée dite par le moteur (`RootInfo.arrival`, RPT.ARRIVAL.01), comme la
  // barre d'état : la marque « estimée » ne se déduit pas de la seule présence d'une heure.
  const estimated = useApp((s) => {
    const root = s.session?.file?.root;
    return root?.type === "transport_stream" && root.arrival === "estimated";
  });
  const name = INDICATOR_NAMES[v.indicator];
  const running = analysis.state === "running";
  const led = stateLed(v.state, running);
  const stateLabel = t(stateLabelId(v.state, running, filtered));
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
        {o.arrival !== null && estimated && (
          // Heure estimée d'après les PCR (RPT.ARRIVAL.01), selon `RootInfo.arrival` du moteur.
          <Tooltip content={t("report-arrival-estimated-tip")}>
            <span
              className="tr-estimated mono"
              data-testid="tr-arrival-estimated"
              role="img"
              aria-label={t("report-arrival-estimated-tip")}
            >
              ≈
            </span>
          </Tooltip>
        )}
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
          <span className="tr-code mono" translate="no">
            {v.indicator}
          </span>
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
        <Histogram session={session} code={v.indicator} pids={pids} total={v.total} state={v.state} analysis={analysis} />
      </div>
    </Tooltip>
  );
}
