import { describe, expect, test } from "vitest";
import {
  syntheticAtDepth,
  syntheticMireU,
  syntheticMireV,
  syntheticMireY,
  syntheticPlanes,
} from "../test/fixtures/syntheticFrames";
import { bitDepth, sampleAt, screenToSource, rgbOfYuv } from "./pixels";

describe("pixels", () => {
  test("sample reads planar 10 bit and nv12 values", () => {
    for (const layout of ["planar10", "semi_planar8", "planar8", "semi_planar10"] as const) {
      const p = syntheticPlanes(layout, 10, 6);
      for (const [x, y] of [
        [0, 0],
        [3, 1],
        [9, 5],
      ] as const) {
        expect(sampleAt(p, x, y), `${layout} (${x}, ${y})`).toEqual({
          y: syntheticAtDepth(syntheticMireY(x, y), layout),
          u: syntheticAtDepth(syntheticMireU(x >> 1, y >> 1), layout),
          v: syntheticAtDepth(syntheticMireV(x >> 1, y >> 1), layout),
        });
      }
    }
    expect(bitDepth("planar10")).toBe(10);
    expect(bitDepth("semi_planar8")).toBe(8);
  });

  test("sample maps source coordinates through the rendered region and output size", () => {
    // Région 100..120 × 50..60 de l'image, réduite de moitié (10 × 5).
    const p = syntheticPlanes("planar8", 10, 5, {
      region: { x: 100, y: 50, width: 20, height: 10 },
      full: { width: 640, height: 360 },
    });
    expect(sampleAt(p, 100, 50).y).toBe(syntheticAtDepth(syntheticMireY(0, 0), "planar8"));
    expect(sampleAt(p, 105, 53).y).toBe(syntheticAtDepth(syntheticMireY(2, 1), "planar8"));
    expect(() => sampleAt(p, 99, 50)).toThrow(RangeError);
    expect(() => sampleAt(p, 100, 60)).toThrow(RangeError);
  });

  test("cursor mapping uses the rendered region not the requested one", () => {
    // Demandé : x = 33, y = 17 ; rendu : région alignée sur le pair (32, 16).
    const { descriptor } = syntheticPlanes("planar8", 64, 32, {
      region: { x: 32, y: 16, width: 64, height: 32 },
      full: { width: 1280, height: 720 },
    });
    const drawn = { x: 10, y: 20, scale: 4 };
    expect(screenToSource(10, 20, descriptor, drawn)).toEqual({ x: 32, y: 16 });
    expect(screenToSource(13.9, 23.9, descriptor, drawn)).toEqual({ x: 32, y: 16 });
    expect(screenToSource(14, 24, descriptor, drawn)).toEqual({ x: 33, y: 17 });
    expect(screenToSource(10 + 64 * 4 - 1, 20, descriptor, drawn)).toEqual({ x: 95, y: 16 });
    expect(screenToSource(9, 20, descriptor, drawn)).toBeNull();
    expect(screenToSource(10 + 64 * 4, 20, descriptor, drawn)).toBeNull();
    expect(screenToSource(10, 20 + 32 * 4, descriptor, drawn)).toBeNull();
  });

  test("bt709 limited range maps black white grey and red", () => {
    expect(rgbOfYuv(16, 128, 128, 8)).toEqual([0, 0, 0]);
    expect(rgbOfYuv(235, 128, 128, 8)).toEqual([255, 255, 255]);
    expect(rgbOfYuv(940, 512, 512, 10)).toEqual([255, 255, 255]);
    const [r, g, b] = rgbOfYuv(126, 128, 128, 8);
    expect(r).toBe(g);
    expect(g).toBe(b);
    // Rouge 75 % BT.709 (Y 51, Cb 109, Cr 212) : R ≈ 191, G et B ≈ 0.
    const red = rgbOfYuv(51, 109, 212, 8);
    expect(Math.abs(red[0] - 191)).toBeLessThanOrEqual(2);
    expect(red[1]).toBeLessThanOrEqual(2);
    expect(red[2]).toBeLessThanOrEqual(2);
  });
});
