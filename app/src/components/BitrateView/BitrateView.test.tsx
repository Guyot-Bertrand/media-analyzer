import type { ApiError, BitrateSeries, BitrateSeriesRequest, BitrateStats, JobInfo, StartAnalysisRequest } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type uPlot from "uplot";
import { afterEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { FakeTransport } from "../../test/fakeTransport";
import { EngineClient } from "../../api/client";
import {
  SYNTHETIC_THEME_COLORS,
  syntheticNoStats,
  syntheticSeries,
  syntheticStats,
} from "../../test/fixtures/syntheticBitrate";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_TR_JOB, syntheticTrJob } from "../../test/fixtures/syntheticTransport";
import { renderWithApp } from "../../test/render";
import { BitrateChart } from "./BitrateChart";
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
    redraws = 0;
    redraw(): void {
      this.redraws++;
    }
    /** Zone tracée (px du canevas) et contexte enregistreur du repère. */
    bbox = { left: 50, top: 10, width: 1000, height: 300 };
    ctx = (() => {
      const calls: string[] = [];
      const rec = (name: string) => (...a: unknown[]) => void calls.push(`${name}(${a.join(",")})`);
      return { calls, strokeStyle: "", lineWidth: 0, save: rec("save"), restore: rec("restore"), beginPath: rec("beginPath"), moveTo: rec("moveTo"), lineTo: rec("lineTo"), stroke: rec("stroke") };
    })() as unknown as CanvasRenderingContext2D & { calls: string[]; strokeStyle: string };
    /** Dessin : crochets `draw` de la vue. */
    draw(): void {
      this.ctx.calls.length = 0;
      for (const h of this.opts.hooks?.draw ?? []) h?.(this as unknown as uPlot);
    }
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
  vi.restoreAllMocks();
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
    .on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 40, items: [syntheticFrameItem(r.pres_idx)] },
    }))
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [SYNTHETIC_TR_JOB] } }))
    .on("cancel_job", () => null);
}

function renderView(transport: FakeTransport, locale: RenderLocale = "fr", jobs = {}, presIdx = 3) {
  return renderWithApp(<BitrateView root={syntheticStructure().root} />, {
    transport,
    locale,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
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

  test("current_frame_marker_at_arrival_time", async () => {
    covers("TS.BR.02");
    const accent = SYNTHETIC_THEME_COLORS[0]["--series-1"];
    document.documentElement.style.setProperty("--accent", accent);
    // Image 22 : paquet 2203, dans le point de la tranche 22 (paquet 2200), arrivée 2,2 s.
    renderView(engine(() => syntheticStats()), "fr", {}, 22);
    await waitFor(() => expect(screen.getByTestId("br-chart")).toHaveAttribute("data-marker", "2.2"));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    const p = live();
    p.draw();
    // Une ligne verticale (x = 220 px) sur toute la hauteur tracée, de la couleur `--accent`.
    const at = (name: string): number[] => {
      const c = p.ctx.calls.find((x) => x.startsWith(`${name}(`));
      return (c ?? "").slice(name.length + 1, -1).split(",").map(Number);
    };
    expect(at("moveTo")[0]).toBeCloseTo(220, 6);
    expect(at("moveTo")[1]).toBe(10);
    expect(at("lineTo")[0]).toBeCloseTo(220, 6);
    expect(at("lineTo")[1]).toBe(310);
    expect(p.ctx.calls).toContain("stroke()");
    expect(p.ctx.strokeStyle).toBe(accent);
    // Plugin de dessin : aucune série de plus (x, cinq PID, total).
    expect(p.opts.series).toHaveLength(7);
    document.documentElement.style.removeProperty("--accent");
  });

  test("marker_hidden_when_frame_outside_range", async () => {
    covers("TS.BR.02");
    // Analyse en cours : la série s'arrête au paquet 2900 ; image 39 (paquet 3903) au-delà.
    renderView(engine(() => syntheticStats("running"), () => syntheticSeries(10, 1, "running")), "fr", {}, 39);
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    await waitFor(() => expect(live().opts.hooks?.draw).toBeDefined());
    expect(screen.getByTestId("br-chart")).not.toHaveAttribute("data-marker");
    const p = live();
    p.draw();
    expect(p.ctx.calls).not.toContain("stroke()");
  });

  test("marker_clamped_to_left_edge_before_first_point", async () => {
    covers("TS.BR.02");
    // Image 3 : paquet 303, avant le premier point (paquet 2000, 2,0 s) : bord gauche.
    // Tâche 17c : le repère (`data-marker`) est posé au rendu, le graphe créé plus tard (module
    // `uplot` chargé à part, puis effet) ; le test lisait le graphe avant sa création (« aucun
    // graphe », 8 fois sur 15 ici). Machine chargée simulée : l'horloge du planificateur de React
    // avance de 50 ms à chaque lecture, il rend donc la main entre le rendu et les effets. Le
    // graphe est attendu (`data-ready`) avant d'être lu. Espion retiré après le test.
    let clock = 0;
    vi.spyOn(performance, "now").mockImplementation(() => (clock += 50));
    renderView(engine(() => syntheticStats()));
    await waitFor(() => expect(screen.getByTestId("br-chart")).toHaveAttribute("data-marker", "2"));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    const p = live();
    p.draw();
    expect(p.ctx.calls).toContain("stroke()");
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
    // Entrée sans point actif : rien.
    fireEvent.keyDown(chart, { key: "Enter" });
    expect(view.store.getState().current?.presIdx).toBe(3);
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
    // Annonce aux lecteurs d'écran : le point choisi au clavier ; l'étiquette visible n'annonce rien.
    expect(readout).not.toHaveAttribute("aria-live");
    const announce = screen.getByTestId("br-announce");
    expect(announce).toHaveAttribute("role", "status");
    expect(announce.textContent).toBe(readout.textContent);
    fireEvent.keyDown(chart, { key: "Enter" });
    expect(view.store.getState().current?.presIdx).toBe(5);
    // Dernier point : image 45 ramenée aux 40 images publiées.
    fireEvent.keyDown(chart, { key: "End" });
    fireEvent.keyDown(chart, { key: "Enter" });
    expect(view.store.getState().current?.presIdx).toBe(39);
    // Survol à la souris : même point actif, rien d'annoncé.
    act(() => live().hover(3));
    expect(chart).toHaveAttribute("data-active", "3");
    expect(plain(screen.getByTestId("br-readout").textContent)).toContain("image 15");
    expect(screen.getByTestId("br-announce")).toHaveTextContent("");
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

  test("a point waiting for its frame says so, then the series is read again as the index advances", async () => {
    let pending = true;
    const series = (): BitrateSeries => {
      const s = syntheticSeries(10);
      const last = s.points[9];
      if (pending && last !== undefined) s.points[9] = { ...last, frame: null, frame_pending: true };
      return s;
    };
    const view = renderView(engine(() => syntheticStats(), series));
    act(() => view.store.setState({ index: { bytes_done: 1000, bytes_total: 1_880_000, complete: false, cancelled: false } }));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
    // 2,9 s : point 9, image pas encore connue ; jamais une autre image à sa place.
    act(() => live().click(290));
    expect(plain(screen.getByTestId("br-note").textContent)).toContain("Position pas encore indexée");
    expect(view.store.getState().current?.presIdx).toBe(3);
    // L'index avance : la série est relue, le point a son image.
    const before = seriesCalls(view.transport).length;
    pending = false;
    act(() => view.store.setState({ index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false } }));
    await waitFor(() => expect(seriesCalls(view.transport).length).toBeGreaterThan(before));
    await waitFor(() => {
      act(() => live().click(290));
      expect(view.store.getState().current?.presIdx).toBe(39);
    });
  });

  test("cancelled and failed analyses are shown with their partial results", async () => {
    let state: "cancelled" | "failed" = "cancelled";
    const view = renderView(engine(() => syntheticStats(state), () => syntheticSeries(10, 1, state)));
    await waitFor(() => expect(screen.getByTestId("br-state")).toHaveAttribute("data-run", "cancelled"));
    expect(plain(screen.getByTestId("br-state").textContent)).toContain("Analyse interrompue · 100 % · résultats partiels");
    expect(within(screen.getByTestId("br-state")).getByRole("img")).toHaveAccessibleName("Avertissement");
    expect(screen.getAllByTestId("br-row")).toHaveLength(5);
    expect(screen.getByTestId("br-rerun")).toBeEnabled();
    state = "failed";
    act(() => view.transport.emit({ type: "job", job: syntheticTrJob("failed", 0.5) }));
    await waitFor(() => expect(screen.getByTestId("br-state")).toHaveAttribute("data-run", "failed"));
    expect(plain(screen.getByTestId("br-state").textContent)).toContain("Analyse en échec · 100 % · résultats partiels");
    expect(screen.getAllByTestId("br-row")).toHaveLength(5);
  });

  test("a bitrate reply that arrives after a session change is ignored", async () => {
    let release: (() => void) | null = null;
    // Lectures de la session 1 telles que la vue les reçoit (promesses du client) : attendues après
    // la réponse, leur suite dans la vue (abonnée avant) est passée — attente sans minuterie.
    const asked: Promise<unknown>[] = [];
    const spy = vi.spyOn(EngineClient.prototype, "query");
    const answers = (): void => {
      spy.mock.calls.forEach(([method, req], i) => {
        const p = spy.mock.results[i]?.value as Promise<unknown> | undefined;
        if (method === "bitrate_stats" && req.session === 1 && p !== undefined && !asked.includes(p)) asked.push(p);
      });
    };
    const transport = new FakeTransport()
      .on("bitrate_stats", (r) =>
        r.session === 1
          ? new Promise((resolve) => {
              release = () => resolve({ type: "ready", session: 1, value: syntheticStats() } as const);
            })
          : { type: "ready", session: r.session, value: syntheticNoStats() },
      )
      .on("bitrate_series", (r) => ({ type: "ready", session: r.session, value: { analysis: null, points: [] } }));
    const view = renderView(transport);
    await waitFor(() => expect(release).not.toBeNull());
    act(() => view.store.setState({ sessionId: 2, session: syntheticReadySession(2) }));
    await waitFor(() =>
      expect(transport.calls.some((c) => c.method === "bitrate_stats" && (c.request as { session: number }).session === 2)).toBe(true),
    );
    await screen.findByTestId("br-run");
    // La réponse de la session 1 arrive et est traitée (React compris) avant les vérifications.
    await act(async () => {
      release?.();
      answers();
      expect(asked.length).toBeGreaterThan(0);
      await Promise.allSettled(asked);
    });
    // Elle n'est jamais montrée pour la session 2.
    expect(screen.getByTestId("br-run")).toBeInTheDocument();
    expect(screen.queryByTestId("br-row")).toBeNull();
    expect(screen.queryByTestId("br-table")).toBeNull();
  });

  test("stop says it stops the whole transport pass", async () => {
    const view = renderView(engine(() => syntheticStats("running")));
    const stop = await screen.findByTestId("br-stop");
    const job = (runs: JobInfo["runs"]): JobInfo => ({ ...syntheticTrJob("running", 0.5), runs });
    act(() => view.store.setState({ jobs: { [SYNTHETIC_TR_JOB]: job([]) } }));
    expect(plain(stop.dataset["tip"])).toContain("TR 101 290 si elle est lancée avec eux");
    act(() =>
      view.store.setState({
        jobs: { [SYNTHETIC_TR_JOB]: job([{ kind: "tr101290", run: 2 }, { kind: "bitrate", run: 3 }]) },
      }),
    );
    expect(plain(stop.dataset["tip"])).toContain("l’analyse TR 101 290 qu’elle fait aussi s’arrêtent");
    act(() => view.store.setState({ jobs: { [SYNTHETIC_TR_JOB]: job([{ kind: "bitrate", run: 3 }]) } }));
    expect(plain(stop.dataset["tip"])).toContain("qui ne fait que les débits");
  });

  test("a failed chart module load is shown in place and retried", async () => {
    let fail = true;
    const load = (): Promise<typeof uPlot> =>
      fail ? Promise.reject(new Error("chunk")) : Promise.resolve(plots as unknown as typeof uPlot);
    renderWithApp(
      <BitrateChart
        xs={[0, 0.1]}
        xRange={[0, 0.2]}
        series={[{ label: "0x0100", slot: 1, values: [1, 2] }]}
        total={[1, 2]}
        marker={null}
        stacked
        active={null}
        formatTime={String}
        formatMbps={String}
        onHover={() => undefined}
        onPick={() => undefined}
        load={load}
      />,
    );
    const failed = await screen.findByTestId("br-plot-failed");
    fail = false;
    fireEvent.click(within(failed).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(screen.getByTestId("br-plot")).toHaveAttribute("data-ready", "true"));
  });
});
