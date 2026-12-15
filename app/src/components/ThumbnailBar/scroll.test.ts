import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { allStart, wheelSteps } from "./scroll";

describe("thumbnail wheel scrolling", () => {
  test("one notch per line or page event", () => {
    covers("NAV.THUMB.04");
    expect(wheelSteps(0, { deltaX: 0, deltaY: 3, deltaMode: 1 }, 160)).toEqual({ steps: 1, acc: 0 });
    expect(wheelSteps(0, { deltaX: 0, deltaY: -3, deltaMode: 1 }, 160)).toEqual({ steps: -1, acc: 0 });
    expect(wheelSteps(0, { deltaX: 0, deltaY: 1, deltaMode: 2 }, 160)).toEqual({ steps: 1, acc: 0 });
  });

  test("mouse wheel in pixels counts per hundred", () => {
    expect(wheelSteps(0, { deltaX: 0, deltaY: 100, deltaMode: 0 }, 160).steps).toBe(1);
    expect(wheelSteps(0, { deltaX: 0, deltaY: -200, deltaMode: 0 }, 160).steps).toBe(-2);
    expect(wheelSteps(37, { deltaX: 0, deltaY: 300, deltaMode: 0 }, 160)).toEqual({ steps: 3, acc: 0 });
  });

  test("pixel deltas accumulate to one step per thumb width", () => {
    let acc = 0,
      total = 0;
    for (let i = 0; i < 40; i++) {
      const r = wheelSteps(acc, { deltaX: 4, deltaY: 1, deltaMode: 0 }, 160);
      acc = r.acc;
      total += r.steps;
    }
    expect(total).toBe(1); // 160 px parcourus
    // Vers l'arrière : de même, reste gardé.
    expect(wheelSteps(-150, { deltaX: 0, deltaY: -20, deltaMode: 0 }, 160)).toEqual({ steps: -1, acc: -10 });
  });

  test("allStart clamps against published", () => {
    expect(allStart(50, 0, 11, 100)).toBe(45);
    expect(allStart(50, 3, 11, 100)).toBe(48);
    expect(allStart(50, 1000, 11, 100)).toBe(89);
    expect(allStart(2, -10, 11, 100)).toBe(0);
    expect(allStart(2, 4, 11, 5)).toBe(0); // fenêtre plus large que les images publiées
  });
});
