// Onglets Variantes et Segments au niveau de l'application (UI.SEG.TAB.01) : ils suivent l'état
// réel de la session (manifeste seul, attente de la reconstitution, variante analysée, fichier
// local), dans l'ordre réel du moteur, et chacun rappelle le raccourci Alt+n de son rang.
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import {
  syntheticOpeningSession,
  syntheticReadySession,
  syntheticStructure,
} from "./test/fixtures/syntheticEngine";
import { syntheticAlignmentPage, syntheticVariantsSummary } from "./test/fixtures/syntheticOtt";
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
 * Moteur dans l'ordre réel : la session 1 est le manifeste seul ; `analyze_variant` ouvre la
 * session suivante (`opening` émis AVANT la réponse), prête à `finish`, la variante demandée
 * analysée (dépliée sur son sous-arbre TS).
 */
function engine() {
  const ready = new Set<number>([1]);
  const which = new Map<number, number | null>([[1, null]]);
  const holder: { current: number; next: number; waiting: { id: number; resolve: () => void } | null } = {
    current: 1,
    next: 2,
    waiting: null,
  };
  const transport = new QuietTransport();
  const analyzed = (session: number): number | null => (ready.has(session) ? (which.get(session) ?? null) : null);
  transport
    .on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticOttTree(
        [0, 1].map((n) =>
          analyzed(r.session) === n ? ottVariant(n, { analyzed: true }, "ok", syntheticStructure().root.children) : ottVariant(n),
        ),
      ),
    }))
    .on("session", () => (ready.has(holder.current) ? syntheticReadySession(holder.current) : syntheticOpeningSession(holder.current)))
    .on("variants", (r) => {
      const s = syntheticVariantsSummary();
      const a = analyzed(r.session);
      return {
        type: "ready",
        session: r.session,
        value: { ...s, variants: s.variants.map((v) => ({ ...v, analyzed: v.variant === a })) },
      };
    })
    .on("segment_alignment", (r) => ({ type: "ready", session: r.session, value: syntheticAlignmentPage() }))
    .on("analyze_variant", (r) => {
      const id = holder.next++;
      which.set(id, r.variant);
      return new Promise<number>((resolve) => {
        holder.waiting = { id, resolve: () => resolve(id) };
      });
    })
    .on("select_video", (r) => ({ session: r.session, value: null }));
  const announce = (session: number, state: "opening" | "ready"): void => {
    if (state === "ready") ready.add(session);
    holder.current = session;
    transport.emit({ type: "session", session, state, error: null });
  };
  return {
    transport,
    opening: async (): Promise<number> => {
      await waitFor(() => expect(holder.waiting).not.toBeNull());
      const id = holder.waiting?.id ?? 0;
      await act(async () => {
        announce(id, "opening");
        await Promise.resolve();
      });
      return id;
    },
    answer: () =>
      act(async () => {
        holder.waiting?.resolve();
        holder.waiting = null;
        await Promise.resolve();
      }),
    finish: (session: number) =>
      act(async () => {
        announce(session, "ready");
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

/** Onglets de la vue centrale, par identifiant (`tab-<id>`), dans l'ordre affiché. */
const tabIds = (): string[] =>
  screen
    .getAllByRole("tab")
    .filter((t) => t.closest(".tabbar") !== null)
    .map((t) => t.id.replace(/^tab-/, ""));

/** Infobulle d'un onglet, ouverte par le focus (texte et raccourci). */
function tooltipOf(id: string): string {
  const tab = document.getElementById(`tab-${id}`);
  if (tab === null) throw new Error(`onglet ${id} absent`);
  act(() => tab.focus());
  const text = screen.getByRole("tooltip").textContent;
  act(() => tab.blur());
  return text;
}

test("a manifest opens on Variantes; the wait keeps it; an analyzed variant adds Segments, each with the Alt+n of its rank", async () => {
  covers("UI.SEG.TAB.01", "UI.MANIFEST.01");
  const e = engine();
  renderWithApp(<App />, { transport: e.transport, state: READY, prefs: PREFS });
  // Manifeste seul : Variantes ouvert, puis Manifeste.
  await screen.findByTestId("variants-summary");
  expect(tabIds()).toEqual(["variants", "manifest"]);
  expect(document.getElementById("tab-variants")).toHaveAttribute("aria-selected", "true");
  expect(tooltipOf("variants")).toContain("Alt+1");
  expect(tooltipOf("manifest")).toContain("Alt+2");
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  // Analyse depuis la synthèse : l'attente garde l'onglet et montre « Annuler » sur la ligne.
  const analyze = screen.getAllByTestId("vs-analyze").find((b) => b.dataset["variant"] === "1");
  if (analyze === undefined) throw new Error("bouton absent");
  fireEvent.click(analyze);
  const id = await e.opening();
  await e.answer();
  expect(await screen.findByTestId("vs-cancel")).toBeInTheDocument();
  // La vue remontée le temps que l'arbre de la session ouverte arrive : « Annuler » garde le focus.
  await waitFor(() => expect(screen.getByTestId("vs-cancel")).toHaveFocus());
  expect(tabIds()).toEqual(["variants", "manifest"]);
  expect(screen.queryByTestId("welcome")).toBeNull();
  // Variante prête : onglets de la vidéo, puis Segments, Manifeste et Variantes, au raccourci de leur rang ;
  // Variantes reste actif (l'analyse y a été lancée, Ruling 29) et le focus va à la ligne analysée.
  await e.finish(id);
  await waitFor(() => expect(tabIds()).toEqual(["video", "syntax", "transport", "bitrate", "timing", "segments", "manifest", "variants"]));
  expect(document.getElementById("tab-variants")).toHaveAttribute("aria-selected", "true");
  expect(screen.queryByTestId("welcome")).toBeNull();
  await waitFor(() => {
    const focused = document.activeElement as HTMLElement | null;
    expect(focused?.dataset["testid"]).toBe("vs-variant");
    expect(focused?.dataset["variant"]).toBe("1");
  });
  expect(document.activeElement).toHaveAttribute("aria-current", "true");
  expect(tooltipOf("segments")).toContain("Alt+6");
  expect(tooltipOf("manifest")).toContain("Alt+7");
  expect(tooltipOf("variants")).toContain("Alt+8");
  fireEvent.keyDown(window, { key: "6", code: "Digit6", altKey: true });
  await screen.findByTestId("segments-view");
  expect(document.getElementById("tab-segments")).toHaveAttribute("aria-selected", "true");
});

test("a local TS has neither Segments, Manifeste nor Variantes", async () => {
  covers("UI.SEG.TAB.01");
  const transport = new QuietTransport()
    .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
    .on("session", () => syntheticReadySession(1))
    .on("select_video", (r) => ({ session: r.session, value: null }));
  renderWithApp(<App />, { transport, state: READY, prefs: PREFS });
  // Session prête annoncée : sa première vidéo est sélectionnée.
  await act(async () => {
    transport.emit({ type: "session", session: 1, state: "ready", error: null });
    await Promise.resolve();
  });
  await waitFor(() => expect(tabIds()).toEqual(["video", "syntax", "transport", "bitrate", "timing"]));
  expect(screen.queryByTestId("variants-summary")).toBeNull();
  expect(screen.queryByTestId("segments-view")).toBeNull();
  expect(screen.queryByTestId("manifest-view")).toBeNull();
});
