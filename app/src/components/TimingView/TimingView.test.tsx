import type { JSX } from "react";
import type { ApiError, CurveInfo, EpisodeView, NoSlope, TimingReason, TimingSeriesRequest, TimingView as View } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { type AppState, timingOf } from "../../store/app";
import type { UiPrefs } from "../../store/prefs";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { FakePlot } from "../../test/fixtures/fakePlot";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { TIMING_AFTER, TIMING_BREAK, TIMING_DURATION, TIMING_EPISODES, TIMING_ESTIMATED, TIMING_S, TIMING_TSTD, syntheticCurve, syntheticEpisode, syntheticTimingPicture, syntheticTimingSeries, syntheticTimingView, timingEngine, timingInstant } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { ThumbnailBar } from "../ThumbnailBar/ThumbnailBar";
import { TimingView } from "./TimingView";

vi.mock("uplot", async () => ({ default: (await import("../../test/fixtures/fakePlot")).FakePlot }));

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
const OTHER = 0x0200;

function size(width: number, height: number): void {
  act(() => {
    Object.assign(window, { innerWidth: width, innerHeight: height });
    window.dispatchEvent(new Event("resize"));
  });
}

beforeEach(() => size(1920, 1080));
afterEach(() => {
  vi.restoreAllMocks();
  FakePlot.made = [];
  size(1024, 768);
});

function engine(view?: Partial<View> | ((video: number) => View)): FakeTransport {
  const t = timingEngine(new FakeTransport(), typeof view === "function" ? view : (video) => syntheticTimingView({ video, ...view }));
  return t.on("frame_data", (r) => ({ type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, r.video) }));
}

function show(transport: FakeTransport, o: { state?: Partial<AppState>; locale?: RenderLocale; prefs?: Partial<UiPrefs>; ui?: JSX.Element } = {}) {
  return renderWithApp(
    <OpenFlowProvider>
      {o.ui ?? <TimingView root={syntheticStructure().root} />}
    </OpenFlowProvider>,
    {
      transport,
      locale: o.locale ?? "fr",
      ...(o.prefs === undefined ? {} : { prefs: o.prefs }),
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 1000 },
        published: [{ video: SYNTHETIC_VIDEO, published: 2500 }],
        index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false },
        ...o.state,
      },
    },
  );
}

/** Tâche de timing de chaque vidéo, comme `analyses` les rend. */
const withJobs = (t: FakeTransport, jobs: Record<number, number>): FakeTransport =>
  t.on("analyses", (r) => ({ session: r.session, value: { analyses: [], videos: [], timings: Object.entries(jobs).map(([video, job]) => ({ video: Number(video), job })) } }));

const plots = (): FakePlot[] => FakePlot.live();
const drift = async (): Promise<FakePlot> => {
  await waitFor(() => expect(plots()[0]?.data[0].length ?? 0).toBeGreaterThan(0));
  return plots()[0] as FakePlot;
};
const panel = (id: string): HTMLElement => screen.getByTestId(`timing-panel-${id}`);
const isOpen = (id: string): boolean => panel(id).dataset["open"] === "true";
const fold = (id: string): HTMLElement => screen.getByTestId(`timing-fold-${id}`);
const rows = (): HTMLElement[] => screen.queryAllByTestId("timing-defect");
const status = (): string => plain(screen.getByTestId("timing-status").textContent);
/** Instant du curseur : dernier trait vertical dessiné. */
const cursorTime = (p: FakePlot): number => {
  const last = p.draw().filter((c) => c.startsWith("moveTo")).at(-1) ?? "";
  return p.posToVal(Number(/\((-?[\d.]+),/.exec(last)?.[1]) - p.bbox.left);
};
const lastWindow = (t: FakeTransport): [number, number] => {
  const q = (t.calls.filter((c) => c.method === "timing_series").at(-1)?.request as TimingSeriesRequest).query;
  return [q.from, q.to];
};

describe("axis", () => {
  test("zoom_is_shared", async () => {
    covers("UI.TIMING.01");
    const t = engine();
    const { store } = show(t);
    const p = await drift();
    expect(p.range("x")).toEqual([0, TIMING_DURATION]);
    // Molette : autour du pointeur ; la fenêtre est celle du magasin. Un seul graphe existe pour l'instant : que les
    // autres la suivent se prouve quand le panneau Buffer a les siens.
    act(() => void p.wheel(500, -100));
    const [from, to] = p.range("x");
    expect(to - from).toBeLessThan(TIMING_DURATION);
    expect((from + to) / 2).toBeCloseTo(TIMING_DURATION / 2, -6);
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).toEqual([from, to]);
    await waitFor(() => expect(lastWindow(t)).toEqual([Math.floor(from), Math.ceil(to)]));
    // Glisser : même zoom, autre endroit.
    act(() => p.drag(500, 600));
    const moved = p.range("x");
    expect(moved[1] - moved[0]).toBeCloseTo(to - from, -3);
    expect(moved[0]).toBeLessThan(from);
    fireEvent.click(screen.getByTestId("timing-zoom-all"));
    expect(p.range("x")).toEqual([0, TIMING_DURATION]);
  });

  test("the zoom buttons and keys keep the cursor in view", async () => {
    show(engine());
    const p = await drift();
    await waitFor(() => expect(status()).toContain("image 1 000"));
    for (let i = 0; i < 4; i++) fireEvent.click(screen.getByTestId("timing-zoom-in"));
    const [from, to] = p.range("x");
    expect(from).toBeLessThanOrEqual(40 * TIMING_S);
    expect(to).toBeGreaterThanOrEqual(40 * TIMING_S);
    fireEvent.keyDown(window, { key: "-", ctrlKey: true });
    expect(p.range("x")[1] - p.range("x")[0]).toBeGreaterThan(to - from);
  });

  test("break_has_no_joining_line", async () => {
    covers("UI.TIMING.01");
    show(engine());
    const p = await drift();
    const xs = p.data[0];
    const cut = (p.data[1] as (number | null | undefined)[]).indexOf(null);
    expect(cut).toBeGreaterThan(0);
    expect(xs[cut]).toBeLessThanOrEqual(TIMING_BREAK);
    // Aucune série ne passe par-dessus un trou.
    for (const s of p.opts.series.slice(1)) expect(s.spanGaps ?? false).toBe(false);
    const mark = screen.getByTestId("timing-break");
    expect(plain(mark.dataset["tip"])).toContain("Le PID qui porte l'horloge (PCR) a changé");
    expect(p.draw().some((c) => c.startsWith("moveTo(664"))).toBe(true);
  });

  test("a break in every point says why the graph is empty and offers to zoom", async () => {
    const t = engine();
    t.on("timing_series", (r) => {
      const s = syntheticTimingSeries(r.query);
      const all = r.query.to - r.query.from > 50 * TIMING_S;
      return { type: "ready", session: r.session, value: { ...s, series: s.series.map((x) => ({ ...x, points: x.points.map((p) => (all && p.min !== null ? { ...p, broken: true } : p)) })) } };
    });
    const { store } = show(t);
    expect(plain((await screen.findByTestId("timing-cut")).textContent)).toContain("chaque point contient une rupture");
    fireEvent.click(screen.getByTestId("timing-cut-zoom"));
    await waitFor(() => expect(screen.queryByTestId("timing-cut")).toBeNull());
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).not.toBeNull();
  });

  test("breaks beyond the marks are counted", async () => {
    const breaks = Array.from({ length: 73 }, (_, i) => ({ at: (i + 1) * TIMING_S, cause: "loss" as const, first_idx: (i + 1) * 25 }));
    const { store } = show(engine({ breaks }));
    await drift();
    expect(screen.getAllByTestId("timing-break")).toHaveLength(50);
    expect(plain(screen.getByTestId("timing-breaks-more").textContent)).toContain("23 autres");
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [60 * TIMING_S, 80 * TIMING_S] }));
    expect(screen.queryByTestId("timing-breaks-more")).toBeNull();
  });

  test("never_curves_of_another_video", async () => {
    let release = (): void => undefined;
    const t = engine((video) => syntheticTimingView({ video, duration: video === OTHER ? 10 * TIMING_S : TIMING_DURATION }));
    t.on("timing_series", async (r) => {
      if (r.query.video === OTHER) await new Promise<void>((ok) => (release = ok));
      return { type: "ready", session: r.session, value: syntheticTimingSeries(r.query) };
    });
    t.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = show(t);
    const p = await drift();
    act(() => store.getState().selectStream(OTHER, OTHER));
    await waitFor(() => expect(screen.getByTestId("timing-view")).toHaveAttribute("data-video", String(OTHER)));
    await waitFor(() => expect(t.calls.some((c) => c.method === "timing_series" && (c.request as TimingSeriesRequest).query.video === OTHER)).toBe(true));
    expect(p.destroyed ? 0 : p.data[0].length).toBe(0);
    act(() => release());
    await waitFor(() => expect(plots()[0]?.data[0].length ?? 0).toBeGreaterThan(0));
  });

  test("a refresh during the analysis never loses its end", async () => {
    let view = syntheticTimingView({ timing: { type: "running", percent: 40 }, duration: 40 * TIMING_S, episodes: [], episodes_total: 0, breaks: [], verdict: "pending" });
    const t = engine(() => view);
    show(t);
    await drift();
    expect(screen.getByTestId("timing-banner")).toHaveTextContent("40");
    view = syntheticTimingView();
    act(() => t.emit({ type: "job", job: { ...syntheticJob(9, "done", 1), kind: "timing" } }));
    await waitFor(() => expect(plots()[0]?.range("x")).toEqual([0, TIMING_DURATION]));
    await waitFor(() => expect(lastWindow(t)).toEqual([0, TIMING_DURATION]));
    expect(screen.queryByTestId("timing-banner")).toBeNull();
  });
});

describe("cursor", () => {
  test("cursor_follows_current_picture", async () => {
    covers("UI.TIMING.02");
    const { store } = show(engine());
    const p = await drift();
    await waitFor(() => expect(cursorTime(p)).toBeCloseTo(40 * TIMING_S, -7));
    act(() => store.getState().setCurrent(2000));
    await waitFor(() => expect(cursorTime(p)).toBeCloseTo(80 * TIMING_S, -7));
    // Zoomée ailleurs, la fenêtre suit l'image.
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [0, 10 * TIMING_S] }));
    act(() => store.getState().setCurrent(1250));
    await waitFor(() => {
      const [from, to] = p.range("x");
      expect(from).toBeLessThanOrEqual(50 * TIMING_S);
      expect(to).toBeGreaterThanOrEqual(50 * TIMING_S);
      expect(to - from).toBeCloseTo(10 * TIMING_S, -3);
    });
  });

  test("click_goes_to_picture", async () => {
    covers("UI.TIMING.02");
    const t = engine();
    const { store } = show(t);
    const p = await drift();
    act(() => p.click(500));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(1250));
    expect(t.calls.filter((c) => c.method === "frame_data").at(-1)?.request).toMatchObject({ decode_idx: 1250, video: SYNTHETIC_VIDEO });
  });

  test("the time of a picture is its own, not the start of its slice", async () => {
    covers("UI.TIMING.02");
    const { store } = show(engine());
    await drift();
    for (const [n, text] of [
      [1, "00:00:00.040"],
      [2, "00:00:00.080"],
      [3, "00:00:00.120"],
      [1503, "00:01:00.110"],
    ] as const) {
      act(() => store.getState().setCurrent(n));
      await waitFor(() => expect(status()).toContain(text));
      expect(status()).not.toContain("≈");
    }
  });

  test("a time that is not known exactly is written without milliseconds, and says why", async () => {
    const t = engine();
    t.on("timing_picture", (r) => {
      const value = syntheticTimingPicture(r.video, r.decode_idx);
      delete value.at;
      return { type: "ready", session: r.session, value };
    });
    show(t);
    await waitFor(() => expect(status()).toContain("marge"));
    await waitFor(() => expect(status()).toMatch(/≈ 00:00:(39|40)\.\d ·/));
    expect(plain(screen.getByTestId("timing-status").dataset["tip"])).toContain("Instant approché");
  });

  test("a click goes to the nearest picture, wherever it falls in its slice", async () => {
    covers("UI.TIMING.02");
    const { store } = show(engine());
    const p = await drift();
    for (const n of [3, 1333, 1501, 1502, 1777]) {
      act(() => p.click((timingInstant(n) / TIMING_DURATION) * 1000));
      await waitFor(() => expect(store.getState().current?.presIdx).toBe(n));
    }
  });

  test("a click corrects its first guess by the exact time of the picture", async () => {
    covers("UI.TIMING.02");
    const t = engine();
    // Les tranches situent mal les images : celle d'un instant est trois rangs plus tôt.
    t.on("timing_picture", (r) => ({ type: "ready", session: r.session, value: syntheticTimingPicture(r.video, r.decode_idx, { at: timingInstant(r.decode_idx + 3) }) }));
    const { store } = show(t);
    const p = await drift();
    act(() => p.click((timingInstant(503) / TIMING_DURATION) * 1000));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(500));
  });

  test("a click on a lost picture goes to one whose time is read", async () => {
    covers("UI.TIMING.02");
    const t = engine();
    // Une image perdue ouvre le tronçon d'après la rupture : aucun horodatage, donc aucun instant.
    t.on("timing_picture", (r) => {
      const value = syntheticTimingPicture(r.video, r.decode_idx);
      if (r.decode_idx === TIMING_AFTER) {
        Object.assign(value, { dts: null, pts: null, margin: null, margin_reason: "start_lost" });
        delete value.at;
      }
      return { type: "ready", session: r.session, value };
    });
    const { store } = show(t);
    const p = await drift();
    act(() => p.click((timingInstant(TIMING_AFTER) / TIMING_DURATION) * 1000));
    await waitFor(() => expect([TIMING_AFTER - 1, TIMING_AFTER + 1]).toContain(store.getState().current?.presIdx));
    await waitFor(() => expect(status()).toMatch(/^00:.*marge/));
  });

  /** `n` images perdues à partir de `first`, sans horodatage ; les autres ont l'instant de l'image `idx + late`. */
  const burst = (first: number, n: number, late = 0, why: TimingReason = "start_lost"): FakeTransport =>
    engine().on("timing_picture", (r) => {
      const idx = r.decode_idx;
      if (idx >= 2500) return { type: "not_decodable", reason: "out_of_range" };
      const value = syntheticTimingPicture(r.video, idx, { at: timingInstant(idx + late) });
      if (idx >= first && idx < first + n) {
        Object.assign(value, { dts: null, pts: null, margin: null, margin_reason: why });
        delete value.at;
      }
      return { type: "ready", session: r.session, value };
    });

  test("a click in a long burst of lost pictures goes to the nearest one whose time is read", async () => {
    covers("UI.TIMING.02");
    for (const [first, n, click, to] of [
      [1000, 20, 1014, 1020],
      [1000, 20, 1004, 999],
      // Perte jusqu'à la fin : rien après.
      [2480, 20, 2495, 2479],
    ] as const) {
      const { store, unmount } = show(burst(first, n));
      const p = await drift();
      act(() => p.click((timingInstant(click) / TIMING_DURATION) * 1000));
      await waitFor(() => expect(store.getState().current?.presIdx).toBe(to));
      unmount();
      FakePlot.made = [];
    }
  });

  test("a corrected guess that falls in a burst of lost pictures is not given up for the first one", async () => {
    covers("UI.TIMING.02");
    // Première estimation : 503, dont l'instant dit 20 images trop loin ; 483 est au milieu des images perdues.
    const { store } = show(burst(475, 14, 20));
    const p = await drift();
    act(() => p.click((timingInstant(503) / TIMING_DURATION) * 1000));
    await waitFor(() => expect(store.getState().current?.presIdx).not.toBe(1000));
    expect(store.getState().current?.presIdx).toBe(489);
  });

  test("a click on a received picture without a time stays on it", async () => {
    covers("UI.TIMING.02");
    // PTS sur les images I seulement, ou plusieurs images par PES : reçues, sans horodatage.
    for (const why of ["no_stamp", "no_timestamps"] as const) {
      for (const [first, n, late, click, to] of [
        [1000, 20, 0, 1014, 1014],
        // L'estimation corrigée, pas la première.
        [475, 14, 20, 503, 483],
      ] as const) {
        const { store, unmount } = show(burst(first, n, late, why));
        const p = await drift();
        act(() => p.click((timingInstant(click) / TIMING_DURATION) * 1000));
        await waitFor(() => expect(store.getState().current?.presIdx).not.toBe(1000));
        expect(store.getState().current?.presIdx, why).toBe(to);
        unmount();
        FakePlot.made = [];
      }
    }
    // Toute image perdue est passée, quelle qu'en soit la raison.
    for (const why of ["start_lost", "capture_start", "before_pmt", "near_pmt"] as const) {
      const { store, unmount } = show(burst(1000, 20, 0, why));
      const p = await drift();
      act(() => p.click((timingInstant(1014) / TIMING_DURATION) * 1000));
      await waitFor(() => expect(store.getState().current?.presIdx, why).toBe(1020));
      unmount();
      FakePlot.made = [];
    }
  });

  test("a picture next to a break has no cadence nor audio offset, and says why", async () => {
    covers("UI.TIMING.02");
    const { store } = show(engine());
    await drift();
    for (const n of [TIMING_AFTER - 1, TIMING_AFTER]) {
      act(() => store.getState().setCurrent(n));
      await waitFor(() => expect(status()).toContain(timingInstant(n) < TIMING_BREAK ? "00:01:00.040" : "00:01:00.070"));
      await waitFor(() => expect(status()).toContain("marge"));
      expect(status()).not.toContain("cadence");
      expect(status()).not.toContain("A/V");
      expect(plain(screen.getByTestId("timing-status").dataset["tip"])).toContain("Une rupture tombe dans la tranche");
    }
    act(() => store.getState().setCurrent(TIMING_AFTER + 100));
    await waitFor(() => expect(status()).toContain("A/V +3,0 ms"));
  });

  test("a click where the curves are not read yet goes nowhere, never to a wrong picture", async () => {
    const t = engine();
    // Courbes lues quand l'analyse n'en était qu'à 10 s.
    t.on("timing_series", (r) => ({ type: "ready", session: r.session, value: syntheticTimingSeries({ ...r.query, to: 10 * TIMING_S }) }));
    const { store } = show(t);
    const p = await drift();
    await waitFor(() => expect(p.data[0].length).toBeGreaterThan(1));
    act(() => p.click(500));
    await act(() => new Promise((done) => setTimeout(done, 50)));
    expect(store.getState().current?.presIdx).toBe(1000);
    act(() => p.click(50));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(125));
  });

  test("arrows_step_one_picture", async () => {
    covers("UI.TIMING.02");
    const nav = syntheticNavEngine();
    timingEngine(nav.transport);
    const { store } = show(nav.transport, {
      state: { current: { video: SYNTHETIC_VIDEO, presIdx: 12 }, published: [{ video: SYNTHETIC_VIDEO, published: 25 }] },
      ui: (
        <>
          <TimingView root={syntheticStructure().root} />
          <ThumbnailBar />
        </>
      ),
    });
    await drift();
    await waitFor(() => expect(nav.transport.calls.some((c) => c.method === "nav_targets")).toBe(true));
    screen.getByTestId("timing-zoom-in").focus();
    fireEvent.keyDown(screen.getByTestId("timing-zoom-in"), { key: "ArrowRight" });
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(13));
    await waitFor(() => expect(status()).toContain("image 13"));
  });

  test("cursor_values_in_status_role", async () => {
    covers("UI.TIMING.02");
    show(engine());
    const s = screen.getByRole("status", { name: "Valeurs à l'image courante" });
    // Marge de l'image elle-même, comme le panneau Données ; les rangs disent leur ordre.
    await waitFor(() => expect(plain(s.textContent)).toContain("marge 300,0 ms"));
    await waitFor(() => expect(plain(s.textContent)).toContain("écart de cadence 0,0 ms"));
    const text = plain(s.textContent);
    expect(text).toContain("00:00:40.000");
    expect(text).toContain("image 1 000 (affichage)");
    expect(text).toContain("1 000 (décodage)");
    expect(text).toContain("A/V +1,0 ms");
  });

  test("the values of a picture not ready yet are asked again", async () => {
    const t = engine();
    let ready = false;
    t.on("timing_picture", (r) =>
      ready
        ? {
            type: "ready",
            session: r.session,
            value: syntheticTimingPicture(r.video, r.decode_idx, { margin: 27_000 * 77 }),
          }
        : { type: "not_ready", reason: "opening" },
    );
    show(t);
    await waitFor(() => expect(t.calls.some((c) => c.method === "timing_picture")).toBe(true));
    ready = true;
    await waitFor(() => expect(status()).toContain("marge 77,0 ms"), { timeout: 2000 });
  });

  test("a picture without margin says why", async () => {
    const t = engine();
    t.on("timing_picture", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticTimingPicture(r.video, r.decode_idx, { arrival_first: null, arrival_last: null, margin: null, margin_reason: "before_pcr" }),
    }));
    show(t);
    await waitFor(() => expect(status()).toContain("marge inconnue"));
    expect(plain(screen.getByTestId("timing-status").dataset["tip"])).toContain("avant la première horloge (PCR)");
  });
});

describe("panels", () => {
  test("defects_collapsed_at_1366x768_with_count", async () => {
    covers("UI.TIMING.01");
    size(1366, 768);
    show(engine());
    await drift();
    expect([isOpen("drift"), isOpen("buffer"), isOpen("defects")]).toEqual([true, true, false]);
    expect(plain(fold("defects").textContent)).toContain("Défauts (3)");
    expect(fold("defects")).toHaveAttribute("aria-expanded", "false");
    size(1920, 1080);
    expect(isOpen("defects")).toBe(true);
  });

  test("default_never_saved_as_choice", async () => {
    covers("UI.TIMING.01");
    size(1366, 768);
    const { store } = show(engine());
    await drift();
    const none = { drift: null, buffer: null, defects: null };
    expect(store.getState().timing.open).toEqual(none);
    size(1920, 1080);
    size(1366, 768);
    fireEvent.click(screen.getByTestId("timing-next"));
    expect(store.getState().timing.open).toEqual(none);
    // Un choix ne porte que sur son panneau, et vaut à toute taille.
    fireEvent.click(fold("defects"));
    expect(store.getState().timing.open).toEqual({ ...none, defects: true });
    fireEvent.click(fold("buffer"));
    expect(store.getState().timing.open).toEqual({ ...none, defects: true, buffer: false });
    size(1920, 1080);
    expect([isOpen("drift"), isOpen("buffer"), isOpen("defects")]).toEqual([true, false, true]);
  });

  test("only one panel is maximized and the others keep their header", async () => {
    covers("UI.TIMING.01");
    const { store } = show(engine());
    await drift();
    fireEvent.click(screen.getByTestId("timing-max-drift"));
    expect([isOpen("drift"), isOpen("buffer"), isOpen("defects")]).toEqual([true, false, false]);
    fireEvent.click(screen.getByTestId("timing-max-defects"));
    expect([isOpen("drift"), isOpen("buffer"), isOpen("defects")]).toEqual([false, false, true]);
    expect(screen.getByTestId("timing-max-drift")).toHaveAttribute("aria-pressed", "false");
    // Déplier un panneau réduit rend la place partagée, sans en faire un choix de repli des autres.
    fireEvent.click(fold("drift"));
    expect(store.getState().timing.maximized).toBeNull();
    expect([isOpen("drift"), isOpen("buffer"), isOpen("defects")]).toEqual([true, true, true]);
  });

  test("folded_panel_keeps_state_and_focus", async () => {
    covers("UI.TIMING.01");
    const t = engine((video) => syntheticTimingView({ video }));
    t.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = show(t);
    await waitFor(() => expect(rows()).toHaveLength(3));
    const second = within(rows()[1] as HTMLElement).getByTestId("timing-defect-title");
    act(() => second.focus());
    fireEvent.click(second);
    size(1366, 768);
    // Replié d'office : le focus passe à son en-tête, jamais perdu.
    expect(isOpen("defects")).toBe(false);
    expect(fold("defects")).toHaveFocus();
    size(1920, 1080);
    expect(within(rows()[1] as HTMLElement).getByTestId("timing-defect-title")).toHaveAttribute("aria-current", "true");
    size(1366, 768);
    act(() => fold("defects").focus());
    act(() => store.getState().selectStream(OTHER, OTHER));
    await waitFor(() => expect(screen.getByTestId("timing-view")).toHaveAttribute("data-video", String(OTHER)));
    await waitFor(() => expect(plain(fold("defects").textContent)).toContain("(3)"));
    expect(isOpen("defects")).toBe(false);
    expect(fold("defects")).toHaveFocus();
  });
});

describe("defects", () => {
  test("prev_next_work_when_collapsed", async () => {
    covers("UI.TIMING.05");
    size(1366, 768);
    const { store } = show(engine());
    await drift();
    const episode = () => timingOf(store.getState(), 1, SYNTHETIC_VIDEO).episode;
    fireEvent.click(screen.getByTestId("timing-next"));
    expect(episode()).toEqual({ id: "tim-cadence-step", first_idx: 500 });
    expect(plain(screen.getByTestId("timing-position").textContent)).toBe("défaut 1 / 3");
    // Le défaut choisi se lit dans l'en-tête replié.
    expect(panel("defects")).toHaveTextContent("Saut de PTS");
    fireEvent.click(screen.getByTestId("timing-next"));
    fireEvent.click(screen.getByTestId("timing-next"));
    expect(episode()).toEqual({ id: "buf-late", first_idx: 2375 });
    expect(screen.getByTestId("timing-next")).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(screen.getByTestId("timing-prev"));
    expect(episode()).toEqual({ id: "tim-margin-low", first_idx: 2000 });
    expect(isOpen("defects")).toBe(false);
  });

  test("a chosen defect out of the window brings it into view", async () => {
    const { store } = show(engine());
    const p = await drift();
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [0, 10 * TIMING_S] }));
    fireEvent.click(screen.getByTestId("timing-next"));
    const [from, to] = p.range("x");
    expect(from).toBeLessThanOrEqual(20 * TIMING_S);
    expect(to).toBeGreaterThanOrEqual(20 * TIMING_S);
  });

  test("a window chosen before the current picture is located stays where it was put", async () => {
    const t = engine();
    let release = (): void => undefined;
    t.on("timing_picture", async (r) => {
      await new Promise<void>((ok) => (release = ok));
      return { type: "ready", session: r.session, value: syntheticTimingPicture(r.video, r.decode_idx) };
    });
    const { store } = show(t);
    await waitFor(() => expect(rows()).toHaveLength(3));
    await waitFor(() => expect(t.calls.some((c) => c.method === "timing_picture")).toBe(true));
    fireEvent.click(within(rows()[1] as HTMLElement).getByTestId("timing-graph"));
    const chosen = timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window;
    act(() => release());
    await waitFor(() => expect(status()).toContain("marge"));
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).toEqual(chosen);
  });

  test("hint_only_under_selected", async () => {
    covers("UI.TIMING.05");
    show(engine());
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(screen.queryByTestId("timing-hint")).toBeNull();
    fireEvent.click(within(rows()[1] as HTMLElement).getByTestId("timing-defect-title"));
    expect(screen.getAllByTestId("timing-hint")).toHaveLength(1);
    expect(within(rows()[1] as HTMLElement).getByTestId("timing-hint")).toHaveTextContent("Le délai du multiplexeur est peut-être trop court");
  });

  test("a defect gives its start, duration and worst value and leads to the graph, picture and message", async () => {
    covers("UI.TIMING.05");
    const t = engine();
    const { store } = show(t);
    await waitFor(() => expect(rows()).toHaveLength(3));
    const row = rows()[1] as HTMLElement;
    const text = plain(row.textContent);
    expect(text).toContain("00:01:20.000");
    expect(text).toContain("Marge avant décodage sous le seuil de 40 ms");
    expect(text).toContain("10,0 s");
    expect(text).toContain("250 images");
    expect(text).toContain("12,5 ms");
    fireEvent.click(within(row).getByTestId("timing-graph"));
    const w = timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window as [number, number];
    expect(w[0]).toBeLessThan(80 * TIMING_S);
    expect(w[1]).toBeGreaterThan(90 * TIMING_S);
    const picture = within(row).getByTestId("timing-picture");
    expect(plain(picture.dataset["tip"])).toContain("2 200 (ordre de décodage");
    fireEvent.click(picture);
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(2200));
    // En sourdine : aucun message à ouvrir, et la raison.
    const muted = within(rows()[2] as HTMLElement).getByTestId("timing-message");
    expect(muted).toHaveAttribute("aria-disabled", "true");
    expect(plain(muted.dataset["tip"])).toContain("Au-delà du seuil de sourdine : compté, pas listé au rapport");
    // Il compte comme les autres : le panneau qui le montre est en erreur.
    expect(within(fold("drift").closest("section") ?? panel("drift")).getAllByRole("img", { name: "Erreur" }).length).toBeGreaterThan(0);
    expect(within(row).getByTestId("timing-message")).not.toHaveAttribute("aria-disabled");
  });

  test("a long list is shown by pages and the chosen defect opens its page", async () => {
    const many: EpisodeView[] = Array.from({ length: 450 }, (_, i) => syntheticEpisode({ start: i * 1000, end: i * 1000, first_idx: i }));
    const { store } = show(engine({ episodes: many, episodes_total: 5000 }));
    await waitFor(() => expect(rows()).toHaveLength(200));
    expect(plain(fold("defects").textContent)).toContain("Défauts (5 000)");
    expect(plain(screen.getByTestId("timing-pages").textContent)).toContain("450");
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { episode: { id: "tim-margin-low", first_idx: 449 } }));
    await waitFor(() => expect(rows()).toHaveLength(50));
  });

  test("thousands of defects are summed up by rule", async () => {
    const mb: EpisodeView[] = Array.from({ length: 300 }, (_, i) => syntheticEpisode({ id: "buf-mb-overflow", severity: "error", worst: 70_000, start: i * 1000, end: i * 1000, first_idx: i, hint: "buf-mb-overflow-hint" }));
    const groups = [
      { id: "buf-mb-overflow", severity: "error", episodes: 41_000, listed: 300 },
      { id: "tim-margin-low", severity: "warning", episodes: 2, listed: 0 },
    ] as const;
    show(engine({ episodes: mb, episodes_total: 41_002, groups: [...groups] }));
    await waitFor(() => expect(rows()).toHaveLength(200));
    const text = plain(screen.getByTestId("timing-groups").textContent);
    expect(text).toContain("Débordement du buffer de multiplexage (MB) (41 000) · Marge avant décodage sous le seuil de 40 ms (2)");
    expect(plain(rows()[0]?.textContent ?? "")).toContain("70 000 octets");
  });

  test("defects of two CPBs at the same picture are chosen one after the other", async () => {
    const cpb = syntheticEpisode({ id: "buf-cpb-overflow", severity: "error", hint: "buf-cpb-overflow-hint" });
    const { store } = show(engine({ episodes: [cpb, { ...cpb, message: 42 }, syntheticEpisode()], episodes_total: 3 }));
    await waitFor(() => expect(rows()).toHaveLength(3));
    fireEvent.click(within(rows()[1] as HTMLElement).getByTestId("timing-defect-title"));
    expect(rows().map((r) => r.dataset["chosen"])).toEqual(["false", "true", "false"]);
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).episode).toEqual({ id: "buf-cpb-overflow", first_idx: 2000, nth: 1 });
  });

  test("a defect asked by another view is chosen and centred once known", async () => {
    const t = engine();
    const { store } = show(t, { state: { settings: null } });
    act(() => store.getState().openTiming({ video: SYNTHETIC_VIDEO, episode: { id: "tim-margin-low", first_idx: 2000 } }));
    expect(store.getState().viewRequest?.tab).toBe("timing");
    await waitFor(() => expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).not.toBeNull());
    const [from, to] = timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window as [number, number];
    expect(from).toBeLessThan(80 * TIMING_S);
    expect(to).toBeGreaterThan(90 * TIMING_S);
    // Une seule fois : l'utilisateur reste libre de sa fenêtre.
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: null }));
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).toBeNull();
  });
});

describe("states", () => {
  const none: Partial<View> = { episodes: [], episodes_total: 0 };

  test("not_applicable_says_why", async () => {
    covers("UI.TIMING.06");
    const off = (id: "margin" | "cadence" | "av", reason: View["curves"][number]["reason"]) => syntheticCurve(id, { available: false, reason, cadence: null });
    show(engine({ ...none, verdict: "not_applicable", curves: [off("margin", "no_arrival"), off("cadence", "variable_rate"), off("av", "no_audio")] }));
    await waitFor(() => expect(screen.getAllByTestId("timing-na")).toHaveLength(3));
    const text = plain(panel("drift").textContent);
    expect(text).toContain("n'a pas d'heure d'arrivée");
    // La raison couvre aussi une image absente et une gigue forte : jamais « cadence variable » seule.
    expect(text).toContain("cadence variable, image absente plus tôt dans la suite ou forte gigue");
    expect(text).toContain("aucune piste audio");
    for (const id of ["margin", "cadence", "av"]) expect(screen.getByTestId(`timing-curve-${id}`)).toBeDisabled();
  });

  test("nothing green while the buffers are not checked", async () => {
    covers("UI.TIMING.06");
    show(engine({ ...none, verdict: "ok" }));
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("Aucun défaut de timing"));
    expect(plain(panel("defects").textContent)).toContain("Buffers non contrôlés");
    expect(document.querySelector('[data-testid="timing-view"] .led[data-state="ok"]')).toBeNull();
    const buffer = panel("buffer");
    expect(buffer).toHaveTextContent("Buffers non contrôlés");
    expect(buffer).toHaveTextContent("Leur contrôle n'a pas été lancé");
  });

  test("content that cannot be checked says so, without a button that would fail", async () => {
    const t = engine({ ...none, verdict: "ok" });
    t.on("analyses", (r) => ({ session: r.session, value: { analyses: [{ kind: "buffers", available: false, current: null, auto: null }], videos: [] } }));
    show(t);
    await waitFor(() => expect(panel("buffer")).toHaveTextContent("ne permet pas de les contrôler"));
    expect(screen.queryByTestId("timing-launch-buffers")).toBeNull();
  });

  test("the open tab says so to the engine, which then starts the buffer pass", async () => {
    covers("UI.TIMING.06");
    const t = engine(none);
    const { store } = show(t);
    const asked = () => t.calls.filter((c) => c.method === "timing_view");
    await waitFor(() => expect(asked()[0]?.request).toEqual({ session: 1, video: SYNTHETIC_VIDEO, opened: true }));
    // Le moteur ne lance rien avant d'avoir pris cette vidéo.
    const before = asked().length;
    act(() => store.setState((s) => ({ videoTaken: s.videoTaken + 1 })));
    await waitFor(() => expect(asked().length).toBeGreaterThan(before));
  });

  test("a waiting buffer pass says what it waits for, remote media what it costs", async () => {
    covers("UI.TIMING.06");
    const busy = show(engine({ ...none, buffers: { type: "waiting" }, buffers_wait: null, buffers_behind: "syntax_check" }));
    await waitFor(() => expect(plain(panel("buffer").textContent)).toContain("attend la fin d'une autre tâche : Contrôle de syntaxe"));
    expect(screen.queryByTestId("timing-launch-buffers")).toBeNull();
    busy.unmount();
    const index = show(engine({ ...none, buffers: { type: "waiting" }, buffers_wait: null, buffers_behind: "index" }));
    await waitFor(() => expect(panel("buffer")).toHaveTextContent("démarre après l'indexation"));
    index.unmount();
    // Le mode de décodage peut tarder : une demande n'attend pas.
    const mode = show(engine({ ...none, buffers: { type: "waiting" }, buffers_wait: "decode_mode" }));
    await screen.findByTestId("timing-launch-buffers");
    expect(panel("buffer")).toHaveTextContent("attend la première image décodée");
    mode.unmount();
    show(engine({ ...none, buffers_wait: "remote_media" }));
    await screen.findByTestId("timing-launch-buffers");
    expect(panel("buffer")).toHaveTextContent("peut la télécharger");
  });

  test("a failed buffer pass gives its reason, a running one can be stopped", async () => {
    const job = (state: "failed" | "running") => ({ ...syntheticJob(7, state, 1), kind: "buffers" as const });
    const with7 = (t: FakeTransport) =>
      t.on("analyses", (r) => ({ session: r.session, value: { analyses: [{ kind: "buffers", available: true, current: null, auto: true }], videos: [], buffers: [{ video: SYNTHETIC_VIDEO, job: 7 }] } }));
    const failed = show(with7(engine({ ...none, buffers: { type: "failed", percent: 40 } })), { state: { jobs: { 7: { ...job("failed"), error: { type: "io", kind: "truncated" } } } } });
    await waitFor(() => expect(plain(panel("buffer").textContent)).toContain("Contrôle en échec à 40 % : "));
    expect(screen.getByTestId("timing-launch-buffers")).toHaveTextContent("Contrôler à nouveau");
    failed.unmount();
    const t = with7(engine({ ...none, buffers: { type: "running", percent: 4 } }));
    t.on("cancel_job", () => null);
    show(t, { state: { jobs: { 7: job("running") } } });
    fireEvent.click(await screen.findByTestId("timing-stop-buffers"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "cancel_job")?.request).toEqual({ session: 1, job: 7 }));
  });

  test("rules changed since the buffer pass are said, with the way to apply them", async () => {
    show(engine({ ...none, verdict: "not_applicable", buffers: { type: "done" }, buffers_rules: { timing: true, buffer: false } }));
    await screen.findByTestId("timing-launch-buffers");
    expect(plain(panel("defects").textContent)).not.toContain("rien n'a pu être jugé");
    expect(panel("buffer")).toHaveTextContent("Les règles ont changé");
    expect(panel("defects").querySelector('.led[data-state="ok"]')).toBeNull();
  });

  test("buffers left unchecked never read as nothing judged", async () => {
    covers("UI.TIMING.06");
    show(engine({ ...none, verdict: "not_applicable", buffers: { type: "off" } }));
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("Aucun défaut de timing. Buffers non contrôlés."));
    expect(plain(panel("defects").textContent)).not.toContain("rien n'a pu être jugé");
  });

  test("without timing rules, unchecked buffers mean that nothing was judged", async () => {
    covers("UI.TIMING.06");
    show(engine({ ...none, verdict: "not_applicable", rules: { threshold_ms: 40, timing: false, buffer: true }, buffers: { type: "off" } }));
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("rien n'a pu être jugé. Les règles de timing sont coupées"));
    expect(plain(panel("defects").textContent)).not.toContain("Aucun défaut de timing");
  });

  test("changed rules are said of a finished check only", async () => {
    covers("UI.TIMING.06");
    show(engine({ ...none, verdict: "not_applicable", buffers: { type: "cancelled", percent: 40 }, buffers_rules: { timing: true, buffer: false } }));
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("Buffers non contrôlés."));
    expect(plain(panel("defects").textContent)).not.toContain("Les règles ont changé");
  });

  describe("the conclusion names only what was judged", () => {
    const off = (reason: CurveInfo["reason"]): CurveInfo[] => (["margin", "cadence", "av"] as const).map((id) => syntheticCurve(id, { available: false, reason, cadence: null }));
    const done = { ...none, verdict: "ok", buffers: { type: "done" }, buffers_wait: null } satisfies Partial<View>;
    const drift = [syntheticCurve("margin"), syntheticCurve("cadence"), syntheticCurve("av")];
    test.each<[string, Partial<View>, string, string]>([
      [
        "raw stream, check over",
        { ...done, curves: [...off("no_timestamps"), ...TIMING_ESTIMATED] },
        "Aucun défaut de buffer. Timing non mesuré : les images n'ont pas d'horodatage. CPB seulement estimé : il n'est pas jugé.",
        "No buffer defect. Timing not measured: the pictures have no timestamps. CPB only estimated: it is not judged.",
      ],
      [
        "raw stream, before the check",
        { ...none, verdict: "not_applicable", curves: off("no_timestamps") },
        "Timing non mesuré : les images n'ont pas d'horodatage. Buffers non contrôlés.",
        "Timing not measured: the pictures have no timestamps. Buffers not checked.",
      ],
      ["MP4", { ...done, curves: [...drift, ...TIMING_ESTIMATED] }, "Aucun défaut de timing ni de buffer. CPB seulement estimé : il n'est pas jugé.", "No timing or buffer defect. CPB only estimated: it is not judged."],
      [
        "MP4 whose only buffer is estimated",
        { ...done, curves: [...drift, ...TIMING_ESTIMATED.filter((c) => c.id !== "dpb")] },
        "Aucun défaut de timing. CPB seulement estimé : il n'est pas jugé.",
        "No timing defect. CPB only estimated: it is not judged.",
      ],
      ["transport stream", { ...done, curves: [...drift, ...TIMING_TSTD] }, "Aucun défaut de timing ni de buffer.", "No timing or buffer defect."],
    ])("%s", async (_name, view, fr, en) => {
      covers("UI.TIMING.06");
      // Panneau Défauts replié : la conclusion est dans son en-tête.
      Object.assign(window, { innerWidth: 1366, innerHeight: 768 });
      for (const [locale, text] of [
        ["fr", fr],
        ["en", en],
      ] as const) {
        const r = show(engine(view), { locale });
        await waitFor(() => expect(plain(screen.getByTestId("timing-conclusion").textContent)).toBe(text));
        r.unmount();
      }
    });
  });

  test("an unknown number of pictures is never written as zero", async () => {
    covers("UI.TIMING.06");
    const all = { partial: false, edge: false, exempt: false, count: 0 } as const;
    show(engine({ ...none, verdict: "not_applicable", buffers: { type: "done" }, unjudged: [{ ...all, rule: "buf-tb-overflow", why: "encrypted" }, { ...all, rule: "tim-margin-low", why: "before_access", partial: true, edge: true }] }));
    const notes = plain((await screen.findByTestId("timing-notes")).textContent);
    expect(notes).toContain("Des images ne sont pas jugées, sans effet sur le verdict : avant le premier point d'accès");
    expect(plain(panel("defects").textContent)).toContain("1 règle non jugée en entier : le contenu est chiffré");
    expect(plain(panel("defects").textContent)).not.toMatch(/\b0 image/);
  });

  test("buffer curves stay out of the drift panel", async () => {
    const eb = syntheticCurve("eb", { available: false, reason: "no_schedule", cadence: null, unit: "bytes" });
    show(engine({ ...none, buffers: { type: "done" }, curves: [syntheticCurve("margin"), syntheticCurve("cadence"), syntheticCurve("av"), eb] }));
    await screen.findByTestId("timing-curve-margin");
    expect(screen.queryByTestId("timing-na")).toBeNull();
    expect(screen.queryByTestId("timing-curve-eb")).toBeNull();
  });

  test("the buffer pass can be launched where the engine offers it", async () => {
    const t = engine({ ...none, verdict: "ok", buffers_wait: "on_demand" });
    t.on("analyses", (r) => ({ session: r.session, value: { analyses: [{ kind: "buffers", available: true, current: null, auto: false }], videos: [] } }));
    t.on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    show(t);
    fireEvent.click(await screen.findByTestId("timing-launch-buffers"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "start_analysis")?.request).toEqual({ session: 1, kinds: ["buffers"] }));
  });

  test("green needs a full judgement of both passes", async () => {
    show(engine({ ...none, verdict: "ok", buffers: { type: "done" } }));
    await waitFor(() => expect(panel("defects").querySelector('.led[data-state="ok"]')).not.toBeNull());
  });

  test("rules left unjudged are counted with their reason, normal edges are said apart", async () => {
    covers("UI.TIMING.06");
    show(
      engine({
        ...none,
        verdict: "not_applicable",
        buffers: { type: "done" },
        unjudged: [
          { rule: "tim-margin-low", why: "after_last_pcr", partial: true, edge: true, exempt: false, count: 3 },
          { rule: "tim-pts-missing", why: "before_access", partial: false, edge: true, exempt: false, count: 3 },
          { rule: "buf-late", why: "low_delay", partial: false, edge: false, exempt: true, count: 3 },
          { rule: "tim-cadence-step", why: "loss", partial: true, edge: false, exempt: false, count: 12 },
          { rule: "tim-cadence-drift", why: "loss", partial: false, edge: false, exempt: false, count: 12 },
        ],
      }),
    );
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("2 règles"));
    // Un raccord non signalé se lit comme une perte : jamais affirmée.
    expect(plain(panel("defects").textContent)).toContain("des paquets sont peut-être perdus, ou un raccord n'est pas signalé");
    expect(plain(panel("defects").textContent)).not.toContain("raison principale");
    expect(panel("defects").querySelector('.led[data-state="ok"]')).toBeNull();
  });

  test("what is not judged without a consequence is still said, with its count and reason", async () => {
    covers("UI.TIMING.06");
    show(
      engine({
        ...none,
        verdict: "ok",
        buffers: { type: "done" },
        unjudged: [
          { rule: "tim-margin-low", why: "before_access", partial: true, edge: true, exempt: false, count: 12 },
          { rule: "tim-cadence-step", why: "before_access", partial: true, edge: true, exempt: false, count: 9 },
          { rule: "tim-margin-low", why: "low_delay", partial: false, edge: false, exempt: true, count: 2500 },
          { rule: "buf-late", why: "low_delay", partial: false, edge: false, exempt: true, count: 2500 },
        ],
      }),
    );
    const notes = plain((await screen.findByTestId("timing-notes")).textContent);
    expect(notes).toContain("12 images non jugées, sans effet sur le verdict : avant le premier point d'accès");
    expect(notes).toContain("2 règles sans objet : le flux déclare un faible délai");
    // Repliée, la liste le dit dans l'infobulle de sa conclusion.
    fireEvent.click(fold("defects"));
    expect(plain(screen.getByTestId("timing-conclusion").dataset["tip"])).toContain("2 règles sans objet");
  });

  test("several reasons give the main one as such", async () => {
    show(
      engine({
        ...none,
        verdict: "not_applicable",
        unjudged: [
          { rule: "tim-cadence-step", why: "loss", partial: true, edge: false, exempt: false, count: 12 },
          { rule: "tim-margin-low", why: "encrypted", partial: false, edge: false, exempt: false, count: 3 },
        ],
      }),
    );
    await waitFor(() => expect(plain(panel("defects").textContent)).toContain("2 règles non jugées en entier : le contenu est chiffré (raison principale)"));
  });

  test("incomplete values come first, with their reason", async () => {
    const t = engine({ unjudged: [{ rule: "tim-margin-low", why: "before_access", partial: true, edge: true, exempt: false, count: 12 }] });
    t.on("timing_series", (r) => {
      const s = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...s, series: s.series.map((x) => (x.stats === null ? x : { ...x, stats: { ...x.stats, partial: true } })) } };
    });
    show(t);
    await waitFor(() => expect(plain(screen.getByTestId("timing-stats").textContent)).toMatch(/^valeurs incomplètes : avant le premier point d'accès/));
  });

  test("access points late or missing are said without a verdict", async () => {
    covers("UI.TIMING.06");
    const late = show(engine({ ...none, verdict: "not_applicable", first_access: 12.4 * TIMING_S, unjudged: [{ rule: "tim-margin-low", why: "access_late", partial: true, edge: false, exempt: false, count: 310 }] }));
    expect(plain((await screen.findByTestId("timing-access")).textContent)).toContain("aucun point d'accès avant 12,4 s");
    late.unmount();
    show(engine({ ...none, verdict: "ok", no_access: true }));
    const note = await screen.findByTestId("timing-access");
    expect(note).toHaveTextContent("Aucune image n'est un point d'accès");
    expect(note.querySelector(".led")).toHaveAttribute("data-state", "info");
  });

  test("a missing slope says why, never zero", async () => {
    covers("UI.TIMING.06");
    const t = engine({ ...none, curves: [syntheticCurve("margin"), syntheticCurve("cadence", { cadence: { num: 25, den: 1, source: "measured", ppm: null, varies: false } }), syntheticCurve("av")] });
    const { store } = show(t);
    await drift();
    const stats = (): string => plain(screen.getByTestId("timing-stats").textContent);
    await waitFor(() => expect(stats()).toContain("pente −18 000,0 ms/h"));
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [0, 5 * TIMING_S] }));
    await waitFor(() => expect(stats()).toContain("pente non calculée : moins de 10 s"));
    let why: NoSlope = "measured";
    t.on("timing_series", (r) => {
      const s = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...s, series: s.series.map((x) => (x.stats === null ? x : { ...x, stats: { ...x.stats, slope_ms_per_hour: null, no_slope: why } })) } };
    });
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: null }));
    for (const [reason, text] of [
      ["measured", "cadence mesurée sur le flux"],
      ["unjudged", "aucune image n'a pu être jugée"],
      ["unfinished", "analyse pas terminée"],
    ] as const) {
      why = reason;
      act(() => t.emit({ type: "resync" }));
      await waitFor(() => expect(stats()).toContain(`pente non calculée : ${text}`));
    }
    expect(stats()).not.toContain("pente 0");
  });

  test("a stopped analysis is not said to be running", async () => {
    const t = engine({ ...none, verdict: "pending", timing: { type: "cancelled", percent: 63 } });
    t.on("timing_series", (r) => {
      const s = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...s, series: s.series.map((x) => (x.stats === null ? x : { ...x, stats: { ...x.stats, slope_ms_per_hour: null, no_slope: "unfinished" as const } })) } };
    });
    show(t);
    await waitFor(() => expect(plain(screen.getByTestId("timing-stats").textContent)).toContain("pente non calculée : analyse pas terminée"));
  });

  test("the reference cadence leaves missing pictures out and says where it comes from", async () => {
    show(engine({ curves: [syntheticCurve("margin"), syntheticCurve("cadence", { cadence: { num: 30000, den: 1001, source: "recognised", ppm: 12, varies: true } }), syntheticCurve("av")] }));
    const box = await screen.findByTestId("timing-curve-cadence");
    const label = box.closest("label") as HTMLElement;
    expect(plain(label.textContent)).toContain("29,97 images/s");
    expect(plain(box.dataset["tip"])).toContain("hors images absentes");
    expect(plain(box.dataset["tip"])).toContain("reconnue");
    // Celle du plus long tronçon, pas du premier.
    expect(plain(box.dataset["tip"])).toContain("sa plus longue partie sans rupture");
    expect(plain(box.dataset["tip"])).toContain("Au-dessus de zéro, l'image s'affiche trop tard");
  });

  test("the audio offset never concludes to a loss of sync", async () => {
    show(engine());
    const box = await screen.findByTestId("timing-curve-av");
    const tip = plain(box.dataset["tip"]);
    expect(tip).toContain("n'est pas la preuve");
    expect(tip).toContain("image absente");
  });

  test("states of the analysis name the cause and the remedy", async () => {
    covers("UI.TIMING.06");
    const t = engine({ ...none, verdict: "pending", timing: { type: "off" }, timing_wait: "on_demand", curves: [], duration: 0 });
    t.on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    const off = show(t);
    fireEvent.click(await screen.findByTestId("timing-launch"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "start_analysis")?.request).toEqual({ session: 1, kinds: ["timing"] }));
    off.unmount();
    const cancelled = show(engine({ ...none, verdict: "pending", timing: { type: "cancelled", percent: 63 } }));
    expect(plain((await screen.findByTestId("timing-banner")).textContent)).toContain("63 %");
    expect(screen.getByTestId("timing-launch")).toHaveTextContent("Relancer");
    cancelled.unmount();
    show(engine({ ...none, verdict: "pending", timing: { type: "off" }, timing_wait: "index_incomplete", curves: [], duration: 0 }));
    expect(plain((await screen.findByTestId("timing-banner")).textContent)).toContain("indexation");
    expect(screen.queryByTestId("timing-launch")).toBeNull();
  });

  test("rewritten_file_offers_reopen", async () => {
    covers("UI.TIMING.06");
    const stale = show(engine({ stale: true }));
    expect(await screen.findByTestId("timing-reopen")).toHaveTextContent("Rouvrir");
    expect(screen.queryByTestId("timing-launch")).toBeNull();
    stale.unmount();
    const failed = { ...syntheticJob(9, "failed", 1), kind: "timing" as const, error: { type: "io", kind: "modified" } as ApiError };
    const t = withJobs(engine({ ...none, verdict: "pending", timing: { type: "failed", percent: 10 } }), { [SYNTHETIC_VIDEO]: 9 });
    show(t, { state: { jobs: { 9: failed } } });
    expect(await screen.findByTestId("timing-reopen")).toBeInTheDocument();
    expect(screen.queryByTestId("timing-launch")).toBeNull();
  });

  test("the banner stops and explains the analysis of its own video", async () => {
    covers("UI.TIMING.06");
    const job = (id: number, state: "running" | "failed") => ({ ...syntheticJob(id, state, 1), kind: "timing" as const });
    // L'autre vidéo a la tâche la plus récente, et en échec sur un fichier réécrit.
    const other = { ...job(12, "failed"), error: { type: "io", kind: "modified" } as ApiError };
    const t = withJobs(engine({ ...none, verdict: "pending", timing: { type: "running", percent: 20 } }), { [SYNTHETIC_VIDEO]: 9, [OTHER]: 12 });
    t.on("cancel_job", () => null);
    const running = show(t, { state: { jobs: { 9: job(9, "running"), 12: other } } });
    fireEvent.click(await screen.findByTestId("timing-stop"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "cancel_job")?.request).toMatchObject({ job: 9 }));
    running.unmount();
    const own = { ...job(9, "failed"), error: null };
    show(withJobs(engine({ ...none, verdict: "pending", timing: { type: "failed", percent: 10 } }), { [SYNTHETIC_VIDEO]: 9, [OTHER]: 12 }), { state: { jobs: { 9: own, 12: other } } });
    expect(await screen.findByTestId("timing-launch")).toHaveTextContent("Relancer");
    expect(screen.queryByTestId("timing-reopen")).toBeNull();
  });

  test("a worst margin just under the threshold is never written as the threshold", async () => {
    show(engine({ episodes: [syntheticEpisode({ worst: 39.97 * 27_000 })], episodes_total: 1 }));
    await waitFor(() => expect(plain(rows()[0]?.textContent)).toContain("au pire 39,9 ms"));
  });

  test("without a video the view says so", () => {
    covers("UI.TIMING.06");
    show(new FakeTransport(), { state: { selection: { video: null, pid: 0x0101 }, current: null } });
    expect(screen.getByTestId("timing-view")).toHaveTextContent("Pas de vidéo");
  });

  test("a failed read is told in the view with a retry", async () => {
    const t = engine();
    let broken = true;
    t.on("timing_view", (r) => (broken ? { type: "internal", message: { id: "err-other", params: [] } } : { type: "ready", session: r.session, value: syntheticTimingView() }));
    show(t);
    const again = await screen.findByRole("button", { name: "Réessayer" });
    broken = false;
    fireEvent.click(again);
    await drift();
  });
});

test("every_glossary_tip_has_both_languages", async () => {
  covers("UI.TIMING.06");
  const ids = [
    ...["fold-drift", "fold-buffer", "fold-defects", "curve-margin", "curve-cadence", "curve-av", "stats", "threshold", "break", "status", "zoom-all"],
    ...["zoom-in", "zoom-out", "prev", "next", "max-drift", "curve-buffer-state"],
  ];
  const read = async (locale: RenderLocale): Promise<string[]> => {
    const r = show(engine({ episodes: TIMING_EPISODES }), { locale });
    await drift();
    await waitFor(() => expect(screen.getByTestId("timing-status")).toHaveTextContent("40.000"));
    const out = ids.map((id) => {
      const el = screen.getByTestId(`timing-${id}`);
      fireEvent.mouseEnter(el);
      const hovered = screen.getByRole("tooltip").textContent ?? "";
      fireEvent.mouseLeave(el);
      act(() => el.focus());
      expect(el, id).toHaveFocus();
      expect(screen.getByRole("tooltip").textContent, id).toBe(hovered);
      act(() => el.blur());
      expect(hovered.length, id).toBeGreaterThan(5);
      return hovered;
    });
    r.unmount();
    FakePlot.made = [];
    return out;
  };
  const fr = await read("fr");
  const en = await read("en");
  fr.forEach((text, i) => expect(text, ids[i]).not.toBe(en[i]));
});

test("a view that cannot be read again says so, and can be asked again", async () => {
  covers("UI.TIMING.01");
  let fails = false;
  const t = engine();
  t.on("timing_view", (r) => {
    if (fails) return { type: "io", kind: "truncated" } as never;
    return { type: "ready", session: r.session, value: syntheticTimingView({ video: r.video }) };
  });
  show(t);
  await drift();
  expect(screen.queryByTestId("timing-reread")).toBeNull();
  fails = true;
  act(() => t.emit({ type: "resync" }));
  const line = await screen.findByTestId("timing-reread");
  expect(plain(line.textContent)).toContain("n'a pas pu être relu");
  fails = false;
  fireEvent.click(within(line).getByRole("button", { name: "Réessayer" }));
  await waitFor(() => expect(screen.queryByTestId("timing-reread")).toBeNull());
});
