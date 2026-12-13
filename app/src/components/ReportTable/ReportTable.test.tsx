import { MAX_PAGE, type ReportGroup, type ReportPageRequest } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import type { RenderLocale } from "../../i18n/locale";
import { covers } from "../../test/covers";
import { syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { syntheticReportEngine, syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { renderWithApp } from "../../test/render";
import { MAX_SCROLL_PX } from "./pages";
import { ReportTable } from "./ReportTable";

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

describe("report table", () => {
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
});
