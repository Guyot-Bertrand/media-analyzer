import { MAX_PAGE, type ReportGroup, type ReportPageRequest } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import type { RenderLocale } from "../../i18n/locale";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { syntheticReportEngine, syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { syntheticDashTree } from "../../test/fixtures/syntheticDash";
import { syntheticOttTree } from "../../test/fixtures/syntheticTree";
import { useTheme } from "../../theme";
import { renderWithApp } from "../../test/render";
import { MAX_SCROLL_PX } from "./pages";
import { ReportTable } from "./ReportTable";
import { filterReportByLine } from "./reveal";

/** Hauteur visible simulée de la liste (jsdom ne calcule aucune mise en page) : 20 lignes. */
const VIEWPORT = 440;

let restore: (() => void) | null = null;
beforeEach(() => {
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return this.dataset["testid"] === "report-scroller" ? VIEWPORT : 0;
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

const ready = { sessionId: 1, session: syntheticReadySession(1) };

function Localized({ locale }: { locale: RenderLocale }): JSX.Element {
  return (
    <I18nProvider locale={locale}>
      <ReportTable />
    </I18nProvider>
  );
}

const rows = (): HTMLElement[] => screen.queryAllByTestId("report-row");
const seqs = (): number[] => rows().map((r) => Number(r.dataset["seq"] ?? "-1"));
const pageRequests = (t: { calls: { method: string; request: unknown }[] }): ReportPageRequest[] =>
  t.calls.filter((c) => c.method === "report_page").map((c) => c.request as ReportPageRequest);

/** Décoche « Regrouper ». */
function ungroup(): void {
  fireEvent.click(screen.getByTestId("report-group"));
}

function scrollTo(top: number): void {
  const scroller = screen.getByTestId("report-scroller");
  scroller.scrollTop = top;
  fireEvent.scroll(scroller);
}

/** Rapport sous la pose du thème et de la densité sur <html> (comme `App`). */
function Themed(): JSX.Element {
  useTheme();
  return <ReportTable />;
}

describe("report table", () => {
  test("density change resizes the report rows at once", async () => {
    // Hauteurs des deux densités, comme `tokens.css` et `global.css`.
    const sheet = document.createElement("style");
    sheet.textContent = ':root { --row-h: 22px; } :root[data-density="comfortable"] { --row-h: 28px; }';
    document.head.append(sheet);
    try {
      const { transport } = syntheticReportEngine({ total: 1_000 });
      const { store } = renderWithApp(<Themed />, { transport, state: ready });
      ungroup();
      await waitFor(() => expect(seqs()).toContain(1));
      const topOf = (seq: number): number =>
        Number.parseFloat(rows().find((r) => r.dataset["seq"] === String(seq))?.style.top ?? "NaN");
      expect(topOf(1) - topOf(0)).toBe(22);
      act(() => store.getState().updatePrefs({ density: "comfortable" }));
      await waitFor(() => expect(topOf(1) - topOf(0)).toBe(28));
      // Ligne active gardée visible avec la nouvelle hauteur.
      const grid = screen.getByTestId("report-table");
      const scroller = screen.getByTestId("report-scroller");
      for (let i = 0; i < 30; i++) fireEvent.keyDown(grid, { key: "ArrowDown" });
      const active = document.getElementById(grid.getAttribute("aria-activedescendant") ?? "");
      const top = Number.parseFloat(active?.style.top ?? "NaN");
      // La première flèche prend la ligne 0 : la 30e mène au rang 29.
      expect(top).toBe(29 * 28);
      expect(top + 28).toBeLessThanOrEqual(scroller.scrollTop + VIEWPORT);
      expect(top).toBeGreaterThanOrEqual(scroller.scrollTop);
    } finally {
      sheet.remove();
      delete document.documentElement.dataset["density"];
    }
  });

  test("five million rows keep the dom bounded and the last row reachable", async () => {
    covers("RPT.SCALE.01");
    const { transport } = syntheticReportEngine({ total: 5_000_000 });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    expect(rows().length).toBeLessThan(100);
    expect(screen.getByTestId("report-total")).toHaveTextContent(/5\s000\s000 messages/);
    // Défilement jusqu'à la fin : page alignée du dernier rang, dernière ligne rendue.
    scrollTo(MAX_SCROLL_PX - VIEWPORT);
    await waitFor(() => expect(seqs()).toContain(4_999_999));
    expect(pageRequests(transport).some((r) => r.from.type === "row" && r.from.row === 4_999_500)).toBe(true);
    expect(rows().length).toBeLessThan(100);
    expect(pageRequests(transport).every((r) => r.limit <= MAX_PAGE)).toBe(true);
  });

  test("end key reaches the last of five million rows", async () => {
    const { transport } = syntheticReportEngine({ total: 5_000_000 });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    const grid = screen.getByTestId("report-table");
    fireEvent.keyDown(grid, { key: "End" });
    await waitFor(() => expect(seqs()).toContain(4_999_999));
    const active = grid.getAttribute("aria-activedescendant") ?? "";
    expect(document.getElementById(active)).toHaveAttribute("data-seq", "4999999");
  });

  test("keyboard moves never cut the active row among five million", async () => {
    const { transport } = syntheticReportEngine({ total: 5_000_000 });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    const grid = screen.getByTestId("report-table");
    const scroller = screen.getByTestId("report-scroller");
    const activeInView = (): void => {
      const row = document.getElementById(grid.getAttribute("aria-activedescendant") ?? "");
      const top = Number.parseFloat(row?.style.top ?? "NaN");
      expect(top).toBeGreaterThanOrEqual(scroller.scrollTop);
      expect(top + 22).toBeLessThanOrEqual(scroller.scrollTop + VIEWPORT);
    };
    for (let i = 0; i < 30; i++) {
      fireEvent.keyDown(grid, { key: "ArrowDown" });
      activeInView();
    }
    for (let i = 0; i < 30; i++) {
      fireEvent.keyDown(grid, { key: "ArrowUp" });
      activeInView();
    }
  });

  test("a resized list brings the active row back into view", async () => {
    let viewport = VIEWPORT;
    const observers: (() => void)[] = [];
    const saved = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      constructor(private readonly cb: () => void) {}
      observe(): void {
        observers.push(this.cb);
      }
      unobserve(): void {}
      disconnect(): void {}
    } as unknown as typeof ResizeObserver;
    const height = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
    Object.defineProperty(HTMLElement.prototype, "clientHeight", {
      configurable: true,
      get(this: HTMLElement) {
        return this.dataset["testid"] === "report-scroller" ? viewport : 0;
      },
    });
    try {
      const { transport } = syntheticReportEngine({ total: 100 });
      renderWithApp(<ReportTable />, { transport, state: ready });
      ungroup();
      await waitFor(() => expect(seqs()).toContain(0));
      const grid = screen.getByTestId("report-table");
      const scroller = screen.getByTestId("report-scroller");
      for (let i = 0; i < 15; i++) fireEvent.keyDown(grid, { key: "ArrowDown" });
      expect(scroller.scrollTop).toBe(0);
      // Première flèche : première ligne ; la quinzième flèche rend active la ligne de rang 14.
      expect(document.getElementById(grid.getAttribute("aria-activedescendant") ?? "")).toHaveAttribute("data-seq", "14");
      // Vue réduite à dix lignes : la ligne active revient en bas de la vue.
      viewport = 220;
      act(() => observers.forEach((cb) => cb()));
      expect(scroller.scrollTop).toBe(15 * 22 - 220);
    } finally {
      globalThis.ResizeObserver = saved;
      if (height !== undefined) Object.defineProperty(HTMLElement.prototype, "clientHeight", height);
    }
  });

  test("fast scroll applies only the last page", async () => {
    const { transport, held } = syntheticReportEngine({ total: 100_000, hold: (from) => from > 0 });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    scrollTo(50_000 * 22);
    await waitFor(() => expect(held.map((h) => h.from)).toContain(50_000));
    scrollTo(90_000 * 22);
    await waitFor(() => expect(held.map((h) => h.from)).toContain(90_000));
    const late = held.find((h) => h.from === 50_000);
    const last = held.find((h) => h.from === 90_000);
    // La dernière page arrive d'abord, l'abandonnée ensuite : elle n'est jamais montrée.
    await act(async () => {
      last?.resolve();
      await Promise.resolve();
      late?.resolve([syntheticReportRow(90_000, { seq: 50_000 })]);
      await Promise.resolve();
    });
    await waitFor(() => expect(seqs()).toContain(90_000));
    expect(seqs().filter((s) => s >= 50_000 && s < 50_500)).toEqual([]);
    expect(seqs().every((s) => s >= 89_990 && s < 90_500)).toBe(true);
  });

  test("a short page is read again while the engine has more rows", async () => {
    let first = true;
    const { transport, held } = syntheticReportEngine({
      total: 3,
      hold: () => {
        const h = first;
        first = false;
        return h;
      },
    });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(held).toHaveLength(1));

    // Réponse courte : une ligne, alors que le moteur en compte trois.
    await act(async () => {
      held[0]?.resolve([syntheticReportRow(0)]);
      await Promise.resolve();
    });
    await waitFor(() => expect(seqs()).toEqual([0, 1, 2]));

    expect(pageRequests(transport).map((r) => r.limit)).toEqual([3, 3]);
  });

  test("a page in flight while the counts grow is finished then read again", async () => {
    let total = 3;
    let first = true;
    const { transport, held } = syntheticReportEngine({
      rowsOf: () => ({ count: total, row: (r) => syntheticReportRow(r) }),
      hold: () => {
        const h = first;
        first = false;
        return h;
      },
    });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(held).toHaveLength(1));
    total = 5;
    act(() =>
      transport.emit({
        type: "report_counts",
        session: 1,
        counts: { errors: 5, warnings: 0, infos: 0, muted: 0, runs: [0, 1] },
      }),
    );
    await waitFor(() => expect(screen.getByTestId("report-chip-error")).toHaveTextContent("5"));
    // La lecture en vol n'est pas abandonnée pour une nouvelle à chaque compteur.
    expect(pageRequests(transport)).toHaveLength(1);
    await act(async () => {
      held[0]?.resolve();
      await Promise.resolve();
    });
    await waitFor(() => expect(seqs()).toEqual([0, 1, 2, 3, 4]));
    expect(pageRequests(transport).map((r) => r.limit)).toEqual([3, 5]);
  });

  test("report page from a closed session is never shown", async () => {
    const { transport, held } = syntheticReportEngine({ total: 30, hold: (_, session) => session === 1 });
    transport.on("session", () => syntheticReadySession(2));
    transport.on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(held).toHaveLength(1));
    act(() => transport.emit({ type: "session", session: 2, state: "ready", error: null }));
    await waitFor(() => expect(store.getState().sessionId).toBe(2));
    await act(async () => {
      held[0]?.resolve([syntheticReportRow(0, { description: { id: "tr-cc-duplicate", params: [["cc", { type: "int", value: 9 }]] } })]);
      await Promise.resolve();
    });
    await waitFor(() => expect(seqs()).toContain(0));
    expect(screen.getByTestId("report-scroller")).not.toHaveTextContent(/compteur 9/);
    expect(screen.getByTestId("report-scroller")).toHaveTextContent(/compteur attendu 1/);
  });

  test("descriptions switch language without a new request", async () => {
    const { transport } = syntheticReportEngine({ total: 3 });
    const view = renderWithApp(<Localized locale="fr" />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(screen.getByTestId("report-scroller")).toHaveTextContent(/compteur attendu 1, reçu 2/));
    const before = transport.calls.length;
    view.rerender(<Localized locale="en" />);
    await waitFor(() => expect(screen.getByTestId("report-scroller")).toHaveTextContent(/expected counter 1, got 2/));
    expect(transport.calls.length).toBe(before);
  });

  test("grouping can be turned off", async () => {
    covers("RPT.GROUP.01");
    const groups: ReportGroup[] = [
      { id: "tr-cc-error", pid: 0x0101, severity: "error", family: "tr101290", stored: 4, total: 4, first_seq: 0 },
      { id: "tr-cc-duplicate", pid: 0x0101, severity: "error", family: "tr101290", stored: 1, total: 1, first_seq: 4 },
    ];
    const { transport } = syntheticReportEngine({
      groups,
      rowsOf: (f) => {
        if (f?.ids?.[0] === "tr-cc-error") return { count: 4, row: (r) => syntheticReportRow(r) };
        if (f?.ids?.[0] === "tr-cc-duplicate") return { count: 1, row: () => syntheticReportRow(4) };
        return { count: 5, row: (r) => syntheticReportRow(r) };
      },
    });
    renderWithApp(<ReportTable />, { transport, state: ready });
    // Regroupé par défaut : deux en-têtes, le premier « × 4 ».
    await waitFor(() => expect(rows().map((r) => r.dataset["kind"])).toEqual(["head", "head"]));
    expect(within(rows()[0] as HTMLElement).getByTestId("report-group-count")).toHaveTextContent("× 4");
    expect(within(rows()[1] as HTMLElement).queryByTestId("report-group-count")).toBeNull();
    // Déplié : ses quatre messages.
    fireEvent.click(within(rows()[0] as HTMLElement).getByTestId("report-group-toggle"));
    await waitFor(() => expect(rows().filter((r) => r.dataset["kind"] === "member")).toHaveLength(4));
    expect(rows().map((r) => r.dataset["kind"])).toEqual(["head", "member", "member", "member", "member", "head"]);
    // Regroupement désactivé : les cinq messages, sans groupe.
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0, 1, 2, 3, 4]));
    expect(rows().every((r) => r.dataset["kind"] === "row")).toBe(true);
    expect(pageRequests(transport).at(-1)?.filter?.ids).toBeUndefined();
  });

  test("groups beyond max groups are said to be cut", async () => {
    const { transport } = syntheticReportEngine({
      total: 1,
      truncated: true,
      groups: [{ id: "tr-cc-error", pid: 0x0101, severity: "error", family: "tr101290", stored: 1, total: 1, first_seq: 0 }],
    });
    renderWithApp(<ReportTable />, { transport, state: ready });
    await waitFor(() => expect(screen.getByTestId("report-groups-truncated")).toBeInTheDocument());
  });

  test("error chip and search filter the requests", async () => {
    const { transport } = syntheticReportEngine({ total: 3 });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toHaveLength(3));
    fireEvent.click(screen.getByTestId("report-chip-error"));
    expect(screen.getByTestId("report-chip-error")).toHaveAttribute("aria-pressed", "true");
    fireEvent.change(screen.getByTestId("report-search"), { target: { value: "PCR" } });
    await waitFor(() =>
      expect(pageRequests(transport).at(-1)?.filter).toEqual({ severities: ["error"], text: "PCR" }),
    );
    // Les compteurs des puces ignorent le filtre de gravité.
    const counts = transport.calls.filter((c) => c.method === "report_counts").at(-1)?.request as { filter: unknown };
    expect(counts.filter).toEqual({ text: "PCR" });
  });

  test("a manifest line filter clears the other filters, reaches every request and the export, and its pill removes it", async () => {
    covers("UI.MANIFEST.01", "RPT.POS.01");
    const at = { playlist: { type: "rendition" as const, rendition: 0 }, line: 12 };
    const { transport } = syntheticReportEngine({
      rowsOf: (f) => (f?.manifest != null ? { count: 2, row: (r) => syntheticReportRow(40 + r, { manifest: at }) } : { count: 30, row: (r) => syntheticReportRow(r) }),
    });
    transport.on("export_report", (r) => ({ session: r.session, value: { job: 9 } }));
    // Nom du rendu tiré du manifeste : montré tel quel, identifiants d'URL compris (diagnostic).
    const manifest = syntheticOttTree().root;
    const rendition = manifest.children.find((c) => c.kind.type === "rendition");
    if (rendition?.kind.type !== "rendition") throw new Error("rendu absent");
    rendition.kind.language = "https://user:secret@cdn.example/fra";
    const ott = { manifest, reconstructed: new Set<number>(), openManifest: () => undefined };
    const { store } = renderWithApp(<ReportTable ott={ott} />, { transport, state: ready, locale: "en" });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    fireEvent.click(screen.getByTestId("report-chip-error"));
    fireEvent.change(screen.getByTestId("report-search"), { target: { value: "PCR" } });
    act(() => store.setState({ reportLine: { pos: at, nonce: 1 } }));
    await waitFor(() => expect(seqs()).toEqual([40, 41]));
    expect(screen.getByTestId("report-chip-error")).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByTestId("report-search")).toHaveValue("");
    expect(pageRequests(transport).at(-1)?.filter).toEqual({ manifest: at });
    const counts = transport.calls.filter((c) => c.method === "report_counts").at(-1)?.request as { filter: unknown };
    expect(counts.filter).toEqual({ manifest: at });
    const pill = screen.getByTestId("report-line-filter");
    expect(pill.textContent).toMatch(/^line 12 of Audio /);
    expect(pill.textContent).toContain("https://user:secret@cdn.example/fra");
    expect(pill.getAttribute("aria-label")).toContain("https://user:secret@cdn.example/fra");
    // Combinable : une gravité s'ajoute au critère de ligne.
    fireEvent.click(screen.getByTestId("report-chip-error"));
    await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual({ severities: ["error"], manifest: at }));
    // L'export reçoit le filtre de l'écran, ligne comprise (le moteur la rappelle dans l'en-tête).
    fireEvent.click(screen.getByTestId("report-export"));
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(transport.calls.some((c) => c.method === "export_report")).toBe(true));
    const exp = transport.calls.find((c) => c.method === "export_report")?.request as { export: { filter: unknown } };
    expect(exp.export.filter).toEqual({ severities: ["error"], manifest: at });
    fireEvent.keyDown(screen.getByTestId("export-dialog"), { key: "Escape" });
    // Retirée d'un clic (pastille focalisée) : le focus passe à la première pastille de gravité.
    act(() => screen.getByTestId("report-line-filter").focus());
    fireEvent.click(screen.getByTestId("report-line-filter"));
    expect(store.getState().reportLine).toBeNull();
    expect(screen.queryByTestId("report-line-filter")).toBeNull();
    expect(screen.getByTestId("report-chip-error")).toHaveFocus();
    await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual({ severities: ["error"] }));
  });

  test("each new line filter clears the other filters, even after the pill was removed", async () => {
    covers("UI.MANIFEST.01");
    const at = (line: number) => ({ playlist: { type: "variant" as const, variant: 1 }, line });
    const { transport } = syntheticReportEngine({
      rowsOf: (f) => (f?.manifest != null ? { count: 1, row: () => syntheticReportRow(f.manifest?.line ?? 0) } : { count: 30, row: (r) => syntheticReportRow(r) }),
    });
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready, locale: "en" });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    // Ligne 5, pastille retirée, filtre Info, puis ligne 7 : le filtre Info est levé.
    act(() => filterReportByLine(store, at(5)));
    await waitFor(() => expect(seqs()).toEqual([5]));
    fireEvent.click(screen.getByTestId("report-line-filter"));
    expect(store.getState().reportLine).toBeNull();
    fireEvent.click(screen.getByTestId("report-chip-info"));
    expect(screen.getByTestId("report-chip-info")).toHaveAttribute("aria-pressed", "true");
    act(() => filterReportByLine(store, at(7)));
    await waitFor(() => expect(seqs()).toEqual([7]));
    expect(screen.getByTestId("report-chip-info")).toHaveAttribute("aria-pressed", "false");
    expect(pageRequests(transport).at(-1)?.filter).toEqual({ manifest: at(7) });
    // Encore une fois : même ligne reposée après un retrait.
    fireEvent.click(screen.getByTestId("report-line-filter"));
    fireEvent.click(screen.getByTestId("report-chip-info"));
    act(() => filterReportByLine(store, at(7)));
    await waitFor(() => expect(screen.getByTestId("report-chip-info")).toHaveAttribute("aria-pressed", "false"));
    expect(seqs()).toEqual([7]);
  });

  test("the sub-family filter offers Declared when such a row is loaded and requests only Declared", async () => {
    const decl = (r: number) =>
      syntheticReportRow(r, { family: "mp4", sub_family: r === 0 ? "Declared" : "stsz", indicator: null, tr_priority: null, frame: null });
    const { transport } = syntheticReportEngine({ rowsOf: () => ({ count: 2, row: decl }) });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0, 1]));
    const input = screen.getByTestId("report-subfamily");
    const list = document.getElementById(input.getAttribute("list") ?? "") as HTMLElement;
    const offered = [...list.querySelectorAll("option")].map((o) => o.getAttribute("value"));
    // Par son libellé ; le nom du moteur reste accepté à la saisie.
    expect(offered).toContain("Déclaré/mesuré");
    // Liste tirée des lignes chargées, pas une liste fixe.
    expect(offered).toContain("stsz");
    fireEvent.change(input, { target: { value: "Declared" } });
    await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual({ sub_families: ["Declared"] }));
  });

  test("an mp4 message: MP4 family filter, Position « path @ 0x… », « seg. n + 0x… » or « fragment n + 0x… », a click opens the box", async () => {
    covers("MP4.CHECK.01");
    const mp4 = (r: number) =>
      r === 0
        ? syntheticReportRow(0, { family: "mp4", sub_family: "stsz", indicator: null, tr_priority: null, frame: null, offset: 0x6ac7_621d, box_pos: { path: "moov/trak[1]/mdia/minf/stbl/stsz", offset: 0x6ac7_621d } })
        : r === 1
          ? syntheticReportRow(1, { family: "mp4", sub_family: "tfdt", indicator: null, tr_priority: null, frame: null, offset: 0x9c, segment: 3, box_pos: { path: "moof/traf/tfdt", offset: 0x9c, unit: { kind: "segment", number: 392 } } })
          : r === 2
            ? syntheticReportRow(2, { family: "mp4", sub_family: "moov", indicator: null, tr_priority: null, offset: 0x20, box_pos: { path: "moov", offset: 0x20 } })
            : syntheticReportRow(3, { family: "mp4", sub_family: "mfhd", indicator: null, tr_priority: null, frame: null, offset: 0x8, segment: 0, box_pos: { path: "moof/mfhd", offset: 0x8, unit: { kind: "fragment", number: 1 } } });
    const { transport } = syntheticReportEngine({ rowsOf: () => ({ count: 4, row: mp4 }) });
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0, 1, 2, 3]));
    const pos = (seq: number): HTMLElement => within(rows().find((r) => r.dataset["seq"] === String(seq)) as HTMLElement).getByTestId("report-pos-box");
    expect(pos(0)).toHaveTextContent("moov/trak[1]/…/stsz @ 0x6AC7621D");
    expect(pos(0)).toHaveAttribute("data-path", "moov/trak[1]/mdia/minf/stbl/stsz");
    // Numéro du segment tel que la table des segments le montre (séquence), pas son rang ;
    // « fragment n » pour un fMP4 local.
    expect(pos(1)).toHaveTextContent("seg. 392 + 0x9C");
    expect(pos(3)).toHaveTextContent("fragment 1 + 0x8");
    // Famille MP4 filtrable.
    fireEvent.change(screen.getByTestId("report-family"), { target: { value: "mp4" } });
    await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual({ families: ["mp4"] }));
    // Clic : onglet Boîtes sur la boîte (portée du fichier), ou Segments et le segment (portée du segment).
    fireEvent.click(pos(0));
    expect(store.getState().boxTarget).toMatchObject({ scope: { type: "file" }, offset: 0x6ac7_621d });
    expect(store.getState().viewRequest?.tab).toBe("boxes");
    fireEvent.click(pos(1));
    expect(store.getState().boxTarget).toMatchObject({ scope: { type: "segment", index: 3 }, offset: 0x9c });
    expect(store.getState().viewRequest?.tab).toBe("segments");
    expect(store.getState().segmentsTarget).toMatchObject({ sub: "segments", row: 3 });
    // Un message qui a son image y mène aussi.
    fireEvent.click(pos(2));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(2));
    expect(store.getState().viewRequest?.tab).toBe("boxes");
  });

  test("report_family_dash_filter: sub-families by their label in the column and in the filter", async () => {
    covers("DASH.CHECK.01");
    const none = { indicator: null, tr_priority: null, frame: null };
    const of = (r: number) =>
      syntheticReportRow(r, {
        ...none,
        ...([
          { family: "dash" as const, sub_family: "Addressing" },
          { family: "mp4" as const, sub_family: "Declared" },
          { family: "dash" as const, sub_family: "Declared" },
          // Sans libellé au catalogue : nom du moteur.
          { family: "dash" as const, sub_family: "Unheard" },
          { family: "hls" as const, sub_family: "Manifest" },
        ][r] ?? {}),
      });
    for (const locale of ["fr", "en"] as const) {
      const fr = locale === "fr";
      const { transport } = syntheticReportEngine({ rowsOf: () => ({ count: 5, row: of }) });
      const { unmount } = renderWithApp(<ReportTable />, { transport, state: ready, locale });
      ungroup();
      await waitFor(() => expect(seqs()).toEqual([0, 1, 2, 3, 4]));
      const labels = [fr ? "Adressage" : "Addressing", fr ? "Déclaré/mesuré" : "Declared vs measured", fr ? "Déclaré" : "Declared", "Unheard", "Manifest"];
      expect(rows().map((r) => within(r).getAllByRole("gridcell")[2]?.textContent)).toEqual(labels);
      const input = screen.getByTestId("report-subfamily");
      const options = (): (string | null)[] =>
        [...(document.getElementById(input.getAttribute("list") ?? "") as HTMLElement).querySelectorAll("option")].map((o) => o.getAttribute("value"));
      expect(new Set(options())).toEqual(new Set(labels));
      const asked = async (text: string, filter: object): Promise<void> => {
        fireEvent.change(input, { target: { value: text } });
        await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual(filter));
      };
      // Le moteur reçoit son propre nom.
      await asked(fr ? "Adressage" : "Addressing", fr ? { families: ["dash"], sub_families: ["Addressing"] } : { sub_families: ["Addressing"] });
      await asked(labels[1] as string, { families: ["mp4"], sub_families: ["Declared"] });
      await asked("Reachability", { sub_families: ["Reachability"] });
      await asked("Unheard", { sub_families: ["Unheard"] });
      fireEvent.change(screen.getByTestId("report-family"), { target: { value: "dash" } });
      await asked(labels[2] as string, { families: ["dash"], sub_families: ["Declared"] });
      unmount();
    }
  });

  test("a label that is also another family's raw name filters its own family in an MPD", async () => {
    covers("DASH.CHECK.01");
    const { transport } = syntheticReportEngine({ total: 3 });
    const ott = { manifest: syntheticDashTree().root, reconstructed: new Set<number>(), openManifest: () => undefined };
    const { unmount } = renderWithApp(<ReportTable ott={ott} />, { transport, state: ready, locale: "en" });
    ungroup();
    const asked = async (filter: object): Promise<void> => {
      fireEvent.change(screen.getByTestId("report-subfamily"), { target: { value: "Declared" } });
      await waitFor(() => expect(pageRequests(transport).at(-1)?.filter).toEqual(filter));
    };
    await asked({ families: ["dash"], sub_families: ["Declared"] });
    unmount();
    // Hors d'un MPD, le nom du moteur garde son sens.
    renderWithApp(<ReportTable />, { transport, state: ready, locale: "en" });
    ungroup();
    await asked({ sub_families: ["Declared"] });
  });

  test("report_dash_path_position: the path of the element, its line in the tooltip, a click opens it", async () => {
    covers("RPT.POS.02", "DASH.PERIOD.01");
    const path = "Period[1]/AdaptationSet[0]/Representation[1]/SegmentTemplate@timescale";
    const at = { playlist: { type: "master" as const }, line: 1234, path };
    const none = { indicator: null, tr_priority: null, frame: null };
    const { transport } = syntheticReportEngine({
      rowsOf: () => ({
        count: 2,
        row: (r) =>
          r === 0
            ? syntheticReportRow(0, { ...none, family: "dash", sub_family: "Addressing", offset: null, manifest: at })
            : syntheticReportRow(1, { ...none, family: "mp4", sub_family: "Fragments", offset: 0x9c, segment: 7, box_pos: { path: "moof/traf/tfdt", offset: 0x9c, unit: { kind: "segment", number: 2, period: 1 } } }),
      }),
    });
    const opened: unknown[] = [];
    const ott = { manifest: syntheticDashTree().root, reconstructed: new Set<number>(), openManifest: (p: unknown) => opened.push(p) };
    const { store } = renderWithApp(<ReportTable ott={ott} />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0, 1]));
    const pos = screen.getByTestId("report-pos-manifest");
    expect(pos.textContent).toBe(path);
    const tip = (pos.getAttribute("data-tip") ?? "").replace(/[\u00a0\u202f]/g, " ");
    expect(tip).toContain(path);
    expect(tip).toContain("ligne 1 234");
    fireEvent.click(pos);
    expect(opened).toEqual([at]);
    // Boîte d'un segment : numéro et Period.
    expect((screen.getByTestId("report-pos-box").textContent ?? "").replace(/[\u00a0\u202f]/g, " ")).toBe("Period[1] · seg. 2 + 0x9C");
    // Pastille de ligne : le MPD, pas une « playlist maître ».
    act(() => store.setState({ reportLine: { pos: at, nonce: 1 } }));
    const pill = await screen.findByTestId("report-line-filter");
    expect(pill).toHaveTextContent("MPD");
    expect(pill).not.toHaveTextContent(/maître/i);
  });

  test("a failed read is shown as a failure, never as no message", async () => {
    const { transport } = syntheticReportEngine({ total: 3 });
    transport.on("report_counts", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }));
    renderWithApp(<ReportTable />, { transport, state: ready });
    await waitFor(() => expect(screen.getByRole("alert")).toBeInTheDocument());
    expect(screen.queryByTestId("report-empty")).toBeNull();
  });

  test("double click on a message makes its frame current", async () => {
    const { transport } = syntheticReportEngine({ total: 30 });
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(7));
    fireEvent.doubleClick(rows().find((r) => r.dataset["seq"] === "7") as HTMLElement);
    await waitFor(() => expect(store.getState().current).toEqual({ video: 0x0100, presIdx: 7 }));
  });

  test("a late message target never undoes a newer navigation", async () => {
    const { transport } = syntheticReportEngine({ total: 30 });
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    const replies = new Map<number, () => void>();
    transport.on("report_target", async (r) => {
      await new Promise<void>((resolve) => replies.set(r.seq, resolve));
      return { type: "ready", session: r.session, value: { video: SYNTHETIC_VIDEO, decode_idx: r.seq, pres_idx: r.seq } };
    });
    const { store } = renderWithApp(<ReportTable />, { transport, state: { ...ready, current: { video: SYNTHETIC_VIDEO, presIdx: 2 } } });
    const open = async (seq: number): Promise<void> => {
      fireEvent.doubleClick(rows().find((r) => r.dataset["seq"] === String(seq)) as HTMLElement);
      await waitFor(() => expect(replies.has(seq)).toBe(true));
    };
    const reply = (seq: number): Promise<void> =>
      act(async () => {
        replies.get(seq)?.();
        await new Promise((done) => setTimeout(done, 0));
      });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(7));
    // Pas fait avant la réponse.
    await open(7);
    act(() => store.getState().setCurrent(3));
    await reply(7);
    expect(store.getState().current?.presIdx).toBe(3);
    // Deux messages ouverts : le dernier gagne, quel que soit l'ordre des réponses.
    await open(8);
    await open(9);
    await reply(9);
    await reply(8);
    expect(store.getState().current?.presIdx).toBe(9);
  });

  test("messages of the current frame are marked", async () => {
    const { transport } = syntheticReportEngine({ total: 30 });
    // Image courante : présentation 3, décodage 4 ; ses messages : rangs 3 et 28.
    transport.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(3, { decode_idx: 4 })] },
    }));
    transport.on("report_of_frame", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        video: r.video,
        decode_idx: r.decode_idx,
        rows: r.decode_idx === 4 ? [syntheticReportRow(3), syntheticReportRow(28)] : [],
        more: false,
      },
    }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    act(() => store.setState({ current: { video: SYNTHETIC_VIDEO, presIdx: 3 } }));
    await waitFor(() =>
      expect(rows().filter((r) => r.dataset["current"] === "true").map((r) => Number(r.dataset["seq"]))).toEqual([3]),
    );
    expect(transport.calls.find((c) => c.method === "report_of_frame")?.request).toEqual({
      session: 1,
      video: SYNTHETIC_VIDEO,
      decode_idx: 4,
      limit: MAX_PAGE,
    });
  });

  test("a message whose check reads the estimated arrival time is marked", async () => {
    covers("RPT.ARRIVAL.01");
    // Rang 0 : 1.3 (intervalle, heure d'arrivée estimée) ; rang 1 : 1.4, sans marque.
    const pat = (r: number) =>
      r === 0
        ? syntheticReportRow(0, {
            indicator: "1.3",
            description: { id: "tr-pat-interval", params: [["limit_ms", { type: "uint", value: 500 }], ["since_packet", { type: "uint", value: 3 }]] },
            arrival: 27_000_000,
            arrival_source: "estimated",
          })
        : syntheticReportRow(r);
    const { transport } = syntheticReportEngine({ rowsOf: () => ({ count: 2, row: pat }) });
    renderWithApp(<Localized locale="fr" />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0, 1]));
    const [marked, plainRow] = rows();
    if (marked === undefined || plainRow === undefined) throw new Error("lignes absentes");
    const mark = within(marked).getByTestId("report-arrival-estimated");
    expect(mark).toHaveTextContent("≈");
    expect(mark.getAttribute("data-tip")).toBe("Heure d’arrivée estimée d’après les PCR");
    expect(mark).toHaveAccessibleName("Heure d’arrivée estimée d’après les PCR");
    // Devant la description.
    const desc = within(marked).getByTestId("report-description");
    expect(mark.compareDocumentPosition(desc) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(plainRow).queryByTestId("report-arrival-estimated")).toBeNull();
  });

  test("the estimated arrival mark is said in english", async () => {
    const { transport } = syntheticReportEngine({
      rowsOf: () => ({ count: 1, row: (r) => syntheticReportRow(r, { arrival_source: "estimated" }) }),
    });
    renderWithApp(<Localized locale="en" />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toEqual([0]));
    expect(screen.getByTestId("report-arrival-estimated").getAttribute("data-tip")).toBe("Arrival time estimated from the PCRs");
  });

  test("an export running when another file opens ends on file closed", async () => {
    const { transport } = syntheticReportEngine({ total: 3 });
    transport.on("export_report", (r) => ({ session: r.session, value: { job: 9 } }));
    transport.on("session", () => syntheticReadySession(2));
    transport.on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    await waitFor(() => expect(screen.getByTestId("report-export")).toHaveAttribute("aria-disabled", "false"));
    fireEvent.click(screen.getByTestId("report-export"));
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "session", session: 2, state: "ready", error: null }));
    await waitFor(() => expect(store.getState().sessionId).toBe(2));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "failed");
    expect(screen.getByTestId("export-message")).toHaveTextContent(/fermé|closed/i);
  });

  test("retry in the same pass as another failure leaves no page loading forever", async () => {
    const asked = new Set<number>();
    const { transport, held } = syntheticReportEngine({
      total: 1000,
      hold: (from) => {
        const first = !asked.has(from);
        asked.add(from);
        return first;
      },
    });
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(held).toHaveLength(1));
    // Rangs 490 à 510 visibles : pages 0 et 500.
    scrollTo(490 * 22);
    await waitFor(() => expect(held.map((h) => h.from)).toEqual([0, 500]));
    await act(async () => {
      held[0]?.fail();
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("report-alert")).toBeInTheDocument());
    // L'échec de la page 500 est réglé, puis « Réessayer », sans rendu entre les deux.
    await act(async () => {
      held[1]?.fail();
      for (let i = 0; i < 10; i++) await Promise.resolve();
      fireEvent.click(within(screen.getByTestId("report-alert")).getByRole("button"));
    });
    await waitFor(() => expect(seqs()).toContain(500));
    expect(seqs()).not.toContain(-1);
  });

  test("an export dialog kept open after another file keeps its own scope", async () => {
    const { transport } = syntheticReportEngine({ total: 3 });
    transport.on("export_report", (r) => ({ session: r.session, value: { job: 9 } }));
    transport.on("session", () => syntheticReadySession(2));
    transport.on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
    transport.on("select_video", (r) => ({ session: r.session, value: null }));
    transport.on("report_counts", (r) => ({
      type: "ready",
      session: r.session,
      value: { errors: r.session === 1 ? 3 : 0, warnings: 0, infos: 0, muted: 0, runs: [0, 1] },
    }));
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready, locale: "en" });
    await waitFor(() => expect(screen.getByTestId("report-export")).toHaveAttribute("aria-disabled", "false"));
    fireEvent.click(screen.getByTestId("report-export"));
    expect(screen.getByTestId("export-scope")).toHaveTextContent("3");
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "session", session: 2, state: "ready", error: null }));
    await waitFor(() => expect(store.getState().sessionId).toBe(2));
    await waitFor(() => expect(screen.getByTestId("report-total")).toHaveTextContent(/^0 /));
    expect(screen.getByTestId("export-scope")).toHaveTextContent("3");
  });

  test("a message asked by the video view is selected in its expanded group", async () => {
    const groups: ReportGroup[] = [
      { id: "tr-pat-error", pid: 0, severity: "error", family: "tr101290", stored: 1, total: 1, first_seq: 5000 },
      { id: "tr-cc-error", pid: 0x0101, severity: "error", family: "tr101290", stored: 1200, total: 1200, first_seq: 0 },
    ];
    const { transport } = syntheticReportEngine({
      groups,
      rowsOf: (f) => {
        if (f?.ids?.[0] === "tr-cc-error") return { count: 1200, row: (r) => syntheticReportRow(r) };
        if (f?.ids?.[0] === "tr-pat-error") return { count: 1, row: () => syntheticReportRow(5000, { description: { id: "tr-pat-error", params: [] }, pid: 0 }) };
        return { count: 1201, row: (r) => syntheticReportRow(r) };
      },
    });
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    await waitFor(() => expect(rows().map((r) => r.dataset["kind"])).toEqual(["head", "head"]));
    act(() => store.setState({ reportReveal: { session: 1, seq: 700, id: "tr-cc-error", pid: 0x0101, holds: () => true } }));
    await waitFor(() => expect(screen.getByRole("row", { selected: true })).toHaveAttribute("data-seq", "700"));
    expect(screen.getByRole("row", { selected: true })).toHaveAttribute("data-kind", "member");
    expect(screen.getByTestId("report-table")).toHaveFocus();
    expect(store.getState().reportReveal).toBeNull();
    // Rang cherché ligne à ligne : jamais la liste entière.
    const probes = pageRequests(transport).filter((r) => r.filter?.ids?.[0] === "tr-cc-error" && r.limit === 1);
    expect(probes.length).toBeLessThanOrEqual(12);
  });

  test("a message hidden by the filters clears them before being selected", async () => {
    const { transport } = syntheticReportEngine({
      rowsOf: (f) => (f?.severities?.includes("warning") === true ? { count: 0, row: (r) => syntheticReportRow(r) } : { count: 30, row: (r) => syntheticReportRow(r) }),
    });
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    fireEvent.click(screen.getByTestId("report-chip-warning"));
    await waitFor(() => expect(screen.getByTestId("report-empty")).toBeInTheDocument());
    act(() => store.setState({ reportReveal: { session: 1, seq: 25, id: "tr-cc-error", pid: 0x0101, holds: () => true } }));
    await waitFor(() => expect(screen.getByRole("row", { selected: true })).toHaveAttribute("data-seq", "25"));
    expect(screen.getByTestId("report-chip-warning")).toHaveAttribute("aria-pressed", "false");
  });

  test("under a severity filter, muted occurrences of any severity are only a complement", async () => {
    covers("RPT.FILTER.01", "RPT.MUTE.01");
    const { transport } = syntheticReportEngine({
      rowsOf: (f) => (f?.severities?.includes("warning") === true ? { count: 0, row: (r) => syntheticReportRow(r) } : { count: 30, row: (r) => syntheticReportRow(r) }),
    });
    transport.on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 30, warnings: 0, infos: 0, muted: 7, runs: [0, 1] } }) as never);
    renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    fireEvent.click(screen.getByTestId("report-chip-warning"));
    const empty = await screen.findByTestId("report-empty");
    expect(empty).toHaveTextContent("Aucun message ne correspond aux filtres");
    expect(empty).toHaveTextContent("7 occurrences en sourdine, toutes gravités confondues");
  });

  test("a message request overtaken by another navigation selects nothing", async () => {
    const { transport } = syntheticReportEngine({ total: 30 });
    const { store } = renderWithApp(<ReportTable />, { transport, state: ready });
    ungroup();
    await waitFor(() => expect(seqs()).toContain(0));
    act(() => store.setState({ reportReveal: { session: 1, seq: 3, id: "tr-cc-error", pid: 0x0101, holds: () => false } }));
    await waitFor(() => expect(store.getState().reportReveal).toBeNull());
    expect(screen.queryByRole("row", { selected: true })).toBeNull();
  });
});
