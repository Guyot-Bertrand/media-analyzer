// LED de Syntaxe et de Timing : Syntaxe ne compte que ses sous-familles ; Timing dit ce que l'onglet dit de la vidéo
// choisie, et ne lance jamais rien.
import type { AnalysisKind, ReportFilter, RunState, TimingView } from "@contract";
import { act, screen, waitFor } from "@testing-library/react";
import type { JSX } from "react";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticEpisode, syntheticTimingView } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { useTabLeds } from "./useTabLeds";

const OTHER = 0x0200;
const CLEAN: Partial<TimingView> = { verdict: "ok", episodes: [], episodes_total: 0, buffers: { type: "done" } };
const FAULT: Partial<TimingView> = { verdict: "warning", episodes: [syntheticEpisode()], episodes_total: 1 };

function Leds(): JSX.Element {
  const leds = useTabLeds(1);
  return <output data-testid="leds">{`${leds.syntax ?? "-"} ${leds.timing ?? "-"}`}</output>;
}

/** Moteur : états des analyses, messages par sous-famille vidéo, et vue de timing des vidéos dont l'analyse est lancée. */
function engine(runs: Partial<Record<AnalysisKind, RunState>>, faults: Record<string, number>, views: Record<number, Partial<TimingView>> = {}): FakeTransport {
  const count = (f: ReportFilter | undefined): number =>
    Object.entries(faults)
      .filter(([sub]) => f?.families?.includes("video") === true && (f.sub_families === undefined || f.sub_families.includes(sub)))
      .reduce((n, [, k]) => n + k, 0);
  const launched = Object.keys(views).map((video, i) => ({ video: Number(video), job: i + 1 }));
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
        ...(launched.length === 0 ? {} : { timings: launched }),
      },
    }))
    .on("select_video", (r) => ({ session: r.session, value: null }))
    .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 0, warnings: count(r.filter), infos: 0, muted: 0, runs: [0] } }))
    .on("timing_view", (r) => ({ type: "ready", session: r.session, value: syntheticTimingView({ video: r.video, ...CLEAN, ...views[r.video] }) }));
}

const show = (transport: FakeTransport) =>
  renderWithApp(<Leds />, { transport, state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } } });
const leds = (): HTMLElement => screen.getByTestId("leds");
const asked = (t: FakeTransport): number[] => t.calls.filter((c) => c.method === "timing_view").map((c) => (c.request as { video: number }).video);

test("syntax_led_ignores_timing", async () => {
  covers("UI.TIMING.01");
  show(engine({ syntax: "complete" }, { timing: 3, buffer: 2 }, { [SYNTHETIC_VIDEO]: FAULT }));
  await waitFor(() => expect(leds()).toHaveTextContent("ok warn"));
});

test("every other video message still reaches the syntax tab", async () => {
  // Une sous-famille oubliée laisserait l'onglet vert malgré un défaut.
  for (const sub of ["order", "profile", "level", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"]) {
    const r = show(engine({ syntax: "complete" }, { [sub]: 1 }));
    await waitFor(() => expect(leds(), sub).toHaveTextContent("warn off"));
    r.unmount();
  }
});

test("led_green_only_if_all_judged", async () => {
  covers("UI.TIMING.01");
  for (const [over, led] of [
    [{}, "ok"],
    [{ verdict: "not_applicable" }, "info"],
    [{ buffers: { type: "off" } }, "info"],
    [{ buffers: { type: "running", percent: 5 } }, "run"],
    // Règles coupées, ou seuil à 0 : comme le panneau Défauts.
    [{ rules: { threshold_ms: 40, timing: false, buffer: true } }, "info"],
    [{ rules: { threshold_ms: 0, timing: true, buffer: true } }, "info"],
  ] as const) {
    const r = show(engine({ syntax: "complete" }, {}, { [SYNTHETIC_VIDEO]: over }));
    await waitFor(() => expect(leds()).toHaveTextContent(new RegExp(`${led}$`)));
    r.unmount();
  }
});

test("the timing led is the one of the chosen video, never of another", async () => {
  covers("UI.TIMING.01");
  const t = engine({ syntax: "complete" }, { timing: 1 }, { [SYNTHETIC_VIDEO]: {}, [OTHER]: FAULT });
  const { store } = show(t);
  await waitFor(() => expect(leds()).toHaveTextContent("ok ok"));
  act(() => store.getState().selectStream(OTHER, OTHER));
  await waitFor(() => expect(leds()).toHaveTextContent("ok warn"));
  act(() => store.getState().selectStream(SYNTHETIC_VIDEO, SYNTHETIC_VIDEO));
  await waitFor(() => expect(leds()).toHaveTextContent("ok ok"));
});

test("a video whose analysis was never launched is inactive, and reading its led launches nothing", async () => {
  covers("UI.TIMING.01");
  const t = engine({ syntax: "complete", timing: "complete" }, {}, { [SYNTHETIC_VIDEO]: FAULT });
  const { store } = show(t);
  await waitFor(() => expect(leds()).toHaveTextContent("ok warn"));
  act(() => store.getState().selectStream(OTHER, OTHER));
  await waitFor(() => expect(leds()).toHaveTextContent("ok off"));
  await act(() => new Promise((ok) => setTimeout(ok, 30)));
  expect(new Set(asked(t))).toEqual(new Set([SYNTHETIC_VIDEO]));
});
