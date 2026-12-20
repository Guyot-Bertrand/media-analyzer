import { describe, expect, test } from "vitest";
import {
  syntheticAtDepth,
  syntheticMireU,
  syntheticMireV,
  syntheticMireY,
  syntheticPlanes,
} from "../test/fixtures/syntheticFrames";
import { bitDepth, colorTransform, sampleAt, screenToSource, rgbOfYuv } from "./pixels";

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
    expect(rgbOfYuv(16, 128, 128, 8, "bt709", false)).toEqual([0, 0, 0]);
    expect(rgbOfYuv(235, 128, 128, 8, "bt709", false)).toEqual([255, 255, 255]);
    expect(rgbOfYuv(940, 512, 512, 10, "bt709", false)).toEqual([255, 255, 255]);
    const [r, g, b] = rgbOfYuv(126, 128, 128, 8, "bt709", false);
    expect(r).toBe(g);
    expect(g).toBe(b);
    // Rouge 75 % BT.709 (Y 51, Cb 109, Cr 212) : R ≈ 191, G et B ≈ 0.
    const red = rgbOfYuv(51, 109, 212, 8, "bt709", false);
    expect(Math.abs(red[0] - 191)).toBeLessThanOrEqual(2);
    expect(red[1]).toBeLessThanOrEqual(2);
    expect(red[2]).toBeLessThanOrEqual(2);
  });

  const MATRICES = ["bt601", "bt709", "bt2020_ncl"] as const;

  test("black white and neutral grey stay neutral in every matrix and range", () => {
    for (const matrix of MATRICES) {
      for (const full of [false, true]) {
        for (const depth of [8, 10] as const) {
          const k = depth === 10 ? 4 : 1;
          const max = depth === 10 ? 1023 : 255;
          const [black, white] = full ? [0, max] : [16 * k, 235 * k];
          const mid = 128 * k;
          const what = `${matrix} ${full ? "pleine" : "limitée"} ${depth} bits`;
          expect(rgbOfYuv(black, mid, mid, depth, matrix, full), what).toEqual([0, 0, 0]);
          expect(rgbOfYuv(white, mid, mid, depth, matrix, full), what).toEqual([255, 255, 255]);
          const [r, g, b] = rgbOfYuv(110 * k, mid, mid, depth, matrix, full);
          expect([g, b], what).toEqual([r, r]);
        }
      }
    }
  });

  test("full range maps luma 0 to 0 and 255 to 255", () => {
    for (const matrix of MATRICES) {
      expect(rgbOfYuv(0, 128, 128, 8, matrix, true)).toEqual([0, 0, 0]);
      expect(rgbOfYuv(255, 128, 128, 8, matrix, true)).toEqual([255, 255, 255]);
      // Plage limitée : 0 et 255 sont hors plage, bornés.
      expect(rgbOfYuv(0, 128, 128, 8, matrix, false)).toEqual([0, 0, 0]);
      expect(rgbOfYuv(255, 128, 128, 8, matrix, false)).toEqual([255, 255, 255]);
      // Plage pleine : la luma 128 est à mi-course (128/255), pas à (128 − 16)/219.
      expect(rgbOfYuv(128, 128, 128, 8, matrix, true)[0]).toBe(128);
      expect(rgbOfYuv(128, 128, 128, 8, matrix, false)[0]).toBe(130);
    }
  });

  test("75 percent red is decoded with each matrix coefficients", () => {
    // (Y, Cb, Cr) du rouge 75 % (R' 0,75, G' et B' 0) en plage limitée, coefficients Kr, Kb :
    // BT.601 0,299 et 0,114 ; BT.709 0,2126 et 0,0722 ; BT.2020 0,2627 et 0,0593.
    const red: Record<(typeof MATRICES)[number], { 8: number[]; 10: number[] }> = {
      bt601: { 8: [65, 100, 212], 10: [260, 399, 848] },
      bt709: { 8: [51, 109, 212], 10: [204, 435, 848] },
      bt2020_ncl: { 8: [59, 105, 212], 10: [237, 418, 848] },
    };
    for (const matrix of MATRICES) {
      for (const depth of [8, 10] as const) {
        const [y = 0, u = 0, v = 0] = red[matrix][depth];
        const got = rgbOfYuv(y, u, v, depth, matrix, false);
        const what = `${matrix} ${depth} bits : ${got.join(",")}`;
        expect(Math.abs(got[0] - 191), what).toBeLessThanOrEqual(1);
        expect(got[1], what).toBeLessThanOrEqual(1);
        expect(got[2], what).toBeLessThanOrEqual(1);
      }
    }
    // Le rouge BT.601 lu en BT.709 n'est plus un rouge pur : la matrice compte.
    const wrong = rgbOfYuv(65, 100, 212, 8, "bt709", false);
    expect(wrong[1]).toBeGreaterThan(10);
  });

  test("color transform feeds the shader the same coefficients as rgbOfYuv", () => {
    // BT.709 limitée, 8 bits : coefficients classiques.
    const t = colorTransform("bt709", false, 8);
    expect(t.range).toEqual([16, 1 / 219, 128, 1 / 224]);
    expect(t.coef[0]).toBeCloseTo(1.5748, 4);
    expect(t.coef[1]).toBeCloseTo(-0.1873, 4);
    expect(t.coef[2]).toBeCloseTo(-0.4681, 4);
    expect(t.coef[3]).toBeCloseTo(1.8556, 4);
    // Plage pleine 10 bits : échelle sur 1023, valeurs ramenées à l'échelle 8 bits (÷ 4).
    expect(colorTransform("bt601", true, 10).range).toEqual([0, 4 / 1023, 128, 4 / 1023]);
    expect(colorTransform("bt601", true, 8).coef[0]).toBeCloseTo(1.402, 4);
    expect(colorTransform("bt2020_ncl", false, 8).coef[3]).toBeCloseTo(1.8814, 4);
  });
});
