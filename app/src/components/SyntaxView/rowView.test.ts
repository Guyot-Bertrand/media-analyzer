import type { UnitTreeView } from "@contract";
import { describe, expect, test } from "vitest";
import type { UnitEntry } from "./rows";
import { unitLabel } from "./rowView";

/** Unité de l'AU dont la 1re structure est `first` ; `typeName` : nom de `nal_unit_type`. */
function unit(first: string, unitType: number | null, typeName?: string): UnitEntry {
  const tree: UnitTreeView = {
    nodes: [
      { name: first, idx: [], bit_offset: 0, bit_len: 8, value: null, interp: null, fault: null, more_faults: [], severity: null, children: [1, 2] },
      {
        name: typeName === undefined ? "picture_coding_type" : "nal_unit_type",
        idx: [],
        bit_offset: 3,
        bit_len: 5,
        value: { type: "u", value: unitType ?? 0 },
        interp: typeName === undefined ? null : { type: "name", name: typeName },
        fault: null,
        more_faults: [],
        severity: null,
        children: [2, 2],
      },
    ],
    end: "complete",
    stream_len: 1,
    capped: false,
    emulation: [],
  };
  return { key: "a0", pane: "au", tree, decodeIdx: 0, auOffset: 0, set: null, treeIdx: 0, unitType };
}

describe("unit label", () => {
  test("h264 and hevc name the nal type given by the engine", () => {
    expect(unitLabel(unit("nal_unit", 5, "IDR slice"), "h264", true)).toBe("IDR slice (5)");
    expect(unitLabel(unit("nal_unit", 20, "IDR_N_LP"), "hevc", true)).toBe("IDR_N_LP (20)");
  });

  test("mpeg2 names the first structure and the start code byte", () => {
    expect(unitLabel(unit("picture_header", 0x00), "mpeg2", true)).toBe("picture_header (0x00)");
    expect(unitLabel(unit("extension", 0xb5), "mpeg2", false)).toBe("extension (0xb5)");
    // Majuscules de l'hexadécimal selon le réglage (lettres présentes : B5, B3).
    expect(unitLabel(unit("extension", 0xb5), "mpeg2", true)).toBe("extension (0xB5)");
    expect(unitLabel(unit("sequence_header", 0xb3), "mpeg2", true)).toBe("sequence_header (0xB3)");
    expect(unitLabel(unit("sequence_header", 0xb3), "mpeg2", false)).toBe("sequence_header (0xb3)");
  });

  test("an unknown codec names the first structure and the raw type", () => {
    // Même avec un nœud nal_unit_type : le codec du contrat décide, jamais la forme de l'arbre.
    expect(unitLabel(unit("nal_unit", 5, "IDR slice"), null, true)).toBe("nal_unit (5)");
    expect(unitLabel(unit("nal_unit", null, "IDR slice"), null, true)).toBe("nal_unit (—)");
  });
});
