import type { JSX } from "react";
import type { ApiError, EpisodeView, TimingSeriesRequest, TimingView as View } from "@contract";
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
import { TIMING_BREAK, TIMING_DURATION, TIMING_EPISODES, TIMING_S, syntheticCurve, syntheticEpisode, syntheticTimingSeries, syntheticTimingView, timingEngine } from "../../test/fixtures/syntheticTiming";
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
    // Molette : autour du pointeur ; la fenêtre est celle du magasin, donc de tous les graphes.
    act(() => void p.wheel(500, -100));
    const [from, to] = p.range("x");
    expect(to - from).toBeLessThan(TIMING_DURATION);
    expect((from + to) / 2).toBeCloseTo(TIMING_DURATION / 2, -6);
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).toEqual([from, to]);
    await waitFor(() => expect(lastWindow(t)).toEqual([Math.floor(from), Math.ceil(to)]));
    for (const other of plots()) expect(other.range("x")).toEqual([from, to]);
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
    await waitFor(() => expect(plain(s.textContent)).toContain("cadence 0,0 ms"));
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
            value: { video: r.video, decode_idx: r.decode_idx, arrival_first: 0, arrival_last: 0, dts: 1, pts: 1, dts_derived: false, margin: 27_000 * 77, margin_reason: null, pes: null, size: 1, eb_delay: null },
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
      value: { video: r.video, decode_idx: r.decode_idx, arrival_first: null, arrival_last: null, dts: 1, pts: 1, dts_derived: false, margin: null, margin_reason: "before_pcr", pes: null, size: 1, eb_delay: null },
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
    expect(plain(muted.dataset["tip"])).toContain("sourdine");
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
    // Cette version ne sait pas encore lancer la passe : aucun bouton qui échouerait.
    expect(buffer).toHaveTextContent("pas encore");
    expect(screen.queryByTestId("timing-launch-buffers")).toBeNull();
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

  test("rules left unjudged are counted with their reason, normal edges are not", async () => {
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
    expect(plain(panel("defects").textContent)).toContain("des paquets sont perdus");
    expect(panel("defects").querySelector('.led[data-state="ok"]')).toBeNull();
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
    t.on("timing_series", (r) => {
      const s = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...s, series: s.series.map((x) => (x.stats === null ? x : { ...x, stats: { ...x.stats, slope_ms_per_hour: null } })) } };
    });
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: null }));
    fireEvent.click(screen.getByTestId("timing-curve-margin"));
    act(() => t.emit({ type: "resync" }));
    await waitFor(() => expect(stats()).toContain("pente non calculée : cadence mesurée sur le flux"));
    expect(stats()).not.toContain("pente 0");
  });

  test("the reference cadence leaves missing pictures out and says where it comes from", async () => {
    show(engine({ curves: [syntheticCurve("margin"), syntheticCurve("cadence", { cadence: { num: 30000, den: 1001, source: "recognised", ppm: 12, varies: true } }), syntheticCurve("av")] }));
    const box = await screen.findByTestId("timing-curve-cadence");
    const label = box.closest("label") as HTMLElement;
    expect(plain(label.textContent)).toContain("29,97 images/s");
    expect(plain(box.dataset["tip"])).toContain("hors images absentes");
    expect(plain(box.dataset["tip"])).toContain("reconnue");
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
    show(engine({ ...none, verdict: "pending", timing: { type: "failed", percent: 10 } }), { state: { jobs: { 9: failed } } });
    expect(await screen.findByTestId("timing-reopen")).toBeInTheDocument();
    expect(screen.queryByTestId("timing-launch")).toBeNull();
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
