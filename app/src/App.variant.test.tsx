// Analyse d'une variante au niveau de l'application (UI.OTT.TREE.01) : l'écran principal reste
// affiché pendant la reconstitution (arbre du manifeste, variante en attente, « Annuler »), un
// échec de la session de la variante est dit, et l'annulation rend la variante d'avant.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession } from "./test/fixtures/syntheticEngine";
import { ottVariant, syntheticOttTree } from "./test/fixtures/syntheticTree";
import { installPanelGeometry } from "./test/panelGeometry";
import { renderWithApp } from "./test/render";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("./video/gl", () => import("./test/fakeGl"));

/** Transport dont les méthodes sans gestionnaire restent sans réponse (vues sans rapport avec le test). */
class QuietTransport extends FakeTransport {
  override async call<M extends Parameters<FakeTransport["call"]>[0]>(
    method: M,
    request: Parameters<FakeTransport["call"]>[1],
  ): ReturnType<FakeTransport["call"]> {
    try {
      return await super.call(method, request as never);
    } catch (e) {
      if (e instanceof TransportFailure && e.kind === "unknown_method") return new Promise(() => undefined);
      throw e;
    }
  }
}

function engine(previous: boolean) {
  let phase: "opening" | "ready" | "failed" = "opening";
  let current = 1;
  const analyzed = (session: number): number | null => (session === 1 && previous ? 0 : session > 2 ? 0 : null);
  const transport = new QuietTransport()
    .on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticOttTree([
        ottVariant(0, { analyzed: analyzed(r.session) === 0 }),
        ottVariant(1, { analyzed: r.session === 2 && phase === "ready" }),
      ]),
    }))
    .on("session", () => {
      if (current === 1) return syntheticReadySession(1);
      return phase === "ready" ? syntheticReadySession(current) : syntheticOpeningSession(current);
    })
    .on("analyze_variant", (r) => (r.session === 1 ? 2 : 3))
    .on("close", () => null)
    .on("open_url", () => 4)
    .on("select_video", (r) => ({ session: r.session, value: null }));
  const calls = (m: string): unknown[] => transport.calls.filter((c) => c.method === m).map((c) => c.request);
  const emit = async (session: number, state: "opening" | "ready" | "failed", error: null | { type: "io" } = null) => {
    phase = state;
    current = session;
    await act(async () => {
      transport.emit({ type: "session", session, state, error: error as never });
      await Promise.resolve();
    });
  };
  return { transport, calls, emit };
}

let restore: () => void = () => undefined;
beforeEach(() => {
  restore = installPanelGeometry();
});
afterEach(() => restore());

const PREFS = { layout: { structure: 20, data: 25, report: 30 }, hidden: { structure: false, data: false, report: false } };
const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };


test("the main screen stays during the wait, shows the pending variant and cancel, then the analyzed variant", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  const rowOf = (n: number): HTMLElement => {
    const r = screen.getAllByTestId("tree-row").find((x) => x.dataset["node"] === `variant:${n}`);
    if (r === undefined) throw new Error("ligne absente");
    return r;
  };
  fireEvent.click(rowOf(1));
  fireEvent.click(screen.getByTestId("tree-analyze-variant"));
  await e.emit(2, "opening");
  // Ni accueil, ni coque démontée : l'arbre, la variante en attente et « Annuler ».
  expect(screen.queryByTestId("welcome")).toBeNull();
  await waitFor(() => expect(screen.getByTestId("tree-analyze-cancel")).toBeInTheDocument());
  expect(rowOf(1)).toHaveAttribute("aria-busy", "true");
  expect(rowOf(1)).not.toHaveAttribute("aria-current");
  await e.emit(2, "ready");
  await waitFor(() => expect(rowOf(1)).toHaveAttribute("aria-current", "true"));
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
});

test("a failed variant session is told in an error dialog, and closing it reopens the manifest", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  const base = syntheticReadySession(1);
  const session = { ...base, file: base.file === null ? null : { ...base.file, path: "https://cdn.test/master.m3u8" } };
  renderWithApp(<App />, { transport: e.transport, state: { ...READY, session }, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  fireEvent.click(screen.getAllByTestId("tree-row")[2] as HTMLElement);
  fireEvent.click(screen.getByTestId("tree-analyze-variant"));
  await e.emit(2, "opening");
  await e.emit(2, "failed", { type: "io" });
  const dialog = await screen.findByRole("alertdialog");
  expect(within(dialog).getByText(/cdn\.test/)).toBeInTheDocument();
  fireEvent.keyDown(dialog, { key: "Escape" });
  await waitFor(() => expect(e.calls("open_url")).toEqual([{ url: "https://cdn.test/master.m3u8" }]));
});

test("cancelling goes back to the variant analyzed before, without reading the manifest again", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(true);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  fireEvent.click(screen.getAllByTestId("tree-row")[2] as HTMLElement);
  fireEvent.click(screen.getByTestId("tree-analyze-variant"));
  await e.emit(2, "opening");
  const cancel = await screen.findByTestId("tree-analyze-cancel");
  expect(cancel).toHaveAttribute("tabindex", "0");
  expect(cancel).toHaveAttribute("aria-keyshortcuts", "Escape");
  fireEvent.click(cancel);
  await waitFor(() => expect(e.calls("analyze_variant")).toEqual([
    { session: 1, variant: 1 },
    { session: 2, variant: 0 },
  ]));
  expect(e.calls("close")).toEqual([]);
  expect(e.calls("open_url")).toEqual([]);
});

test("Escape and Enter on the pending variant cancel the wait", async () => {
  covers("UI.OTT.TREE.01");
  for (const key of ["Escape", "Enter"]) {
    const e = engine(true);
    const { unmount } = renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
    await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
    const tree = screen.getByTestId("tree");
    fireEvent.click(screen.getAllByTestId("tree-row")[2] as HTMLElement);
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.emit(2, "opening");
    await screen.findByTestId("tree-analyze-cancel");
    fireEvent.keyDown(screen.getByTestId("tree"), { key });
    await waitFor(() => expect(e.calls("analyze_variant"), key).toHaveLength(2));
    void tree;
    unmount();
  }
});

test("a double click on Analyze never cancels, and Cancel only exists once the engine answered", async () => {
  covers("UI.OTT.TREE.01");
  let answer: (id: number) => void = () => undefined;
  const e = engine(false);
  e.transport.on("analyze_variant", () => new Promise<number>((resolve) => (answer = resolve)));
  const { store } = renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  fireEvent.click(screen.getAllByTestId("tree-row")[2] as HTMLElement);
  const analyze = screen.getByTestId("tree-analyze-variant");
  fireEvent.click(analyze);
  fireEvent.click(analyze);
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
  // Même par le store ou le clavier : rien ne ferme la session du manifeste avant la réponse.
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await act(async () => {
    await store.getState().cancelVariant();
  });
  expect(e.calls("close")).toEqual([]);
  expect(e.calls("analyze_variant")).toEqual([{ session: 1, variant: 1 }]);
  await act(async () => {
    answer(2);
    await Promise.resolve();
  });
  await e.emit(2, "opening");
  await screen.findByTestId("tree-analyze-cancel");
  expect(screen.getByTestId("tree-analyze-cancel").closest(".st-actionrow")).toHaveClass("st-actionrow-end");
});
