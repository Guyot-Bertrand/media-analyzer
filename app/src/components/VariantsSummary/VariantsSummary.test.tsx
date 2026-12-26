// Onglet Variantes (UI.SEG.TAB.01, HLS.CHECK.07) : une ligne par variante et par rendu, mini-frise
// de l'alignement des segments, « Analyser » passé par le store (attente, « Annuler », refus), pas
// de bouton pour une variante injoignable.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticAlignmentPage, syntheticVariantsSummary } from "../../test/fixtures/syntheticOtt";
import { dashRep, syntheticDashSummary, syntheticTwoSets } from "../../test/fixtures/syntheticDash";
import { renderWithApp } from "../../test/render";
import { VariantsSummary, dashStripOf } from "./VariantsSummary";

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

test("a rendition whose playlist is unreachable is red and says why, like a variant", async () => {
  covers("UI.SEG.TAB.01");
  const value = syntheticVariantsSummary();
  const first = value.renditions[0];
  if (first === undefined) throw new Error("rendu absent");
  first.error = "timeout";
  const transport = engine().transport.on("variants", (r) => ({ type: "ready", session: r.session, value }));
  renderWithApp(<VariantsSummary />, { transport, state: READY });
  const r = (await screen.findAllByTestId("vs-rendition"))[0] as HTMLElement;
  expect(r).toHaveAttribute("data-led", "err");
  expect(within(r).getByTestId("vs-error")).toHaveTextContent("injoignable (délai dépassé)");
  expect(screen.getByTestId("vs-counts")).toHaveTextContent("2 injoignables");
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

test("the rows stay from the closed session to the new one, and no analysis starts before the summary read at ready", async () => {
  covers("UI.SEG.TAB.01");
  const e = engine();
  let release: () => void = () => undefined;
  let gate: Promise<void> | null = null;
  e.transport.on("variants", async (r) => {
    if (gate !== null) await gate;
    return { type: "ready", session: r.session, value: syntheticVariantsSummary() };
  });
  const { transport } = renderWithApp(<VariantsSummary />, { transport: e.transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(4));
  const emit = (session: number, state: "closed" | "ready"): Promise<void> =>
    act(async () => {
      transport.emit({ type: "session", session, state, error: null });
      await Promise.resolve();
    });
  fireEvent.click(within(row(2)).getByTestId("vs-analyze"));
  await emit(1, "closed");
  expect(screen.getAllByTestId("vs-variant")).toHaveLength(4);
  const id = await e.opening();
  expect(screen.getAllByTestId("vs-variant")).toHaveLength(4);
  await e.answer();
  await waitFor(() => expect(transport.calls.filter((c) => c.method === "variants").map((c) => c.request)).toContainEqual({ session: id }));
  gate = new Promise<void>((resolve) => (release = resolve));
  await emit(id, "ready");
  const analyses = (): number => transport.calls.filter((c) => c.method === "analyze_variant").length;
  expect(within(row(1)).getByTestId("vs-analyze")).toHaveAttribute("aria-disabled", "true");
  fireEvent.click(within(row(1)).getByTestId("vs-analyze"));
  expect(analyses()).toBe(1);
  await act(async () => {
    release();
    await Promise.resolve();
  });
  await waitFor(() => expect(within(row(1)).getByTestId("vs-analyze")).not.toHaveAttribute("aria-disabled"));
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

/** Synthèse d'un MPD ; l'alignement a deux groupes, dont les clés `seq` portent la Period. */
function dashEngine(summary = syntheticDashSummary(), bases = [0, 0, 0, 3, 3]): FakeTransport {
  const rows = [0, 1].flatMap((period) =>
    [0, 1, 2].map((k) => ({
      seq: period * 2 ** 32 + k,
      period,
      number: k + 1,
      places: [0, 1, 2, 3, 4].map((v) => ((v < 3 ? 0 : 1) === period ? { number: k + 1 } : null)),
      reconstructed: false,
      starts_s: period === 0 ? [k * 6, k * 6 + 0.04, k * 6, null, null] : [null, null, null, 348 + k * 6, 348 + k * 6],
      offsets_ms: period === 0 ? [0, 40, 0, null, null] : [null, null, null, 0, 0],
      out_of_tolerance: [false, period === 0, false, false, false],
    })),
  );
  return new FakeTransport()
    .on("variants", (r) => ({ type: "ready", session: r.session, value: summary }))
    .on("segment_alignment", (r) => ({
      type: "ready",
      session: r.session,
      value: { variants: [0, 1, 2, 3, 4], shared: [[], [], [], [], []], base: 0, bases, total: 6, rows, tolerance_ms: 0 },
    }))
    .on("session", () => syntheticReadySession(1));
}

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

test("variants_grouped_by_period_and_set", async () => {
  covers("UI.DASH.TREE.01", "DASH.VAR.04", "DASH.VAR.03");
  // Ordre du moteur gardé tel quel : les groupes viennent de `periods` et `sets`.
  for (const locale of ["fr", "en"] as const) {
    const { unmount } = renderWithApp(<VariantsSummary />, { transport: dashEngine(), state: READY, locale });
    await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(5));
    const lines = [...screen.getByTestId("vs-table").querySelectorAll("tbody tr")].map(
      (tr) => `${(tr as HTMLElement).dataset["testid"]}|${plain(tr.querySelector("th")?.textContent)}`,
    );
    const fr = locale === "fr";
    expect(lines).toEqual([
      `vs-period|Period[0] · p0 start PT0S · ${fr ? "durée" : "duration"} PT5M48S`,
      `vs-set|AdaptationSet[0] · ${fr ? "vidéo" : "video"} · avc1 · SegmentTemplate + SegmentTimeline`,
      "vs-variant|v1080",
      "vs-variant|v720",
      "vs-variant|v540",
      "vs-set|AdaptationSet[1] · audio · mp4a.40.2 · fra · SegmentTemplate",
      "vs-rendition|a-fra",
      `vs-set|AdaptationSet[2] · ${fr ? "texte" : "text"} · stpp · fra · SegmentList`,
      "vs-period|Period[1] · p1 start PT5M48S",
      `vs-set|AdaptationSet[0] · ${fr ? "vidéo" : "video"} · avc1 · SegmentTemplate + SegmentTimeline`,
      "vs-variant|v1080-b",
      "vs-variant|v720-b",
    ]);
    expect(plain(screen.getByTestId("vs-counts").textContent)).toBe(
      fr ? "2 Period · 4 AdaptationSet · 6 Representation analysables" : "2 Periods · 4 AdaptationSets · 6 analyzable Representations",
    );
    unmount();
  }
});

test("a DASH row: same action as HLS, audio with M9, no engine key shown as a number", async () => {
  covers("DASH.VAR.04", "DASH.VAR.03");
  const transport = dashEngine().on("analyze_variant", () => new Promise<number>(() => undefined));
  const { container } = renderWithApp(<VariantsSummary />, { transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(5));
  await waitFor(() => expect(within(row(1)).getByTestId("vs-strip-text")).toHaveTextContent("hors tolérance"));
  // Chaque AdaptationSet a sa base.
  expect([0, 2, 3, 4].map((v) => within(row(v)).getByTestId("vs-strip-text").textContent)).toEqual(["base", "aligné", "base", "aligné"]);
  // Chaque frise ne montre que les segments de sa Period.
  expect(within(row(0)).getAllByTestId("vs-strip-cell")).toHaveLength(3);
  expect(within(row(3)).getAllByTestId("vs-strip-cell")).toHaveLength(3);
  // `seq` = Period << 32 | rang : une clé, jamais montrée.
  expect(container.innerHTML.replace(/[\u00a0\u202f,\s]/g, "")).not.toContain("429496729");
  const audio = screen.getByTestId("vs-rendition");
  expect(audio).toHaveTextContent("Avec M9");
  expect(plain(audio.textContent)).toContain("128 kb/s");
  expect(within(audio).queryByRole("button")).toBeNull();
  fireEvent.click(within(row(4)).getByTestId("vs-analyze"));
  expect(transport.calls.filter((c) => c.method === "analyze_variant").map((c) => c.request)).toEqual([{ session: 1, variant: 4 }]);
});

test("a Representation alone in its AdaptationSet is neither a base nor aligned", async () => {
  covers("DASH.CHECK.06", "DASH.VAR.04");
  renderWithApp(<VariantsSummary />, { transport: dashEngine(syntheticDashSummary(), [0, 0, 0, 3, 4]), state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(5));
  await waitFor(() => expect(within(row(0)).getByTestId("vs-strip-text")).toHaveTextContent("base"));
  for (const v of [3, 4]) {
    expect(within(row(v)).getByTestId("vs-strip-text")).toHaveTextContent(/^—$/);
    expect(row(v)).not.toHaveTextContent("aligné");
  }
});

test("DASH segments: to read, unknown, or counted in the window; never a zero", async () => {
  covers("DASH.SEG.04", "DASH.LIVE.01");
  const base = syntheticDashSummary();
  const segments = [
    dashRep(0, 0, "v1080", { segments: null, index_pending: true, origin: "listed" }),
    dashRep(0, 0, "v720", { segments: null }),
    dashRep(0, 0, "v540", { segments: 6 }),
  ];
  const variants = base.variants.map((v, k) => {
    const dash = segments[k];
    return dash === undefined ? v : { ...v, dash, segments: dash.segments ?? 0, listed_s: dash.segments == null ? 0 : 12 };
  });
  renderWithApp(<VariantsSummary />, { transport: dashEngine({ ...base, variants }), state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(5));
  const cell = (v: number): string => plain(within(row(v)).getByTestId("vs-segments").textContent);
  expect(cell(0)).toBe("segments à lire");
  expect(cell(1)).toBe("—");
  expect(cell(2)).toBe("6 segments · 12 s");
});

test("a DASH audio Representation: a tip that agrees with the tree, its wait shown with Cancel", async () => {
  covers("DASH.VAR.03");
  let analyzed = false;
  const base = syntheticDashSummary();
  const transport = dashEngine()
    .on("variants", (r) => ({ type: "ready", session: r.session, value: { ...base, renditions: base.renditions.map((x) => ({ ...x, analyzed })) } }))
    .on("analyze_rendition", () => 2)
    .on("analyze_variant", () => 3);
  const { store } = renderWithApp(<VariantsSummary />, { transport, state: READY });
  await waitFor(() => expect(screen.getAllByTestId("vs-variant")).toHaveLength(5));
  const audio = (): HTMLElement => screen.getByTestId("vs-rendition");
  expect(plain(within(audio()).getByText("Avec M9").getAttribute("data-tip"))).toBe(
    "Analyse audio avec M9. Table des segments et événements : « Analyser cette Representation » dans l'arbre",
  );
  const emit = (session: number, state: "opening" | "ready") =>
    act(async () => {
      transport.emit({ type: "session", session, state, error: null });
      await Promise.resolve();
    });
  await act(async () => store.getState().analyzeRendition(0, null));
  await emit(2, "opening");
  await waitFor(() => expect(audio()).toHaveAttribute("aria-busy", "true"));
  expect(audio()).toHaveAttribute("data-led", "run");
  expect(audio()).toHaveTextContent("Analyse en attente");
  const cancel = within(audio()).getByTestId("vs-cancel");
  cancel.focus();
  fireEvent.click(cancel);
  await waitFor(() =>
    expect(transport.calls.filter((c) => c.method === "analyze_variant").map((c) => c.request)).toEqual([{ session: 2, variant: null }]),
  );
  await emit(3, "opening");
  await emit(3, "ready");
  await waitFor(() => expect(audio()).not.toHaveAttribute("aria-busy"));
  // « Annuler » parti : le focus reste dans la synthèse.
  await waitFor(() => expect(screen.getByTestId("variants-summary").contains(document.activeElement)).toBe(true));
  // Analysée : dite comme telle.
  analyzed = true;
  await emit(4, "ready");
  await waitFor(() => expect(within(audio()).getByTestId("vs-analyzed")).toBeInTheDocument());
});

test("the worst offset of a Representation names its own segment", () => {
  covers("DASH.CHECK.06");
  const { alignment } = syntheticTwoSets();
  expect(dashStripOf(alignment, 2).worst).toEqual({ offset: 80, at: "$Number$ 101" });
});
