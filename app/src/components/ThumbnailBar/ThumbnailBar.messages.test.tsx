
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { syntheticIssueRow, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { mockBarWidth, plain, renderBar } from "../../test/fixtures/thumbnailBar";

describe("thumbnail bar messages", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

  test("messages are read after the last one and a cut list is never reported as empty", async () => {
    // 20 001 erreurs, toutes avant l'image 24 : la lecture s'arrête aux 20 000 premières.
    const rows = Array.from({ length: 20_001 }, (_, i) => syntheticIssueRow(i + 1, i % 20));
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 24);
    const pages = (): { from: unknown }[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => c.request as { from: unknown });
    await waitFor(() => expect(pages()).toHaveLength(40));
    await waitFor(() =>
      expect(plain(screen.getByTestId("posbar").getAttribute("data-tip"))).toContain("Repères des 20 000 premiers messages seulement"),
    );
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toContain("Rien d’autre parmi les 20 000 premiers messages lus"),
    );
    // Premiers compteurs : les analyses comptées changent (aucune ⇒ 0 et 1), relecture du début.
    act(() => store.setState({ reportCounts: { errors: 20_002, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(pages()).toHaveLength(80));
    // Mêmes analyses, liste coupée : de nouveaux compteurs n'entraînent aucune relecture.
    act(() => store.setState({ reportCounts: { errors: 20_003, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    expect(pages()).toHaveLength(80);
  });

  test("new report counts resume reading after the last message", async () => {
    const rows = [syntheticIssueRow(4, 4)];
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 0);
    const froms = (): unknown[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { from: unknown }).from);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(1));
    // Mêmes analyses, plus de messages : reprise après le dernier lu.
    act(() => store.setState({ reportCounts: { errors: 1, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(froms()).toHaveLength(2));
    rows.push(syntheticIssueRow(9, 15));
    act(() => store.setState({ reportCounts: { errors: 2, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(froms().at(-1)).toEqual({ type: "after", seq: 4 }));
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(2));
  });

  test("a goto reply arriving after a session change is ignored", async () => {
    const nav = syntheticNavEngine();
    let release: () => void = () => undefined;
    const held = new Promise<void>((r) => (release = r));
    nav.transport.on("goto_frame", async (r) => {
      await held;
      return { session: r.session, value: { video: r.video, pres_idx: r.pres_idx, target: { type: "none" } } };
    });
    const { store } = renderBar(nav, 5);
    const input = screen.getByTestId("goto-input");
    await waitFor(() => expect(input).toHaveValue("5"));
    fireEvent.change(input, { target: { value: "500" } });
    fireEvent.keyDown(input, { key: "Enter" });
    // Autre session avant la réponse : la réponse de l'ancienne ne dit rien.
    act(() => store.setState({ sessionId: 2, session: syntheticReadySession(2) }));
    await act(async () => {
      release();
      await held;
    });
    expect(screen.queryByTestId("nav-notice")).toBeNull();
  });

  test("a list filled exactly to the cap learns it is cut from the counts without a request", async () => {
    const rows = Array.from({ length: 20_000 }, (_, i) => syntheticIssueRow(i + 1, i % 20));
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 24, false, { errors: 20_000, warnings: 0, infos: 0, muted: 0, runs: [0, 1] });
    const limits = (): number[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { limit: number }).limit);
    await waitFor(() => expect(limits()).toHaveLength(40));
    // Pile 20 000 : rien ne dit encore qu'il y a une suite.
    await waitFor(() => expect(screen.getByTestId("posbar").getAttribute("data-tip")).not.toContain("premiers messages"));
    act(() => store.setState({ reportCounts: { errors: 20_001, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() =>
      expect(plain(screen.getByTestId("posbar").getAttribute("data-tip"))).toContain("Repères des 20 000 premiers messages seulement"),
    );
    expect(limits()).toHaveLength(40);
    expect(limits()).not.toContain(0);
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toContain("Rien d’autre parmi les 20 000 premiers messages lus"),
    );
  });

  test("f8 says the message list is unavailable or still being read, never that there is none", async () => {
    const failing = syntheticNavEngine();
    failing.transport.on("report_page", () => ({ type: "io", kind: "truncated" }));
    const first = renderBar(failing, 0);
    await waitFor(() => expect(screen.getByTestId("posbar").getAttribute("data-tip")).toContain("tronqué"));
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe(
        "Liste des messages indisponible : Le fichier a été tronqué pendant la lecture.",
      ),
    );
    first.unmount();
    // Lecture qui ne finit pas : « en cours ».
    const slow = syntheticNavEngine();
    slow.transport.on("report_page", () => new Promise(() => undefined));
    renderBar(slow, 0);
    await waitFor(() => expect(slow.transport.calls.some((c) => c.method === "report_page")).toBe(true));
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("Lecture des messages en cours ; réessayez dans un instant."),
    );
  });

  test("a read interrupted by new counts keeps the pages already read", async () => {
    const rows = Array.from({ length: 1_200 }, (_, i) => syntheticIssueRow(i + 1, i % 25));
    const nav = syntheticNavEngine({ rows });
    let held = true;
    const answered = new Map<number, () => void>();
    const page = (after: number, limit: number) => {
      const out = rows.filter((r) => r.seq > after).slice(0, limit);
      return { type: "ready" as const, session: 1, value: { rows: out, total: rows.length, first_row: null, runs: [0, 1] } };
    };
    nav.transport.on("report_page", (r) => {
      const after = r.from.type === "after" ? r.from.seq : -1;
      // Deuxième page retenue tant que les compteurs n'ont pas changé.
      if (after === 500 && held) return new Promise((resolve) => answered.set(after, () => resolve(page(after, r.limit))));
      return page(after, r.limit);
    });
    const { store } = renderBar(nav, 0, false, { errors: 1_100, warnings: 0, infos: 0, muted: 0, runs: [0, 1] });
    const froms = (): unknown[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { from: unknown }).from);
    await waitFor(() => expect(froms()).toEqual([{ type: "start" }, { type: "after", seq: 500 }]));
    // Première page déjà montrée.
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker").length).toBeGreaterThan(0));
    held = false;
    act(() => store.setState({ reportCounts: { errors: 1_200, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    // Reprise après la page déjà lue, pas du début.
    await waitFor(() => expect(froms()[2]).toEqual({ type: "after", seq: 500 }));
    await waitFor(() => expect(froms().at(-1)).toEqual({ type: "after", seq: 1_000 }));
    expect(answered.size).toBe(1);
  });
});
