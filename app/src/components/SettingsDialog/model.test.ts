import { describe, expect, test } from "vitest";
import { mergeExtRows, type ExtRow } from "./model";

const row = (key: number, ext: string, format: ExtRow["format"]): ExtRow => ({ key, ext, format });

describe("mergeExtRows", () => {
  test("an extension remembered during the write is added, not taken as removed", () => {
    // Envoyé : es (h264), m2v ; pendant l'écriture, « es » passé en HEVC et « m2v » retiré dans le
    // dialogue ; appliqué : es, m2v et xyz (mémorisée par le moteur avant la relecture).
    const snap = [row(1, "es", "h264"), row(2, "m2v", "mpeg2")];
    const now = [row(1, "es", "hevc")];
    const applied = [row(1, "es", "h264"), row(2, "m2v", "mpeg2"), row(9, "xyz", "ts")];
    expect(mergeExtRows(snap, now, applied)).toEqual([row(1, "es", "hevc"), row(9, "xyz", "ts")]);
  });

  test("rows untouched while saving take the applied value and rows added are kept", () => {
    const snap = [row(1, "es", "h264"), row(2, "abc", "ts")];
    const now = [row(1, "es", "h264"), row(2, "abc", "ts"), row(3, "", "ts")];
    // Appliqué : « es » rangé en HEVC par une relecture, « abc » plus là.
    const applied = [row(1, "es", "hevc")];
    expect(mergeExtRows(snap, now, applied)).toEqual([row(1, "es", "hevc"), row(3, "", "ts")]);
  });
});
