import type { Analyses, AnalysisKind, ApiError, StartAnalysisRequest } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { syntheticTrJob } from "../../test/fixtures/syntheticTransport";
import { renderWithApp } from "../../test/render";
import { AnalysisBanner } from "./AnalysisBanner";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** État des analyses : `started` déjà lancées. */
function analyses(started: AnalysisKind[]): Analyses {
  return {
    analyses: (["tr101290", "bitrate", "syntax"] as const).map((kind) => ({
      kind,
      available: true,
      current: started.includes(kind)
        ? { kind, run: 1, state: "running", bytes_done: 0, bytes_total: 100, job: 3 }
        : null,
      auto: false,
    })),
  };
}

function setup(started: AnalysisKind[] = [], decided = true) {
  const transport = new FakeTransport()
    .on("analyses", (r) => {
      const v = analyses(started);
      // Avant la décision du moteur, `auto` vaut `null` : rien à proposer.
      return { session: r.session, value: decided ? v : { analyses: v.analyses.map((a) => ({ ...a, auto: null })) } };
    })
    .on("start_analysis", (r) => ({ session: r.session, value: { jobs: [3, 4] } }))
    .on("session", () => syntheticReadySession(1));
  const settings = syntheticSettings();
  const r = renderWithApp(<AnalysisBanner />, {
    transport,
    state: { sessionId: 1, session: syntheticReadySession(1), settings },
  });
  return { ...r, transport };
}

const KINDS: AnalysisKind[] = ["tr101290", "bitrate", "syntax"];
const startCalls = (t: FakeTransport): StartAnalysisRequest[] =>
  t.calls.filter((c) => c.method === "start_analysis").map((c) => c.request as StartAnalysisRequest);

describe("analysis banner", () => {
  test("analysis banner proposes the received kinds and launches only on demand", async () => {
    const { transport } = setup([], false);
    await waitFor(() => expect(transport.calls.some((c) => c.method === "analyses")).toBe(true));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    transport.on("analyses", (r) => ({ session: r.session, value: analyses([]) }));
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    const banner = await screen.findByTestId("analysis-banner");
    // Raison dite d'après les réglages (décodage matériel désactivé), jamais déduite.
    expect(plain(banner.textContent)).toContain("Décodage matériel désactivé");
    expect(plain(banner.textContent)).toContain("À lancer : TR 101 290, débits, syntaxe");
    // Jamais de lancement implicite.
    await waitFor(() => expect(transport.calls.some((c) => c.method === "analyses")).toBe(true));
    expect(startCalls(transport)).toEqual([]);
    fireEvent.click(screen.getByTestId("analysis-launch"));
    await waitFor(() => expect(startCalls(transport)).toEqual([{ session: 1, kinds: KINDS }]));
    await waitFor(() => expect(screen.queryByTestId("analysis-banner")).toBeNull());
  });

  test("later hides the proposal for the session without launching", async () => {
    const { transport } = setup();
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    fireEvent.click(await screen.findByTestId("analysis-later"));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    expect(startCalls(transport)).toEqual([]);
    // Un événement d'une autre session est ignoré.
    act(() => transport.emit({ type: "analysis_available", session: 9, kinds: KINDS }));
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
  });

  test("proposal leaves out the analyses already started", async () => {
    const { transport } = setup(["tr101290", "bitrate"]);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    fireEvent.click(screen.getByTestId("analysis-launch"));
    await waitFor(() => expect(startCalls(transport)).toEqual([{ session: 1, kinds: ["syntax"] }]));
  });

  test("proposal is rebuilt from the engine state without the event", async () => {
    // Page rechargée : l'événement est passé, `analyses` suffit à retrouver la proposition.
    setup(["tr101290"]);
    const banner = await screen.findByTestId("analysis-banner");
    expect(plain(banner.textContent)).toContain("À lancer : débits, syntaxe");
  });

  test("an unreadable analysis state proposes nothing and says so", async () => {
    const { transport } = setup();
    const io: ApiError = { type: "io", kind: "other" };
    transport.on("analyses", () => io);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    expect(await screen.findByTestId("analysis-banner-failed")).toHaveTextContent(/n’a pas pu être lu/);
    expect(screen.queryByTestId("analysis-launch")).toBeNull();
    // « Réessayer » relit l'état ; lu, la proposition revient.
    transport.on("analyses", (r) => ({ session: r.session, value: analyses(["tr101290", "bitrate"]) }));
    fireEvent.click(screen.getByTestId("analysis-reread"));
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    expect(startCalls(transport)).toEqual([]);
  });

  test("a refused launch is said in the banner", async () => {
    const { transport } = setup();
    const refused: ApiError = { type: "not_ready", reason: "index_incomplete" };
    transport.on("start_analysis", () => refused);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    fireEvent.click(await screen.findByTestId("analysis-launch"));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Indexation pas encore terminée/);
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
  });

  test("a pass just launched from a view disables launch until the analyses are read again", async () => {
    const { transport } = setup();
    const banner = await screen.findByTestId("analysis-banner");
    expect(plain(banner.textContent)).toContain("À lancer : TR 101 290, débits, syntaxe");
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
    // Passe transport lancée depuis la vue : relecture en attente, « Lancer » inactif.
    let answer: (() => void) | null = null;
    transport.on(
      "analyses",
      (r) =>
        new Promise((resolve) => {
          answer = () => resolve({ session: r.session, value: analyses(["tr101290", "bitrate"]) });
        }),
    );
    act(() => transport.emit({ type: "job", job: syntheticTrJob("running", 0) }));
    await waitFor(() => expect(answer).not.toBeNull());
    expect(screen.getByTestId("analysis-launch")).toBeDisabled();
    // Relue : seule la syntaxe reste proposée, « Lancer » de nouveau actif.
    act(() => answer?.());
    await waitFor(() => expect(plain(screen.getByTestId("analysis-banner").textContent)).toContain("À lancer : syntaxe"));
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
    expect(startCalls(transport)).toEqual([]);
  });

  test("a lifecycle step of the session reads the analyses again", async () => {
    const { transport } = setup();
    await screen.findByTestId("analysis-banner");
    const reads = transport.calls.filter((c) => c.method === "analyses").length;
    transport.on("analyses", (r) => ({ session: r.session, value: analyses(["tr101290", "bitrate", "syntax"]) }));
    act(() =>
      transport.emit({ type: "lifecycle", message: { seq: 7, severity: "info", message: { id: "lifecycle-x", params: [] } } }),
    );
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "analyses").length).toBeGreaterThan(reads));
    await waitFor(() => expect(screen.queryByTestId("analysis-banner")).toBeNull());
  });
});
