// Onglet Variantes (UI.SEG.TAB.01, HLS.CHECK.07) : une ligne par variante et par rendu, mini-frise
// de l'alignement des segments, « Analyser » passé par le store (attente, « Annuler », refus), pas
// de bouton pour une variante injoignable.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticAlignmentPage, syntheticVariantsSummary } from "../../test/fixtures/syntheticOtt";
import { renderWithApp } from "../../test/render";
import { VariantsSummary } from "./VariantsSummary";

const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };

/**
 * Moteur dans l'ordre réel : `analyze_variant` ouvre la session suivante, dont `opening` est émis
 * AVANT la réponse (`opening`, puis `answer`). `refuse` : la demande est refusée.
 */
function engine(o: { refuse?: boolean } = {}) {
  const holder: { waiting: { id: number; resolve: () => void } | null; next: number } = { waiting: null, next: 2 };
  const transport = new FakeTransport()
    .on("variants", (r) => ({ type: "ready", session: r.session, value: syntheticVariantsSummary() }))
    .on("segment_alignment", (r) => ({ type: "ready", session: r.session, value: syntheticAlignmentPage() }))
    .on("session", () => syntheticReadySession(1))
    .on("analyze_variant", () => {
      if (o.refuse === true) return { type: "invalid_request", field: "variant" } as never;
      const id = holder.next++;
      return new Promise<number>((resolve) => {
        holder.waiting = { id, resolve: () => resolve(id) };
      });
    });
  return {
    transport,
    opening: async (): Promise<number> => {
      await waitFor(() => expect(holder.waiting).not.toBeNull());
      const id = holder.waiting?.id ?? 0;
      await act(async () => {
        transport.emit({ type: "session", session: id, state: "opening", error: null });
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
  };
}

const row = (v: number): HTMLElement => {
  const r = screen.getAllByTestId("vs-variant").find((x) => x.dataset["variant"] === String(v));
  if (r === undefined) throw new Error(`variante ${v} absente`);
  return r;
};

test("one row per variant and rendition; the 404 variant is red without a button; the strip marks the misaligned segment", async () => {
  covers("UI.SEG.TAB.01", "HLS.CHECK.07");
  renderWithApp(<VariantsSummary />, { transport: engine().transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  expect(screen.getAllByTestId("vs-rendition")).toHaveLength(2);
  expect(screen.getByTestId("vs-counts")).toHaveTextContent("4 variantes · 2 rendus · 1 injoignable");
  // Variante analysée : marquée, sans bouton.
  expect(row(0)).toHaveAttribute("aria-current", "true");
  expect(within(row(0)).getByTestId("vs-analyzed")).toBeInTheDocument();
  expect(within(row(0)).queryByTestId("vs-analyze")).toBeNull();
  // Injoignable : LED rouge, raison dite, aucun bouton.
  expect(row(3)).toHaveAttribute("data-led", "err");
  expect(within(row(3)).getByTestId("vs-error")).toHaveTextContent("injoignable (404)");
  expect(within(row(3)).queryByRole("button")).toBeNull();
  // Mini-frise : la 720p a une case hors tolérance (séquence 418, +40 ms), la 540p aucune.
  const out = within(row(1)).getAllByTestId("vs-strip-cell").filter((c) => c.dataset["out"] === "true");
  expect(out).toHaveLength(1);
  expect(out[0]).toHaveAttribute("data-seq", "418");
  expect(within(row(1)).getByTestId("vs-strip").textContent).toContain("+40\u00a0ms · 418");
  expect(within(row(2)).getAllByTestId("vs-strip-cell").some((c) => c.dataset["out"] === "true")).toBe(false);
  expect(within(row(0)).getByTestId("vs-strip")).toHaveTextContent("base");
  // Rendus audio : analyse avec M9, sans bouton.
  expect(within(screen.getAllByTestId("vs-rendition")[0] as HTMLElement).queryByRole("button")).toBeNull();
});

test("« Analyser » goes through the store: same wait, Cancel focused, cancel returns to the variant analyzed before", async () => {
  covers("UI.SEG.TAB.01");
  const e = engine();
  const { store, transport } = renderWithApp(<VariantsSummary />, { transport: e.transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  fireEvent.click(within(row(2)).getByTestId("vs-analyze"));
  expect(store.getState().variantRequest).toMatchObject({ from: 1, variant: 2, previous: { kind: "variant", index: 0 }, kind: "analysis" });
  const id = await e.opening();
  await e.answer();
  // Attente visible sur la ligne, autres boutons inactifs, « Annuler » focalisé.
  await waitFor(() => expect(screen.getByTestId("vs-cancel")).toHaveFocus());
  const cancel = screen.getByTestId("vs-cancel");
  expect(row(2)).toHaveAttribute("aria-busy", "true");
  expect(row(2)).toHaveAttribute("data-led", "run");
  expect(within(row(1)).getByTestId("vs-analyze")).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(within(row(1)).getByTestId("vs-analyze"));
  fireEvent.click(cancel);
  await waitFor(() =>
    expect(transport.calls.filter((c) => c.method === "analyze_variant").map((c) => c.request)).toEqual([
      { session: 1, variant: 2 },
      { session: id, variant: 0 },
    ]),
  );
  expect(store.getState().variantRequest).toMatchObject({ kind: "return", variant: 0 });
  expect(store.getState().session).toEqual(syntheticOpeningSession(id));
  // « Annuler » parti : le focus ne tombe jamais sur body ; une fois revenu, il va à la ligne analysée.
  await act(async () => {
    transport.emit({ type: "session", session: id, state: "ready", error: null });
    await Promise.resolve();
  });
  await waitFor(() => expect(screen.getByTestId("variants-summary").contains(document.activeElement)).toBe(true));
  expect(document.body).not.toHaveFocus();
});

test("a refused analysis is told, and the button keeps the focus", async () => {
  covers("UI.SEG.TAB.01");
  renderWithApp(<VariantsSummary />, { transport: engine({ refuse: true }).transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  const button = within(row(2)).getByTestId("vs-analyze");
  act(() => button.focus());
  fireEvent.click(button);
  expect(await screen.findByTestId("vs-notice")).toHaveTextContent("Analyse refusée");
  await waitFor(() => expect(within(row(2)).getByTestId("vs-analyze")).toHaveFocus());
  expect(row(2)).not.toHaveAttribute("aria-busy");
});

test("a segment out of tolerance beyond the strip's 200 sequences: the row is not called aligned", async () => {
  covers("UI.SEG.TAB.01", "HLS.CHECK.07");
  // 1 800 séquences ; la frise lit les 200 premières, toutes dans la tolérance ; le moteur compte
  // 2 segments hors tolérance pour la 540p (séquence 900, par exemple).
  const rows = Array.from({ length: 200 }, (_, k) => ({
    seq: k,
    reconstructed: false,
    starts_s: [k * 6, k * 6, k * 6],
    offsets_ms: [0, 0, 0],
    out_of_tolerance: [false, false, false],
  }));
  const summary = syntheticVariantsSummary();
  const transport = new FakeTransport()
    .on("variants", (r) => ({
      type: "ready",
      session: r.session,
      value: { ...summary, variants: summary.variants.map((v) => (v.variant === 2 ? { ...v, misaligned: 2 } : v)) },
    }))
    .on("segment_alignment", (r) => ({ type: "ready", session: r.session, value: { ...syntheticAlignmentPage(), total: 1800, rows } }))
    .on("session", () => syntheticReadySession(1));
  renderWithApp(<VariantsSummary />, { transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  const text = within(row(2)).getByTestId("vs-strip-text");
  expect(text).toHaveTextContent("2 hors tolérance");
  expect(text).toHaveAttribute("data-bad", "true");
  expect(within(row(2)).getByTestId("vs-strip").getAttribute("aria-label")).toContain("au-delà des séquences de la frise");
  // La frise dit sa couverture partielle.
  expect(screen.getByTestId("vs-align-window").textContent).toBe("Frise\u00a0: séquences 0–199 sur 1\u202f800");
  // La 720p (misaligned 1 dans la synthèse) n'est pas dite alignée non plus ; la base reste « base ».
  expect(within(row(1)).getByTestId("vs-strip-text")).toHaveAttribute("data-bad", "true");
  expect(within(row(0)).getByTestId("vs-strip-text")).toHaveTextContent("base");
});
