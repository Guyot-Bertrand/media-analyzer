import { describe, expect, test } from "vitest";
import { aspectLabel, alignLabel, durationLabel, ptsDelta } from "./labels";

describe("data panel labels", () => {
  test("aspect ratios are labelled sar and dar", () => {
    expect(aspectLabel("sar", { num: 1, den: 1 })).toBe("SAR 1:1");
    expect(aspectLabel("dar", { num: 16, den: 9 })).toBe("DAR 16:9");
    expect(aspectLabel("sar", null)).toBe("SAR —");
  });

  test("near discontinuity alignment reads up to n units", () => {
    const t = (id: string, args?: Record<string, unknown>): string => `${id}${args === undefined ? "" : JSON.stringify(args)}`;
    expect(alignLabel({ type: "near_discontinuity", unaligned: 3 }, t)).toBe('data-align-near{"n":3}');
    expect(alignLabel({ type: "complete" }, t)).toBe("data-align-complete");
    expect(alignLabel({ type: "partial" }, t)).toBe("data-align-partial");
  });

  test("duration and pts delta follow the 90 khz clock and wrap at 2^33", () => {
    expect(durationLabel(180_000)).toBe("00:00:02.000");
    expect(durationLabel(90_000 * 3_723 + 45)).toBe("01:02:03.000");
    expect(ptsDelta(129_600 + 1_800, 129_600)).toBe(1_800);
    expect(ptsDelta(900, 2 ** 33 - 900)).toBe(1_800);
    // PTS qui recule (discontinuité) : pas d'écart proche de 2^33.
    expect(ptsDelta(0, 1_000)).toBeNull();
  });
});
