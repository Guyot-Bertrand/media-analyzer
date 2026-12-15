import { describe, expect, test } from "vitest";
import { normalizeExtension, normalizeExtensions } from "./extensions";

describe("normalizeExtensions", () => {
  test("extensions are normalized by the engine rule", () => {
    // Même table que `extensions_follow_the_interface_rule` (`ma-engine/src/settings.rs`) : une
    // seule règle des deux côtés.
    const cases: [string, string][] = [
      [".TS", "ts"],
      ["ts", "ts"],
      [" h265 ", "h265"],
      ["..Mpv", "mpv"],
      [" .M2TS ", "m2ts"],
      [". ts", "ts"],
      ["", ""],
      [" . ", ""],
    ];
    for (const [input, kept] of cases) expect(normalizeExtension(input), JSON.stringify(input)).toBe(kept);
  });

  test("extensions are stored lowercase without dot", () => {
    expect(
      normalizeExtensions([
        { ext: ".M2TS", format: "ts" },
        { ext: " h265 ", format: "hevc" },
        { ext: "..Mpv", format: "mpeg2" },
      ]),
    ).toEqual({ value: { m2ts: "ts", h265: "hevc", mpv: "mpeg2" }, errors: [] });
  });

  test("empty and colliding extensions are refused", () => {
    const out = normalizeExtensions([
      { ext: ".TS", format: "ts" },
      { ext: "ts", format: "h264" },
      { ext: "", format: "ts" },
      { ext: " . ", format: "hevc" },
      { ext: "264", format: "h264" },
    ]);
    expect(out.errors).toEqual([
      { ext: "ts", kind: "collision" },
      { ext: "", kind: "empty" },
      { ext: " . ", kind: "empty" },
    ]);
    // La première des extensions en collision est gardée, les vides jamais.
    expect(out.value).toEqual({ ts: "ts", "264": "h264" });
  });

  test("a collision is reported once whatever the number of duplicates", () => {
    const out = normalizeExtensions([
      { ext: "es", format: "h264" },
      { ext: ".ES", format: "hevc" },
      { ext: "Es", format: "mpeg2" },
    ]);
    expect(out.errors).toEqual([{ ext: "es", kind: "collision" }]);
  });
});
