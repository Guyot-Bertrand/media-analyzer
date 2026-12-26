// Onglet Segments d'un MPD (UI.DASH.SEG.01) : origine « calculé » et sa synthèse, Period séparées et
// numéro à la place de la clé `seq`, index à lire, segment absent en direct, événement du MPD sur
// la ligne de son segment, alignement par Period et par AdaptationSet.
import type { AlignmentPage, SegmentPage, Structure, VariantsSummary } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { DASH_KEY, dashSegment, dashSegmentPage, syntheticDashAlignment, syntheticDashSummary, syntheticDashTree, syntheticTwoSets } from "../../test/fixtures/syntheticDash";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticEvent } from "../../test/fixtures/syntheticOtt";
import { renderWithApp } from "../../test/render";
import { SegmentsView } from "./SegmentsView";

let restore: (() => void) | null = null;
beforeEach(() => {
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? 440 : 0;
    },
  });
  restore = () => {
    if (saved === undefined) Reflect.deleteProperty(proto, "clientHeight");
    else Object.defineProperty(proto, "clientHeight", saved);
  };
});
afterEach(() => {
  restore?.();
  restore = null;
});

const READY = {
  connection: "up" as const,
  sessionId: 1,
  session: syntheticReadySession(1),
  current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
};

function engine(o: { page: () => SegmentPage; alignment?: AlignmentPage; summary?: VariantsSummary }): FakeTransport {
  return new FakeTransport()
    .on("segments", (r) => {
      const page = o.page();
      return { type: "ready", session: r.session, value: { ...page, rows: page.rows.slice(r.from, r.from + r.count) } };
    })
    .on("segment_detail", (r) => ({ type: "ready", session: r.session, value: { index: r.segment, psi: [], events: [] } }))
    .on("events", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        total: 1,
        rows: [{ ...syntheticEvent(1, true), kind: "dash_event", source: { type: "dash_event", period: 0, stream: 1, event: 0, line: 21, path: "Period[0]/AdaptationSet[2]/EventStream[0]/Event[ad]" } }],
      },
    }))
    .on("variants", (r) => ({ type: "ready", session: r.session, value: o.summary ?? syntheticDashSummary() }))
    .on("segment_alignment", (r) => ({ type: "ready", session: r.session, value: o.alignment ?? syntheticDashAlignment() }));
}

const tree = (rep: Parameters<typeof syntheticDashTree>[0] = {}): Structure => syntheticDashTree({ analyzed: 0, live: false, ...rep });

function show(transport: FakeTransport, structure: Structure = tree()) {
  const r = renderWithApp(<SegmentsView root={structure.root} />, { transport, state: READY });
  return { ...r, transport, update: (s: Structure) => r.rerender(<SegmentsView root={s.root} />) };
}

const rows = (): HTMLElement[] => within(screen.getByTestId("seg-table")).getAllByRole("row").filter((r) => r.dataset["state"] !== undefined);
const cell = (row: HTMLElement | undefined, i: number): string => within(row as HTMLElement).getAllByRole("gridcell")[i]?.textContent ?? "";
const loaded = (n: number): Promise<void> => waitFor(() => expect(rows()).toHaveLength(n));
const plain = (s: string | null | undefined): string => (s ?? "").replace(/\u00a0/g, " ");

describe("segments of an MPD", () => {
  test("computed_style_and_summary: « calculé », its letter and pattern, and how many", async () => {
    covers("UI.DASH.SEG.01", "SEG.TABLE.01");
    show(engine({ page: () => dashSegmentPage([6]) }));
    await loaded(6);
    for (const r of rows()) {
      expect(r).toHaveAttribute("data-origin", "computed");
      expect(r).toHaveClass("sg-computed");
      expect(cell(r, 2)).toBe("Ccalculé");
    }
    expect(plain(screen.getByTestId("seg-summary").textContent)).toBe("6 segments calculés · $Number$ 1 à 6");
    // Légende des trois origines.
    const legend = plain(screen.getByTestId("seg-legend").parentElement?.textContent);
    for (const o of ["Llisté", "Rreconstitué", "Ccalculé"]) expect(legend).toContain(o);
  });

  test("the summary counts one segment, $Time$ only, and each origin apart", async () => {
    covers("UI.DASH.SEG.01");
    let page = dashSegmentPage([1]);
    const summary = (): string => plain(screen.getByTestId("seg-summary").textContent);
    const { transport } = show(engine({ page: () => page }));
    await loaded(1);
    expect(summary()).toBe("1 segment calculé · $Number$ 1");
    let generation = 10;
    const next = async (p: SegmentPage, text: string): Promise<void> => {
      page = p;
      generation += 1;
      act(() => transport.emit({ type: "structure_changed", session: 1, generation }));
      await waitFor(() => expect(summary()).toBe(text));
    };
    await next({ ...page, tallies: [{ period: 0, origin: "computed", count: 1857, times: [0, 47_513_600] }] }, "1\u202f857 segments calculés · $Time$ 0 à 47513600");
    await next(
      {
        ...page,
        tallies: [
          { period: 0, origin: "reconstructed", count: 3, numbers: [1, 3] },
          { period: 0, origin: "computed", count: 6, numbers: [4, 9] },
        ],
      },
      "6 segments calculés · $Number$ 4 à 9 · 3 segments reconstitués",
    );
    await next({ ...page, tallies: [{ period: 0, origin: "listed", count: 6 }] }, "6 segments listés");
  });

  test("periods_separated: number and Period, never the key, and a mark between Periods", async () => {
    covers("DASH.PERIOD.01", "UI.DASH.SEG.01");
    show(engine({ page: () => dashSegmentPage([6, 5]) }));
    await loaded(11);
    expect(rows().map((r) => cell(r, 1))).toEqual([
      ...[1, 2, 3, 4, 5, 6].map((k) => `Period[0] · ${k}`),
      ...[1, 2, 3, 4, 5].map((k) => `Period[1] · ${k}`),
    ]);
    // Aucune valeur de l'ordre de la clé, où que ce soit.
    const shown = (document.body.textContent ?? "").replace(/[\s\u00a0\u202f]/g, "");
    expect((shown.match(/\d+/g) ?? []).filter((d) => Number(d) >= DASH_KEY)).toEqual([]);
    expect(rows().filter((r) => r.classList.contains("sg-period-start")).map((r) => cell(r, 1))).toEqual(["Period[1] · 1"]);
    expect(plain(screen.getByTestId("seg-summary").textContent)).toBe("11 segments calculés · 2 Period");
    expect(plain(screen.getByTestId("seg-summary").getAttribute("data-tip"))).toBe(
      "Period[0] : 6 segments calculés · $Number$ 1 à 6\nPeriod[1] : 5 segments calculés · $Number$ 1 à 5",
    );
    // Détail : même numéro, même Period.
    fireEvent.click(rows()[6] as HTMLElement);
    await waitFor(() => expect(screen.getByTestId("seg-detail")).toHaveTextContent("Segment 1 · Period[1]"));
    expect(screen.getByTestId("seg-detail")).toHaveTextContent("calculé");
  });

  test("a segment without $Number$ says its $Time$, else only its Period", async () => {
    covers("UI.DASH.SEG.01", "SEG.TABLE.01");
    const timed = dashSegment(0, 0, 0, { time: 25_600 });
    const indexed = dashSegment(1, 0, 1, { origin: "listed" });
    delete timed.number;
    delete indexed.number;
    delete indexed.time;
    const page: SegmentPage = { total: 2, rows: [timed, indexed] };
    show(engine({ page: () => page }));
    await loaded(2);
    expect(rows().map((r) => cell(r, 1))).toEqual(["Period[0] · $Time$ 25600", "Period[0] · —"]);
    expect(cell(rows()[1], 2)).toBe("Llisté");
  });

  test("an index not read yet says « segments à lire », then shows its segments", async () => {
    covers("DASH.SEG.04", "UI.DASH.SEG.01");
    let page = dashSegmentPage([0]);
    const { transport, update } = show(engine({ page: () => page }), tree({ rep: { index_pending: true, segments: null } }));
    await waitFor(() => expect(screen.getByTestId("segments-view")).toHaveTextContent("segments à lire"));
    const view = screen.getByTestId("segments-view");
    expect(view).not.toHaveTextContent(/Aucun segment|0\s*segment/);
    expect(screen.getByTestId("seg-sub-segments")).toHaveTextContent(/^Segments$/);
    page = dashSegmentPage([6]);
    act(() => transport.emit({ type: "structure_changed", session: 1, generation: 10 }));
    update(tree({ rep: { index_pending: false, segments: 6 } }));
    await loaded(6);
    expect(view).not.toHaveTextContent("segments à lire");
    expect(screen.getByTestId("seg-sub-segments")).toHaveTextContent("Segments6");
  });

  test("a missing segment has the state the engine gives it: information at the live edge", async () => {
    covers("DASH.LIVE.01", "SEG.TABLE.01");
    const gone = { state: "missing" as const, error: "404", size: null, first_frame: null };
    const page = dashSegmentPage([3], (r) =>
      r.index === 0 ? { ...gone, led: "error", errors: 1 } : r.index === 1 ? { ...gone, led: "warning", warnings: 1 } : { ...gone, led: "ok" },
    );
    show(engine({ page: () => page }), tree({ live: true }));
    await loaded(3);
    expect(rows().map((r) => r.dataset["led"])).toEqual(["err", "warn", "info"]);
    expect(rows().map((r) => within(r).getByTestId("seg-uri").classList.contains("sg-missing"))).toEqual([true, false, false]);
    expect(rows().every((r) => plain(within(r).getByTestId("seg-uri").textContent).includes("absent (404)"))).toBe(true);
  });

  test("manifest_event_on_segment_row: the MPD event is on the row of its segment, source « manifeste »", async () => {
    covers("DASH.EVENT.01");
    const page = dashSegmentPage([4], (r) =>
      r.index === 1 ? { events: 1, manifest_events: 1 } : r.index === 2 ? { events: 3, manifest_events: 1 } : r.index === 3 ? { events: 2, manifest_events: 0 } : {},
    );
    show(engine({ page: () => page }));
    await loaded(4);
    expect(rows().map((r) => plain(cell(r, 8)))).toEqual(["", "1manifeste", "31 manifeste", "2"]);
    // La liste dit l'élément du MPD et sa ligne.
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    const row = await waitFor(() => within(screen.getByTestId("ev-table")).getAllByRole("row")[1] as HTMLElement);
    expect(row).toHaveTextContent("manifeste");
    expect(row).toHaveTextContent("ligne 21");
    // Le chemin du moteur, jamais un chemin composé avec le rang du flux.
    expect(row.getAttribute("data-tip")).toContain("\nPeriod[0]/AdaptationSet[2]/EventStream[0]/Event[ad]");
    expect(row.getAttribute("data-tip")).not.toContain("EventStream[1]");
  });

  test("an index that could not be read is said, never « Aucun segment » nor another cause", async () => {
    covers("DASH.SEG.04", "UI.DASH.SEG.01");
    const transport = engine({ page: () => dashSegmentPage([0]) }).on("segments", () => ({ type: "unsupported", reason: "not_ott" }));
    show(transport, tree({ rep: { index_failed: true, segments: null } }));
    const view = screen.getByTestId("segments-view");
    await waitFor(() => expect(view).toHaveTextContent("L'index (sidx) de cette Representation n'a pas pu être lu"));
    expect(view).not.toHaveTextContent(/Aucun segment|0\s*segment|à lire/);
    expect(view).not.toHaveTextContent("Choisissez un segment");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("seg-sub-segments")).toHaveTextContent(/^Segments$/);
  });
});

describe("alignment of an MPD", () => {
  const open = async (o: Partial<Parameters<typeof engine>[0]> = {}, structure?: Structure): Promise<void> => {
    show(engine({ page: () => dashSegmentPage([6, 5]), ...o }), structure);
    fireEvent.click(screen.getByTestId("seg-sub-alignment"));
    await screen.findByTestId("al-view");
  };
  const track = (v: number): HTMLElement => screen.getAllByTestId("al-track").find((x) => x.dataset["variant"] === String(v)) as HTMLElement;
  const max = (v: number): string => plain(screen.getAllByTestId("al-max").find((x) => x.dataset["variant"] === String(v))?.textContent);

  test("alignment_subtab_dash: by Period and AdaptationSet, each with its base, by number", async () => {
    covers("DASH.CHECK.06", "DASH.PERIOD.01");
    await open();
    const periods = await screen.findAllByTestId("al-period");
    expect(periods.map((p) => p.dataset["period"])).toEqual(["0", "1"]);
    expect(periods[0]).toHaveTextContent("Period[0] · p0");
    // Frise d'une Period : ses Representation, ses numéros ; rien d'une autre.
    const [p0, p1] = periods as [HTMLElement, HTMLElement];
    const ruler = (p: HTMLElement): string[] => within(p).getAllByTestId("al-ruler").map((r) => r.textContent ?? "");
    expect(ruler(p0)).toEqual(["1", "2", "3", "4", "5", "6"]);
    expect(ruler(p1)).toEqual(["1", "2", "3", "4", "5"]);
    expect(within(p0).getAllByTestId("al-track").map((x) => x.dataset["variant"])).toEqual(["0", "1", "2"]);
    expect(within(p0).getAllByTestId("al-cell")).toHaveLength(18);
    expect(within(p1).getAllByTestId("al-cell")).toHaveLength(10);
    // Nom de la Representation, base de chaque AdaptationSet.
    expect(track(0)).toHaveTextContent("v1080");
    expect(track(3)).toHaveTextContent("v1080-b");
    expect(screen.getAllByTestId("al-track").filter((x) => x.dataset["base"] !== undefined).map((x) => x.dataset["variant"])).toEqual(["0", "3"]);
    expect([0, 1, 2, 3, 4].map(max)).toEqual(["—", "+80 ms · 4", "aligné", "—", "aligné"]);
    const out = screen.getAllByTestId("al-cell").filter((c) => c.dataset["out"] !== undefined);
    expect(out.map((c) => plain(c.getAttribute("aria-label")))).toEqual([
      "Segment 4, v720 : +80 ms par rapport à la Representation de base (v1080), hors de la tolérance (40 ms)",
    ]);
    expect(document.body.textContent ?? "").not.toMatch(/Séquence|variante de base/i);
    expect((screen.getByTestId("al-view").textContent ?? "").replace(/[\s\u00a0\u202f]/g, "")).not.toMatch(/429496/);
  });

  test("each AdaptationSet has its own rule and names its own segments", async () => {
    covers("DASH.CHECK.06");
    const { summary, alignment } = syntheticTwoSets();
    await open({ summary, alignment });
    await screen.findAllByTestId("al-period");
    // Une case par segment qui existe : trois par Representation du second.
    const tips = (v: number): string[] =>
      screen.getAllByTestId("al-cell").filter((c) => c.dataset["variant"] === String(v)).map((c) => plain(c.getAttribute("aria-label")));
    expect([0, 1, 2].map((v) => tips(v).length)).toEqual([6, 3, 3]);
    // Le segment 12 de la base existe, son début n'est pas mesuré.
    expect(tips(1)[2]).toBe("Segment 12, v720 : début non mesuré");
    // Numéro de la Representation elle-même, pas celui de sa base ni de l'autre AdaptationSet.
    expect(tips(2)[1]).toMatch(/^Segment 101, v540 : \+80 ms/);
    expect([0, 1, 2].map(max)).toEqual(["—", "—", "+80 ms · 101"]);
    // Une règle par AdaptationSet.
    const sets = screen.getAllByTestId("al-set");
    const ruler = (s: HTMLElement | undefined): (string | null)[] => within(s as HTMLElement).getAllByTestId("al-ruler").map((r) => r.textContent);
    expect(sets.map(ruler)).toEqual([
      ["1", "2", "3", "4", "5", "6"],
      ["10", "11", "12"],
    ]);
  });

  test("an unreadable index is said of its Representation", async () => {
    covers("DASH.CHECK.06", "DASH.SEG.04");
    const page = syntheticDashAlignment();
    const first = page.rows.filter((r) => r.period === 0);
    const summary = syntheticDashSummary();
    summary.variants[3] = { ...summary.variants[3], dash: { ...summary.variants[3]?.dash, index_failed: true, segments: null } } as (typeof summary.variants)[number];
    await open({ alignment: { ...page, rows: first, total: first.length }, summary });
    await waitFor(() => expect(screen.getAllByTestId("al-other")[0]).toHaveTextContent("v1080-b — index illisible"));
  });

  test("a Representation alone in its AdaptationSet is compared to nothing", async () => {
    covers("DASH.CHECK.06");
    const page = syntheticDashAlignment();
    // Deux AdaptationSet d'une Representation.
    const alone: AlignmentPage = { ...page, bases: [0, 1, 2, 3, 4], rows: page.rows.map((r) => ({ ...r, out_of_tolerance: r.out_of_tolerance.map(() => false) })) };
    await open({ alignment: alone });
    await screen.findAllByTestId("al-period");
    expect([0, 1, 2, 3, 4].map(max)).toEqual(["—", "—", "—", "—", "—"]);
    expect(screen.queryByTestId("al-base-mark")).toBeNull();
    expect(screen.getByTestId("al-view")).not.toHaveTextContent("aligné");
    expect(screen.getByTestId("al-summary")).toHaveTextContent(/^rien à comparer$/);
  });

  test("without a measured base nothing is « aligné »", async () => {
    covers("DASH.CHECK.06");
    const page = syntheticDashAlignment();
    const rows = page.rows.map((r) => ({ ...r, offsets_ms: r.offsets_ms.map(() => null), out_of_tolerance: r.out_of_tolerance.map(() => false) }));
    await open({ alignment: { ...page, rows } });
    await screen.findAllByTestId("al-period");
    expect([0, 1, 2, 3, 4].map(max)).toEqual(["—", "non mesuré", "non mesuré", "—", "non mesuré"]);
  });

  test("a Representation not measured is never « aligné »", async () => {
    covers("DASH.CHECK.06", "DASH.SEG.04");
    const page = syntheticDashAlignment();
    const first = page.rows.filter((r) => r.period === 0);
    const summary = syntheticDashSummary();
    summary.variants[3] = { ...summary.variants[3], dash: { ...summary.variants[3]?.dash, index_pending: true } } as (typeof summary.variants)[number];
    summary.variants[4] = { ...summary.variants[4], error: "404" } as (typeof summary.variants)[number];
    await open({ alignment: { ...page, rows: first, total: first.length }, summary });
    await waitFor(() => expect(screen.getAllByTestId("al-other")).toHaveLength(2));
    const [a, b] = screen.getAllByTestId("al-other");
    expect(a).toHaveTextContent("v1080-b — segments à lire");
    expect(b).toHaveTextContent("v720-b — Representation injoignable");
  });
});
