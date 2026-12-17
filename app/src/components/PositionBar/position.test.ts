import { describe, expect, test, vi } from "vitest";
import { frameToPosition, markerBuckets, markerLabels, positionToFrame } from "./position";

describe("position bar geometry", () => {
  test("position maps to the nearest frame of the indexed part", () => {
    // Index complet : toute la barre, 101 images.
    expect(positionToFrame(0, 1000, 1, 101)).toBe(0);
    expect(positionToFrame(1000, 1000, 1, 101)).toBe(100);
    expect(positionToFrame(504, 1000, 1, 101)).toBe(50);
    // Indexation à 64 % : la partie indexée couvre 640 px ; au-delà, rien.
    expect(positionToFrame(640, 1000, 0.64, 65)).toBe(64);
    expect(positionToFrame(320, 1000, 0.64, 65)).toBe(32);
    expect(positionToFrame(641, 1000, 0.64, 65)).toBeNull();
    expect(positionToFrame(900, 1000, 0.64, 65)).toBeNull();
    // Rien de publié, barre sans largeur.
    expect(positionToFrame(10, 1000, 1, 0)).toBeNull();
    expect(positionToFrame(10, 0, 1, 10)).toBeNull();
  });

  test("frame position is the inverse of the click mapping", () => {
    expect(frameToPosition(0, 0.64, 65)).toBe(0);
    expect(frameToPosition(64, 0.64, 65)).toBeCloseTo(0.64);
    for (const pres of [0, 7, 32, 64]) {
      expect(positionToFrame(frameToPosition(pres, 0.64, 65) * 1000, 1000, 0.64, 65)).toBe(pres);
    }
    expect(frameToPosition(0, 1, 1)).toBe(0);
  });

  test("markers group close messages and keep the error severity", () => {
    const buckets = markerBuckets(
      [
        { seq: 3, severity: "warning", offset: 1000 },
        { seq: 1, severity: "error", offset: 1010 },
        { seq: 7, severity: "error", offset: 600_000 },
        { seq: 9, severity: "warning", offset: null },
      ],
      1_000_000,
    );
    expect(buckets).toEqual([
      { fraction: 0.001, severity: "error", count: 2, errors: 1, seq: 1 },
      { fraction: 0.6, severity: "error", count: 1, errors: 1, seq: 7 },
    ]);
  });

  test("marker labels are built once per marker", () => {
    const rows = Array.from({ length: 1_000 }, (_, i) => ({ seq: i + 1, text: `m${i + 1}` }));
    const markers = [
      { fraction: 0.1, severity: "error" as const, count: 2, errors: 1, seq: 5 },
      { fraction: 0.5, severity: "warning" as const, count: 1, errors: 0, seq: 500 },
      { fraction: 0.9, severity: "error" as const, count: 3, errors: 3, seq: 1_000 },
    ];
    const label = vi.fn((row: { seq: number; text: string }, count: number) => `${row.text}/${count}`);
    const labels = markerLabels(markers, rows, label);
    expect(label).toHaveBeenCalledTimes(3);
    expect(labels.size).toBe(3);
    expect(labels.get(5)).toBe("m5/2");
    expect(labels.get(500)).toBe("m500/1");
    expect(labels.get(1_000)).toBe("m1000/3");
    // Message absent de la liste : texte vide, sans appel.
    const missing = markerLabels([{ fraction: 0.2, severity: "error", count: 1, errors: 1, seq: 5_000 }], rows, label);
    expect(missing.get(5_000)).toBe("");
    expect(label).toHaveBeenCalledTimes(3);
  });
});
