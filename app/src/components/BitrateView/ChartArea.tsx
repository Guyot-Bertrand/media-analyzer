// Zone du graphe de la vue Débits : le graphe (`BitrateChart`), ou ce qui le remplace (lecture
// en cours, en échec, série vide) ; série ramenée par le moteur dite ; débit moyen du multiplex ;
// étiquette du point actif (survol ou clavier) ; annonce aux lecteurs d'écran des seuls
// changements faits au clavier (`announced`), jamais du survol.
import { MAX_SERIES_POINTS, type BitrateSeries, type SeriesPointView } from "@contract";
import { useMemo, type JSX, type KeyboardEvent } from "react";
import { formatPid } from "../../format/pid";
import type { QueryState } from "../../hooks/useEngineQuery";
import { formatDecimal, formatInt, formatRate } from "../../i18n/format";
import { useT } from "../../i18n/I18nProvider";
import { EmptyState, LoadingState, ViewError } from "../EmptyState/EmptyState";
import { Tooltip } from "../Tooltip/Tooltip";
import { BitrateChart, type ChartSeries } from "./BitrateChart";
import { arrivalText, clock, type L } from "./format";
import type { PidInfo } from "./pids";
import { isReduced, sliceSeconds, stacked } from "./series";

/** Étiquette d'un point : instant, total, image située (ou attendue), débit de chaque PID. */
function pointText(p: SeriesPointView, t: ReturnType<typeof useT>, l: L, upper: boolean): string {
  const frame =
    p.frame?.pres_idx !== undefined && p.frame.pres_idx !== null
      ? t("br-point-frame", { frame: formatInt(p.frame.pres_idx, l) })
      : t(p.frame_pending ? "br-point-pending" : "br-point-no-frame");
  return [
    t("br-point", { time: arrivalText(sliceSeconds(p.slice_from)), total: formatRate(p.total_bps, l) }),
    frame,
    ...p.bps.map((b) => t("br-point-pid", { pid: formatPid(b.pid, upper), rate: formatRate(b.bps, l) })),
  ].join(" · ");
}

/** Zone du graphe : graphe, ou ce qui le remplace (lecture en cours, en échec, série vide). */
export function ChartArea({
  session,
  series,
  query,
  running,
  stacked: isStacked,
  infos,
  upper,
  l,
  activeIndex,
  announced,
  readoutId,
  note,
  muxBps,
  marker,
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
  /** Point choisi au clavier, annoncé (`null` : rien à annoncer). */
  announced: number | null;
  readoutId: string;
  note: string | null;
  muxBps: number | null;
  /** Instant d'arrivée (s) de l'image courante, `null` : hors du graphe. */
  marker: number | null;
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
  const readout = p === undefined ? null : pointText(p, t, l, upper);
  const a = announced === null ? undefined : points[announced];
  const announce = a === undefined ? "" : pointText(a, t, l, upper);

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
          data-marker={marker === null ? undefined : Math.round(marker * 1000) / 1000}
          onKeyDown={onKey}
        >
          <BitrateChart
            xs={xs}
            xRange={[sliceSeconds(first?.slice_from ?? 0), sliceSeconds(lastPoint?.slice_to ?? 0)]}
            series={chartSeries}
            total={total}
            stacked={isStacked}
            active={activeIndex}
            marker={marker}
            formatTime={(s) => clock(s, span)}
            formatMbps={(v) => formatDecimal(v / 1e6, v % 1e6 === 0 ? 0 : 1, l)}
            onHover={onHover}
            onPick={onPick}
          />
          {readout !== null && (
            <span id={readoutId} className="br-readout mono" data-testid="br-readout">
              {readout}
            </span>
          )}
          <span className="br-live" role="status" data-testid="br-announce">
            {announce}
          </span>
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

