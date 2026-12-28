import { expect, test } from "vitest";
import { TIMING_BREAK, TIMING_DURATION, TIMING_S, syntheticTimingSeries } from "../../test/fixtures/syntheticTiming";
import { MIN_SPAN, episodeSpan, knotsOf, mergeSeries, panSpan, pictureAt,
  runsOf, ticksOf, timeOf, valueAt, valueRange, zoomSpan } from "./axis";

const D = TIMING_DURATION;
const whole = syntheticTimingSeries({ video: 1, curves: ["margin", "av"], from: 0, to: D, points: 100 });

test("a zoom keeps the point under the pointer, stays in the file and has a floor", () => {
  const z = zoomSpan([0, D], 0.5, D / 4, D);
  expect(z).toEqual([D / 8, D / 8 + D / 2]);
  expect(zoomSpan(z, 100, D / 4, D)).toEqual([0, D]);
  let tight = z;
  for (let i = 0; i < 40; i++) tight = zoomSpan(tight, 0.5, D / 4, D);
  expect(tight[1] - tight[0]).toBe(MIN_SPAN);
  // Fichier plus court que le plancher : tout le fichier.
  expect(zoomSpan([0, 100], 0.5, 50, 100)).toEqual([0, 100]);
});

test("a pan stops at both ends without changing the zoom", () => {
  expect(panSpan([10 * TIMING_S, 20 * TIMING_S], -50 * TIMING_S, D)).toEqual([0, 10 * TIMING_S]);
  expect(panSpan([10 * TIMING_S, 20 * TIMING_S], 500 * TIMING_S, D)).toEqual([90 * TIMING_S, D]);
});

test("an episode is shown with room on both sides", () => {
  const [from, to] = episodeSpan({ start: 80 * TIMING_S, end: 90 * TIMING_S }, D);
  expect(from).toBeLessThan(80 * TIMING_S);
  expect(to).toBeGreaterThan(90 * TIMING_S);
  const [a, b] = episodeSpan({ start: 0, end: 0 }, D);
  expect(a).toBe(0);
  expect(b - a).toBeGreaterThanOrEqual(MIN_SPAN);
});

test("series are merged on one axis and a break leaves a null, never a value", () => {
  const { xs, columns } = mergeSeries(whole.series);
  expect([...xs].sort((a, b) => a - b)).toEqual(xs);
  expect(new Set(xs).size).toBe(xs.length);
  const margin = columns.get("margin");
  const cut = margin?.min.indexOf(null) ?? -1;
  expect(cut).toBeGreaterThan(0);
  expect(xs[cut]).toBeLessThanOrEqual(TIMING_BREAK);
  expect(margin?.max[cut]).toBeNull();
  expect(margin?.min[cut + 1]).not.toBeNull();
});

test("a break at the very instant of a point keeps both the cut and the value", () => {
  const { xs, columns } = mergeSeries([
    { curve: "margin", stats: null, points: [{ t: 0, min: 1, max: 1, idx: 0 }, { t: 10, min: null, max: null, idx: null }, { t: 10, min: 2, max: 2, idx: 1 }] },
  ]);
  expect(columns.get("margin")?.min).toEqual([1, null, 2]);
  expect(xs[1]).toBeGreaterThan(0);
  expect(xs[1]).toBeLessThan(10);
});

test("a picture and an instant map to each other between two points", () => {
  const knots = knotsOf(whole.series, [{ at: TIMING_BREAK, first_idx: 1500 }]);
  expect(timeOf(knots, 0, D)).toBe(0);
  expect(timeOf(knots, 1010, D)).toBeCloseTo(40.4 * TIMING_S, -4);
  expect(pictureAt(knots, 40.41 * TIMING_S)).toBe(1010);
  // Après le dernier point, sans dépasser le fichier.
  expect(timeOf(knots, 2499, D)).toBeCloseTo(99.96 * TIMING_S, -5);
  expect(timeOf(knots, 9999, D)).toBe(D);
  expect(timeOf([], 3, D)).toBeNull();
  expect(pictureAt([], 3)).toBeNull();
});

test("the value of a picture is the range of its point, none in a hole", () => {
  const points = [
    { t: 0, min: 1, max: 4, idx: 0 },
    { t: 10, min: null, max: null, idx: null },
    { t: 20, min: 7, max: 7, idx: 5 },
  ];
  expect(valueAt(points, 3)).toEqual([1, 4]);
  expect(valueAt(points, 5)).toEqual([7, 7]);
  expect(valueAt([{ t: 0, min: 1, max: 1, idx: 4 }], 2)).toBeNull();
});

test("the scale holds the zero line, the values and the threshold", () => {
  const [low, high] = valueRange([[-38, 620]], 40);
  expect(low).toBeLessThan(-38);
  expect(high).toBeGreaterThan(620);
  const [flat, top] = valueRange([[0, 0]], null);
  expect(flat).toBeLessThan(0);
  expect(top).toBeGreaterThan(0);
  expect(valueRange([], 40)[1]).toBeGreaterThan(40);
});

test("time marks are spread from one end of the window to the other", () => {
  expect(ticksOf([0, 100], 5)).toEqual([0, 25, 50, 75, 100]);
});

test("a slice that holds a break is not drawn: its values are from both sides", () => {
  const p = (t: number, v: number) => ({ t, min: v, max: v, idx: t });
  const { xs, columns } = mergeSeries([
    { curve: "margin", stats: null, points: [p(0, 5), p(100, 4), { t: 200, min: 3, max: 9, idx: 200 }, { t: 260, min: null, max: null, idx: null }, p(300, 9)] },
  ]);
  expect(xs).toEqual([0, 100, 260, 300]);
  expect(columns.get("margin")?.max).toEqual([5, 4, null, 9]);
});

test("runs stop at a break, step over the instants of other curves and are cut at the window", () => {
  const xs = [0, 10, 20, 30, 40, 50];
  expect(runsOf(xs, [0, undefined, 20, null, 40, 50], [0, 50])).toEqual([
    [
      [0, 0],
      [20, 20],
    ],
    [
      [40, 40],
      [50, 50],
    ],
  ]);
  expect(runsOf(xs, [0, 10, 20, 30, 40, 50], [12, 38])).toEqual([
    [
      [12, 12],
      [20, 20],
      [30, 30],
      [38, 38],
    ],
  ]);
  expect(runsOf(xs, [0, undefined, undefined, undefined, undefined, 50], [20, 30])).toEqual([
    [
      [20, 20],
      [30, 30],
    ],
  ]);
  expect(runsOf(xs, [null, 10, null, null, null, 50], [0, 30])).toEqual([[[10, 10]]]);
});
