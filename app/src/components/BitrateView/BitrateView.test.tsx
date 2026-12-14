import type { ApiError, BitrateSeries, BitrateSeriesRequest, BitrateStats, StartAnalysisRequest } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type uPlot from "uplot";
import { afterEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { FakeTransport } from "../../test/fakeTransport";
import {
  SYNTHETIC_THEME_COLORS,
  syntheticNoStats,
  syntheticSeries,
  syntheticStats,
} from "../../test/fixtures/syntheticBitrate";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_TR_JOB, syntheticTrJob } from "../../test/fixtures/syntheticTransport";
import { renderWithApp } from "../../test/render";
import { BitrateView } from "./BitrateView";

// `uplot` dessine sur un canevas, absent de jsdom : un graphe factice garde ses options et ses
// données, et expose ce que la vue lui demande (clic, curseur).
const plots = vi.hoisted(() => {
  class FakePlot {
    static made: FakePlot[] = [];
    readonly over = document.createElement("div");
    cursor: { left?: number; idx?: number | null } = {};
    destroyed = false;
    cursorSets: number[] = [];
    constructor(
      readonly opts: uPlot.Options,
      public data: uPlot.AlignedData,
      readonly target: HTMLElement,
    ) {
      FakePlot.made.push(this);
    }
    /** Position (px) ⇒ valeur : 1 px = 0,01 s. */
    posToVal(left: number): number {
      return left / 100;
    }
    valToPos(v: number): number {
      return v * 100;
    }
    setCursor(o: { left: number }): void {
      this.cursorSets.push(o.left);
    }
    setData(d: uPlot.AlignedData): void {
      this.data = d;
    }
    setSize(): void {}
    destroy(): void {
      this.destroyed = true;
    }
    /** Clic à `left` px. */
    click(left: number): void {
      this.cursor.left = left;
      this.over.dispatchEvent(new MouseEvent("click"));
    }
    /** Survol du point `idx` (crochet `setCursor`). */
    hover(idx: number | null): void {
      this.cursor.idx = idx;
      for (const h of this.opts.hooks?.setCursor ?? []) h?.(this as unknown as uPlot);
    }
  }
  return FakePlot;
});
vi.mock("uplot", () => ({ default: plots }));

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const live = (): InstanceType<typeof plots> => {
  const p = plots.made.filter((x) => !x.destroyed).at(-1);
  if (p === undefined) throw new Error("aucun graphe");
  return p;
};

afterEach(() => {
  plots.made = [];
  for (const name of Object.keys(SYNTHETIC_THEME_COLORS[0])) document.documentElement.style.removeProperty(name);
  delete document.documentElement.dataset["theme"];
});

function engine(stats: () => BitrateStats | ApiError, series: () => BitrateSeries | ApiError = () => syntheticSeries()): FakeTransport {
  return new FakeTransport()
    .on("bitrate_stats", (r) => {
      const v = stats();
      return "type" in v ? v : { type: "ready", session: r.session, value: v };
    })
    .on("bitrate_series", (r) => {
      const v = series();
      return "type" in v ? v : { type: "ready", session: r.session, value: v };
    })
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [SYNTHETIC_TR_JOB] } }))
    .on("cancel_job", () => null);
}

function renderView(transport: FakeTransport, locale: RenderLocale = "fr", jobs = {}) {
  return renderWithApp(<BitrateView root={syntheticStructure().root} />, {
    transport,
    locale,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx: 3 },
      published: [{ video: SYNTHETIC_VIDEO, published: 40 }],
      jobs,
    },
  });
}

const row = (pid: number): HTMLElement => {
  const r = screen.getAllByTestId("br-row").find((x) => x.dataset["pid"] === String(pid));
  if (r === undefined) throw new Error(`ligne ${pid} absente`);
  return r;
};
const seriesCalls = (t: FakeTransport): BitrateSeriesRequest[] =>
  t.calls.filter((c) => c.method === "bitrate_series").map((c) => c.request as BitrateSeriesRequest);

describe("bitrate view", () => {
  test("pid shares are shown as the engine gives them", async () => {
    renderView(engine(() => syntheticStats()));
    await waitFor(() => expect(screen.getAllByTestId("br-row")).toHaveLength(5));
    // Parts du moteur telles quelles (une décimale), jamais une somme refaite.
    expect(plain(within(row(0x0100)).getByTestId("br-share").textContent)).toBe("67,9 %");
    expect(plain(within(row(0x0000)).getByTestId("br-share").textContent)).toBe("1,2 %");
    expect(row(0x0100).dataset["share"]).toBe("0.6789");
    expect(within(row(0x0100)).getByTestId("br-mean-cell")).toHaveTextContent("4,07");
    expect(within(row(0x0100)).getByTestId("br-min")).toHaveTextContent("3,50");
    expect(within(row(0x0100)).getByTestId("br-max")).toHaveTextContent("4,60");
    // Extrêmes inconnus : « — », jamais 0.
    expect(within(row(0x1000)).getByTestId("br-min")).toHaveTextContent("—");
    // Nature des PID lue dans l'arbre du moteur.
    expect(within(row(0x0000)).getByTestId("br-type")).toHaveTextContent("PAT");
    expect(within(row(0x0100)).getByTestId("br-type")).toHaveTextContent("Vidéo H.264");
    expect(within(row(0x0101)).getByTestId("br-type")).toHaveTextContent("Audio");
    expect(within(row(0x1000)).getByTestId("br-type")).toHaveTextContent("PMT · programme 1");
    expect(within(row(0x1fff)).getByTestId("br-type")).toHaveTextContent("Bourrage (paquets nuls)");
    // Total : débit du multiplex du moteur ; aucune part additionnée par l'interface.
    const total = screen.getByTestId("br-total-row");
    expect(within(total).getByTestId("br-total-mean")).toHaveTextContent("6,00");
    expect(plain(total.textContent)).not.toContain("%");
    expect(plain(screen.getByTestId("br-mean").textContent)).toBe("6,0 Mbit/s");
  });

  test("graph has one series per pid and the engine total, colored from the theme variables", async () => {
    for (const [name, value] of Object.entries(SYNTHETIC_THEME_COLORS[0])) document.documentElement.style.setProperty(name, value);
    renderView(engine(() => syntheticStats()));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    const p = live();
    const series = p.opts.series;
    // x, cinq PID, le total.
    expect(series).toHaveLength(7);
    expect(series.slice(1, 6).map((s) => s.label)).toEqual(["0x0000", "0x0100", "0x0101", "0x1000", "0x1FFF"]);
    // Vidéo et audio sur les deux premières couleurs, tables sur la 5e, bourrage sur la 6e.
    const c = SYNTHETIC_THEME_COLORS[0];
    expect(series.slice(1, 6).map((s) => s.stroke)).toEqual([c["--series-5"], c["--series-1"], c["--series-2"], c["--series-5"], c["--series-6"]]);
    expect(series[6]?.stroke).toBe(c["--text"]);
    // Empilé : bornes hautes ; la courbe du total est celle du moteur.
    const xs = Array.from(p.data[0] as ArrayLike<number>);
    expect(xs).toHaveLength(10);
    xs.forEach((x, k) => expect(x).toBeCloseTo(2 + k / 10, 9));
    expect(p.data[1]?.[0]).toBe(10_000);
    expect(p.data[2]?.[0]).toBe(4_030_000);
    expect(p.data[6]?.[0]).toBe(6_000_000);
    expect(p.opts.bands).toHaveLength(4);
    // Axe des temps : du début de la première tranche (2,0 s) à la fin de la dernière (3,0 s).
    const range = p.opts.scales?.["x"]?.range;
    expect(typeof range === "function" ? range(p as unknown as uPlot, 0, 0, "x") : range).toEqual([
      expect.closeTo(2, 9),
      expect.closeTo(3, 9),
    ]);
    // Légende : une entrée par PID et le total.
    expect(screen.getAllByTestId("br-legend-item").map((x) => x.dataset["pid"])).toEqual(["0", "256", "257", "4096", "8191"]);
    expect(screen.getByTestId("br-legend-total")).toBeInTheDocument();
    // Superposé : valeurs du moteur, sans bandes.
    fireEvent.click(screen.getByTestId("br-mode-overlaid"));
    await waitFor(() => expect(live().opts.bands).toEqual([]));
    expect(live().data[2]?.[0]).toBe(4_020_000);
    // Thème changé : couleurs relues.
    const d = SYNTHETIC_THEME_COLORS[1];
    act(() => {
      for (const [name, value] of Object.entries(d)) document.documentElement.style.setProperty(name, value);
      document.documentElement.dataset["theme"] = "light";
    });
    await waitFor(() => expect(live().opts.series[2]?.stroke).toBe(d["--series-1"]));
  });

  test("clicking the graph goes to the frame the engine located for that time", async () => {
    const view = renderView(engine(() => syntheticStats()));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    // 243 px ⇒ 2,43 s : point 4 (placé à 2,4 s), image 20 du moteur.
    act(() => live().click(243));
    expect(view.store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 20 });
    // Série demandée pour la piste courante.
    expect(seriesCalls(view.transport).at(-1)?.video).toBe(SYNTHETIC_VIDEO);
  });

  test("keyboard moves the active point, shows its values and goes to its frame", async () => {
    const view = renderView(engine(() => syntheticStats()));
    const chart = await screen.findByTestId("br-chart");
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    expect(chart).toHaveAttribute("tabindex", "0");
    fireEvent.keyDown(chart, { key: "ArrowRight" });
    expect(chart).toHaveAttribute("data-active", "0");
    fireEvent.keyDown(chart, { key: "ArrowRight" });
    expect(chart).toHaveAttribute("data-active", "1");
    // Valeurs du point actif, atteignables au clavier (description du graphe).
    const readout = screen.getByTestId("br-readout");
    expect(chart.getAttribute("aria-describedby")).toBe(readout.id);
    expect(plain(readout.textContent)).toBe(
      "00:00:02.100 · total 6,0 Mbit/s · image 5 · 0x0000 10,0 kbit/s · 0x0100 4,0 Mbit/s · 0x0101 600,0 kbit/s · 0x1000 10,0 kbit/s · 0x1FFF 1,4 Mbit/s",
    );
    expect(live().cursorSets.at(-1)).toBeCloseTo(210, 6);
    fireEvent.keyDown(chart, { key: "Enter" });
    expect(view.store.getState().current?.presIdx).toBe(5);
    // Dernier point : image 45 ramenée aux 40 images publiées.
    fireEvent.keyDown(chart, { key: "End" });
    fireEvent.keyDown(chart, { key: "Enter" });
    expect(view.store.getState().current?.presIdx).toBe(39);
    // Survol à la souris : même point actif.
    act(() => live().hover(3));
    expect(chart).toHaveAttribute("data-active", "3");
  });

  test("a series reduced by the engine says so", async () => {
    renderView(engine(() => syntheticStats(), () => syntheticSeries(10, 3)));
    expect(plain((await screen.findByTestId("br-reduced")).textContent)).toBe(
      "Série ramenée à 10 points : chaque point regroupe jusqu’à 3 tranches de 100 ms",
    );
  });

  test("a failed graph read is shown in place and never as an empty graph", async () => {
    let fail = true;
    renderView(
      engine(
        () => syntheticStats(),
        () => (fail ? { type: "io", kind: "other" } : syntheticSeries()),
      ),
    );
    const err = await screen.findByTestId("br-chart-error");
    expect(screen.queryByTestId("br-chart-empty")).toBeNull();
    expect(screen.queryByTestId("br-chart")).toBeNull();
    fail = false;
    fireEvent.click(within(err).getByRole("button"));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
  });

  test("an empty series waits while the analysis runs and is said empty after", async () => {
    let state: "running" | "complete" = "running";
    const empty = (): BitrateSeries => ({ ...syntheticSeries(0, 1, state) });
    const view = renderView(engine(() => syntheticStats(state), empty));
    expect(plain((await screen.findByTestId("br-chart-empty")).textContent)).toContain("Aucune tranche mesurée pour l’instant");
    state = "complete";
    act(() => view.transport.emit({ type: "job", job: syntheticTrJob("done", 1) }));
    await waitFor(() => expect(plain(screen.getByTestId("br-chart-empty").textContent)).toContain("Aucune tranche datée"));
  });

  test("bitrates reload on each event of the transport job", async () => {
    let state: "running" | "complete" = "running";
    const view = renderView(engine(() => syntheticStats(state)));
    await waitFor(() => expect(screen.getByTestId("br-state")).toHaveAttribute("data-run", "running"));
    const before = seriesCalls(view.transport).length;
    state = "complete";
    act(() => view.transport.emit({ type: "job", job: syntheticTrJob("done", 1) }));
    await waitFor(() => expect(screen.getByTestId("br-state")).toHaveAttribute("data-run", "complete"));
    expect(seriesCalls(view.transport).length).toBeGreaterThan(before);
    // Un événement d'une autre tâche ne relit rien.
    const after = seriesCalls(view.transport).length;
    act(() => view.transport.emit({ type: "job", job: { ...syntheticTrJob("running", 0.5), kind: "export", job: 99 } }));
    expect(seriesCalls(view.transport).length).toBe(after);
  });

  test("without analysis the view proposes the bitrate run, never while a transport pass runs", async () => {
    const transport = engine(() => syntheticNoStats());
    const view = renderView(transport);
    const run = await screen.findByTestId("br-run");
    expect(run).toBeEnabled();
    fireEvent.click(run);
    await waitFor(() => expect(transport.calls.some((c) => c.method === "start_analysis")).toBe(true));
    const req = transport.calls.find((c) => c.method === "start_analysis")?.request as StartAnalysisRequest;
    expect(req.kinds).toEqual(["bitrate"]);
    // Une passe de transport en cours (TR seule) : un lancement la relancerait, il est refusé.
    act(() => view.store.setState({ jobs: { [SYNTHETIC_TR_JOB]: { ...syntheticJob(SYNTHETIC_TR_JOB, "running"), kind: "transport" } } }));
    await waitFor(() => expect(screen.getByTestId("br-run")).toBeDisabled());
  });

  test("a failed stats read is shown in place with retry", async () => {
    let fail = true;
    renderView(engine(() => (fail ? { type: "io", kind: "other" } : syntheticStats())));
    const retry = await screen.findByRole("button", { name: "Réessayer" });
    expect(screen.queryByTestId("br-table")).toBeNull();
    fail = false;
    fireEvent.click(retry);
    await waitFor(() => expect(screen.getAllByTestId("br-row")).toHaveLength(5));
  });

  test("english bitrate view uses english number formats", async () => {
    renderView(engine(() => syntheticStats()), "en");
    await waitFor(() => expect(screen.getAllByTestId("br-row")).toHaveLength(5));
    expect(plain(within(row(0x0100)).getByTestId("br-share").textContent)).toBe("67.9 %");
    expect(within(row(0x1fff)).getByTestId("br-type")).toHaveTextContent("Stuffing (null packets)");
  });
});
