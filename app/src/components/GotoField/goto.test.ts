import { describe, expect, test } from "vitest";
import { parseGoto } from "./goto";

describe("goto input", () => {
  test("accepts a presentation index written with or without group separators", () => {
    expect(parseGoto("1234")).toEqual({ ok: true, presIdx: 1234 });
    expect(parseGoto(" 12 345 ")).toEqual({ ok: true, presIdx: 12345 });
    expect(parseGoto("12 345")).toEqual({ ok: true, presIdx: 12345 });
    expect(parseGoto("0")).toEqual({ ok: true, presIdx: 0 });
  });

  test("refuses empty negative decimal and non numeric input", () => {
    for (const raw of ["", "  ", "-3", "1.5", "1,5", "abc", "12a", "00:00:01"]) {
      expect(parseGoto(raw)).toEqual({ ok: false });
    }
    // Au-delà d'un index de présentation (u32) : refusé.
    expect(parseGoto("4294967296")).toEqual({ ok: false });
  });
});
