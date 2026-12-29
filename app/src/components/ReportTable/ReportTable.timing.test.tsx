// Le rapport et l'onglet Timing (UI.TIMING.07, RPT.HINT.01) : sous-familles, piste, « Voir dans Timing ».
import type { ReportRow, TimingView } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { type AppState, timingOf } from "../../store/app";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticReportEngine, syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { syntheticEpisode, syntheticTimingView } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { ReportTable } from "./ReportTable";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
beforeEach(() => void vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(440));
afterEach(() => vi.restoreAllMocks());

const defect = (row: number, over: Partial<ReportRow> = {}): ReportRow =>
  syntheticReportRow(row, {
    family: "video",
    sub_family: "timing",
    indicator: null,
    tr_priority: null,
    severity: "warning",
    description: { id: "tim-margin-low", params: [] },
    hint: "tim-margin-low-hint",
    ...over,
  });

function open(rows: ReportRow[], locale: "fr" | "en" = "fr", state: Partial<AppState> = {}, view: Partial<TimingView> = {}) {
  const { transport } = syntheticReportEngine({ rowsOf: () => ({ count: rows.length, row: (r) => rows[r] as ReportRow }) });
  // Deux défauts à la même image : le message dit lequel.
  const episodes = [syntheticEpisode({ first_idx: 7, message: 50 }), syntheticEpisode({ first_idx: 7, message: 1 })];
  transport.on("timing_view", (r) => ({ type: "ready", session: r.session, value: syntheticTimingView({ video: r.video, episodes, ...view }) }));
  const shown = renderWithApp(<ReportTable />, { transport, locale, state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: null }, current: { video: SYNTHETIC_VIDEO, presIdx: 3 }, ...state } });
  fireEvent.click(screen.getByTestId("report-group"));
  return { ...shown, transport };
}
const rowAt = async (seq: number): Promise<HTMLElement> => {
  await waitFor(() => expect(screen.queryAllByTestId("report-row").some((r) => r.dataset["seq"] === String(seq))).toBe(true));
  return screen.getAllByTestId("report-row").find((r) => r.dataset["seq"] === String(seq)) as HTMLElement;
};

describe("timing in the report", () => {
  test("see_in_timing_opens_episode", async () => {
    covers("UI.TIMING.07", "RPT.HINT.01");
    const { store } = open([syntheticReportRow(0), defect(1), syntheticReportRow(2)]);
    fireEvent.click(await rowAt(0));
    expect(screen.queryByTestId("report-detail")).toBeNull();
    fireEvent.click(await rowAt(1));
    const detail = screen.getByTestId("report-detail");
    // La piste est à part du message, et conditionnelle.
    expect(plain(detail.textContent)).toContain("Piste possible : Le délai du multiplexeur est peut-être trop court");
    expect(plain((await rowAt(1)).textContent)).not.toContain("peut-être trop court");
    fireEvent.click(within(detail).getByTestId("report-see-timing"));
    await waitFor(() => expect(store.getState().viewRequest?.tab).toBe("timing"));
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO)).toMatchObject({ reveal: true, episode: { id: "tim-margin-low", first_idx: 7, nth: 1 } });
  });

  test("a message without a defect in the tab leads to its picture there", async () => {
    covers("UI.TIMING.07");
    const { store } = open([defect(5)]);
    fireEvent.click(await rowAt(5));
    fireEvent.click(screen.getByTestId("report-see-timing"));
    await waitFor(() => expect(store.getState().viewRequest?.tab).toBe("timing"));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(5));
    expect(timingOf(store.getState(), 1, SYNTHETIC_VIDEO).episode).toBeNull();
  });

  test("an audio stream chosen in the tree does not leave the tab without its video", async () => {
    covers("UI.TIMING.07");
    for (const row of [defect(1), defect(5), defect(5, { frame: null })]) {
      const { store, unmount } = open([row], "fr", { selection: { video: null, pid: 0x0101 } });
      fireEvent.click(await rowAt(row.seq));
      fireEvent.click(screen.getByTestId("report-see-timing"));
      await waitFor(() => expect(store.getState().viewRequest?.tab).toBe("timing"));
      expect(store.getState().selection.video).toBe(SYNTHETIC_VIDEO);
      unmount();
    }
  });

  test("a message that nothing places on the graph says so", async () => {
    covers("UI.TIMING.07");
    const { store } = open([defect(5, { frame: null })]);
    fireEvent.click(await rowAt(5));
    fireEvent.click(screen.getByTestId("report-see-timing"));
    await waitFor(() => expect(plain(document.body.textContent)).toContain("Ce message n'a pas de place sur le graphe"));
    expect(store.getState().viewRequest?.tab).toBe("timing");
  });

  test("an empty report is green only once timing and buffers are judged", async () => {
    covers("UI.TIMING.01");
    const none: Partial<TimingView> = { verdict: "ok", episodes: [], episodes_total: 0 };
    const led = (): string | undefined => screen.getByTestId("report-empty").querySelector<HTMLElement>(".led")?.dataset["state"];
    const state = (videos: number): Partial<AppState> => {
      const session = syntheticReadySession(1);
      const [video] = session.file?.videos ?? [];
      return session.file === null || video === undefined ? {} : { session: { ...session, file: { ...session.file, videos: Array.from({ length: videos }, () => video) } } };
    };
    const first = open([], "fr", state(1), { ...none, buffers: { type: "done" }, buffers_wait: null });
    await screen.findByTestId("report-empty");
    await waitFor(() => expect(led()).toBe("ok"));
    first.unmount();
    for (const [videos, view, said] of [
      [1, { ...none }, "Buffers non contrôlés"],
      [1, { ...none, timing: { type: "running", percent: 3 }, verdict: "pending" }, "Analyse pas terminée"],
      [2, { ...none, buffers: { type: "done" }, buffers_wait: null }, "la vidéo choisie"],
    ] as [number, Partial<TimingView>, string][]) {
      const { unmount } = open([], "fr", state(videos), view);
      await waitFor(() => expect(plain(screen.getByTestId("report-empty").textContent)).toContain(said));
      expect(led()).toBe("info");
      unmount();
    }
  });

  test("the hint takes its place under the row, and moves nothing above", async () => {
    open([0, 1, 2, 3].map((r) => defect(r)), "en");
    fireEvent.click(await rowAt(1));
    const top = async (seq: number): Promise<number> => Number.parseFloat((await rowAt(seq)).style.top);
    const detail = screen.getByTestId("report-detail");
    expect(plain(detail.textContent)).toContain("Possible fix:");
    expect(await top(1)).toBe(22);
    expect(Number.parseFloat(detail.style.top)).toBe(44);
    expect(await top(2)).toBeGreaterThan(44);
    // Entrée sur le bouton : son action, pas celle de la ligne.
    const button = within(detail).getByTestId("report-see-timing");
    expect(fireEvent.keyDown(button, { key: "Enter" })).toBe(true);
  });

  test("chosen again at the bottom of the view, the detail is shown again; scrolling away keeps the user's place", async () => {
    // Vue de vingt lignes : le détail de la vingtième en sortirait.
    open(Array.from({ length: 200 }, (_, r) => (r === 19 ? defect(r) : syntheticReportRow(r))));
    fireEvent.click(await rowAt(19));
    const scroller = screen.getByTestId("report-scroller");
    expect(scroller.scrollTop).toBe(22);
    fireEvent.click(await rowAt(18));
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);
    fireEvent.click(await rowAt(19));
    expect(scroller.scrollTop).toBe(22);
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);
    expect(scroller.scrollTop).toBe(0);
  });

  test("a hint of another family has no way to the Timing tab", async () => {
    open([syntheticReportRow(0, { hint: "tim-margin-low-hint" })]);
    fireEvent.click(await rowAt(0));
    expect(screen.getByTestId("report-detail")).toBeInTheDocument();
    expect(screen.queryByTestId("report-see-timing")).toBeNull();
  });
});
