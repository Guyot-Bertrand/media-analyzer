import { describe, expect, test } from "vitest";
import { syntheticPlanes } from "../test/fixtures/syntheticFrames";
import { clampCenter, drawnRect, nextZoom, viewRequest, zoomScale } from "./viewport";

const FULL = { width: 1280, height: 720 };
const VIEW = { width: 800, height: 600 };

describe("viewport", () => {
  test("fit scale keeps the whole image in the view", () => {
    expect(zoomScale("fit", FULL, VIEW)).toBeCloseTo(800 / 1280);
    expect(zoomScale(400, FULL, VIEW)).toBe(4);
    expect(zoomScale(50, FULL, VIEW)).toBe(0.5);
  });

  test("fit request asks for the whole image reduced to the view", () => {
    const s = zoomScale("fit", FULL, VIEW);
    const center = clampCenter(null, FULL, VIEW, s);
    expect(center).toEqual({ x: 640, y: 360 });
    expect(viewRequest(FULL, VIEW, s, center)).toEqual({ region: null, out_width: 800, out_height: 450 });
  });

  test("zoom 400 requests the visible region at its native size", () => {
    const center = clampCenter({ x: 100, y: 100 }, FULL, VIEW, 4);
    // Centre ramené pour que la vue reste dans l'image : 100 px source de part et d'autre en x.
    expect(center).toEqual({ x: 100, y: 100 });
    expect(viewRequest(FULL, VIEW, 4, center)).toEqual({
      region: { x: 0, y: 24, width: 200, height: 152 },
      out_width: 200,
      out_height: 152,
    });
    expect(clampCenter({ x: 0, y: 2000 }, FULL, VIEW, 4)).toEqual({ x: 100, y: 645 });
  });

  test("visible span is aligned on even bounds and rendered natively at 100 percent", () => {
    const view = { width: 800, height: 450 };
    const center = clampCenter(null, FULL, view, 1);
    expect(viewRequest(FULL, view, 1, center)).toEqual({
      region: { x: 240, y: 134, width: 800, height: 452 },
      out_width: 800,
      out_height: 452,
    });
    // Image de largeur impaire : la fin alignée reste bornée à l'image.
    const odd = { width: 1281, height: 720 };
    expect(viewRequest(odd, view, 2, { x: 1100, y: 360 })).toMatchObject({
      region: { x: 900, y: 246, width: 381, height: 228 },
      out_width: 381,
    });
  });

  test("unknown image size asks for the view size", () => {
    expect(viewRequest(null, VIEW, 1, { x: 0, y: 0 })).toEqual({
      region: null,
      out_width: 800,
      out_height: 600,
    });
  });

  test("drawn rect follows the rendered region and the zoom", () => {
    // Région rendue alignée (32, 16) alors que la vue est centrée sur (100, 100).
    const { descriptor } = syntheticPlanes("planar8", 200, 150, {
      region: { x: 32, y: 16, width: 200, height: 150 },
      full: FULL,
    });
    expect(drawnRect(descriptor, VIEW, 4, { x: 100, y: 100 })).toEqual({
      x: 400 - (100 - 32) * 4,
      y: 300 - (100 - 16) * 4,
      width: 800,
      height: 600,
      scale: 4,
    });
  });

  test("zoom steps go through the presets", () => {
    expect(nextZoom("fit", 0.3, 1)).toBe(50);
    expect(nextZoom("fit", 0.6, -1)).toBe(50);
    expect(nextZoom("fit", 3, 1)).toBe(400);
    expect(nextZoom(100, 0.5, 1)).toBe(200);
    expect(nextZoom(400, 0.5, 1)).toBe(400);
    expect(nextZoom(50, 0.5, -1)).toBe(50);
  });
});
