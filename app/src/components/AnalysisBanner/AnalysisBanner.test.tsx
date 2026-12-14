import type { Analyses, AnalysisKind, ApiError, StartAnalysisRequest } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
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

function setup(started: AnalysisKind[] = []) {
  const transport = new FakeTransport()
    .on("analyses", (r) => ({ session: r.session, value: analyses(started) }))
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
    const { transport } = setup();
    expect(screen.queryByTestId("analysis-banner")).toBeNull();
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    const banner = await screen.findByTestId("analysis-banner");
    expect(plain(banner.textContent)).toContain("Décodage logiciel");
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

  test("a refused launch is said in the banner", async () => {
    const { transport } = setup();
    const refused: ApiError = { type: "not_ready", reason: "index_incomplete" };
    transport.on("start_analysis", () => refused);
    act(() => transport.emit({ type: "analysis_available", session: 1, kinds: KINDS }));
    fireEvent.click(await screen.findByTestId("analysis-launch"));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Indexation pas encore terminée/);
    expect(screen.getByTestId("analysis-launch")).toBeEnabled();
  });
});
