// Graphe des débits (BitrateView.dc.html) dessiné par `uplot` : une série par PID (empilées en
// bandes, ou superposées depuis zéro) et la courbe du débit du multiplex. `uplot` dessine sur un
// canevas et veut des couleurs concrètes : elles sont lues dans les variables du thème
// (`--series-1…6`, `--text`, `--text-3`, `--line`) par `getComputedStyle`, et relues quand le
// thème change (`data-theme` sur <html>) ; aucune couleur n'est écrite ici. Le point sous le
// curseur est remonté à la vue (`onHover`), le clic donne l'instant cliqué (`onPick`) ; le point
// actif choisi au clavier par la vue est montré par le curseur (`active`).
import { useEffect, useRef, useState, type JSX } from "react";
import type uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { TransportFailure } from "../../api/errors";
import { ViewError } from "../EmptyState/EmptyState";

/**
 * `uplot`, chargé à la première vue du graphe : le module lit `matchMedia` dès son import, et
 * n'a rien à faire dans le reste de l'interface.
 */
let loading: Promise<typeof uPlot> | null = null;
function loadPlot(): Promise<typeof uPlot> {
  loading ??= import("uplot").then(
    (m) => m.default,
    (e: unknown) => {
      // Chargement en échec : le suivant (« Réessayer ») retente l'import.
      loading = null;
      throw e;
    },
  );
  return loading;
}

/** Variables du thème lues pour le canevas. */
const TOKENS = ["--series-1", "--series-2", "--series-3", "--series-4", "--series-5", "--series-6", "--text", "--text-3", "--line"] as const;
type Token = (typeof TOKENS)[number];

function readTokens(): Record<Token, string> {
  const style = getComputedStyle(document.documentElement);
  const out = {} as Record<Token, string>;
  for (const name of TOKENS) out[name] = style.getPropertyValue(name).trim();
  return out;
}

/** Couleurs du thème courant, relues à chaque changement de `data-theme`. */
export function useThemeColors(): Record<Token, string> {
  const [colors, setColors] = useState(readTokens);
  useEffect(() => {
    const obs = new MutationObserver(() => setColors(readTokens()));
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "style", "class"] });
    return () => obs.disconnect();
  }, []);
  return colors;
}

export interface ChartSeries {
  /** Libellé de la série (PID). */
  label: string;
  /** Rang de sa couleur dans `--series-1…6`. */
  slot: number;
  /** Valeurs dessinées (bornes hautes empilées, ou débits superposés), en bit/s. */
  values: number[];
}

export interface ChartProps {
  /** Instants des points (s d'arrivée, début de leur première tranche). */
  xs: number[];
  /** Étendue de l'axe des temps : début de la première tranche, fin de la dernière (s). */
  xRange: [number, number];
  series: ChartSeries[];
  /** Débit du multiplex de chaque point (bit/s). */
  total: number[];
  stacked: boolean;
  /** Point actif choisi au clavier (curseur posé dessus), `null` : aucun. */
  active: number | null;
  /** Instant d'arrivée (s) de l'image courante : repère vertical ; `null` : hors du graphe. */
  marker: number | null;
  /** Écriture d'un instant (axe des temps) et d'un débit en Mbit/s (axe des débits). */
  formatTime: (s: number) => string;
  formatMbps: (bps: number) => string;
  onHover: (index: number | null) => void;
  /** Clic dans le graphe : instant cliqué (s d'arrivée). */
  onPick: (t: number) => void;
  /** Chargement de `uplot` (par défaut l'import du module ; remplacé par les tests). */
  load?: () => Promise<typeof uPlot>;
}

/** Bandes empilées : la série `k` remplit jusqu'à la série `k − 1` (la première jusqu'à zéro). */
function bands(count: number): uPlot.Band[] {
  const out: uPlot.Band[] = [];
  for (let k = 2; k <= count; k++) out.push({ series: [k, k - 1] });
  return out;
}

export function BitrateChart(p: ChartProps): JSX.Element {
  const host = useRef<HTMLDivElement>(null);
  const plot = useRef<uPlot | null>(null);
  // Graphes créés (le module se charge à part) : le curseur du point actif est reposé sur le neuf.
  const [ready, setReady] = useState(0);
  // Chargement de `uplot` en échec (dit avec « Réessayer », qui le retente : `tries`).
  const [failed, setFailed] = useState<TransportFailure | null>(null);
  const [tries, setTries] = useState(0);
  const colors = useThemeColors();
  // Rappels et données de la vue tenus à jour sans recréer le graphe (avant les effets qui les lisent).
  const latest = useRef(p);
  useEffect(() => {
    latest.current = p;
  });
  const data = (): uPlot.AlignedData => {
    const v = latest.current;
    return [v.xs, ...v.series.map((s) => s.values), v.total];
  };

  // Forme du graphe : séries, mode et couleurs ; les données seules passent par `setData`.
  const shape = JSON.stringify({ s: p.series.map((s) => [s.label, s.slot]), stacked: p.stacked, colors });

  useEffect(() => {
    const el = host.current;
    if (el === null) return undefined;
    const color = (slot: number): string => colors[`--series-${Math.min(6, Math.max(1, slot))}` as Token];
    const axis = { stroke: colors["--text-3"], grid: { stroke: colors["--line"], width: 1 }, ticks: { show: false } };
    const opts: uPlot.Options = {
      width: Math.max(1, el.clientWidth),
      height: Math.max(1, el.clientHeight),
      legend: { show: false },
      cursor: { y: false, drag: { x: false, y: false }, points: { show: false } },
      select: { show: false, left: 0, top: 0, width: 0, height: 0 },
      scales: { x: { time: false, range: (): uPlot.Range.MinMax => latest.current.xRange } },
      axes: [
        { ...axis, values: (_u, splits) => splits.map((v) => latest.current.formatTime(v)) },
        { ...axis, size: 52, values: (_u, splits) => splits.map((v) => latest.current.formatMbps(v)) },
      ],
      series: [
        {},
        ...p.series.map((s) => {
          const c = color(s.slot);
          return {
            label: s.label,
            stroke: c,
            width: p.stacked ? 0 : 1,
            fill: c,
            // Opacités de la maquette : 0,9 empilé (0,55 pour le bourrage), 0,45 superposé.
            alpha: p.stacked ? (s.slot === 6 ? 0.55 : 0.9) : 0.45,
            points: { show: false },
          } satisfies uPlot.Series;
        }),
        { label: "total", stroke: colors["--text"], width: 2, points: { show: false } },
      ],
      bands: p.stacked ? bands(p.series.length) : [],
      hooks: {
        // Repère de l'image courante : plugin de dessin (aucune série), couleur `--accent` lue à
        // chaque dessin pour suivre le thème.
        draw: [
          (u) => {
            const at = latest.current.marker;
            if (at === null) return;
            const x = u.valToPos(at, "x", true);
            const { left, top, width, height } = u.bbox;
            if (x < left || x > left + width) return;
            const ctx = u.ctx;
            ctx.save();
            ctx.strokeStyle = getComputedStyle(document.documentElement).getPropertyValue("--accent").trim();
            ctx.lineWidth = 2 * devicePixelRatio;
            ctx.beginPath();
            ctx.moveTo(x, top);
            ctx.lineTo(x, top + height);
            ctx.stroke();
            ctx.restore();
          },
        ],
        setCursor: [(u) => latest.current.onHover(u.cursor.idx ?? null)],
      },
    };
    let gone = false;
    let undo = (): void => {};
    const click = (u: uPlot): void => {
      const left = u.cursor.left;
      if (left === undefined || left < 0) return;
      latest.current.onPick(u.posToVal(left, "x"));
    };
    (p.load ?? loadPlot)().then((Plot) => {
      if (gone) return;
      const u = new Plot({ ...opts, width: Math.max(1, el.clientWidth), height: Math.max(1, el.clientHeight) }, data(), el);
      plot.current = u;
      setReady((n) => n + 1);
      const onClick = (): void => click(u);
      u.over.addEventListener("click", onClick);
      const resize = new ResizeObserver(() => u.setSize({ width: Math.max(1, el.clientWidth), height: Math.max(1, el.clientHeight) }));
      resize.observe(el);
      undo = () => {
        resize.disconnect();
        u.over.removeEventListener("click", onClick);
        u.destroy();
        plot.current = null;
      };
    }, (e: unknown) => {
      if (!gone) setFailed(new TransportFailure("other", e instanceof Error ? e.message : String(e)));
    });
    return () => {
      gone = true;
      undo();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- la forme résume séries, mode et couleurs
  }, [shape, tries]);

  // Nouvelles valeurs de la même forme.
  useEffect(() => {
    plot.current?.setData(data());
  }, [p.xs, p.series, p.total]);

  // Image courante changée : repère redessiné.
  useEffect(() => {
    plot.current?.redraw(false);
  }, [p.marker, ready]);

  // Point actif choisi au clavier : curseur posé dessus, sans rappel `onHover`.
  useEffect(() => {
    const u = plot.current;
    const x = p.active === null ? undefined : p.xs[p.active];
    if (u === null || x === undefined) return;
    u.setCursor({ left: u.valToPos(x, "x"), top: 0 }, false);
  }, [p.active, p.xs, ready]);

  if (failed !== null) {
    return (
      <div className="br-plot br-plot-failed" data-testid="br-plot-failed">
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
  return <div ref={host} className="br-plot" data-testid="br-plot" data-ready={ready > 0} />;
}
