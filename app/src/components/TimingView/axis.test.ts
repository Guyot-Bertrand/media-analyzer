import { expect, test } from "vitest";
import { TIMING_AFTER, TIMING_BREAK, TIMING_DURATION, TIMING_S, syntheticTimingSeries, timingInstant } from "../../test/fixtures/syntheticTiming";
import { MIN_SPAN, episodeSpan, knotsOf, mergeSeries, panSpan, pictureAt,
  periodAt, runsOf, ticksOf, timeOf, valueAt, valueRange, zoomSpan } from "./axis";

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
  // Le point qui contient la rupture, puis la rupture : la courbe reprend au point suivant.
  expect(margin?.min.slice(cut, cut + 3)).toEqual([null, null, expect.any(Number)]);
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
  const knots = knotsOf(whole.series, [{ at: TIMING_BREAK, first_idx: TIMING_AFTER }]);
  // Un repère date une image du début de sa tranche : à une tranche près seulement, dans les deux sens.
  const slice = 0.1 * TIMING_S;
  for (const n of [0, 7, 1010, 1501, 1502, 1503, 2100]) {
    expect(Math.abs((timeOf(knots, n, D) ?? NaN) - timingInstant(n)), String(n)).toBeLessThan(slice);
    expect(Math.abs((pictureAt(knots, timingInstant(n)) ?? NaN) - n), String(n)).toBeLessThanOrEqual(3);
  }
  // De quoi corriger : le temps d'une image, autour d'elle.
  expect((periodAt(knots, 1010) ?? NaN) / TIMING_S).toBeCloseTo(0.04, 2);
  expect(periodAt([], 3)).toBeNull();
  // Après le dernier point, sans dépasser le fichier.
  expect(Math.abs((timeOf(knots, 2499, D) ?? NaN) - timingInstant(2499))).toBeLessThan(slice);
  expect(timeOf(knots, 9999, D)).toBe(D);
  expect(timeOf([], 3, D)).toBeNull();
  expect(pictureAt([], 3)).toBeNull();
});

test("the value of a picture is the range of its point, none in a hole nor in a point that holds a break", () => {
  const points = [
    { t: 0, min: 1, max: 4, idx: 0 },
    { t: 10, min: null, max: null, idx: null },
    { t: 20, min: 7, max: 7, idx: 5 },
    { t: 30, min: 7, max: 90, idx: 8, broken: true },
    { t: 36, min: null, max: null, idx: null },
    { t: 40, min: 90, max: 90, idx: 12 },
  ];
  expect(valueAt(points, 1, 4)).toEqual([1, 4]);
  // Image sans valeur, dans le trou : pas celle d'avant.
  expect(valueAt(points, 3, 14)).toBeNull();
  expect(valueAt(points, 5, 21)).toEqual([7, 7]);
  // Des deux côtés de la rupture : la plage mêle les deux tronçons.
  expect(valueAt(points, 8, 31)).toBe("broken");
  expect(valueAt(points, 11, 38)).toBe("broken");
  expect(valueAt(points, 12, 41)).toEqual([90, 90]);
  expect(valueAt([{ t: 0, min: 1, max: 1, idx: 4 }], 2, 0)).toBeNull();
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

const point = (t: number, v: number) => ({ t, min: v, max: v, idx: t });
const mixed = (t: number) => ({ t, min: 3, max: 9, idx: t, broken: true });
const hole = (t: number) => ({ t, min: null, max: null, idx: null });

test("a point that holds a break is a cut, whatever the widths of the points", () => {
  // Le point mêlé (200 à 400) est deux fois plus large que ses voisins.
  const uneven = [point(0, 5), point(100, 4), mixed(200), hole(350), point(400, 9), point(500, 9)];
  const { xs, columns } = mergeSeries([{ curve: "margin", stats: null, points: uneven }]);
  expect(xs).toEqual([0, 100, 200, 350, 400, 500]);
  expect(columns.get("margin")?.max).toEqual([5, 4, null, null, 9, 9]);
  expect(columns.get("margin")?.min).toEqual([5, 4, null, null, 9, 9]);
});

test("a healthy point before a hole is kept", () => {
  // 5 images/s : une tranche sur deux est vide, et la coupure suit de près un point sain.
  const { columns } = mergeSeries([{ curve: "margin", stats: null, points: [point(0, 5), point(200, 4), hole(300), point(2000, 6)] }]);
  expect(columns.get("margin")?.max).toEqual([5, 4, null, 6]);
});

test("a break in every point leaves nothing to draw", () => {
  const { columns } = mergeSeries([{ curve: "margin", stats: null, points: [0, 100, 200].flatMap((t) => [mixed(t), hole(t + 40)]) }]);
  expect(columns.get("margin")?.max.every((v) => v === null)).toBe(true);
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
