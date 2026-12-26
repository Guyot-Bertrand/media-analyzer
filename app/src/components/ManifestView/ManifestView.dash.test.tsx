// Vue Manifeste d'un MPD (UI.DASH.MANIFEST.01) : texte reçu exact et numéroté, éléments repliables,
// segments calculés de la Representation choisie par pages, renvoi du rapport sur un élément.
import type { ComputedPage, ComputedSegmentsRequest, DashRepInfo, LineCounts, ManifestText, StructureNode } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { computedPage, mpdLine, syntheticDashSummary, syntheticDashTree, syntheticMpdSource, syntheticMpdText, type DashOptions } from "../../test/fixtures/syntheticDash";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { App } from "../../App";
import { ManifestView } from "./ManifestView";
import { mpdRows, placeAt, rowAtPlace, wrapOf, type MpdRow } from "./mpd";
import { XmlLexer, type XmlKind } from "./xml";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

// Découpe du texte en lignes affichées : la vraie, chaque appel noté.
vi.mock("./mpd", async (original) => {
  const real = await original<typeof import("./mpd")>();
  return { ...real, mpdRows: vi.fn(real.mpdRows) };
});

/** Hauteur visible simulée de la liste : 40 lignes de 22 px, sauf dans un test qui la réduit. */
const VIEWPORT = 880;
let viewport = VIEWPORT;
/** Lignes montées au plus : celles de la vue et une de marge. */
const MOUNTED = 41;

let restore: (() => void) | null = null;
beforeEach(() => {
  viewport = VIEWPORT;
  vi.mocked(mpdRows).mockClear();
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? viewport : 0;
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
  vi.unstubAllGlobals();
});

const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };
const MASTER = { type: "master" as const };
const SOURCE = syntheticMpdSource();
const TIMELINE = mpdLine(SOURCE, "<SegmentTimeline>");
const TIMELINE_720 = mpdLine(SOURCE, "<SegmentTimeline>", 1);

const tree = (o: DashOptions = {}): StructureNode => syntheticDashTree({ live: false, analyzed: 0, ...o }).root;

type Pages = (r: ComputedSegmentsRequest) => ComputedPage | Promise<ComputedPage>;
const pages: Pages = (r) =>
  r.rendition != null
    ? computedPage(r, { anchor_line: TIMELINE_720, total: 7, rep: "a-fra" })
    : r.variant === 0 ? computedPage(r, { anchor_line: TIMELINE, total: 1800 }) : computedPage(r, { anchor_line: TIMELINE_720, total: 1800, rep: "v720" });

/** Compteurs que porte le texte lui-même. */
const countsOf = (text: ManifestText): LineCounts[] =>
  text.lines.flatMap((x, i) => (x.errors + x.warnings + x.infos === 0 ? [] : [{ line: i + 1, errors: x.errors, warnings: x.warnings, infos: x.infos }]));

/** Moteur : le MPD, ses messages par ligne, et les pages de segments calculés (au plus 100, comme le vrai). */
function engine(text: ManifestText = syntheticMpdText(SOURCE), computed: Pages = pages): FakeTransport {
  return new FakeTransport()
    .on("manifest_text", (r) =>
      r.playlist.type === "master" ? { type: "ready", session: r.session, value: text } : ({ type: "invalid_request", field: "playlist" } as never),
    )
    .on("manifest_counts", (r) => ({ type: "ready", session: r.session, value: { lines: countsOf(text) } }))
    .on("computed_segments", async (r) => {
      if (r.count > 100) return { type: "invalid_request", field: "count" } as never;
      return { type: "ready" as const, session: r.session, value: await computed(r) };
    });
}

const lines = (): HTMLElement[] => screen.queryAllByTestId("mf-line");
const lineEl = (n: number): HTMLElement => {
  const el = lines().find((l) => l.dataset["line"] === String(n));
  if (el === undefined) throw new Error(`ligne ${n} non montrée`);
  return el;
};
const computed = (): HTMLElement[] => screen.queryAllByTestId("mf-computed");
const src = (el: HTMLElement): string => within(el).getByTestId("mf-text").textContent ?? "";
const shown = (): string => lines().map(src).join("\n");
const numbers = (): string[] => lines().map((l) => within(l).getByTestId("mf-no").textContent ?? "");
const grid = (): HTMLElement => screen.getByTestId("mf-text-area");
const active = (): HTMLElement | null => document.getElementById(grid().getAttribute("aria-activedescendant") ?? "");
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
const requests = (t: FakeTransport): ComputedSegmentsRequest[] =>
  t.calls.filter((c) => c.method === "computed_segments").map((c) => c.request as ComputedSegmentsRequest);
const called = (t: FakeTransport, method: string): number => t.calls.filter((c) => c.method === method).length;
const scrollTop = (): number => screen.getByTestId("mf-scroller").scrollTop;
/** Le rapport a de nouveaux compteurs (jusqu'à dix fois par seconde pendant un contrôle). */
const reported = (t: FakeTransport, errors: number): void =>
  act(() => t.emit({ type: "report_counts", session: 1, counts: { errors, warnings: 0, infos: 0, muted: 0, runs: [0] } }));
const settle = (): Promise<void> => act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
const key = (k: string): void => void fireEvent.keyDown(grid(), { key: k });
const uncheck = (): void => void fireEvent.click(screen.getByRole("checkbox", { name: "Afficher les segments calculés" }));

describe("manifest view of an MPD", () => {
  test("mpd_shown_byte_for_byte", async () => {
    covers("UI.DASH.MANIFEST.01");
    const text = syntheticMpdText(SOURCE, { 5: { errors: 1, warnings: 2 } });
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(text), state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    uncheck();
    expect(shown()).toBe(SOURCE);
    expect(numbers()).toEqual(SOURCE.split("\n").map((_, i) => String(i + 1)));
    // Coloration : balise, attribut, valeur, y compris sur les lignes qui suivent celle de la balise.
    expect(within(lineEl(2)).getByText("<MPD")).toHaveClass("mf-tok-tag");
    expect(within(lineEl(3)).getByText("profiles")).toHaveClass("mf-tok-attr");
    expect(within(lineEl(3)).getByText('"urn:mpeg:dash:profile:isoff-live:2011"')).toHaveClass("mf-tok-value");
    // Messages en marge : leur nombre, et le rapport filtré sur la ligne.
    expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("3");
    // Le MPD seul : rien à choisir, et son nom de fichier plutôt que « Maître ».
    expect(screen.queryAllByRole("radio")).toEqual([]);
    expect(screen.getByTestId("mf-file")).toHaveTextContent("one_program.ts");
    expect(screen.queryByText("Maître")).toBeNull();
  });

  test("computed_first_page_bounded", async () => {
    covers("UI.DASH.MANIFEST.01");
    const transport = engine();
    renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    // Sous la ligne du SegmentTimeline : l'en-tête, puis les segments, sans numéro et marqués « C ».
    const block = screen.getByTestId("mf-block");
    expect(lineEl(TIMELINE).nextElementSibling).toBe(block);
    expect(block.nextElementSibling).toBe(computed()[0]);
    expect(plain(block.textContent)).toContain("v1080 · 6 Mb/s · 1 800 segments calculés");
    const first = computed()[0] as HTMLElement;
    expect(within(first).getByTestId("mf-no")).toHaveTextContent("");
    expect(within(first).getByRole("img", { name: "calculé" })).toHaveTextContent("C");
    expect(first).toHaveClass("mf-comp");
    expect(plain(first.textContent)).toContain("https://user:secret@demo-host/vod/seg-v1080-0.m4s");
    expect(plain((computed()[1] as HTMLElement).textContent)).toContain("$Number$ 2$Time$ 2560000:00:02.0002,000 s");
    // Une page : 100 rangs demandés, une seule requête, et rien de plus au-delà.
    expect(requests(transport)).toEqual([{ session: 1, variant: 0, from: 0, count: 100 }]);
    const source = SOURCE.split("\n").length;
    expect(grid()).toHaveAttribute("aria-rowcount", String(source + 1 + 100 + 1));
    expect(lines().length + computed().length).toBeLessThanOrEqual(MOUNTED);
    act(() => grid().focus());
    for (let k = 0; k < 4; k++) {
      key("PageDown");
      expect(computed().length).toBeLessThanOrEqual(MOUNTED);
      expect(computed().every((el) => Number(el.dataset["rank"]) < 100)).toBe(true);
    }
    expect(requests(transport)).toHaveLength(1);
  });

  test("the next page comes on demand, up to the last, ranks without URL left out", async () => {
    covers("UI.DASH.MANIFEST.01");
    const transport = engine(undefined, (r) => computedPage(r, { anchor_line: TIMELINE, total: 250, skip: (k) => k === 1 || (k >= 60 && k < 100) || k === 249 }));
    renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    expect(computed().slice(0, 2).map((c) => c.dataset["rank"])).toEqual(["0", "2"]);
    act(() => grid().focus());
    const source = SOURCE.split("\n").length;
    // Page de 59 lignes pour 100 rangs : il en reste 150, pas 191, et la page n'est pas prise pour la dernière.
    const toMore = async (label: string): Promise<void> => {
      key("End");
      for (let k = 0; k < source && active()?.dataset["testid"] !== "mf-more"; k++) key("ArrowUp");
      expect(plain(active()?.textContent)).toContain(label);
      key("Enter");
      await waitFor(() => expect(active()?.dataset["testid"]).not.toBe("mf-more"));
    };
    await toMore("150 de plus — afficher la suite");
    // La première ligne de la suite prend la place et le focus.
    expect(active()).toHaveAttribute("data-rank", "100");
    expect(grid()).toHaveFocus();
    await toMore("50 de plus — afficher la suite");
    expect(requests(transport).map((r) => r.from)).toEqual([0, 100, 200]);
    expect(grid()).toHaveAttribute("aria-rowcount", String(source + 1 + 59 + 100 + 49));
    key("End");
    expect(screen.queryByTestId("mf-more")).toBeNull();
  }, 20_000); // Une centaine de touches : plusieurs secondes sur une machine occupée.

  test("unchecked_shows_original_only", async () => {
    covers("UI.DASH.MANIFEST.01");
    const writeText = vi.fn<(text: string) => Promise<void>>(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    const transport = engine();
    renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    const box = screen.getByRole("checkbox", { name: "Afficher les segments calculés" });
    expect(box).toBeChecked();
    // Copier : le texte reçu, segments calculés affichés ou non.
    fireEvent.click(screen.getByTestId("mf-copy"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(SOURCE));
    fireEvent.click(box);
    expect(computed()).toEqual([]);
    expect(screen.queryByTestId("mf-block")).toBeNull();
    expect(shown()).toBe(SOURCE);
    fireEvent.click(box);
    expect(computed().length).toBeGreaterThan(0);
    expect(requests(transport)).toHaveLength(1);
  });

  test("fold_element", async () => {
    covers("UI.DASH.MANIFEST.01");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    const period = mpdLine(SOURCE, "<Period");
    const end = mpdLine(SOURCE, "</Period>");
    expect(lineEl(period)).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(within(lineEl(period)).getByTestId("mf-fold"));
    // Tout le bloc part, segments calculés compris ; la ligne dit ce qui la ferme.
    expect(lineEl(period)).toHaveAttribute("aria-expanded", "false");
    expect(numbers().map(Number)).toEqual(SOURCE.split("\n").map((_, i) => i + 1).filter((n) => n <= period || n > end));
    expect(computed()).toEqual([]);
    expect(screen.queryByTestId("mf-block")).toBeNull();
    expect(within(lineEl(period)).getByTestId("mf-folded")).toHaveTextContent("… </Period>");
    expect(src(lineEl(period))).toBe(SOURCE.split("\n")[period - 1]);
    // Au clavier, sur la ligne active, focus gardé.
    expect(active()).toBe(lineEl(period));
    key("ArrowRight");
    expect(lineEl(period)).toHaveAttribute("aria-expanded", "true");
    expect(computed().length).toBeGreaterThan(0);
    key("ArrowLeft");
    expect(lineEl(period)).toHaveAttribute("aria-expanded", "false");
    expect(grid()).toHaveFocus();
    // Une ligne sans bloc n'offre aucun repli.
    expect(lineEl(1)).not.toHaveAttribute("aria-expanded");
    expect(within(lineEl(1)).queryByTestId("mf-fold")).toBeNull();
  });

  test("a line that also opens the next element stays shown when the first is folded", async () => {
    covers("UI.DASH.MANIFEST.01");
    const source = ["<MPD>", '<Period id="a">', "<X/>", '</Period><Period id="b">', "<Y/>", "</Period>", "</MPD>"].join("\n");
    const text = syntheticMpdText(source, { 2: { path: "Period[0]", fold_end: 4 }, 4: { path: "Period[1]", fold_end: 6 } });
    renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(text), state: READY });
    await waitFor(() => expect(lines()).toHaveLength(7));
    fireEvent.click(within(lineEl(2)).getByTestId("mf-fold"));
    expect(numbers()).toEqual(["1", "2", "4", "5", "6", "7"]);
    fireEvent.click(within(lineEl(4)).getByTestId("mf-fold"));
    expect(numbers()).toEqual(["1", "2", "4", "7"]);
  });

  test("the last line of a folded element stays shown when it holds anything but the end of that element", async () => {
    covers("UI.DASH.MANIFEST.01");
    // Le moteur ne situe ni `S` ni `SegmentURL` : ces lignes n'ont pas de `path`.
    const at = async (end: string): Promise<string[]> => {
      const source = ["<MPD>", "<SegmentTimeline>", '<S d="1"/>', end, "</MPD>"].join("\n");
      const text = syntheticMpdText(source, { 2: { path: "x", fold_end: 4 }, 1: { fold_end: null } });
      const { unmount } = renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(text), state: READY });
      await waitFor(() => expect(lines()).toHaveLength(5));
      fireEvent.click(within(lineEl(2)).getByTestId("mf-fold"));
      const left = numbers();
      unmount();
      return left;
    };
    expect(await at('</SegmentTimeline><S d="2"/>')).toEqual(["1", "2", "4", "5"]);
    expect(await at("</SegmentTimeline> <!-- suite -->")).toEqual(["1", "2", "4", "5"]);
    expect(await at('<S d="2"/></SegmentTimeline>')).toEqual(["1", "2", "4", "5"]);
    expect(await at("  </SegmentTimeline >  ")).toEqual(["1", "2", "5"]);
  });

  test("report_path_navigates_to_element", async () => {
    covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
    const second = mpdLine(SOURCE, "<Period", 1);
    const rep = mpdLine(SOURCE, '<Representation id="v1080-b"');
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    act(() => grid().focus());
    key("End");
    // La Representation, son AdaptationSet et sa Period repliés.
    for (const at of [rep, rep - 1, second]) {
      for (let k = 0; k < 40 && active()?.dataset["line"] !== String(at); k++) key("ArrowUp");
      key("ArrowLeft");
    }
    key("Home");
    expect(lines().some((l) => l.dataset["line"] === String(rep))).toBe(false);
    act(() => store.getState().showManifest(MASTER, rep, "Period[1]/AdaptationSet[0]/Representation[v1080-b]@codecs"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", String(rep)));
    // Déplié lui aussi : son contenu suit.
    expect(active()).toHaveAttribute("aria-expanded", "true");
    expect(lineEl(rep + 1)).toBeInTheDocument();
    // La Representation choisie n'a pas changé.
    key("Home");
    expect(screen.queryByText(/v1080-b · /)).toBeNull();
    // Même demande après un repli : de nouveau servie.
    act(() => store.getState().showManifest(MASTER, second, "Period[1]"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", String(second)));
  });

  test("the Representation chosen in the tree has its own segments, a late page of the previous one is dropped", async () => {
    covers("UI.DASH.MANIFEST.01");
    const late: ((p: ComputedPage) => void)[] = [];
    const transport = engine(undefined, (r) => (r.variant === 0 ? new Promise((resolve) => late.push(resolve)) : pages(r)));
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(late).toHaveLength(1));
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    await act(async () => {
      late[0]?.(computedPage({ from: 0, count: 100 }, { anchor_line: TIMELINE, total: 1800 }));
      await Promise.resolve();
    });
    expect(computed().length).toBeGreaterThan(0);
    expect(lineEl(TIMELINE_720).nextElementSibling).toBe(screen.getByTestId("mf-block"));
    expect(plain(screen.getByTestId("mf-block").textContent)).toContain("v720 · 3 Mb/s");
    expect(computed().every((c) => (c.textContent ?? "").includes("seg-v720-"))).toBe(true);
    // Un message du rapport mène ailleurs dans le texte, la Representation choisie reste.
    act(() => store.getState().showManifest(MASTER, 3, "MPD@profiles"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", "3"));
    expect(plain(screen.getByTestId("mf-block").textContent)).toContain("v720 · 3 Mb/s");
    expect(computed().length).toBeGreaterThan(0);
    expect(computed().every((c) => (c.textContent ?? "").includes("seg-v720-"))).toBe(true);
  });

  test("nothing computed: neither block nor checkbox; an index not read yet says so; nothing chosen says what to do", async () => {
    covers("UI.DASH.MANIFEST.01");
    const none: Pages = () => ({ anchor_line: 0, total: 0, capped: false, rows: [] });
    const show = async (o: DashOptions, c: Pages = none): Promise<{ transport: FakeTransport; unmount: () => void }> => {
      const transport = engine(undefined, c);
      const { unmount } = renderWithApp(<ManifestView manifest={tree(o)} />, { transport, state: READY });
      await waitFor(() => expect(lines().length).toBeGreaterThan(0));
      await act(() => Promise.resolve());
      expect(screen.queryByTestId("mf-block")).toBeNull();
      expect(screen.queryByTestId("mf-show-computed")).toBeNull();
      return { transport, unmount };
    };
    const rep = (over: Partial<DashRepInfo>): DashOptions => ({ rep: over });
    // SegmentBase, BaseURL seule : rien à dire.
    let view = await show(rep({ origin: "listed" }));
    expect(requests(view.transport)).toEqual([]);
    expect(screen.queryByTestId("mf-computed-note")).toBeNull();
    view.unmount();
    // SegmentTemplate dont le moteur ne calcule rien.
    view = await show({});
    expect(screen.queryByTestId("mf-computed-note")).toBeNull();
    view.unmount();
    for (const origin of ["listed", "computed"] as const) {
      view = await show(rep({ origin, index_pending: true, segments: null }));
      expect(requests(view.transport)).toEqual([]);
      expect(screen.getByTestId("mf-computed-note")).toHaveTextContent("v1080 · 6 Mb/s · segments à lire");
      view.unmount();
    }
    view = await show({ analyzed: null });
    expect(plain(screen.getByTestId("mf-computed-note").textContent)).toBe("Segments calculés : choisir une Representation dans l'arbre");
    view.unmount();
    await show({ analyzed: null, rep: { origin: "listed" } });
    expect(screen.queryByTestId("mf-computed-note")).toBeNull();
  });

  test("a live MPD: segments of the window, at the instants the engine gives; the bound of the calculation is said", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.SEG.07");
    const transport = engine(undefined, (r) => computedPage(r, { anchor_line: TIMELINE, total: 200_000, capped: true, start: 3600.5 }));
    renderWithApp(<ManifestView manifest={tree({ live: true })} />, { transport, state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    expect(plain(screen.getByTestId("mf-block").textContent)).toContain("200 000 segments calculés dans la fenêtre · calcul arrêté à cette borne");
    expect(computed()[0]).toHaveTextContent("01:00:00.500");
  });

  test("a page that fails says so and can be asked again; the text stays", async () => {
    covers("UI.DASH.MANIFEST.01");
    let refuse = true;
    const transport = engine().on("computed_segments", async (r) =>
      refuse ? ({ type: "invalid_request", field: "variant" } as never) : { type: "ready" as const, session: r.session, value: await pages(r) },
    );
    renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    const alert = await screen.findByRole("alert");
    expect(lines().length).toBeGreaterThan(0);
    refuse = false;
    fireEvent.click(within(alert).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("the markup of the MPD is text, never elements of the page", async () => {
    covers("UI.DASH.MANIFEST.01");
    const source = ["<MPD>", '<BaseURL><img src=x onerror="window.pwned=1">&lt;b&gt;</BaseURL>', "<!-- <script>window.pwned=1</script> -->", "</MPD>"].join("\n");
    renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(syntheticMpdText(source)), state: READY });
    await waitFor(() => expect(lines()).toHaveLength(4));
    expect(shown()).toBe(source);
    expect(grid().querySelector("img, script, b")).toBeNull();
    expect(within(lineEl(3)).getByText("<!-- <script>window.pwned=1</script> -->")).toHaveClass("mf-tok-comment");
  });

  test("an MPD on one very long line is wrapped, exact, and a report message lands on its element", async () => {
    covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
    const reps = Array.from({ length: 20_000 }, (_, i) => `<Representation id="r${i}" bandwidth="${i}"/>`);
    const head = '<MPD><Period id="p0"><AdaptationSet>';
    const source = `${head}${reps.join("")}</AdaptationSet></Period></MPD>`;
    const wanted = "Period[0]/AdaptationSet[0]/Representation[r15000]";
    const column = source.indexOf('<Representation id="r15000"');
    const text = syntheticMpdText(source, {
      1: { path: "MPD", elements: [{ path: "MPD", column: 0 }, { path: "Period[0]", column: 5 }, { path: wanted, column }], errors: 1 },
    });
    const { store } = renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(text), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(1));
    // Peu de lignes montées, aucune très longue ; mises bout à bout, le début exact du texte.
    expect(lines().length).toBeLessThanOrEqual(MOUNTED);
    const mounted = lines().map(src);
    expect(Math.max(...mounted.map((m) => m.length))).toBeLessThan(400);
    expect(source.startsWith(mounted.join(""))).toBe(true);
    // Un numéro et une marge pour toute la ligne.
    expect(numbers().filter((n) => n !== "")).toEqual(["1"]);
    expect(screen.getAllByTestId("mf-count")).toHaveLength(1);
    act(() => store.getState().showManifest(MASTER, 1, `${wanted}@codecs`));
    await waitFor(() => expect(active()).not.toBeNull());
    const from = Number(active()?.dataset["from"]);
    const here = src(active() as HTMLElement);
    expect(from).toBeLessThanOrEqual(column);
    expect(from + here.length).toBeGreaterThan(column);
    expect(source.slice(from, from + here.length)).toBe(here);
    // Colorée comme au début, si loin que soit la ligne.
    let at = from;
    const token = [...within(active() as HTMLElement).getByTestId("mf-text").children].find((c) => (at += (c.textContent ?? "").length) > column);
    expect(token).toHaveClass("mf-tok-tag");
  });

  test("the text is cut into rows only once the width is known, into no more rows than it needs", async () => {
    covers("UI.DASH.MANIFEST.01");
    const source = `<MPD>${'<S t="0" d="1"/>'.repeat(20_000)}</MPD>`;
    renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(syntheticMpdText(source)), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(1));
    // Largeur d'une vue sans mise en page (jsdom) : 160 caractères.
    const width = src(lines()[0] as HTMLElement).length;
    expect(width).toBe(160);
    const cuts = vi.mocked(mpdRows).mock.calls.map(([, , cols], i) => ({ cols, rows: (vi.mocked(mpdRows).mock.results[i]?.value as unknown[]).length }));
    expect(cuts.filter((c) => c.cols !== width)).toEqual([]);
    expect(Math.max(...cuts.map((c) => c.rows))).toBe(Math.ceil(source.length / width));
    expect(wrapOf(source, width)).toHaveLength(Math.ceil(source.length / width) + 1);
  });

  test("a burst of report counters neither drops nor repeats a slow read of the text; only the margin follows", async () => {
    covers("UI.DASH.MANIFEST.01");
    const text = syntheticMpdText(SOURCE);
    const slow: (() => void)[] = [];
    let errors = 0;
    const transport = engine(text)
      .on("manifest_text", (r) => new Promise((resolve) => slow.push(() => resolve({ type: "ready", session: r.session, value: text }))))
      .on("manifest_counts", (r) => ({ type: "ready", session: r.session, value: { lines: errors === 0 ? [] : [{ line: 5, errors, warnings: 0, infos: 0 }] } }));
    renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(slow).toHaveLength(1));
    for (errors = 1; errors < 30; errors++) reported(transport, errors);
    expect(called(transport, "manifest_text")).toBe(1);
    // La première lecture, celle d'avant la rafale, s'affiche.
    await act(async () => {
      slow[0]?.();
      await Promise.resolve();
    });
    await waitFor(() => expect(shown()).toContain("<BaseURL>"));
    errors = 42;
    reported(transport, errors);
    await waitFor(() => expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("42"));
    expect(screen.getByTestId("mf-total-err")).toHaveTextContent("42");
    expect(called(transport, "manifest_text")).toBe(1);
    // La rafale tient en peu de lectures des compteurs.
    expect(called(transport, "manifest_counts")).toBeLessThan(6);
    // Le texte n'est pas redécoupé pour un compteur.
    const cut = vi.mocked(mpdRows).mock.calls.length;
    errors = 43;
    reported(transport, errors);
    await waitFor(() => expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("43"));
    expect(vi.mocked(mpdRows).mock.calls.length).toBe(cut);
  });

  test("from one session to the next the margin keeps the last counters read, never the older ones of the text", async () => {
    covers("UI.DASH.MANIFEST.01");
    const text = syntheticMpdText(SOURCE);
    let hold = false;
    const transport = engine(text).on("manifest_counts", (r) =>
      hold ? new Promise(() => undefined) : { type: "ready", session: r.session, value: { lines: [{ line: 5, errors: 42, warnings: 0, infos: 0 }] } },
    );
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("42"));
    hold = true;
    act(() =>
      store.setState({
        variantRequest: { from: 1, origin: 1, variant: 1, session: 2, previous: null, kind: "analysis", action: "analyze" },
        sessionId: 2,
        session: syntheticReadySession(2),
      }),
    );
    await settle();
    expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("42");
    expect(screen.getByTestId("mf-total-err")).toHaveTextContent("42");
  });

  test("the block of the Representation chosen in the tree comes into view; nothing else scrolls", async () => {
    covers("UI.DASH.MANIFEST.01");
    viewport = 10 * 22;
    const transport = engine();
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(requests(transport)).toHaveLength(1));
    await settle();
    // Vue ouverte par son onglet : en haut.
    expect(scrollTop()).toBe(0);
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v720 · 3 Mb/s"));
    expect(active()).toBe(screen.getByTestId("mf-block"));
    expect(scrollTop()).toBeGreaterThan(0);
    // Ni un compteur, ni une autre page ne ramènent au bloc.
    key("Home");
    expect(scrollTop()).toBe(0);
    reported(transport, 3);
    await settle();
    expect(scrollTop()).toBe(0);
    // Même Representation choisie de nouveau, repliée entre-temps : dépliée et ramenée.
    const period = mpdLine(SOURCE, "<Period");
    fireEvent.click(within(lineEl(period)).getByTestId("mf-fold"));
    expect(screen.queryByTestId("mf-block")).toBeNull();
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    await waitFor(() => expect(active()).toBe(screen.getByTestId("mf-block")));
    // Le manifeste choisi dans l'arbre : bloc de la Representation analysée.
    act(() => store.getState().showManifest(MASTER, null));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v1080 · 6 Mb/s"));
    // Page suivante : la vue reste où la touche l'a laissée.
    for (let k = 0; k < 101; k++) key("ArrowDown");
    const before = scrollTop();
    expect(active()).toBe(screen.getByTestId("mf-more"));
    key("Enter");
    await waitFor(() => expect(active()).toHaveAttribute("data-rank", "100"));
    expect(scrollTop()).toBe(before);
  }, 20_000);

  test("segments unchecked or folded header: a choice in the tree does not fight the reader; a report message goes first", async () => {
    covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
    viewport = 10 * 22;
    const late: (() => void)[] = [];
    const transport = engine(undefined, (r) => (r.variant === 1 ? new Promise((resolve) => late.push(() => resolve(computedPage(r, { anchor_line: TIMELINE_720, total: 1800, rep: "v720" })))) : pages(r)));
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(screen.getByTestId("mf-show-computed")).toBeInTheDocument());
    // Representation choisie, sa page tarde ; un message du rapport mène ailleurs avant elle.
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    const last = mpdLine(SOURCE, "</MPD>");
    act(() => store.getState().showManifest(MASTER, last, "MPD"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", String(last)));
    await waitFor(() => expect(late).toHaveLength(1));
    await act(async () => {
      late[0]?.();
      await Promise.resolve();
    });
    await settle();
    expect(active()).toHaveAttribute("data-line", String(last));
    key("Home");
    uncheck();
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 0 }));
    await settle();
    // Déjà lue : rien n'est relu.
    expect(requests(transport)).toHaveLength(2);
    expect(scrollTop()).toBe(0);
    // Recochée : les segments reviennent, la vue ne bouge pas.
    uncheck();
    await settle();
    expect(scrollTop()).toBe(0);
  });

  test("the MPD chosen while nothing is analyzed: segments that come later do not scroll the view", async () => {
    covers("UI.DASH.MANIFEST.01");
    viewport = 10 * 22;
    const { store, rerender } = renderWithApp(<ManifestView manifest={tree({ analyzed: null })} />, { transport: engine(), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(1));
    act(() => store.getState().showManifest(MASTER, null));
    await settle();
    rerender(<ManifestView manifest={tree()} />);
    await waitFor(() => expect(screen.getByTestId("mf-show-computed")).toBeInTheDocument());
    await settle();
    await settle();
    expect(scrollTop()).toBe(0);
  });

  /** Bloc v720 choisi dans l'arbre ; chaque page demandée après `hold` attend `release` (ou `fail`). */
  async function v720() {
    viewport = 10 * 22;
    const held: { release: () => void; fail: () => void }[] = [];
    const gate = { hold: false };
    const transport = engine().on("computed_segments", async (r) => {
      const ok = { type: "ready" as const, session: r.session, value: await pages(r) };
      if (!gate.hold) return ok;
      return new Promise((resolve) => held.push({ release: () => resolve(ok), fail: () => resolve({ type: "invalid_request", field: "variant" } as never) }));
    });
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(requests(transport)).toHaveLength(1));
    await settle();
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    await waitFor(() => expect(active()).toBe(screen.getByTestId("mf-block")));
    act(() => grid().focus());
    return { store, transport, held, gate };
  }
  const answer = (f: (() => void) | undefined): Promise<void> => act(async () => {
    f?.();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  /** « Afficher la suite » amené en haut de la vue, depuis le bas. */
  const moreOnTop = (): void => {
    key("End");
    for (let k = 0; k < 60 && active()?.dataset["testid"] !== "mf-more"; k++) key("ArrowUp");
    expect(firstRow()).toBe(screen.getByTestId("mf-more"));
  };
  const firstRow = (): Element | null => screen.getByTestId("mf-scroller").querySelector('[role="row"]');
  const scrollTo = (top: number): void => {
    const el = screen.getByTestId("mf-scroller");
    el.scrollTop = top;
    fireEvent.scroll(el);
  };

  test.each(["keyboard", "mouse"])("the next page takes the place of a button at the top of the view (%s), late or after a failure", async (by) => {
    covers("UI.DASH.MANIFEST.01");
    const { transport, gate, held } = await v720();
    const press = (): void => (by === "mouse" ? void fireEvent.click(screen.getByTestId("mf-more")) : key("Enter"));
    moreOnTop();
    const top = scrollTop();
    press();
    await waitFor(() => expect(requests(transport).at(-1)).toMatchObject({ variant: 1, from: 100 }));
    await settle();
    expect(scrollTop()).toBe(top);
    expect(active()).toHaveAttribute("data-rank", "100");
    expect(firstRow()).toHaveAttribute("data-rank", "100");
    // Page suivante en erreur, puis relue : le bouton, puis la page, à la même place.
    gate.hold = true;
    moreOnTop();
    const second = scrollTop();
    press();
    await waitFor(() => expect(held).toHaveLength(1));
    await answer(held[0]?.fail);
    expect(scrollTop()).toBe(second);
    expect(firstRow()).toBe(screen.getByTestId("mf-more"));
    fireEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(held).toHaveLength(2));
    await answer(held[1]?.release);
    expect(scrollTop()).toBe(second);
    expect(firstRow()).toHaveAttribute("data-rank", "200");
    expect(active()).toHaveAttribute("data-rank", "200");
    // Page tardive : la vue reste où l'on est allé entre-temps.
    moreOnTop();
    press();
    await waitFor(() => expect(held).toHaveLength(3));
    scrollTo(second);
    await answer(held[2]?.release);
    expect(scrollTop()).toBe(second);
    expect(firstRow()).toHaveAttribute("data-rank", "200");
  }, 20_000);

  /**
   * Application entière, v1080 analysée, bloc v720 choisi dans l'arbre. Chaque demande d'analyse ouvre
   * une session (2, 3…) dont le test émet les événements dans l'ordre du moteur : `closed` de l'ancienne,
   * `opening`, puis `ready` ou `failed` ; l'arbre est relu par session, et peut tarder (`trees.hold`).
   */
  async function analysisShell() {
    viewport = 10 * 22;
    const held: (() => void)[] = [];
    const gate = { hold: false };
    const trees = { hold: false, late: [] as (() => void)[] };
    const analyzed = new Map<number, number | null>([[1, 0]]);
    const ready = new Set([1]);
    let last = 1;
    let current = 1;
    const transport = engine()
      .on("computed_segments", async (r) => {
        const ok = { type: "ready" as const, session: r.session, value: await pages(r) };
        return gate.hold ? new Promise((resolve) => held.push(() => resolve(ok))) : ok;
      })
      // Session en attente : l'arbre du manifeste, sans rien d'analysé.
      .on("structure", async (r) => {
        if (trees.hold && r.session > 1) await new Promise<void>((resolve) => trees.late.push(resolve));
        return {
          type: "ready",
          session: r.session,
          value: syntheticDashTree({ live: false, analyzed: ready.has(r.session) ? (analyzed.get(r.session) ?? null) : null }),
        };
      })
      .on("variants", (r) => ({ type: "ready", session: r.session, value: syntheticDashSummary({ analyzed: 99 }) }))
      .on("session", () => syntheticReadySession(last))
      .on("analyze_variant", (r) => {
        analyzed.set(++last, r.variant ?? null);
        return last;
      })
      .on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<App />, { transport, prefs: { hidden: { structure: false, data: true, report: true } }, state: READY });
    const settled = (f: () => void): Promise<void> =>
      act(async () => {
        f();
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    /** `opening` : précédé de `closed` de la session remplacée, chacun montré avant le suivant. */
    const emit = async (session: number, state: "opening" | "ready" | "failed"): Promise<void> => {
      if (state === "opening") {
        const old = current;
        await settled(() => transport.emit({ type: "session", session: old, state: "closed", error: null }));
        steps.at("closed");
        current = session;
      }
      if (state === "ready") ready.add(session);
      last = Math.max(last, session);
      await settled(() => transport.emit({ type: "session", session, state, error: state === "failed" ? ({ type: "io", message: "" } as never) : null }));
      steps.at(state);
    };
    /** Appelé après chaque événement montré. */
    const steps: { at: (state: string) => void } = { at: () => undefined };
    /** Analyse de `session` menée à `ready`, l'arbre rendu avant (`early`) ou après (`late`) lui. */
    const run = async (session: number, tree: "early" | "late"): Promise<void> => {
      trees.hold = tree === "late";
      await emit(session, "opening");
      await emit(session, "ready");
      trees.hold = false;
      await settled(() => trees.late.splice(0).forEach((f) => f()));
      steps.at("tree");
    };
    const node = (id: string): HTMLElement => {
      const el = screen.getAllByTestId("tree-row").find((x) => x.dataset["node"] === id);
      if (el === undefined) throw new Error(`nœud ${id} absent`);
      return el;
    };
    const tab = async (id: string): Promise<void> => {
      const el = await waitFor(() => {
        const found = document.getElementById(`tab-${id}`);
        if (found === null) throw new Error(`onglet ${id} absent`);
        return found;
      });
      fireEvent.click(el);
      await settle();
    };
    await waitFor(() => expect(node("variant:1")).toBeInTheDocument());
    await tab("manifest");
    await waitFor(() => expect(requests(transport)).toHaveLength(1));
    fireEvent.click(node("variant:1"));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v720"));
    act(() => grid().focus());
    const read = (): (number | undefined)[][] => requests(transport).map((r) => [r.session, r.variant, r.from]);
    return { store, transport, held, gate, emit, run, steps, tab, node, read };
  }
  /** Ce que l'utilisateur voit : première ligne, défilement, ligne active, replis, case. */
  const seen = (): unknown => ({
    first: [firstRow()?.getAttribute("data-rank"), firstRow()?.getAttribute("data-line")],
    top: scrollTop(),
    active: grid().getAttribute("aria-activedescendant")?.replace(/^mf-\d+-/, "") ?? null,
    folded: grid().getAttribute("aria-rowcount"),
    checked: screen.getByTestId<HTMLInputElement>("mf-show-computed").checked,
  });
  /** v1080 repliée plus haut, deuxième page lue, vue sur le segment 150 ; rend la vérification que rien n'a bougé. */
  async function atSegment150(): Promise<() => void> {
    key("Home");
    fireEvent.click(within(lineEl(TIMELINE)).getByTestId("mf-fold"));
    moreOnTop();
    key("Enter");
    await waitFor(() => expect(active()).toHaveAttribute("data-rank", "100"));
    scrollTo(scrollTop() + 50 * 22 + 7);
    expect(firstRow()).toHaveAttribute("data-rank", "150");
    fireEvent.click(computed()[3] as HTMLElement);
    const before = seen();
    return () => expect(seen()).toEqual(before);
  }
  const PAGES_READ = [[1, 0, 0], [1, 1, 0], [1, 1, 100]];

  test.each(["early", "late"] as const)("analyzing the Representation looked at leaves the view as it is, read once (tree %s)", async (tree) => {
    covers("UI.DASH.MANIFEST.01");
    const e = await analysisShell();
    const still = await atSegment150();
    const view = screen.getByTestId("mf-scroller");
    const tabs = document.querySelectorAll('.tabbar [role="tab"]').length;
    const at: string[] = [];
    e.steps.at = (state) => {
      at.push(state);
      // Ni la vue ni la barre d'onglets ne se vident, à aucune étape.
      expect(screen.getByTestId("mf-scroller")).toBe(view);
      expect(document.getElementById("tab-manifest")).toHaveAttribute("aria-selected", "true");
      expect(screen.queryByRole("alert")).toBeNull();
      still();
    };
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    still();
    await e.run(2, tree);
    expect(at).toEqual(["closed", "opening", "ready", "tree"]);
    await waitFor(() => expect(e.node("variant:1")).toHaveAttribute("aria-current", "true"));
    expect(document.querySelectorAll('.tabbar [role="tab"]')).toHaveLength(tabs);
    still();
    expect(e.read()).toEqual(PAGES_READ);
    // La suite se lit dans la session courante ; une Representation déjà lue revient sans être relue.
    moreOnTop();
    key("Enter");
    await waitFor(() => expect(e.read()).toEqual([...PAGES_READ, [2, 1, 200]]));
    fireEvent.click(e.node("variant:0"));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v1080"));
    expect(e.read()).toHaveLength(4);
  }, 20_000);

  test.each(["early", "late"] as const)("cancelling the analysis of the Representation looked at leaves the view as it is too (tree %s)", async (tree) => {
    covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
    const e = await analysisShell();
    const still = await atSegment150();
    const view = screen.getByTestId("mf-scroller");
    e.steps.at = () => {
      expect(screen.getByTestId("mf-scroller")).toBe(view);
      still();
    };
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    fireEvent.click(await screen.findByTestId("tree-analyze-cancel"));
    await e.run(3, tree);
    await waitFor(() => expect(e.node("variant:0")).toHaveAttribute("aria-current", "true"));
    still();
    expect(e.read()).toEqual(PAGES_READ);
  }, 20_000);

  test("a failed analysis, then the way back: the view is as it was left, nothing is read again", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
    const e = await analysisShell();
    const still = await atSegment150();
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    await e.emit(2, "failed");
    fireEvent.keyDown(await screen.findByRole("alertdialog"), { key: "Escape" });
    await settle();
    await e.run(3, "early");
    await e.tab("manifest");
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    still();
    expect(e.read()).toEqual(PAGES_READ);
  }, 20_000);

  test("a report message already shown is not replayed by an analysis or a return to the tab; a new one is shown", async () => {
    covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
    const e = await analysisShell();
    const period = mpdLine(SOURCE, "<Period");
    act(() => e.store.getState().showManifest(MASTER, period, "MPD/Period[0]"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", String(period)));
    const still = await atSegment150();
    e.steps.at = still;
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.run(2, "early");
    await e.tab("variants");
    await e.tab("manifest");
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    still();
    act(() => e.store.getState().showManifest(MASTER, period, "MPD/Period[0]"));
    await waitFor(() => expect(active()).toHaveAttribute("data-line", String(period)));
    expect(scrollTop()).toBeLessThan(period * 22);
  }, 20_000);

  test("back to the tab: same place, folds, active row and checkbox; a request made meanwhile wins", async () => {
    covers("UI.DASH.MANIFEST.01");
    const e = await analysisShell();
    const still = await atSegment150();
    await e.tab("variants");
    expect(screen.queryByTestId("mf-scroller")).toBeNull();
    await e.tab("manifest");
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    still();
    expect(e.read()).toEqual(PAGES_READ);
    // Vue plus haute au retour : la même première ligne.
    await e.tab("variants");
    viewport = 20 * 22;
    await e.tab("manifest");
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    expect(firstRow()).toHaveAttribute("data-rank", "150");
    viewport = 10 * 22;
    await e.tab("variants");
    await e.tab("manifest");
    // Page demandée puis onglet quitté avant sa réponse : elle est lue au retour, à la même place.
    moreOnTop();
    const button = scrollTop();
    e.gate.hold = true;
    key("Enter");
    await e.tab("variants");
    e.gate.hold = false;
    await e.tab("manifest");
    await waitFor(() => expect(firstRow()).toHaveAttribute("data-rank", "200"));
    expect(active()).toHaveAttribute("data-rank", "200");
    expect(scrollTop()).toBe(button);
    // Case décochée : elle le reste, la première ligne de texte aussi.
    fireEvent.click(screen.getByTestId("mf-show-computed"));
    scrollTo(5 * 22);
    const text = firstRow()?.getAttribute("data-line");
    await e.tab("variants");
    await e.tab("manifest");
    await waitFor(() => expect(lines().length).toBeGreaterThan(1));
    expect(computed()).toEqual([]);
    expect(screen.getByTestId("mf-show-computed")).not.toBeChecked();
    expect(firstRow()).toHaveAttribute("data-line", text);
    fireEvent.click(screen.getByTestId("mf-show-computed"));
    // Choix fait dans l'arbre pendant l'absence : son bloc.
    await e.tab("variants");
    fireEvent.click(e.node("variant:0"));
    await e.tab("manifest");
    await waitFor(() => expect(active()).toBe(screen.getByTestId("mf-block")));
    expect(plain(screen.getByTestId("mf-block").textContent)).toContain("v1080");
  }, 20_000);

  test("launching an analysis chooses the Representation: from Variantes, its block at the next arrival; from the keyboard, at once", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
    const e = await analysisShell();
    await atSegment150();
    await e.tab("variants");
    // Celle que la vue montrait déjà : son bloc aussi, l'onglet n'étant pas affiché.
    fireEvent.click(await waitFor(() => document.querySelector('[data-testid="vs-analyze"][data-variant="1"]') as HTMLElement));
    await e.run(2, "early");
    await e.tab("manifest");
    await waitFor(() => expect(active()).toBe(screen.getByTestId("mf-block")));
    expect(plain(screen.getByTestId("mf-block").textContent)).toContain("v720");
    // Une autre, au clavier dans l'arbre, sans clic sur sa ligne.
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "ArrowUp" });
    fireEvent.keyDown(screen.getByTestId("tree"), { key: "Enter" });
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v1080"));
    expect(active()).toBe(screen.getByTestId("mf-block"));
  }, 20_000);

  test("a page being read when the session changes is asked again to the new one, with no error; another MPD starts afresh", async () => {
    covers("UI.DASH.MANIFEST.01");
    const e = await analysisShell();
    moreOnTop();
    const button = scrollTop();
    e.gate.hold = true;
    key("Enter");
    await waitFor(() => expect(e.held).toHaveLength(1));
    e.steps.at = () => {
      expect(screen.queryByRole("alert")).toBeNull();
      expect(firstRow()).toBe(screen.getByTestId("mf-more"));
    };
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    await waitFor(() => expect(e.read()).toEqual([...PAGES_READ, [2, 1, 100]]));
    // Réponse de la session d'avant : ignorée. Celle de la nouvelle : à la place du bouton.
    await answer(e.held[0]);
    expect(firstRow()).toBe(screen.getByTestId("mf-more"));
    await e.emit(2, "ready");
    await answer(e.held[1]);
    expect(firstRow()).toHaveAttribute("data-rank", "100");
    expect(active()).toHaveAttribute("data-rank", "100");
    expect(scrollTop()).toBe(button);
    expect(e.read()).toHaveLength(4);
    // Session ouverte par l'utilisateur, sans demande d'analyse : ni choix, ni page, ni place gardés.
    e.steps.at = () => undefined;
    e.gate.hold = false;
    await e.emit(50, "opening");
    expect(e.store.getState().mpdView).toBeNull();
    await e.emit(50, "ready");
    await e.tab("manifest");
    await waitFor(() => expect(lines().length).toBeGreaterThan(1));
    expect(e.store.getState().manifestTarget).toBeNull();
    expect(scrollTop()).toBe(0);
    expect(screen.getByTestId("mf-computed-note")).toBeInTheDocument();
    fireEvent.click(e.node("variant:1"));
    await waitFor(() => expect(e.read().slice(4)).toEqual([[50, 1, 0]]));
  }, 20_000);

  test("the place kept is a line of the text or a segment, whatever the width", () => {
    covers("UI.DASH.MANIFEST.01");
    const text = syntheticMpdText(["<MPD>", `<!--${"x".repeat(500)}-->`, "<Period>", "</Period>", "</MPD>"].join("\n")).lines;
    const page = { anchor: 3, total: 7, capped: false, next: 100, rows: computedPage({ from: 0, count: 7 }, { anchor_line: 3, total: 7 }).rows };
    const cut = (cols: number, c: typeof page | null = page): MpdRow[] => mpdRows(text, new Set(), cols, c, true);
    const [wide, narrow] = [cut(200), cut(50)];
    const at = wide.findIndex((r) => r.type === "text" && r.at === 1 && r.from === 200);
    expect(narrow[rowAtPlace(narrow, placeAt(wide, at, 0.5))]).toMatchObject({ at: 1, from: 200 });
    // Un segment ; à défaut (segments retirés), la ligne de texte qui le précède.
    const seg = placeAt(wide, wide.findIndex((r) => r.type === "segment" && r.segment.rank === 4), 0);
    expect(narrow[rowAtPlace(narrow, seg)]).toMatchObject({ type: "segment", segment: { rank: 4 } });
    const none = cut(50, null);
    expect(none[rowAtPlace(none, seg)]).toMatchObject({ type: "text", at: 2 });
  });

  test("an index read after the Representation was chosen: its segments appear", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.SEG.04");
    const transport = engine();
    const { store, rerender } = renderWithApp(<ManifestView manifest={tree({ rep: { index_pending: true, segments: null } })} />, { transport, state: READY });
    act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant: 1 }));
    await waitFor(() => expect(plain(screen.getByTestId("mf-computed-note").textContent)).toContain("v720"));
    expect(requests(transport)).toHaveLength(0);
    rerender(<ManifestView manifest={tree()} />);
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v720"));
    expect(requests(transport)).toHaveLength(1);
  });

  test("nothing to compute when first asked: asked again from the start when the Representation is chosen again", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.SEG.04");
    let known = false;
    const transport = engine(undefined, (r) => (r.variant === 1 && !known ? computedPage(r, { anchor_line: 0, total: 0 }) : pages(r)));
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    const choose = (variant: number): void => act(() => store.getState().showManifest(MASTER, null, null, { type: "variant", variant }));
    choose(1);
    await waitFor(() => expect(requests(transport).at(-1)?.variant).toBe(1));
    await settle();
    expect(screen.queryByTestId("mf-block")).toBeNull();
    known = true;
    choose(0);
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v1080"));
    choose(1);
    await waitFor(() => expect(requests(transport).at(-1)).toMatchObject({ variant: 1, from: 0 }));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("v720"));
  });

  test("an audio Representation has its segments too; a text one says why it has none", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.SEG.02");
    const transport = engine();
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport, state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    act(() => store.getState().showManifest(MASTER, null, null, { type: "rendition", rendition: 0 }));
    await waitFor(() => expect(plain(screen.queryByTestId("mf-block")?.textContent)).toContain("a-fra · 128 kb/s · 7 segments calculés"));
    expect(requests(transport).at(-1)).toMatchObject({ rendition: 0, from: 0 });
    expect(computed()).toHaveLength(7);
    expect(computed()[0]).toHaveTextContent("seg-a-fra-0.m4s");
    expect(screen.queryByTestId("mf-computed-note")).toBeNull();
    act(() => store.getState().showManifest(MASTER, null, null, "other"));
    await waitFor(() => expect(screen.queryByTestId("mf-block")).toBeNull());
    expect(plain(screen.getByTestId("mf-computed-note").textContent)).toBe("Segments calculés : Representation vidéo ou audio seulement");
  });

  test("a click renders the view once", async () => {
    covers("UI.DASH.MANIFEST.01");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    await settle();
    act(() => grid().focus());
    const colored = vi.spyOn(XmlLexer.prototype, "tokens");
    fireEvent.click(lineEl(3));
    expect(active()).toBe(lineEl(3));
    expect(colored.mock.calls.length).toBe(lines().length);
    colored.mockRestore();
  });

  test("the copy tooltip of an MPD says what the copy is", async () => {
    covers("UI.DASH.MANIFEST.01");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    const tip = plain(screen.getByTestId("mf-copy").getAttribute("data-tip"));
    expect(tip).toContain("identifiants des URL compris");
    expect(tip).toContain("fins de ligne normalisées (LF)");
  });

  test("a copied selection is the original text: folded lines in, computed lines and numbers out", async () => {
    covers("UI.DASH.MANIFEST.01");
    renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(), state: READY });
    await waitFor(() => expect(computed().length).toBeGreaterThan(0));
    const all = SOURCE.split("\n");
    const copy = (a: number, from: number, b: number, to: number): string | null => {
      const point = (n: number, at: number): [Node, number] => {
        const walker = document.createTreeWalker(within(lineEl(n)).getByTestId("mf-text"), NodeFilter.SHOW_TEXT);
        let left = at;
        for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
          const size = node.textContent?.length ?? 0;
          if (left <= size) return [node, left];
          left -= size;
        }
        throw new Error("hors de la ligne");
      };
      document.getSelection()?.setBaseAndExtent(...point(a, from), ...point(b, to));
      const data = new Map<string, string>();
      fireEvent.copy(grid(), { clipboardData: { setData: (k: string, v: string) => data.set(k, v) } });
      return data.get("text/plain") ?? null;
    };
    const first = mpdLine(SOURCE, "<SegmentTemplate");
    fireEvent.click(within(lineEl(TIMELINE)).getByTestId("mf-fold"));
    fireEvent.click(within(lineEl(TIMELINE)).getByTestId("mf-fold"));
    // De part et d'autre du bloc « calculé » replié à son en-tête.
    fireEvent.click(screen.getByTestId("mf-block"));
    expect(computed()).toEqual([]);
    const last = mpdLine(SOURCE, "</SegmentTimeline>");
    const wanted = [all[first - 1]?.slice(4), ...all.slice(first, last - 1), all[last - 1]?.slice(0, 9)].join("\n");
    expect(copy(first, 4, last, 9)).toBe(wanted);
    // Même texte, le SegmentTimeline replié entre les deux bouts.
    const after = mpdLine(SOURCE, "</SegmentTemplate>");
    fireEvent.click(within(lineEl(TIMELINE)).getByTestId("mf-fold"));
    expect(copy(first, 0, after, 3)).toBe([...all.slice(first - 1, after - 1), all[after - 1]?.slice(0, 3)].join("\n"));
  });

  test("the margin counter filters the report on its line", async () => {
    covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
    const { store } = renderWithApp(<ManifestView manifest={tree()} />, { transport: engine(syntheticMpdText(SOURCE, { 5: { warnings: 1 } })), state: READY });
    await waitFor(() => expect(lines().length).toBeGreaterThan(0));
    fireEvent.click(within(lineEl(5)).getByTestId("mf-count"));
    expect(store.getState().reportLine?.pos).toEqual({ playlist: MASTER, line: 5 });
    expect(active()).toBe(lineEl(5));
    act(() => store.setState({ reportLine: null }));
    key("Enter");
    expect(store.getState().reportLine?.pos.line).toBe(5);
  });
});

describe("XML coloring", () => {
  const kinds = (lexer: XmlLexer, i: number, from: number, to: number): [string, XmlKind][] => lexer.tokens(i, from, to).map((t) => [t.text, t.kind]);

  test("follows a tag, a value, a comment and a CDATA section over lines, and gives back every character", () => {
    covers("UI.DASH.MANIFEST.01");
    const source = [
      '<?xml version="1.0"?>',
      "<a b='1 >",
      "2' c = \"x\"/><!-- <d",
      'e="f"> --><![CDATA[ <g> ]]]>',
      "t &amp; <ns:h/>é</a >",
      "<?p it's <x> ?><z>",
    ];
    const lexer = new XmlLexer(source);
    source.forEach((line, i) => expect(lexer.tokens(i, 0, line.length).map((t) => t.text).join("")).toBe(line));
    expect(kinds(lexer, 0, 0, 21)).toEqual([["<?xml", "tag"], [" ", "text"], ["version", "attr"], ["=", "punct"], ['"1.0"', "value"], ["?>", "tag"]]);
    expect(kinds(lexer, 1, 0, 9)).toEqual([["<a", "tag"], [" ", "text"], ["b", "attr"], ["=", "punct"], ["'1 >", "value"]]);
    expect(kinds(lexer, 2, 0, 19).at(0)).toEqual(["2'", "value"]);
    expect(kinds(lexer, 2, 0, 19).at(-1)).toEqual(["<!-- <d", "comment"]);
    expect(kinds(lexer, 3, 0, 10)).toEqual([['e="f"> -->', "comment"]]);
    expect(kinds(lexer, 4, 0, 21)).toEqual([["t &amp; ", "text"], ["<ns:h/>", "tag"], ["é", "text"], ["</a", "tag"], [" ", "text"], [">", "tag"]]);
    expect(kinds(lexer, 5, 15, 18)).toEqual([["<z>", "tag"]]);
    // Déclaration entre apostrophes, comme entre guillemets ; section CDATA : ses bornes, puis du texte.
    const quoted = new XmlLexer(["<?xml version='1.0' x=\"'\"?><a/>", "<a><![CDATA[ <b> ]] ]]>t</a>"]);
    expect(kinds(quoted, 0, 0, 34)).toEqual([
      ["<?xml", "tag"], [" ", "text"], ["version", "attr"], ["=", "punct"], ["'1.0'", "value"], [" ", "text"],
      ["x", "attr"], ["=", "punct"], ['"\'"', "value"], ["?><a/>", "tag"],
    ]);
    expect(kinds(quoted, 1, 0, 30)).toEqual([["<a>", "tag"], ["<![CDATA[", "comment"], [" <b> ]] ", "text"], ["]]>", "comment"], ["t", "text"], ["</a>", "tag"]]);
    // Même résultat pris en plein milieu, dans n'importe quel ordre.
    const cold = new XmlLexer(source);
    expect(kinds(cold, 4, 9, 14)).toEqual([["ns:h/", "tag"]]);
    expect(kinds(cold, 2, 0, 1)).toEqual([["2", "value"]]);
  });

  test("stays linear on hostile lines, read from their end", () => {
    covers("UI.DASH.MANIFEST.01");
    const size = 1 << 21;
    for (const line of ["<".repeat(size), `<a ${'b="'.repeat(size / 3)}`, `<!--${"-".repeat(size)}`, `<a ${"b=".repeat(size / 2)}`]) {
      const lexer = new XmlLexer([line]);
      const t0 = performance.now();
      for (let k = 0; k < 200; k++) {
        const from = line.length - 200 * (k + 1);
        expect(lexer.tokens(0, from, from + 200).map((t) => t.text).join("")).toBe(line.slice(from, from + 200));
      }
      // Garde large : un parcours repris du début à chaque lecture prendrait plus d'une minute.
      expect(performance.now() - t0).toBeLessThan(5000);
    }
  });
});
