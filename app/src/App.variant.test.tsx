// Analyse d'une variante au niveau de l'application (UI.OTT.TREE.01) : l'écran principal reste
// affiché pendant la reconstitution (arbre du manifeste, variante en attente, « Annuler »), un
// échec de la session de la variante est dit, et l'annulation rend la variante d'avant.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession, syntheticSettings } from "./test/fixtures/syntheticEngine";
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

/**
 * Moteur simulé dans l'ordre réel : `analyze_variant` ouvre la session suivante (`opening` émis AVANT
 * la réponse), qui reste en ouverture jusqu'à `finish`. Une session de retour (variante d'avant ou
 * manifeste seul) est prête tout de suite. `previous` : la variante 0 est analysée dans la session 1.
 */
function engine(previous: boolean) {
  const states = new Map<number, "opening" | "ready" | "failed">([[1, "ready"]]);
  // Variante analysée par session (`null` : manifeste seul).
  const which = new Map<number, number | null>([[1, previous ? 0 : null]]);
  const holder: { current: number; next: number; waiting: { id: number; resolve: () => void } | null } = {
    current: 1,
    next: 2,
    waiting: null,
  };
  const transport = new QuietTransport();
  /** Arbre d'une session de variante prête : retenu jusqu'à cette promesse. */
  const readyTree = { gate: Promise.resolve() };
  /** Vérification faite une fois `closed` montré. */
  const onClosed = { run: (): void => undefined };
  /**
   * Évènement de session émis tout de suite (dans l'`act` de l'appel qui le provoque, ou celui du test).
   * `opening` suit `closed` de la session remplacée, montré avant lui (deux événements séparés).
   */
  const announce = async (session: number, state: "opening" | "ready" | "failed", error: unknown = null): Promise<void> => {
    if (state === "opening") {
      transport.emit({ type: "session", session: holder.current, state: "closed", error: null });
      await new Promise((resolve) => setTimeout(resolve, 0));
      onClosed.run();
    }
    states.set(session, state);
    holder.current = session;
    transport.emit({ type: "session", session, state, error: error as never });
  };
  transport
    .on("structure", async (r) => {
      const ready = states.get(r.session) === "ready";
      if (ready && r.session !== 1) await readyTree.gate;
      return {
        type: "ready",
        session: r.session,
        value: syntheticOttTree([0, 1].map((n) => ottVariant(n, { analyzed: ready && which.get(r.session) === n }))),
      };
    })
    .on("session", () => {
      const st = states.get(holder.current) ?? "opening";
      return st === "ready" ? syntheticReadySession(holder.current) : syntheticOpeningSession(holder.current);
    })
    .on("analyze_variant", (r) => {
      const id = holder.next++;
      which.set(id, r.variant);
      return new Promise<number>((resolve) => {
        holder.waiting = { id, resolve: () => resolve(id) };
      });
    })
    .on("analyze_rendition", () => 9)
    .on("select_video", (r) => ({ session: r.session, value: null }));
  const calls = (m: string): unknown[] => transport.calls.filter((c) => c.method === m).map((c) => c.request);
  return {
    transport,
    calls,
    onClosed,
    readyTree,
    /** `opening` de la session que la requête en cours ouvre : émis AVANT la réponse, comme le moteur. */
    opening: async (): Promise<number> => {
      for (let i = 0; i < 100 && holder.waiting === null; i++) await new Promise((resolve) => setTimeout(resolve, 5));
      const id = holder.waiting?.id ?? 0;
      await act(async () => {
        await announce(id, "opening");
        await Promise.resolve();
      });
      return id;
    },
    /** Réponse de la requête en cours. */
    answer: () =>
      act(async () => {
        holder.waiting?.resolve();
        holder.waiting = null;
        await Promise.resolve();
      }),
    finish: (session: number) =>
      act(async () => {
        await announce(session, "ready");
        await Promise.resolve();
      }),
    fail: (session: number, error: unknown = { type: "io" }) =>
      act(async () => {
        await announce(session, "failed", error);
        await Promise.resolve();
      }),
  };
}

let restore: () => void = () => undefined;
beforeEach(() => {
  restore = installPanelGeometry();
});
afterEach(() => restore());

const PREFS = { layout: { structure: 20, data: 25, report: 30 }, hidden: { structure: false, data: false, report: false } };
const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };


const rowOf = (n: number): HTMLElement => {
  const r = screen.getAllByTestId("tree-row").find((x) => x.dataset["node"] === `variant:${n}`);
  if (r === undefined) throw new Error("ligne absente");
  return r;
};

async function startAnalysis(e: ReturnType<typeof engine>, variant: number): Promise<void> {
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  fireEvent.click(rowOf(variant));
  fireEvent.click(screen.getByTestId("tree-analyze-variant"));
  await e.opening();
  await e.answer();
  await screen.findByTestId("tree-analyze-cancel");
}

test("the main screen stays during the wait, shows the pending variant and cancel, then the analyzed variant", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  expect(screen.queryByTestId("welcome")).toBeNull();
  expect(rowOf(1)).toHaveAttribute("aria-busy", "true");
  expect(rowOf(1)).not.toHaveAttribute("aria-current");
  await e.finish(2);
  await waitFor(() => expect(rowOf(1)).toHaveAttribute("aria-current", "true"));
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
});

test("a failed variant session is told in an error dialog, and closing it returns to the manifest", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  await e.fail(2);
  const dialog = await screen.findByRole("alertdialog");
  fireEvent.keyDown(dialog, { key: "Escape" });
  await waitFor(() =>
    expect(e.calls("analyze_variant")).toEqual([
      { session: 1, variant: 1 },
      { session: 2, variant: null },
    ]),
  );
});

test("cancelling returns to the manifest alone, on the same state, never as a cancellable wait", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  const cancel = screen.getByTestId("tree-analyze-cancel");
  expect(cancel).toHaveAttribute("tabindex", "0");
  expect(cancel).toHaveAttribute("aria-keyshortcuts", "Escape");
  // Double clic, puis Échap : un seul retour, le moteur émet `opening` avant de répondre.
  fireEvent.click(cancel);
  fireEvent.click(cancel);
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  // Session de retour en ouverture (`opening` avant la réponse) : ni attente ni « Annuler ».
  await e.opening();
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
  expect(rowOf(1)).not.toHaveAttribute("aria-busy");
  expect(screen.queryByTestId("welcome")).toBeNull();
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await e.answer();
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await e.finish(3);
  expect(e.calls("analyze_variant")).toEqual([
    { session: 1, variant: 1 },
    { session: 2, variant: null },
  ]);
  expect(e.calls("close")).toEqual([]);
  expect(e.calls("open_url")).toEqual([]);
  expect(screen.queryByTestId("welcome")).toBeNull();
});

test("cancelling returns to the variant analyzed before, and a rendition goes through analyze_rendition", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(true);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await e.opening();
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await e.answer();
  expect(e.calls("analyze_variant")).toEqual([
    { session: 1, variant: 1 },
    { session: 2, variant: 0 },
  ]);
  expect(rowOf(0)).not.toHaveAttribute("aria-busy");
  await e.finish(3);
  await waitFor(() => expect(rowOf(0)).toHaveAttribute("aria-current", "true"));
  expect(rowOf(0)).not.toHaveAttribute("aria-busy");
});

test("Enter on the pending variant cancels the wait", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Enter" });
  await e.opening();
  await e.answer();
  await e.finish(3);
  expect(e.calls("analyze_variant")).toHaveLength(2);
});

test("a double click on Analyze never cancels, and Cancel only exists once the engine answered", async () => {
  covers("UI.OTT.TREE.01");
  let answer: (id: number) => void = () => undefined;
  const e = engine(false);
  e.transport.on("analyze_variant", () => new Promise<number>((resolve) => (answer = resolve)));
  const { store } = renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  fireEvent.click(rowOf(1));
  const analyze = screen.getByTestId("tree-analyze-variant");
  fireEvent.click(analyze);
  fireEvent.click(analyze);
  expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Escape" });
  await act(async () => {
    await store.getState().cancelVariant();
  });
  expect(e.calls("analyze_variant")).toEqual([{ session: 1, variant: 1 }]);
  await act(async () => {
    answer(2);
    await Promise.resolve();
  });
  act(() => store.setState({ sessionId: 2, session: syntheticOpeningSession(2) }));
  await screen.findByTestId("tree-analyze-cancel");
  expect(screen.getByTestId("tree-analyze-cancel").closest(".st-actionrow")).toHaveClass("st-actionrow-end");
});

test("the manifest tree and the tab bar stay rendered while the variant session's tree is read", async () => {
  // Revue finale (T17) : pendant l'attente, l'arbre du manifeste reste affiché (ni l'arbre ni la
  // barre d'onglets ne disparaissent le temps que la session de la variante rende le sien).
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  let release: () => void = () => undefined;
  const gate = new Promise<void>((resolve) => (release = resolve));
  const tree = (analyzed: boolean) =>
    syntheticOttTree([0, 1].map((n) => ottVariant(n, { analyzed: analyzed && n === 1 })));
  e.transport.on("structure", async (r) => {
    if (r.session !== 1) await gate;
    return { type: "ready", session: r.session, value: tree(false) };
  });
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  const tabs = (): string[] => screen.queryAllByRole("tab").map((t) => t.id);
  const before = tabs();
  expect(before.length).toBeGreaterThan(0);
  let closed = 0;
  e.onClosed.run = () => {
    closed++;
    expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
    expect(tabs()).toEqual(before);
  };
  fireEvent.click(rowOf(1));
  fireEvent.click(screen.getByTestId("tree-analyze-variant"));
  await e.opening();
  expect(closed).toBe(1);
  expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
  expect(tabs()).toEqual(before);
  await e.answer();
  // La lecture de l'arbre de la session 2 n'a pas encore répondu : l'arbre du manifeste reste.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 30));
  });
  expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
  expect(tabs()).toEqual(before);
  expect(rowOf(1)).toHaveAttribute("aria-busy", "true");
  // Session prête avant son arbre : de même.
  await e.finish(2);
  expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
  expect(tabs()).toEqual(before);
  await act(async () => {
    release();
    await Promise.resolve();
  });
  expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
});

test("between ready and its tree, no second analysis can start and the tabs do not move", async () => {
  // L'arbre lu pendant l'attente (celui du manifeste) ne dit aucune variante analysée : tant que
  // celui de la session prête n'est pas lu, il est montré occupé.
  covers("UI.OTT.TREE.01");
  const e = engine(true);
  let release: () => void = () => undefined;
  e.readyTree.gate = new Promise<void>((resolve) => (release = resolve));
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await startAnalysis(e, 1);
  // Arbre de la session 2 lu pendant l'attente.
  await waitFor(() => expect(e.calls("structure")).toContainEqual({ session: 2 }));
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 10));
  });
  const tabs = (): string[] => screen.queryAllByRole("tab").map((t) => t.id);
  const before = tabs();
  await e.finish(2);
  fireEvent.click(rowOf(1));
  expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
  fireEvent.keyDown(screen.getByTestId("tree"), { key: "Enter" });
  expect(e.calls("analyze_variant")).toHaveLength(1);
  expect(tabs()).toEqual(before);
  await act(async () => {
    release();
    await Promise.resolve();
  });
  await waitFor(() => expect(rowOf(1)).toHaveAttribute("aria-current", "true"));
  expect(e.calls("analyze_variant")).toHaveLength(1);
});

test("a failed variant session keeps the main screen, its tab and its tree, before and after « Fermer »", async () => {
  covers("UI.OTT.TREE.01");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  const shell = screen.getByTestId("shell");
  const tab = (): string | undefined => screen.queryAllByRole("tab").find((x) => x.getAttribute("aria-selected") === "true" && x.id.startsWith("tab-"))?.id;
  fireEvent.click(document.getElementById("tab-manifest") as HTMLElement);
  await startAnalysis(e, 1);
  await e.fail(2);
  const dialog = await screen.findByRole("alertdialog");
  expect(screen.getByTestId("shell")).toBe(shell);
  expect(screen.queryByTestId("welcome")).toBeNull();
  expect(screen.getAllByTestId("tree-row")).toHaveLength(4);
  expect(tab()).toBe("tab-manifest");
  fireEvent.keyDown(dialog, { key: "Escape" });
  await e.opening();
  expect(screen.getByTestId("shell")).toBe(shell);
  await e.answer();
  await e.finish(3);
  await waitFor(() => expect(rowOf(1)).not.toHaveAttribute("aria-busy"));
  expect(screen.getByTestId("shell")).toBe(shell);
  expect(tab()).toBe("tab-manifest");
});

test("a failed variant session can be described: the export takes the place of its dialog, then gives it back", async () => {
  covers("DIAG.EXPORT.01");
  const e = engine(false);
  e.transport.on("export_diagnostic", (r) => ({ session: r.session, value: { job: 9 } }));
  renderWithApp(<App />, { transport: e.transport, state: { ...READY, settings: syntheticSettings() }, prefs: PREFS });
  await startAnalysis(e, 1);
  await e.fail(2);
  fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Exporter un diagnostic…" }));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  await waitFor(() => expect(screen.getByTestId("export-start")).toHaveAttribute("aria-disabled", "false"));
  fireEvent.click(screen.getByTestId("export-start"));
  await waitFor(() => expect(e.calls("export_diagnostic")).toEqual([{ session: 2, export: { path: expect.stringMatching(/\/diagnostic\.txt$/) as unknown, lang: "fr" } }]));
  await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
  act(() =>
    e.transport.emit({
      type: "job",
      job: { job: 9, session: 2, kind: "export", priority: "background", state: "done", progress: 1, step: null, runs: [], error: null },
    }),
  );
  fireEvent.click(screen.getByTestId("export-close"));
  expect(screen.getByRole("alertdialog")).toBeInTheDocument();
});

test("a variant missing from a local copy: the dialog says so, with what to do, and nothing about the network", async () => {
  covers("NET.DL.03");
  const e = engine(false);
  renderWithApp(<App />, { transport: e.transport, state: { ...READY, settings: syntheticSettings() }, prefs: PREFS });
  await waitFor(() => expect(screen.getAllByTestId("tree-row")).toHaveLength(4));
  await startAnalysis(e, 1);
  await e.fail(2, { type: "unsupported", reason: "not_copied" });
  const dialog = await screen.findByRole("alertdialog");
  expect(dialog).toHaveTextContent("Contenu absent de la copie locale");
  expect(dialog).not.toHaveTextContent("Format non pris en charge");
  expect(dialog).toHaveTextContent("Absent de la copie locale");
  expect(dialog).toHaveTextContent("ouvrir le manifeste d’origine ou refaire la copie");
  expect(dialog).not.toHaveTextContent(/injoignable|serveur/i);
});
