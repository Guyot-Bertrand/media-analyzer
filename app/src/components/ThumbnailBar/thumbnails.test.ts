import { describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { paramTags, thumbnailCount, thumbnailOut, windowStart } from "./thumbnails";

describe("thumbnail helpers", () => {
  test("thumbnail count fits the window width", () => {
    covers("NAV.THUMB.01");
    expect(thumbnailCount(1920)).toBe(11);
    expect(thumbnailCount(1366)).toBeGreaterThanOrEqual(7);
    // Jamais plus de 11, au moins une.
    expect(thumbnailCount(4000)).toBe(11);
    expect(thumbnailCount(300)).toBe(1);
  });

  test("window centres the current frame and stays inside the published frames", () => {
    expect(windowStart(50, 11, 100)).toBe(45);
    expect(windowStart(2, 11, 100)).toBe(0);
    expect(windowStart(98, 11, 100)).toBe(89);
    expect(windowStart(3, 11, 5)).toBe(0);
  });

  test("parameter set tags use the normative short names", () => {
    expect(paramTags(["aud", "vps", "sps", "pps", "sei"])).toEqual(["VPS", "SPS", "PPS", "SEI"]);
    expect(paramTags(["seq_header", "seq_ext", "gop_header"])).toEqual(["SH", "GH"]);
    expect(paramTags([])).toEqual([]);
  });

  test("thumbnail output keeps the picture aspect with even sizes", () => {
    expect(thumbnailOut(56, 16 / 9)).toEqual({ width: 100, height: 56 });
    expect(thumbnailOut(40, 720 / 576)).toEqual({ width: 50, height: 40 });
  });
});
