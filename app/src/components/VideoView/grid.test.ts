import { describe, expect, test } from "vitest";
import { syntheticGridFrameData } from "../../test/fixtures/syntheticFrames";
import { locate, sliceLayout, tileLayout } from "./grid";

describe("grid", () => {
  test("slice and tile layouts follow the header positions", () => {
    const data = syntheticGridFrameData();
    const grid = data.grids[0];
    if (grid === undefined || data.tiles === null) throw new Error("fixture incomplète");
    const slices = sliceLayout(grid);
    expect(slices.labels).toEqual([
      { text: "S0", x: 0, y: 0 },
      { text: "S1", x: 0, y: 64 },
      { text: "S2", x: 0, y: 128 },
      { text: "S3", x: 0, y: 192 },
    ]);
    const tiles = tileLayout(data.tiles);
    expect(tiles.xs).toEqual([0, 128, 256, 384, 512]);
    expect(tiles.ys).toEqual([0, 128, 256]);
    expect(tiles.labels.map((l) => l.text)).toEqual(["T0", "T1", "T2", "T3", "T4", "T5", "T6", "T7"]);
    expect(locate(511, 255, slices, tiles)).toEqual({ block: [7, 3], slice: 3, tile: 7 });
    expect(locate(512, 0, slices, tiles)).toEqual({ block: null, slice: null, tile: null });
  });

  test("field grid rows cover two block rows of the picture", () => {
    const grid = {
      block: 16,
      width_blocks: 2,
      height_blocks: 2,
      structure: "top_field" as const,
      shape: "runs" as const,
      slices: [
        { index: 0, first_block: 0, picture: "I" as const, dependent_segments: 0, slice_group: null, runs: [{ y: 0, x0: 0, x1: 2 }] },
        { index: 1, first_block: 2, picture: "P" as const, dependent_segments: 0, slice_group: null, runs: [{ y: 1, x0: 0, x1: 1 }] },
      ],
    };
    const slices = sliceLayout(grid);
    expect(slices.bh).toBe(32);
    expect(slices.labels[1]).toEqual({ text: "S1", x: 0, y: 32 });
    expect(slices.path).toBe("M0 32h16M16 32v32M16 32h16");
    // Bloc sans tranche : pas de numéro de tranche.
    expect(locate(20, 40, slices, null)).toEqual({ block: [1, 1], slice: null, tile: null });
  });
});
