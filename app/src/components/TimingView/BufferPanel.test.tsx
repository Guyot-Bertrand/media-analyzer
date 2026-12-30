// Panneau Buffer : bandes, modèles, défauts, estimation, passe et fenêtre fine.
import type { ApiError, CurveInfo, EpisodeView, JobInfo, TimingSeriesRequest, TimingUnjudged, TimingView as View } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { RenderLocale } from "../../i18n/locale";
import { type AppState, timingOf } from "../../store/app";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { FakePlot } from "../../test/fixtures/fakePlot";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import {
  TIMING_DURATION,
  TIMING_ESTIMATED,
  TIMING_MPEG2,
  TIMING_S,
  TIMING_TSTD,
  syntheticEpisode,
  syntheticTimingSeries,
  syntheticTimingPicture,
  syntheticTimingView,
  timingEngine,
  timingInstant,
  withBuffers,
} from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { TimingView } from "./TimingView";

vi.mock("uplot", async () => ({ default: (await import("../../test/fixtures/fakePlot")).FakePlot }));

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
const none = { episodes: [], episodes_total: 0, verdict: "ok" } as const satisfies Partial<View>;

beforeEach(() => Object.assign(window, { innerWidth: 1920, innerHeight: 1080 }));
afterEach(() => {
  vi.restoreAllMocks();
  FakePlot.made = [];
  Object.assign(window, { innerWidth: 1024, innerHeight: 768 });
});

/** Moteur dont la passe des buffers de la vidéo est la tâche 7. */
function engine(view: Partial<View> | (() => Partial<View>)): FakeTransport {
  const t = timingEngine(new FakeTransport(), (video) => syntheticTimingView({ video, ...(typeof view === "function" ? view() : view) }));
  return t
    .on("frame_data", (r) => ({ type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, r.video) }))
    .on("analyses", (r) => ({
      session: r.session,
      value: { analyses: [{ kind: "buffers", available: true, current: null, auto: true }], videos: [], buffers: [{ video: SYNTHETIC_VIDEO, job: 7 }] },
    }))
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [8] } }))
    .on("cancel_job", () => null);
}

const pass = (state: JobInfo["state"], error: ApiError | null = null): JobInfo => ({ ...syntheticJob(7, state, 1), kind: "buffers", error });

function show(transport: FakeTransport, state: Partial<AppState> = {}, locale: RenderLocale = "fr") {
  return renderWithApp(
    <OpenFlowProvider>
      <TimingView root={syntheticStructure().root} />
    </OpenFlowProvider>,
    {
      transport,
      locale,
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 1000 },
        published: [{ video: SYNTHETIC_VIDEO, published: 2500 }],
        index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false },
        ...state,
      },
    },
  );
}

const panel = (): HTMLElement => screen.getByTestId("timing-panel-buffer");
const text = (): string => plain(panel().textContent);
const bands = (): string[] => screen.queryAllByTestId(/^timing-band-(?!name-)/).map((b) => (b.dataset["testid"] ?? "").replace("timing-band-", ""));
/** Graphe d'une bande, une fois ses courbes lues. */
async function plotOf(id: string): Promise<FakePlot> {
  const find = (): FakePlot | undefined => FakePlot.live().find((p) => p.target.closest(`[data-testid="timing-band-${id}"]`) !== null);
  // Délai large : 300 marques prennent près d'une demi-seconde à vide, plus d'une sous la charge de la suite.
  await waitFor(() => expect(find()?.data[0].length ?? 0).toBeGreaterThan(0), { timeout: 4000 });
  return find() as FakePlot;
}
const ticks = (p: FakePlot): string[] => {
  const axis = p.opts.axes?.[1];
  const splits = (axis?.splits as unknown as (u: FakePlot) => number[])(p);
  return (axis?.values as unknown as (u: FakePlot, s: number[]) => string[])(p, splits).map(plain);
};
/** Traits horizontaux dessinés à la valeur `v`. */
const lineAt = (p: FakePlot, v: number): boolean => p.draw().some((c) => c === `moveTo(${p.bbox.left},${p.valToPos(v, "y", true)})`);
const model = (): HTMLSelectElement => screen.getByTestId("timing-model");
const leds = (): (string | null)[] => [...panel().querySelectorAll(".led")].map((x) => x.getAttribute("data-state"));
const overflow = (over: Partial<EpisodeView> = {}): EpisodeView =>
  syntheticEpisode({ id: "buf-mb-overflow", severity: "error", start: 30 * TIMING_S, end: 32 * TIMING_S, worst: 160_000, first_idx: 750, worst_idx: 760, message: 50, hint: "buf-mb-overflow-hint", ...over });

describe("bands", () => {
  test("three_bands_each_with_max_line", async () => {
    covers("UI.TIMING.03");
    show(engine(withBuffers(TIMING_TSTD, none)));
    for (const [id, max] of [
      ["tb", 512],
      ["mb", 150_000],
      ["eb", 1_500_000],
    ] as const) {
      const p = await plotOf(id);
      const [low, high] = p.range("y");
      expect(low).toBeLessThanOrEqual(0);
      expect(high).toBeGreaterThan(max);
      expect(lineAt(p, max)).toBe(true);
      expect(p.range("x")).toEqual([0, TIMING_DURATION]);
    }
    expect(bands()).toEqual(["tb", "mb", "eb"]);
    expect(ticks(await plotOf("eb")).at(-1)).toBe("12 Mbit");
    // Chaque nom s'explique, au survol comme au focus.
    for (const id of ["tb", "mb", "eb"]) {
      const name = screen.getByTestId(`timing-band-name-${id}`);
      expect(name).toHaveAttribute("tabindex", "0");
      expect(plain(name.dataset["tip"]).length).toBeGreaterThan(40);
    }
  });

  test("percent_changes_scale_only", async () => {
    covers("UI.TIMING.03");
    const t = engine(withBuffers(TIMING_TSTD, none));
    show(t);
    const p = await plotOf("eb");
    const [range, data] = [p.range("y"), JSON.stringify(p.data)];
    const reads = t.calls.filter((c) => c.method === "timing_series").length;
    const redraws = p.redraws;
    fireEvent.click(screen.getByRole("radio", { name: "%" }));
    expect(ticks(p)).toEqual(["0", "50 %", "100 %"]);
    expect(p.redraws).toBeGreaterThan(redraws);
    expect(p.range("y")).toEqual(range);
    expect(JSON.stringify(p.data)).toBe(data);
    expect(p.destroyed).toBe(false);
    expect(t.calls.filter((c) => c.method === "timing_series")).toHaveLength(reads);
    expect(plain(screen.getByTestId("timing-fill").textContent)).toMatch(/^EB \d+ % à \d+ %$/);
  });

  test("models_offered_by_content", async () => {
    covers("UI.TIMING.03");
    const t = engine(withBuffers(TIMING_TSTD, none));
    const ts = show(t);
    await plotOf("eb");
    expect([...model().options].map((o) => plain(o.textContent))).toEqual(["T-STD", "CPB NAL · test 0", "CPB VCL · test 1", "DPB"]);
    fireEvent.change(model(), { target: { value: "cpb:vcl:1" } });
    await plotOf("cpb");
    expect(bands()).toEqual(["cpb"]);
    const asked = t.calls.filter((c) => c.method === "timing_series").map((c) => (c.request as TimingSeriesRequest).query);
    expect(asked.at(-1)).toMatchObject({ curves: ["cpb"], cpb: { vcl: true, index: 1 } });
    // Changer de modèle ne relit ni la dérive ni le fichier.
    expect(asked.filter((q) => q.curves.includes("margin"))).toHaveLength(1);
    expect(t.calls.some((c) => c.method === "start_analysis")).toBe(false);
    ts.unmount();
    // Seuls s'offrent les modèles qui ont une courbe ; la raison des autres se lit dans l'infobulle.
    const mp4 = show(engine(withBuffers(TIMING_ESTIMATED, none)));
    await plotOf("cpb_estimated");
    expect([...model().options].map((o) => plain(o.textContent))).toEqual(["CPB estimé", "DPB"]);
    expect(plain(model().dataset["tip"])).toContain("T-STD (ce format n'a pas d'heure d'arrivée");
    mp4.unmount();
    show(engine(withBuffers(TIMING_MPEG2, none)));
    await plotOf("eb");
    expect([...model().options].map((o) => o.textContent)).toEqual(["T-STD", "VBV"]);
  });

  test("a pictures buffer counts pictures, not bits", async () => {
    show(engine(withBuffers(TIMING_TSTD, none)));
    await plotOf("eb");
    fireEvent.change(model(), { target: { value: "dpb" } });
    const p = await plotOf("dpb");
    expect(ticks(p)).toEqual(["0", "2", "4"]);
    expect(plain(screen.getByTestId("timing-fill").textContent)).toBe("DPB 2 à 4 images");
    expect(screen.queryByRole("radio", { name: "bits" })).toBeNull();
  });

  test("a size that changes along the stream has both its lines and says so", async () => {
    const eb = TIMING_TSTD.map((c): CurveInfo => (c.id === "eb" ? { ...c, max_least: 1_000_000 } : c));
    show(engine(withBuffers(eb, none)));
    const p = await plotOf("eb");
    expect(lineAt(p, 1_500_000) && lineAt(p, 1_000_000)).toBe(true);
    expect(plain(screen.getByTestId("timing-band-name-eb").dataset["tip"])).toContain("de 8 Mbit à 12 Mbit");
  });

  test("bands share the window of the drift, and a click leads to the picture", async () => {
    covers("UI.TIMING.01");
    const { store } = show(engine(withBuffers(TIMING_TSTD, none)));
    const p = await plotOf("eb");
    act(() => void p.wheel(500, -100));
    const w = p.range("x");
    expect(w[1] - w[0]).toBeLessThan(TIMING_DURATION);
    for (const q of FakePlot.live()) expect(q.range("x")).toEqual(w);
    fireEvent.click(screen.getByTestId("timing-zoom-all"));
    act(() => p.click(500));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(1250));
  });

  test("a break interrupts every band", async () => {
    covers("UI.TIMING.03");
    show(engine(withBuffers(TIMING_TSTD, none)));
    for (const id of ["tb", "mb", "eb"]) expect((await plotOf(id)).data[1]).toContain(null);
  });

  test("a band can be taken out and put back", async () => {
    show(engine(withBuffers(TIMING_TSTD, none)));
    await plotOf("eb");
    fireEvent.click(screen.getByTestId("timing-curve-tb"));
    expect(bands()).toEqual(["mb", "eb"]);
    for (const id of ["mb", "eb"]) fireEvent.click(screen.getByTestId(`timing-curve-${id}`));
    expect(text()).toContain("Aucun buffer coché");
  });

  test("the fullness at the current picture is read as text", async () => {
    covers("UI.TIMING.02");
    show(engine(withBuffers(TIMING_TSTD, none)));
    await plotOf("eb");
    await waitFor(() => expect(plain(screen.getByTestId("timing-status").textContent)).toMatch(/EB [\d,]+ Mbit/));
    fireEvent.click(screen.getByRole("radio", { name: "%" }));
    expect(plain(screen.getByTestId("timing-status").textContent)).toMatch(/EB \d+ %/);
  });
});

describe("defects", () => {
  test("defect_has_colour_and_shape", async () => {
    covers("UI.TIMING.03");
    show(engine(withBuffers(TIMING_TSTD, { episodes: [overflow()], episodes_total: 1, verdict: "error" })));
    const p = await plotOf("mb");
    // Couleur : la zone. Forme : la LED d'erreur, nommée, dans la bande en cause seulement.
    expect(p.draw().some((c) => c.startsWith("fillRect("))).toBe(true);
    expect((await plotOf("eb")).draw().some((c) => c.startsWith("fillRect("))).toBe(false);
    const [mark, ...others] = screen.getAllByTestId("timing-mark");
    expect(others).toEqual([]);
    expect(mark?.closest('[data-testid="timing-band-mb"]')).not.toBeNull();
    expect(mark?.querySelector(".led")).toHaveAttribute("data-state", "err");
    expect(plain(mark?.dataset["tip"])).toContain("Débordement du buffer de multiplexage (MB)");
    fireEvent.click(mark as HTMLElement);
    expect(screen.getByTestId("timing-defect")).toHaveAttribute("data-chosen", "true");
    expect(panel().querySelector(".tm-head .led")).toHaveAttribute("data-state", "err");
  });

  test("marks too close to tell apart are one, with their number and the worst", async () => {
    const many = Array.from({ length: 300 }, (_, i) => overflow({ start: 30 * TIMING_S + i, end: 30 * TIMING_S + i, severity: i === 7 ? "error" : "warning" }));
    show(engine(withBuffers(TIMING_TSTD, { episodes: many, episodes_total: 300, verdict: "error" })));
    await plotOf("mb");
    const marks = screen.getAllByTestId("timing-mark");
    expect(marks).toHaveLength(1);
    expect(marks[0]?.querySelector(".led")).toHaveAttribute("data-state", "err");
    expect(plain(marks[0]?.dataset["tip"])).toContain("300 défauts");
  });

  test("the model shown first is the one at fault, and a chosen defect shows its own", async () => {
    covers("UI.TIMING.03");
    const cpb = overflow({ id: "buf-cpb-overflow", start: 10 * TIMING_S, end: 11 * TIMING_S, hint: "buf-cpb-overflow-hint" });
    const only = show(engine(withBuffers(TIMING_TSTD, { episodes: [cpb], episodes_total: 1, verdict: "error" })));
    await plotOf("cpb");
    // Plusieurs CPB : l'épisode ne dit pas lequel, donc le graphe non plus.
    expect(plain(screen.getByTestId("timing-mark").dataset["tip"])).toContain("un des CPB déclarés");
    // Le choix de l'utilisateur l'emporte.
    fireEvent.change(model(), { target: { value: "dpb" } });
    await plotOf("dpb");
    only.unmount();
    FakePlot.made = [];
    show(engine(withBuffers(TIMING_TSTD, { episodes: [cpb, overflow()], episodes_total: 2, verdict: "error" })));
    await plotOf("mb");
    fireEvent.click(screen.getAllByTestId("timing-defect-title")[0] as HTMLElement);
    await plotOf("cpb");
    fireEvent.click(screen.getAllByTestId("timing-defect-title")[1] as HTMLElement);
    await plotOf("mb");
  });

  test("a defect of one CPB never marks a healthy one", async () => {
    covers("UI.TIMING.03");
    const cpb = overflow({ id: "buf-cpb-overflow", hint: "buf-cpb-overflow-hint" });
    const curves = TIMING_TSTD.map((c): CurveInfo => (c.cpb == null ? c : { ...c, faults: c.cpb.vcl ? 0 : 1 }));
    show(engine(withBuffers(curves, { episodes: [cpb], episodes_total: 1, verdict: "error" })));
    await plotOf("cpb");
    // Un seul CPB en défaut : c'est bien lui.
    expect(model().value).toBe("cpb:nal:0");
    expect(plain(screen.getByTestId("timing-mark").dataset["tip"])).not.toContain("un des CPB");
    fireEvent.change(model(), { target: { value: "cpb:vcl:1" } });
    await plotOf("cpb");
    expect(screen.queryByTestId("timing-mark")).toBeNull();
    // Un défaut choisi revient au CPB qu'il concerne.
    fireEvent.click(screen.getAllByTestId("timing-defect-title")[0] as HTMLElement);
    await waitFor(() => expect(model().value).toBe("cpb:nal:0"));
  });

  test("a defect of another model is told next to the menu", async () => {
    covers("UI.TIMING.03");
    show(engine(withBuffers(TIMING_TSTD, { episodes: [overflow()], episodes_total: 1, verdict: "error" })));
    await plotOf("mb");
    expect(plain(model().dataset["tip"])).not.toContain("Défauts dans");
    fireEvent.change(model(), { target: { value: "dpb" } });
    await plotOf("dpb");
    expect(plain(model().dataset["tip"])).toContain("Défauts dans un autre modèle : T-STD.");
    expect([...model().options].map((o) => plain(o.textContent))).toEqual(["T-STD · en défaut", "CPB NAL · test 0", "CPB VCL · test 1", "DPB"]);
  });

  test("each model gives the cause of its own missing values", async () => {
    covers("UI.TIMING.03");
    const u = { partial: true, edge: false, exempt: false } as const;
    const unjudged: TimingUnjudged[] = [
      { ...u, rule: "buf-dpb-overflow", why: "unknown_refs", count: 500 },
      { ...u, rule: "buf-mb-overflow", why: "loss", count: 20 },
      // Jugé par l'analyse de timing, pas par le T-STD.
      { ...u, rule: "buf-late", why: "unknown_byte", count: 900 },
      // Le séjour seul : il ne rend pas la courbe partielle.
      { ...u, rule: "buf-delay", why: "maybe_still", count: 900 },
    ];
    const t = engine(withBuffers(TIMING_TSTD, { ...none, verdict: "not_applicable", unjudged }));
    t.on("timing_series", (r) => {
      const v = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...v, series: v.series.map((s) => (s.stats === null ? s : { ...s, stats: { ...s.stats, partial: true } })) } };
    });
    show(t);
    await plotOf("eb");
    const fill = (): string => plain(screen.getByTestId("timing-fill").textContent);
    await waitFor(() => expect(fill()).toContain("valeurs incomplètes : des paquets sont peut-être perdus, ou un raccord n'est pas signalé"));
    expect(fill()).not.toContain("raison principale");
    fireEvent.change(model(), { target: { value: "dpb" } });
    await waitFor(() => expect(fill()).toContain("valeurs incomplètes : des images dépendent de références"));
    expect(fill()).not.toContain("paquets");
    // Le CPB n'a pas de règle non jugée : aucune cause d'un autre modèle.
    fireEvent.change(model(), { target: { value: "cpb:nal:0" } });
    await waitFor(() => expect(fill()).toMatch(/^CPB .*valeurs incomplètes$/));
  });

  test("unjudged_shown_not_green", async () => {
    covers("UI.TIMING.04");
    const u: TimingUnjudged = { rule: "buf-tb-overflow", why: "unknown_level", partial: false, edge: false, exempt: false, count: 0 };
    show(engine(withBuffers(TIMING_TSTD, { ...none, verdict: "not_applicable", unjudged: [u, { ...u, rule: "buf-mb-overflow" }] })));
    await plotOf("eb");
    expect(plain(screen.getByTestId("timing-buffers-gaps").textContent)).toContain("2 règles non jugées en entier : le niveau du flux est inconnu");
    expect(leds()).not.toContain("ok");
    expect(leds()).toContain("info");
  });
});

describe("estimate", () => {
  const dip = syntheticEpisode({ id: "buf-estimated-underflow", severity: "info", start: 19 * TIMING_S, end: 21 * TIMING_S, worst: -27_000, first_idx: 475, worst_idx: 480, message: 60, hint: "buf-estimated-underflow-hint" });

  test("estimated_everywhere", async () => {
    covers("UI.TIMING.04");
    show(engine(withBuffers(TIMING_ESTIMATED, { episodes: [dip], episodes_total: 1, verdict: "ok" })));
    const p = await plotOf("cpb_estimated");
    // Trait pointillé.
    for (const s of p.opts.series.slice(1)) expect((s.dash ?? []).length).toBeGreaterThan(0);
    const banner = plain(screen.getByTestId("timing-estimate").textContent);
    expect(banner).toContain("Estimé");
    for (const part of ["30 Mbit/s", "37,5 Mbit", "1,0 s", "de son niveau"]) expect(banner).toContain(part);
    // Profil et niveau dont viennent les valeurs.
    await waitFor(() => expect(plain(screen.getByTestId("timing-estimate").textContent)).toContain("de son niveau (Main 10, 4.0"));
    // Trait bien plus épais que la ligne de taille, qui reste dessous.
    for (const s of p.opts.series.slice(1)) expect(s.width).toBeGreaterThan(2);
    // Légende et chiffres.
    expect(plain(screen.getByTestId("timing-band-name-cpb_estimated").textContent)).toBe("CPB estimé");
    expect(plain(screen.getByTestId("timing-fill").textContent)).toContain("estimé");
    await waitFor(() => expect(plain(screen.getByTestId("timing-status").textContent)).toContain("CPB estimé"));
    // Infobulles.
    for (const id of ["timing-model", "timing-band-name-cpb_estimated", "timing-fill", "timing-mark", "timing-estimate"]) {
      expect(plain(screen.getByTestId(id).dataset["tip"]).toLowerCase(), id).toContain("estim");
    }
    expect(screen.getByTestId("timing-mark").querySelector(".led")).toHaveAttribute("data-state", "info");
    expect(leds()).not.toContain("err");
    expect(leds()).not.toContain("warn");
  });

  test("declared figures are not said to come from the level", async () => {
    const curves = TIMING_ESTIMATED.map((c): CurveInfo => (c.assumptions == null ? c : { ...c, assumptions: { ...c.assumptions, declared: true, varies: true } }));
    show(engine(withBuffers(curves, none)));
    await plotOf("cpb_estimated");
    const banner = plain(screen.getByTestId("timing-estimate").textContent);
    expect(banner).toContain("déclarés par le flux");
    expect(banner).not.toContain("niveau");
    expect(banner).toContain("changent");
  });

  test("banner_visible_when_maximised", async () => {
    covers("UI.TIMING.04");
    Object.assign(window, { innerWidth: 1366, innerHeight: 768 });
    show(engine(withBuffers(TIMING_ESTIMATED, none)));
    await plotOf("cpb_estimated");
    const seen = (): boolean => screen.getByTestId("timing-estimate").closest('.tm-panel[data-open="true"]') !== null;
    expect(seen()).toBe(true);
    fireEvent.click(screen.getByTestId("timing-max-buffer"));
    expect(seen()).toBe(true);
    // Le DPB n'est pas une estimation.
    fireEvent.change(model(), { target: { value: "dpb" } });
    expect(screen.queryByTestId("timing-estimate")).toBeNull();
  });
});

describe("pass", () => {
  const upTo = (t: FakeTransport, end: number): FakeTransport =>
    t.on("timing_series", (r) => {
      const drift = r.query.curves.includes("margin");
      const v = syntheticTimingSeries(drift ? r.query : { ...r.query, to: Math.min(r.query.to, end) });
      return { type: "ready", session: r.session, value: { ...v, to: r.query.to, complete_to: drift ? null : end } };
    });
  const unsized = TIMING_TSTD.slice(0, 3).map((c): CurveInfo => ({ ...c, max: null }));

  test("partial_is_hatched", async () => {
    covers("BUF.PASS.01", "UI.TIMING.03");
    show(upTo(engine(withBuffers(unsized, { ...none, buffers: { type: "running", percent: 42 } })), 42 * TIMING_S), { jobs: { 7: pass("running") } });
    await plotOf("eb");
    const hatched = [...panel().querySelectorAll<HTMLElement>(".tm-undone")];
    expect(hatched.map((x) => x.style.left)).toEqual(["42%", "42%", "42%"]);
    // La dérive, elle, est complète : la passe des buffers ne la coupe pas.
    expect(screen.getByTestId("timing-panel-drift").querySelector(".tm-undone")).toBeNull();
    expect(text()).toContain("Contrôle en cours : 42 %");
    expect(within(panel()).getByRole("progressbar")).toHaveAttribute("aria-valuenow", "42");
    // Taille pas encore connue : pas de pourcentage inventé.
    expect(screen.getByRole("radio", { name: "%" })).toHaveAttribute("aria-disabled", "true");
    expect(leds()).not.toContain("ok");
  });

  test("cancel_and_restart", async () => {
    covers("BUF.PASS.01");
    let buffers: View["buffers"] = { type: "running", percent: 42 };
    const t = upTo(engine(() => withBuffers(unsized, { ...none, buffers })), 42 * TIMING_S);
    const { store } = show(t, { jobs: { 7: pass("running") } });
    await plotOf("eb");
    fireEvent.click(await screen.findByTestId("timing-stop-buffers"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "cancel_job")?.request).toEqual({ session: 1, job: 7 }));
    buffers = { type: "cancelled", percent: 42 };
    act(() => {
      store.setState({ jobs: { 7: pass("cancelled") } });
      t.emit({ type: "job", job: pass("cancelled") });
    });
    await waitFor(() => expect(text()).toContain("Contrôle interrompu à 42 %"));
    // Le calculé reste affiché, marqué partiel.
    expect(bands()).toEqual(["tb", "mb", "eb"]);
    expect(panel().querySelectorAll(".tm-undone")).toHaveLength(3);
    fireEvent.click(screen.getByTestId("timing-launch-buffers"));
    await waitFor(() => expect(t.calls.find((c) => c.method === "start_analysis")?.request).toEqual({ session: 1, kinds: ["buffers"] }));
  });

  test("remote_mp4_reason_and_button", async () => {
    covers("BUF.PASS.01");
    const t = engine({ ...none, buffers: { type: "off" }, buffers_wait: "remote_media" });
    show(t);
    const button = await screen.findByTestId("timing-launch-buffers");
    expect(text()).toContain("ce contenu est distant");
    expect(text()).toContain("télécharger en entier");
    expect(t.calls.some((c) => c.method === "start_analysis")).toBe(false);
    fireEvent.click(button);
    await waitFor(() => expect(t.calls.some((c) => c.method === "start_analysis")).toBe(true));
  });

  test("a rewritten file is reopened, never checked again", async () => {
    covers("BUF.PASS.01");
    show(engine({ ...none, buffers: { type: "failed", percent: 40 } }), { jobs: { 7: pass("failed", { type: "io", kind: "modified" }) } });
    await waitFor(() => expect(text()).toContain("a été réécrit"));
    expect(within(panel()).getByRole("button", { name: "Rouvrir le fichier" })).toBeInTheDocument();
    expect(screen.queryByTestId("timing-launch-buffers")).toBeNull();
  });

  test("a failed pass says why and can be launched again", async () => {
    covers("BUF.PASS.01");
    show(engine({ ...none, buffers: { type: "failed", percent: 40 } }), { jobs: { 7: pass("failed", { type: "io", kind: "truncated" }) } });
    await waitFor(() => expect(text()).toMatch(/Contrôle en échec à 40 % : \S/));
    expect(screen.getByTestId("timing-launch-buffers")).toHaveTextContent("Contrôler à nouveau");
  });

  test("no model at all gives every reason", async () => {
    covers("UI.TIMING.06");
    const off = TIMING_ESTIMATED.map((c): CurveInfo => ({ ...c, available: false, max: null, assumptions: null, reason: c.id === "dpb" || c.id === "cpb_estimated" ? "unknown_level" : c.reason }));
    show(engine(withBuffers(off, { ...none, verdict: "not_applicable" })));
    await waitFor(() => expect(text()).toContain("Aucun buffer n'a pu être simulé"));
    expect(text()).toContain("le niveau du flux est inconnu");
    expect(text()).toContain("ce format n'a pas d'heure d'arrivée");
    expect(leds()).not.toContain("ok");
  });

  test("buffer rules turned off are said next to the curves", async () => {
    show(engine(withBuffers(TIMING_TSTD, { ...none, rules: { threshold_ms: 40, timing: true, buffer: false } })));
    await plotOf("eb");
    expect(text()).toContain("Les règles de buffer sont coupées dans les réglages");
  });

  test("a curve that cannot be read says so in this panel only", async () => {
    const t = engine(withBuffers(TIMING_TSTD, none));
    t.on("timing_series", (r) => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      if (r.query.curves.includes("eb")) throw { type: "io", kind: "other" };
      return { type: "ready", session: r.session, value: syntheticTimingSeries(r.query) };
    });
    show(t);
    await waitFor(() => expect(within(panel()).getByRole("button", { name: "Réessayer" })).toBeInTheDocument());
    expect(within(screen.getByTestId("timing-panel-drift")).queryByRole("button", { name: "Réessayer" })).toBeNull();
  });
});

describe("fine window", () => {
  test("fine_window_shows_pictures", async () => {
    covers("BUF.CURVE.01", "UI.TIMING.03");
    const { store } = show(engine(withBuffers(TIMING_TSTD, none)));
    const p = await plotOf("eb");
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [timingInstant(1000), timingInstant(1010)] }));
    const pictures = await screen.findAllByTestId("timing-fine-picture");
    expect(plain(pictures[0]?.textContent)).toBe("1 000I");
    expect(plain(pictures[0]?.dataset["tip"])).toContain("Image 1 000 (ordre de décodage, à partir de 0), type I");
    // Entrées en rampe, retrait en marche : deux points au même instant, dans l'ordre.
    const at = p.data[0].indexOf(timingInstant(1000));
    expect(p.data[0][at + 1]).toBe(timingInstant(1000));
    expect(Number(p.data[1]?.[at])).toBeGreaterThan(Number(p.data[1]?.[at + 1]));
    fireEvent.click(pictures[1] as HTMLElement);
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(1001));
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).window).toEqual([timingInstant(1000), timingInstant(1010)]);
  });

  test("the place given to a lost picture is never said exact", async () => {
    covers("UI.TIMING.02");
    const t = engine(withBuffers(TIMING_TSTD, none));
    let release = (): void => undefined;
    const held = new Promise<void>((ok) => (release = ok));
    t.on("timing_picture", async (r) => {
      await held;
      const value = syntheticTimingPicture(r.video, r.decode_idx, { dts: null, pts: null, margin: null, margin_reason: "start_lost" });
      delete value.at;
      return { type: "ready", session: r.session, value };
    });
    t.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 2500, items: [syntheticFrameItem(r.pres_idx, { lost: { why: "nothing", count: { type: "one" } }, dts: null, pts: null, pts_unknown: true })] },
    }));
    const { store } = show(t);
    await plotOf("eb");
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [timingInstant(1000), timingInstant(1010)] }));
    act(() => store.getState().setCurrent(1002));
    await screen.findAllByTestId("timing-fine-picture");
    const status = (): string => plain(screen.getByTestId("timing-status").textContent);
    await waitFor(() => expect(status()).toContain("1 002"));
    // Avant même que ses horodatages soient lus, puis après.
    expect(status()).toMatch(/^≈/);
    act(release);
    await waitFor(() => expect(status()).toContain("marge inconnue"));
    expect(status()).toMatch(/^≈/);
  });

  test("exact points that cannot be read again are said missing", async () => {
    const t = engine(withBuffers(TIMING_TSTD, none));
    t.on("timing_series", (r) => {
      const v = syntheticTimingSeries(r.query);
      return { type: "ready", session: r.session, value: { ...v, pictures: null, series: v.series.map((s) => ({ ...s, exact: false })) } };
    });
    const { store } = show(t);
    await plotOf("eb");
    act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { window: [timingInstant(1000), timingInstant(1010)] }));
    await waitFor(() => expect(text()).toContain("Le détail image par image n'a pas pu être relu"));
  });
});

test("every tooltip of the panel exists in english", async () => {
  covers("UI.TIMING.06");
  show(engine(withBuffers(TIMING_ESTIMATED, none)), {}, "en");
  await plotOf("cpb_estimated");
  for (const el of panel().querySelectorAll<HTMLElement>("[data-tip]")) expect(el.dataset["tip"]).not.toMatch(/timing-|[àéè]/);
  expect(plain(screen.getByTestId("timing-band-name-cpb_estimated").textContent)).toBe("Estimated CPB");
});

test("a CPB filled with estimated sizes says so everywhere, and keeps its defects", async () => {
  covers("UI.TIMING.01", "BUF.EST.01");
  const curves = TIMING_TSTD.filter((c) => c.id === "cpb").map((c) => (c.cpb?.vcl === false ? { ...c, sizes_estimated: true, faults: 1 } : { ...c, faults: 0 }));
  const defect = syntheticEpisode({ id: "buf-cpb-underflow", severity: "error", hint: "buf-cpb-underflow-hint" });
  const { store } = show(engine(withBuffers(curves, { episodes: [defect], episodes_total: 1, verdict: "error" })));
  const plot = await plotOf("cpb");
  expect(plot.opts.series[1]?.dash).toBeTruthy();
  expect(plain(screen.getByTestId("timing-sizes-estimated").textContent)).toContain("Remplissage estimé");
  expect(within(screen.getByTestId("timing-model")).getAllByRole("option").map((o) => plain(o.textContent))[0]).toContain("remplissage estimé");
  expect(plain(screen.getByTestId("timing-status").textContent)).toContain("CPB (estimé)");
  // Le défaut garde sa gravité.
  expect(screen.getByTestId("timing-mark").querySelector(".led")).toHaveAttribute("data-state", "err");
  // L'autre CPB, compté sans ces octets, est exact.
  act(() => store.getState().keepTiming(1, SYNTHETIC_VIDEO, { model: "cpb:vcl:1" }));
  await waitFor(() => expect(screen.queryByTestId("timing-sizes-estimated")).toBeNull());
  expect(plain(screen.getByTestId("timing-status").textContent)).not.toContain("estimé");
});
