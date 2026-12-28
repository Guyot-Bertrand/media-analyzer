// Panneau Dérive : marge avant décodage, écart à la cadence, écart audio/vidéo, en ms sur une même échelle. Une
// courbe absente dit pourquoi ; une pente absente aussi, jamais 0.
import type { CurveInfo, CurveName, SeriesStats, TimingSeries, TimingView } from "@contract";
import { Fragment, useMemo, type JSX } from "react";
import { formatInt } from "../../i18n/format";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { Tooltip } from "../Tooltip/Tooltip";
import { MIN_SPAN, type Span, drawnIn, mergeSeries, overlaps, ticksOf, valueRange } from "./axis";
import { CurveChart, type ChartCurve, type ChartZone, type CurveColor } from "./CurveChart";
import { CURVES, type DriftCurve, MS_INCREMENTS, type Translate, axisText, breakText, cadenceText, gapText, isDrift, msText, noSlopeText, partialText, rateText, timeText, whyText } from "./format";

/** Repères de rupture atteignables un à un ; au-delà, seulement dessinés. */
export const BREAK_MARKS = 50;

const STYLES: Record<DriftCurve, { color: CurveColor; dash: readonly number[] }> = {
  margin: { color: "--timing-series-1", dash: [] },
  cadence: { color: "--timing-series-2", dash: [6, 4] },
  av: { color: "--timing-series-3", dash: [7, 3, 1.5, 3] },
};

const NAMES = { margin: "timing-margin", cadence: "timing-cadence", av: "timing-av" } as const satisfies Record<DriftCurve, string>;
const NOT_DONE = { margin: "timing-na-margin", cadence: "timing-na-cadence", av: "timing-na-av" } as const satisfies Record<DriftCurve, string>;

const infoOf = (view: TimingView, id: CurveName): CurveInfo | undefined => view.curves.find((c) => c.id === id);
export const isShown = (view: TimingView, id: CurveName, hidden: readonly CurveName[]): boolean => infoOf(view, id)?.available === true && !hidden.includes(id);

/** Cases des courbes, avec leur trait. */
export function DriftTools({ view, hidden, onToggle }: { view: TimingView; hidden: readonly CurveName[]; onToggle: (id: DriftCurve) => void }): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const tipOf = (id: DriftCurve): string => {
    if (id === "margin") return t("timing-margin-tip");
    if (id === "av") return t("timing-av-tip");
    const cadence = infoOf(view, id)?.cadence ?? null;
    return cadence === null ? t("timing-cadence-tip") : `${t("timing-cadence-tip")} ${cadenceText(cadence, l, t)}`;
  };
  return (
    <>
      {CURVES.map((id) => {
        const info = infoOf(view, id);
        const cadence = id === "cadence" ? (info?.cadence ?? null) : null;
        const tip = info?.available === false && info.reason !== null ? `${tipOf(id)} ${t(NOT_DONE[id], { why: whyText(info.reason, t) })}` : tipOf(id);
        return (
          <Tooltip key={id} content={tip}>
            <label className="tm-curve" data-off={info?.available !== true || undefined}>
              <Tooltip content={tip} hover={false}>
                <input type="checkbox" data-testid={`timing-curve-${id}`} checked={isShown(view, id, hidden)} disabled={info?.available !== true} onChange={() => onToggle(id)} />
              </Tooltip>
              <svg width="18" height="8" viewBox="0 0 18 8" aria-hidden="true">
                <line x1="1" y1="4" x2="17" y2="4" className={`timing-line--${CURVES.indexOf(id) + 1}`} strokeWidth="2" />
              </svg>
              {cadence === null ? t(NAMES[id]) : t("timing-cadence-to", { rate: rateText(cadence, l) })}
            </label>
          </Tooltip>
        );
      })}
    </>
  );
}

const slopeText = (s: SeriesStats, view: TimingView, l: "fr" | "en", t: Translate): string =>
  s.slope_ms_per_hour === null ? noSlopeText(s.no_slope, view.timing, t) : t("timing-slope", { v: gapText(s.slope_ms_per_hour * 27_000, l) });

/** Chiffres clés de la fenêtre : la première courbe montrée en clair, toutes dans l'infobulle. */
export function DriftStats({ view, series, hidden }: { view: TimingView; series: TimingSeries | null; hidden: readonly CurveName[] }): JSX.Element | null {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const shown = CURVES.filter((id) => isShown(view, id, hidden));
  if (shown.length === 0) return null;
  const lines = shown.flatMap((id) => {
    const s = series?.series.find((x) => x.curve === id)?.stats ?? null;
    if (s === null) return [];
    const write = (v: number): string => (id === "margin" ? msText(v, l) : gapText(v, l));
    const parts = [
      // D'abord ce qui limite les chiffres.
      ...(s.partial ? [partialText(id, view.unjudged, t)] : []),
      t("timing-stats", { curve: t(NAMES[id]), min: write(s.min), max: write(s.max) }),
      slopeText(s, view, l, t),
      ...(s.max_step === null ? [] : [t("timing-step", { v: gapText(s.max_step, l) })]),
    ];
    return [parts.join(" · ")];
  });
  const main = lines[0] ?? t(series === null ? "timing-reading" : "timing-stats-none");
  return (
    <Tooltip content={[...lines.map((x) => `${x}.`), t("timing-stats-tip")].join(" ")}>
      <span className="tm-stats mono" data-testid="timing-stats" tabIndex={0}>
        {main}
      </span>
    </Tooltip>
  );
}

export function DriftPanel({
  view,
  series,
  window,
  cursor,
  threshold,
  hidden,
  chosen,
  compact,
  onPick,
  onZoom,
  onPan,
  onWidth,
}: {
  view: TimingView;
  /** Courbes qui couvrent la fenêtre ; `null` : pas encore lues. */
  series: TimingSeries | null;
  window: Span;
  cursor: number | null;
  threshold: number;
  hidden: readonly CurveName[];
  /** Rang du défaut choisi ; −1 : aucun. */
  chosen: number;
  compact: boolean;
  onPick: (t: number) => void;
  onZoom: (factor: number, at: number) => void;
  onPan: (delta: number) => void;
  onWidth: (width: number) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const [from, to] = window;
  const shownKey = CURVES.filter((id) => isShown(view, id, hidden)).join(" ");
  const merged = useMemo(() => {
    const ids = shownKey.split(" ");
    const list = (series?.series ?? []).filter((s) => ids.includes(s.curve));
    const { xs, columns } = mergeSeries(list);
    const curves: ChartCurve[] = CURVES.filter((id) => ids.includes(id)).map((id) => ({
      id,
      ...STYLES[id],
      column: columns.get(id) ?? { min: [], max: [] },
    }));
    return { xs, curves, list };
  }, [series, shownKey]);
  // Seuil de la marge : sans elle, la ligne n'a pas de sens.
  const line = threshold > 0 && isShown(view, "margin", hidden) ? threshold * 27_000 : null;
  const { range, cut } = useMemo(() => {
    const drawn = merged.list.map((s) => drawnIn(s.points, [from, to]));
    let [low, high] = [0, 0];
    for (const [a, b] of drawn.flatMap((d) => d.spans)) [low, high] = [Math.min(low, a), Math.max(high, b)];
    // Rien à tracer, faute de points sans rupture : à dire, le graphe serait vide à côté de ses chiffres.
    const cut = drawn.some((d) => d.broken) && drawn.every((d) => d.spans.length === 0);
    return { range: valueRange([[low, high]], line), cut };
  }, [merged, from, to, line]);
  const zones = useMemo(
    (): ChartZone[] => view.episodes.map((e, i) => ({ from: e.start, to: e.end, fault: e.severity !== "info", chosen: i === chosen, e })).filter((z) => (z.chosen || isDrift(z.e)) && overlaps(z.e, [from, to])),
    [view.episodes, chosen, from, to],
  );
  const breaks = useMemo(() => view.breaks.map((b) => b.at), [view.breaks]);
  const place = (at: number): string => `${((at - from) / (to - from)) * 100}%`;
  const inside = view.breaks.filter((b) => b.at >= from && b.at < to);
  const marks = inside.slice(0, BREAK_MARKS);
  const unnamed = inside.length - marks.length;
  const missing = CURVES.flatMap((id) => {
    const c = infoOf(view, id);
    return c !== undefined && !c.available && c.reason !== null ? [{ id, why: c.reason }] : [];
  });
  const n = compact ? 3 : 5;
  return (
    <div className="tm-graph">
      {missing.length > 0 && (
        <div className="tm-na">
          <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
            <circle cx="6" cy="6" r="4.8" fill="none" stroke="var(--text-3)" strokeWidth="1.3" />
            <path d="M2.8 9.2L9.2 2.8" stroke="var(--text-3)" strokeWidth="1.3" />
          </svg>
          <span>
            {missing.map(({ id, why }, i) => (
              <Fragment key={id}>
                {i > 0 && " "}
                <span role="note" data-testid="timing-na">
                  {t(NOT_DONE[id], { why: whyText(why, t) })}
                </span>
              </Fragment>
            ))}
          </span>
        </div>
      )}
      {cut && (
        <div className="tm-na" role="note" data-testid="timing-cut">
          <span>{t("timing-cut")}</span>
          {to - from > MIN_SPAN && (
            <button type="button" className="tm-button" data-testid="timing-cut-zoom" onClick={() => onZoom(0.25, cursor !== null && cursor >= from && cursor < to ? cursor : (from + to) / 2)}>
              {t("timing-cut-zoom")}
            </button>
          )}
        </div>
      )}
      {unnamed > 0 && (
        <div className="tm-na" role="note" data-testid="timing-breaks-more">
          {t("timing-breaks-more", { shown: BREAK_MARKS, n: unnamed, count: formatInt(unnamed, l) })}
        </div>
      )}
      {merged.curves.length > 0 && (
        <>
          <CurveChart
            label={t("timing-drift-alt", { curves: merged.curves.map((c) => t(NAMES[c.id as DriftCurve])).join(", ") })}
            xs={merged.xs}
            curves={merged.curves}
            window={window}
            range={range}
            formatValue={(v) => axisText(v, l)}
            increments={MS_INCREMENTS}
            threshold={line}
            zones={zones}
            breaks={breaks}
            cursor={cursor}
            completeTo={series?.complete_to ?? null}
            onPick={onPick}
            onZoom={onZoom}
            onPan={onPan}
            onWidth={onWidth}
          >
            {marks.map((b) => {
              const tip = t("timing-break-tip", { cause: breakText(b.cause, t), at: timeText(b.at) });
              return (
                <Tooltip key={b.at} content={tip}>
                  <span className="tm-break" role="img" aria-label={tip} tabIndex={0} data-testid="timing-break" style={{ left: place(b.at) }} />
                </Tooltip>
              );
            })}
            {line !== null && (
              <Tooltip content={t("timing-threshold-tip")}>
                <span className="tm-tag" tabIndex={0} data-testid="timing-threshold">
                  {t("timing-threshold", { ms: String(threshold) })}
                </span>
              </Tooltip>
            )}
          </CurveChart>
          <span className="tm-unit" aria-hidden="true">
            ms
          </span>
          <div className="tm-times mono" aria-hidden="true">
            {ticksOf(window, n).map((at, i) => (
              <span key={i} data-edge={i === 0 ? "start" : i === n - 1 ? "end" : undefined} style={{ left: `${(i / (n - 1)) * 100}%` }}>
                {timeText(at)}
              </span>
            ))}
          </div>
        </>
      )}
    </div>
  );
}
