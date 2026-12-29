// Bande d'un buffer : son remplissage dans le temps, sa taille en tireté, les défauts qui s'y voient, chacun par une
// zone teintée et par la forme de sa LED. Une estimation est en pointillé, sans jamais de rouge.
import type { BreakView, EpisodeView, Series } from "@contract";
import { useCallback, useMemo, type JSX } from "react";
import { useLocale, useT } from "../../i18n/I18nProvider";
import { LED_LABEL_IDS, Led } from "../Led/Led";
import { Tooltip } from "../Tooltip/Tooltip";
import { BREAK_MARKS, BreakMarks, placeOf } from "./AxisMarks";
import { CurveChart, type ChartCurve, type ChartZone, type CurveColor } from "./CurveChart";
import { type Span, columnOf, overlaps } from "./axis";
import { BAND_TIPS, type Band, type BufferCurve, type FillUnit, bandName, fillText, guessed, isIn, marksOf, sizeText } from "./buffers";
import { episodeMeta, episodeTitle, timeText } from "./format";
import { SEVERITY_LEDS } from "./verdict";

export const BAND_COLORS: Record<BufferCurve, CurveColor> = {
  tb: "--timing-series-4",
  mb: "--timing-series-2",
  eb: "--timing-series-1",
  cpb: "--timing-series-1",
  cpb_estimated: "--estimate",
  dpb: "--timing-series-1",
  vbv: "--timing-series-1",
};

/** Écart minimal entre deux repères de défaut, en part de la fenêtre : la largeur d'une LED à 1366 px. */
const MARK_GAP = 1 / 60;
/** Hauteur (px) à partir de laquelle la moitié de l'échelle a sa graduation. */
const HALF_PX = 80;
/** Écart minimal (px) entre deux graduations écrites. */
const TICK_PX = 14;

export function BufferBand({
  band,
  series,
  unit,
  window,
  cursor,
  completeTo,
  undone,
  episodes,
  threshold,
  chosen,
  breaks,
  marked,
  cpbUnsure,
  onChoose,
  onPick,
  onZoom,
  onPan,
  onWidth,
}: {
  band: Band;
  /** Courbe qui couvre la fenêtre ; `null` : pas encore lue. */
  series: Series | null;
  unit: FillUnit;
  window: Span;
  cursor: number | null;
  completeTo: number | null;
  /** Ce que dit la partie hachurée. */
  undone: string | undefined;
  episodes: readonly EpisodeView[];
  threshold: number;
  /** Rang du défaut choisi ; −1 : aucun. */
  chosen: number;
  /** Ruptures de la fenêtre. */
  breaks: readonly BreakView[];
  /** Porte les repères des ruptures : une seule bande suffit. */
  marked: boolean;
  /** Plusieurs CPB ont des défauts : on ne sait pas ici lesquels sont de celui-ci. */
  cpbUnsure: boolean;
  onChoose: (at: number) => void;
  onPick: (t: number) => void;
  onZoom: (factor: number, at: number) => void;
  onPan: (delta: number) => void;
  onWidth: (width: number) => void;
}): JSX.Element {
  const t = useT();
  const l = useLocale() === "en" ? "en" : "fr";
  const { id, info } = band;
  const [from, to] = window;
  const name = bandName(id, t, info.sizes_estimated === true);
  const dotted = guessed(info);
  const { xs, curves } = useMemo(() => {
    const { xs, column } = columnOf(series?.points ?? []);
    const curve: ChartCurve = { id, color: BAND_COLORS[id], dash: dotted ? [1.5, 4] : [], round: dotted, column };
    return { xs, curves: [curve] };
  }, [series, id, dotted]);
  // Échelle : la taille, et ce qui la dépasse. Sans taille connue, le plus haut point.
  const seen = useMemo(() => (series?.points ?? []).reduce((m, p) => Math.max(m, p.broken === true ? 0 : (p.max ?? 0)), 0), [series]);
  const top = Math.max(info.max ?? 0, seen, 1);
  const range = useMemo((): [number, number] => [0, top * 1.04], [top]);
  const mark = info.max ?? top;
  const ticks = useCallback(
    (height: number): number[] => {
      const apart = (a: number, b: number): boolean => ((b - a) / (top * 1.04)) * height >= TICK_PX;
      const half = height >= HALF_PX && apart(0, mark / 2) && (info.unit !== "pictures" || mark % 2 === 0);
      // Taille largement dépassée : elle passe avant le zéro, et le plus haut point a sa graduation.
      return [...(apart(0, mark) ? [0] : []), ...(half ? [mark / 2] : []), mark, ...(apart(mark, top) ? [top] : [])];
    },
    [mark, top, info.unit],
  );
  const formatValue = useCallback((v: number) => fillText(band, v, unit, l, t, true), [band, unit, l, t]);
  const limits = useMemo(() => [info.max, info.max_least].filter((x) => x != null), [info.max, info.max_least]);
  const mine = useMemo(() => episodes.flatMap((e, at) => (isIn(e, band) ? [{ e, at }] : [])), [episodes, band]);
  const zones = useMemo(
    (): ChartZone[] => mine.filter(({ e }) => overlaps(e, [from, to])).map(({ e, at }) => ({ from: e.start, to: e.end, fault: e.severity !== "info" && !info.estimated, chosen: at === chosen })),
    [mine, chosen, from, to, info.estimated],
  );
  const lines = useMemo(() => breaks.map((b) => b.at), [breaks]);
  return (
    <div className="tm-band" data-testid={`timing-band-${id}`}>
      <CurveChart
        label={t("timing-buffer-alt", { name, size: sizeText(band, l, t) })}
        xs={xs}
        curves={curves}
        window={window}
        range={range}
        formatValue={formatValue}
        ticks={ticks}
        threshold={null}
        limits={limits}
        zones={zones}
        breaks={lines}
        cursor={cursor}
        completeTo={completeTo}
        {...(undone === undefined ? {} : { undone })}
        onPick={onPick}
        onZoom={onZoom}
        onPan={onPan}
        onWidth={onWidth}
      >
        {marked && <BreakMarks breaks={breaks.slice(0, BREAK_MARKS)} window={window} testId="timing-buffer-break" />}
        {marksOf(mine, window, (to - from) * MARK_GAP).map((m) => {
          const e = episodes[m.worst];
          if (e === undefined) return null;
          const led = info.estimated ? "info" : SEVERITY_LEDS[e.severity];
          const tip = [
            ...(m.count > 1 ? [t("timing-mark-several", { n: m.count, count: String(m.count) })] : []),
            `${episodeTitle(e, threshold, t)}, ${timeText(e.start)} · ${episodeMeta(e, l, t)}.`,
            ...(info.estimated ? [t("timing-mark-estimated")] : info.sizes_estimated === true ? [t("timing-sizes-estimated")] : []),
            ...(id === "cpb" && cpbUnsure ? [t("timing-mark-cpbs")] : []),
          ].join(" ");
          return (
            <Tooltip key={m.at} content={tip}>
              <button type="button" className="tm-mark" data-testid="timing-mark" aria-label={tip} style={{ left: `clamp(8px, ${placeOf(m.at, window)}, calc(100% - 8px))` }} onClick={() => onChoose(m.worst)}>
                <Led state={led} size={12} label={t(LED_LABEL_IDS[led])} />
              </button>
            </Tooltip>
          );
        })}
      </CurveChart>
      <Tooltip content={[`${t(BAND_TIPS[id])} ${sizeText(band, l, t)}.`, ...(info.sizes_estimated === true ? [t("timing-sizes-estimated")] : [])].join(" ")}>
        <span className="tm-band-name tm-help" tabIndex={0} data-testid={`timing-band-name-${id}`}>
          {name}
        </span>
      </Tooltip>
    </div>
  );
}
