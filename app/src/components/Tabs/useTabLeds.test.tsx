// LED de Syntaxe et de Timing : chacune ne compte que ses sous-familles ; Timing n'est vert qu'une fois tout jugé.
import type { AnalysisKind, ReportFilter, RunState, TimingView } from "@contract";
import { screen, waitFor } from "@testing-library/react";
import type { JSX } from "react";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticTimingView } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { useTabLeds } from "./useTabLeds";

function Leds(): JSX.Element {
  const leds = useTabLeds(1);
  return <output data-testid="leds">{`${leds.syntax ?? "-"} ${leds.timing ?? "-"}`}</output>;
}

const TIMING = ["timing", "buffer"];

/** Moteur : états des analyses, et messages par sous-famille vidéo. */
function engine(runs: Partial<Record<AnalysisKind, RunState>>, faults: Record<string, number>, view: Partial<TimingView> = {}): FakeTransport {
  const count = (f: ReportFilter | undefined): number =>
    Object.entries(faults)
      .filter(([sub]) => f?.families?.includes("video") === true && (f.sub_families === undefined || f.sub_families.includes(sub)))
      .reduce((n, [, k]) => n + k, 0);
  return new FakeTransport()
    .on("analyses", (r) => ({
      session: r.session,
      value: {
        analyses: (Object.entries(runs) as [AnalysisKind, RunState][]).map(([kind, state]) => ({
          kind,
          available: true,
          auto: true,
          current: { kind, run: 1, state, bytes_done: 1, bytes_total: 1, job: 1 },
        })),
        videos: [{ video: SYNTHETIC_VIDEO, pass: { type: "done" }, unjudged: [] }],
      },
    }))
    .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 0, warnings: count(r.filter), infos: 0, muted: 0, runs: [0] } }))
    .on("timing_view", (r) => ({ type: "ready", session: r.session, value: syntheticTimingView({ verdict: "ok", buffers: { type: "done" }, ...view }) }));
}

function show(transport: FakeTransport): void {
  renderWithApp(<Leds />, { transport, state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } } });
}

test("tab_led_counts_timing_and_buffer", async () => {
  covers("UI.TIMING.01");
  const t = engine({ syntax: "complete", timing: "complete" }, { buffer: 1 });
  show(t);
  await waitFor(() => expect(screen.getByTestId("leds")).toHaveTextContent("ok warn"));
  const filters = t.calls.filter((c) => c.method === "report_counts").map((c) => (c.request as { filter?: ReportFilter }).filter);
  expect(filters).toContainEqual({ families: ["video"], sub_families: TIMING });
});

test("syntax_led_ignores_timing", async () => {
  covers("UI.TIMING.01");
  show(engine({ syntax: "complete", timing: "complete" }, { timing: 3, buffer: 2 }));
  await waitFor(() => expect(screen.getByTestId("leds")).toHaveTextContent("ok warn"));
});

test("every other video message still reaches the syntax tab", async () => {
  // Une sous-famille oubliée laisserait l'onglet vert malgré un défaut.
  for (const sub of ["order", "profile", "level", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"]) {
    const t = engine({ syntax: "complete", timing: "complete" }, { [sub]: 1 });
    const r = renderWithApp(<Leds />, { transport: t, state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } } });
    await waitFor(() => expect(screen.getByTestId("leds"), sub).toHaveTextContent("warn info"));
    r.unmount();
  }
});

test("led_green_only_if_all_judged", async () => {
  covers("UI.TIMING.01");
  const both = { syntax: "complete", timing: "complete", buffers: "complete" } as const;
  const led = async (t: FakeTransport): Promise<string> => {
    const r = renderWithApp(<Leds />, { transport: t, state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } } });
    await waitFor(() => expect(screen.getByTestId("leds")).not.toHaveTextContent(/off$/));
    await new Promise((ok) => setTimeout(ok, 20));
    const text = (screen.getByTestId("leds").textContent ?? "").split(" ")[1] ?? "";
    r.unmount();
    return text;
  };
  expect(await led(engine(both, {}))).toBe("ok");
  expect(await led(engine(both, {}, { verdict: "not_applicable" }))).toBe("info");
  expect(await led(engine(both, {}, { buffers: { type: "off" } }))).toBe("info");
  // Buffers pas contrôlés : jamais vert, et la vue n'est pas lue (la lire lancerait une analyse en attente).
  const partial = engine({ syntax: "complete", timing: "complete" }, {});
  expect(await led(partial)).toBe("info");
  expect(partial.calls.some((c) => c.method === "timing_view")).toBe(false);
  const running = engine({ syntax: "complete", timing: "complete", buffers: "running" }, {});
  expect(await led(running)).toBe("run");
});
