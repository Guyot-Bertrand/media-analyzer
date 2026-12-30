import type { TimingUnjudged, TimingView } from "@contract";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { syntheticEpisode, syntheticTimingView } from "../../test/fixtures/syntheticTiming";
import { summary, timingLed } from "./verdict";

const clean = { verdict: "ok", episodes: [], episodes_total: 0, buffers: { type: "done" } } satisfies Partial<TimingView>;
const led = (over: Partial<TimingView>) => timingLed(syntheticTimingView({ ...clean, ...over }));
const gap: TimingUnjudged = { rule: "tim-cadence-step", why: "loss", partial: true, edge: false, exempt: false, count: 1 };

test("green needs every rule on and judged, buffers included", () => {
  covers("UI.TIMING.01");
  expect(led({})).toBe("ok");
  expect(led({ buffers: { type: "off" } })).toBe("info");
  expect(led({ rules: { threshold_ms: 40, timing: false, buffer: true } })).toBe("info");
  expect(led({ rules: { threshold_ms: 40, timing: true, buffer: false } })).toBe("info");
  expect(led({ rules: { threshold_ms: 0, timing: true, buffer: true } })).toBe("info");
  expect(led({ rules: { threshold_ms: 40, timing: false, buffer: false } })).toBe("off");
  expect(led({ unjudged: [gap] })).toBe("info");
  expect(led({ unjudged: [{ ...gap, exempt: true }] })).toBe("ok");
  expect(led({ verdict: "not_applicable" })).toBe("info");
  expect(led({ stale: true })).toBe("info");
});

test("listed defects do not hide the rules that are off", () => {
  covers("UI.TIMING.01");
  const said = (rules: TimingView["rules"], unjudged: TimingUnjudged[] = []): string => summary(syntheticTimingView({ rules, unjudged }), "fr", (id) => id).text;
  expect(said({ threshold_ms: 40, timing: true, buffer: true })).toBe("");
  expect(said({ threshold_ms: 40, timing: true, buffer: false })).toBe("timing-rules-buffer-off");
  expect(said({ threshold_ms: 0, timing: true, buffer: true })).toBe("timing-threshold-off");
  expect(said({ threshold_ms: 40, timing: false, buffer: true }, [gap])).toBe("timing-gaps. timing-rules-timing-off");
});

test("a fault comes first, then the state of both passes", () => {
  const one = (severity: "error" | "warning" | "info", message: number | null = 1) => ({ episodes: [syntheticEpisode({ severity, message })], episodes_total: 1 });
  expect(led({ ...one("error"), verdict: "error" })).toBe("err");
  expect(led({ ...one("warning"), verdict: "warning" })).toBe("warn");
  expect(led({ ...one("info") })).toBe("info");
  // Au-delà du seuil de sourdine : pas listé au rapport, mais compté et tout aussi grave.
  expect(led({ ...one("error", null), verdict: "error" })).toBe("err");
  expect(led({ timing: { type: "running", percent: 3 }, verdict: "pending" })).toBe("run");
  expect(led({ buffers: { type: "running", percent: 3 } })).toBe("run");
  expect(led({ timing: { type: "cancelled", percent: 3 }, verdict: "pending" })).toBe("off");
  expect(led({ timing: { type: "failed", percent: 3 }, verdict: "pending" })).toBe("off");
});

test("an incomplete copy says so first, whatever it makes the rules lose", () => {
  covers("COPY.OPEN.01");
  const why = (unjudged: TimingUnjudged[]): string => {
    let said = "";
    summary(syntheticTimingView({ ...clean, verdict: "not_applicable", unjudged }), "fr", (id, args) => {
      if (id.startsWith("timing-why-")) said = id;
      return typeof args?.["why"] === "string" ? args["why"] : id;
    });
    return said;
  };
  const lost = { ...gap, count: 33 };
  expect(why([lost])).toBe("timing-why-loss");
  expect(why([lost, { ...gap, why: "not_copied", count: 0 }])).toBe("timing-why-not-copied");
});
