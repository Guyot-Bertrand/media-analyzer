import type { FramesWindow } from "@contract";
import { describe, expect, test } from "vitest";
import { SYNTHETIC_VIDEO } from "../../test/fixtures/syntheticEngine";
import { syntheticFrame, syntheticPoint, syntheticSeries } from "../../test/fixtures/syntheticBitrate";
import { isReduced, pointAt, sliceSeconds, stacked, timeToFrame } from "./series";

const window = (published: number): FramesWindow => ({ video: SYNTHETIC_VIDEO, mode: "all", published, items: [] });

describe("bitrate series helpers", () => {
  test("time to frame takes the frame the engine located for the point under the time", () => {
    const s = syntheticSeries(10);
    // Point 4 : tranche 24, placé à 2,4 s d'arrivée ; image 20 rendue par le moteur.
    expect(timeToFrame(2.43, s, 100)).toBe(20);
    expect(timeToFrame(2.37, s, 100)).toBe(20);
    expect(timeToFrame(2.4, s, window(100))).toBe(20);
    // Avant la première tranche et après la dernière : le point le plus proche.
    expect(timeToFrame(0, s, 100)).toBe(0);
    expect(timeToFrame(99, s, 100)).toBe(45);
  });

  test("time to frame falls back on the nearest point that has a frame", () => {
    const points = [
      syntheticPoint(10, 11, null),
      syntheticPoint(11, 12, syntheticFrame(7)),
      syntheticPoint(12, 13, null),
      syntheticPoint(13, 14, null),
      syntheticPoint(14, 15, syntheticFrame(30)),
    ];
    const s = { analysis: null, points };
    expect(timeToFrame(1.04, s, 100)).toBe(7);
    expect(timeToFrame(1.24, s, 100)).toBe(7);
    expect(timeToFrame(1.36, s, 100)).toBe(30);
  });

  test("a point still waiting for its frame never leads to another frame", () => {
    const points = [syntheticPoint(10, 11, syntheticFrame(7)), syntheticPoint(11, 12, null, true)];
    const s = { analysis: null, points };
    expect(timeToFrame(1.1, s, 100)).toBe(-1);
    expect(timeToFrame(1.0, s, 100)).toBe(7);
  });

  test("time to frame stays within the published frames and says when there is none", () => {
    const s = syntheticSeries(10);
    expect(timeToFrame(99, s, 12)).toBe(11);
    expect(timeToFrame(99, s, window(0))).toBe(-1);
    expect(timeToFrame(1, { analysis: null, points: [] }, 100)).toBe(-1);
    expect(timeToFrame(1, { analysis: null, points: [syntheticPoint(10, 11, null)] }, 100)).toBe(-1);
  });

  test("point at a time is the nearest by the start of its slices", () => {
    const s = syntheticSeries(10, 3);
    expect(sliceSeconds(25)).toBeCloseTo(2.5, 12);
    expect(pointAt(2.0, s.points)).toBe(0);
    // Points à 2,0 s, 2,3 s, 2,6 s, 2,9 s… : 2,95 s est au plus près du 4e, 2,52 s du 3e.
    expect(pointAt(2.95, s.points)).toBe(3);
    expect(pointAt(2.52, s.points)).toBe(2);
    expect(pointAt(-5, s.points)).toBe(0);
    expect(pointAt(500, s.points)).toBe(9);
    expect(pointAt(1, [])).toBe(-1);
  });

  test("a series grouped by the engine is said reduced", () => {
    expect(isReduced(syntheticSeries(10, 1).points)).toBe(false);
    expect(isReduced(syntheticSeries(10, 3).points)).toBe(true);
    expect(isReduced([])).toBe(false);
  });

  test("stacked bands pile the engine values of each pid in order", () => {
    const s = syntheticSeries(2);
    const bands = stacked(s.points);
    expect(bands).toHaveLength(5);
    expect(bands[0]).toEqual([10_000, 10_000]);
    expect(bands[1]).toEqual([4_030_000, 4_031_000]);
    expect(bands[4]).toEqual([6_020_000, 6_021_000]);
  });
});
