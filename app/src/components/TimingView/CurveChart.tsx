// Graphe de l'onglet Timing : courbes sur l'axe commun, chacune par son minimum et son maximum à chaque point.
// Une coupure ne se franchit pas ; ruptures, seuil, défauts et image courante sont dessinés par-dessus. Clic :
// aller à l'image ; molette : zoom autour du pointeur ; glisser : défiler. `uplot` ne garde aucun état de la
// fenêtre : elle vient de l'appelant, la même pour tous les graphes.
import { useEffect, useRef, useState, type JSX, type ReactNode } from "react";
import type uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { TransportFailure } from "../../api/errors";
import { loadPlot, useThemeTokens } from "../../plot/uplot";
import { ViewError } from "../EmptyState/EmptyState";
import { type Column, type Span, runsOf } from "./axis";

const TOKENS = [
  "--timing-series-1",
  "--timing-series-2",
  "--timing-series-3",
  "--timing-series-4",
  "--estimate",
  "--estimate-bg",
  "--timing-defect-zone",
  "--accent",
  "--warn",
  "--text-2",
  "--text-3",
  "--line",
] as const;
export type CurveColor = Extract<(typeof TOKENS)[number], `--timing-series-${string}` | "--estimate">;

export interface ChartCurve {
  id: string;
  color: CurveColor;
  dash: readonly number[];
  /** Bouts ronds : pointillé d'une estimation. */
  round?: boolean;
  column: Column;
}

export interface ChartZone {
  from: number;
  to: number;
  /** Erreur ou avertissement ; faux : simple information, sans la couleur d'un défaut. */
  fault: boolean;
  chosen: boolean;
}

export interface CurveChartProps {
  /** Ce que le graphe montre, pour un lecteur d'écran. */
  label: string;
  xs: readonly number[];
  curves: readonly ChartCurve[];
  window: Span;
  /** Étendue des valeurs, et leur écriture sur l'axe. */
  range: readonly [number, number];
  formatValue: (v: number) => string;
  /** Pas permis entre deux graduations des valeurs. */
  increments?: readonly number[];
  /** Graduations imposées, d'après la hauteur tracée (px) ; sinon, au pas de `increments`. */
  ticks?: (height: number) => number[];
  threshold: number | null;
  /** Tailles du buffer : tiretés que la courbe ne devrait pas dépasser. */
  limits?: readonly number[];
  zones: readonly ChartZone[];
  breaks: readonly number[];
  /** Instant de l'image courante ; `null` : inconnu. */
  cursor: number | null;
  /** Fin de ce qui est calculé ; `null` : tout l'est. */
  completeTo: number | null;
  /** Ce que dit la partie hachurée. */
  undone?: string;
  onPick: (t: number) => void;
  onZoom: (factor: number, at: number) => void;
  onPan: (delta: number) => void;
  /** Largeur de la zone tracée (px). */
  onWidth: (width: number) => void;
  /** Repères posés sur la zone tracée. */
  children?: ReactNode;
}

/** Largeur de l'axe des valeurs (px), la même pour tous les graphes : ils restent alignés. */
export const AXIS_WIDTH = 64;
/** Déplacement du pointeur (px) à partir duquel un appui défile au lieu de choisir une image. */
const DRAG_PX = 4;
/** Largeur minimale d'un défaut (px) : un seul instant se voit encore. */
const ZONE_PX = 2;

/** Couleur `#RRGGBB` du thème, à un quart de son opacité. */
const tint = (color: string): string => (/^#[0-9a-f]{6}$/i.test(color) ? `${color}40` : "transparent");

export function CurveChart(p: CurveChartProps): JSX.Element {
  const host = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  const [ready, setReady] = useState(0);
  const [failed, setFailed] = useState<TransportFailure | null>(null);
  const [tries, setTries] = useState(0);
  const colors = useThemeTokens(TOKENS);
  const latest = useRef(p);
  useEffect(() => {
    latest.current = p;
  });
  const data = (): uPlot.AlignedData => {
    const v = latest.current;
    return [[...v.xs], ...v.curves.flatMap((c) => [c.column.max, c.column.min])] as uPlot.AlignedData;
  };

  // Forme du graphe : courbes et couleurs ; valeurs et fenêtre passent par `setData`.
  const shape = JSON.stringify([p.curves.map((c) => [c.id, c.color, c.dash]), colors]);

  useEffect(() => {
    const el = host.current;
    if (el === null) return undefined;
    const vertical = (u: uPlot, t: number, color: string, width: number, dash: number[]): void => {
      const x = u.valToPos(t, "x", true);
      const { left, top, width: w, height } = u.bbox;
      if (x < left - 1 || x > left + w + 1) return;
      u.ctx.strokeStyle = color;
      u.ctx.lineWidth = width * devicePixelRatio;
      u.ctx.setLineDash(dash.map((d) => d * devicePixelRatio));
      u.ctx.beginPath();
      u.ctx.moveTo(x, top);
      u.ctx.lineTo(x, top + height);
      u.ctx.stroke();
    };
    const horizontal = (u: uPlot, v: number, color: string, dash: number[]): void => {
      const y = u.valToPos(v, "y", true);
      const { left, width } = u.bbox;
      u.ctx.strokeStyle = color;
      u.ctx.lineWidth = devicePixelRatio;
      u.ctx.setLineDash(dash.map((d) => d * devicePixelRatio));
      u.ctx.beginPath();
      u.ctx.moveTo(left, y);
      u.ctx.lineTo(left + width, y);
      u.ctx.stroke();
    };
    const estimated = (): boolean => latest.current.curves.some((c) => c.round === true);
    const under = (u: uPlot): void => {
      const v = latest.current;
      const { left, top, width, height } = u.bbox;
      u.ctx.save();
      for (const z of v.zones) {
        const a = Math.max(left, u.valToPos(z.from, "x", true));
        const b = Math.min(left + width, u.valToPos(z.to, "x", true));
        const size = Math.max(b - a, ZONE_PX * devicePixelRatio);
        if (a > left + width || b < left) continue;
        u.ctx.fillStyle = colors[z.fault ? "--timing-defect-zone" : "--estimate-bg"];
        u.ctx.fillRect(a, top, size, height);
        if (!z.chosen) continue;
        // Défaut choisi : cerné en haut et en bas, sans cacher la courbe.
        u.ctx.fillStyle = colors["--accent"];
        u.ctx.fillRect(a, top, size, 2 * devicePixelRatio);
        u.ctx.fillRect(a, top + height - 2 * devicePixelRatio, size, 2 * devicePixelRatio);
      }
      // Sous le trait d'une estimation, plus pâle que lui : tous deux sont pointillés, et souvent au même niveau.
      if (estimated()) for (const limit of v.limits ?? []) horizontal(u, limit, colors["--text-3"], [8, 6]);
      horizontal(u, 0, colors["--text-2"], []);
      u.ctx.restore();
    };
    const over = (u: uPlot): void => {
      const v = latest.current;
      u.ctx.save();
      // Par-dessus la grille : une graduation au même niveau le cacherait.
      if (v.threshold !== null) horizontal(u, v.threshold, colors["--warn"], [3, 3]);
      if (!estimated()) for (const limit of v.limits ?? []) horizontal(u, limit, colors["--text-2"], [4, 3]);
      for (const at of v.breaks) vertical(u, at, colors["--text-2"], 1.5, [2, 2]);
      if (v.cursor !== null) vertical(u, v.cursor, colors["--accent"], 1.5, []);
      u.ctx.restore();
    };
    // Tracé maison : celui d'`uplot` relie les points d'un pixel à l'autre par-dessus une coupure étroite.
    const trace = (u: uPlot, curve: number, edge: "min" | "max"): uPlot.Series.Paths => {
      const v = latest.current;
      const stroke = new Path2D();
      const fill = new Path2D();
      const column = v.curves[curve]?.column ?? { min: [], max: [] };
      const place = ([t, value]: Span): [number, number] => [u.valToPos(t, "x", true), u.valToPos(value, "y", true)];
      const runs = (values: Column["min"]): [number, number][][] => runsOf(v.xs, values, v.window).map((run) => run.map(place));
      const lines = runs(column[edge]);
      for (const line of lines) {
        line.forEach(([x, y], i) => (i === 0 ? stroke.moveTo(x, y) : stroke.lineTo(x, y)));
        // Point seul entre deux coupures : un trait court le montre.
        const [only] = line;
        if (line.length === 1 && only !== undefined) {
          stroke.moveTo(only[0] - devicePixelRatio, only[1]);
          stroke.lineTo(only[0] + devicePixelRatio, only[1]);
        }
      }
      if (edge === "max") {
        const lows = runs(column.min);
        lines.forEach((line, n) => {
          [...line, ...(lows[n] ?? []).reverse()].forEach(([x, y], i) => (i === 0 ? fill.moveTo(x, y) : fill.lineTo(x, y)));
          fill.closePath();
        });
      }
      return { stroke, fill, clip: null, flags: 0 };
    };
    const opts: uPlot.Options = {
      width: Math.max(1, el.clientWidth),
      height: Math.max(1, el.clientHeight),
      padding: p.ticks === undefined ? [8, 0, 4, 0] : [5, 0, 5, 0],
      legend: { show: false },
      cursor: { show: false },
      select: { show: false, left: 0, top: 0, width: 0, height: 0 },
      scales: {
        x: { time: false, range: (): uPlot.Range.MinMax => [latest.current.window[0], latest.current.window[1]] },
        y: { range: (): uPlot.Range.MinMax => [latest.current.range[0], latest.current.range[1]] },
      },
      axes: [
        { show: false },
        {
          size: AXIS_WIDTH,
          space: 24,
          ...(p.increments === undefined ? {} : { incrs: [...p.increments] }),
          ...(p.ticks === undefined ? {} : { splits: (u: uPlot) => latest.current.ticks?.(u.bbox.height / devicePixelRatio) ?? [] }),
          stroke: colors["--text-3"],
          grid: { stroke: colors["--line"], width: 1 },
          ticks: { show: false },
          // « 12,1 Mbit » tient dans l'axe.
          font: `${p.ticks === undefined ? "10.5px" : "10px"} 'IBM Plex Mono', monospace`,
          values: (_u, splits) => splits.map((v) => latest.current.formatValue(v)),
        },
      ],
      series: [
        {},
        ...latest.current.curves.flatMap((c, i) =>
          (["max", "min"] as const).map(
            (edge): uPlot.Series => ({
              label: `${c.id}-${edge}`,
              stroke: colors[c.color],
              // Entre le minimum et le maximum d'un point : plage teintée.
              ...(edge === "max" ? { fill: tint(colors[c.color]) } : {}),
              width: c.round === true ? 2.4 : c.dash.length === 0 ? 2 : 1.6,
              dash: [...c.dash],
              ...(c.round === true ? { cap: "round" as const } : {}),
              points: { show: false },
              paths: (u) => trace(u, i, edge),
            }),
          ),
        ),
      ],
      hooks: { drawClear: [under], draw: [over] },
    };
    let gone = false;
    let undo = (): void => {};
    loadPlot().then(
      (Plot) => {
        if (gone) return;
        const u = new Plot({ ...opts, width: Math.max(1, el.clientWidth), height: Math.max(1, el.clientHeight) }, data(), el);
        plot.current = u;
        setReady((n) => n + 1);
        const px = (e: MouseEvent): number => e.clientX - u.over.getBoundingClientRect().left;
        let press: { start: number; last: number; moved: boolean } | null = null;
        const down = (e: MouseEvent): void => {
          if (e.button === 0) press = { start: px(e), last: px(e), moved: false };
        };
        const move = (e: MouseEvent): void => {
          if (press === null) return;
          const at = px(e);
          press.moved ||= Math.abs(at - press.start) >= DRAG_PX;
          if (!press.moved) return;
          latest.current.onPan(u.posToVal(press.last, "x") - u.posToVal(at, "x"));
          press.last = at;
        };
        const up = (e: MouseEvent): void => {
          const was = press;
          press = null;
          if (was !== null && !was.moved) latest.current.onPick(u.posToVal(px(e), "x"));
        };
        const wheel = (e: WheelEvent): void => {
          if (e.deltaY === 0) return;
          e.preventDefault();
          latest.current.onZoom(e.deltaY < 0 ? 1 / 1.5 : 1.5, u.posToVal(px(e), "x"));
        };
        u.over.addEventListener("mousedown", down);
        u.over.addEventListener("wheel", wheel, { passive: false });
        window.addEventListener("mousemove", move);
        window.addEventListener("mouseup", up);
        const measure = (): void => {
          u.setSize({ width: Math.max(1, el.clientWidth), height: Math.max(1, el.clientHeight) });
          latest.current.onWidth(Math.max(0, el.clientWidth - AXIS_WIDTH));
        };
        measure();
        const resize = new ResizeObserver(measure);
        resize.observe(el);
        undo = () => {
          resize.disconnect();
          window.removeEventListener("mousemove", move);
          window.removeEventListener("mouseup", up);
          u.destroy();
          plot.current = null;
        };
      },
      (e: unknown) => {
        if (!gone) setFailed(new TransportFailure("other", e instanceof Error ? e.message : String(e)));
      },
    );
    return () => {
      gone = true;
      undo();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- la forme résume courbes et couleurs
  }, [shape, tries]);

  const [from, to] = p.window;
  const [low, high] = p.range;
  useEffect(() => {
    plot.current?.setData(data());
  }, [p.xs, p.curves, from, to, low, high]);

  useEffect(() => {
    plot.current?.redraw(false);
  }, [p.cursor, p.zones, p.breaks, p.threshold, p.limits, ready]);
  // Autre écriture des valeurs, même échelle : seul l'axe est redessiné.
  useEffect(() => {
    plot.current?.redraw(false, true);
  }, [p.formatValue]);

  if (failed !== null) {
    return (
      <div className="tm-plot">
        <ViewError
          error={failed}
          onRetry={() => {
            setFailed(null);
            setTries((n) => n + 1);
          }}
        />
      </div>
    );
  }
  const done = p.completeTo === null ? 1 : Math.min(1, Math.max(0, (p.completeTo - from) / (to - from)));
  return (
    <div className="tm-plot">
      <div ref={host} className="tm-canvas" role="img" aria-label={p.label} data-ready={ready > 0} />
      <div className="tm-over" style={{ left: AXIS_WIDTH }}>
        {done < 1 && (
          <div className="tm-undone" style={{ left: `${done * 100}%` }}>
            {p.undone !== undefined && <span className="tm-undone-text">{p.undone}</span>}
          </div>
        )}
        {p.children}
      </div>
    </div>
  );
}
