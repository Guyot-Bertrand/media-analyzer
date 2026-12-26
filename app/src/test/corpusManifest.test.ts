// @vitest-environment node
// Lecteur TypeScript du manifeste du corpus (`tests/bridge/manifest.ts`) : champs DASH de M8d
// (`[file.dash]`, `[[file.representation]]`, `[[file.dash_expect]]`), lus comme les lisent `xtask`
// et `ma-testkit`.
import { describe, expect, it } from "vitest";
import { dashLayout, manifest } from "../../tests/bridge/manifest";

describe("manifeste du corpus : DASH", () => {
  it("lit [file.dash] et [[file.representation]] d'une entrée DASH", () => {
    const d = dashLayout("dash_template_number");
    expect(d.mpd).toBe("manifest.mpd");
    expect(d.addressing).toBe("template_number");
    expect(d.periods).toBe(1);
    expect(d.dynamic).toBe(false);
    expect(d.representations.map((r) => [r.id, r.kind])).toEqual([
      ["0", "video"],
      ["1", "video"],
      ["2", "audio"],
    ]);
    expect(d.representations[0]).toMatchObject({ size: "640x360", bitrate: 1_000_000, segments: 6 });
    expect(d.representations[2]?.size).toBe("");
    // Débits mesurés : une information par Representation, et rien d'autre dans une entrée propre.
    expect(d.expects.map((x) => x.id)).toEqual(Array(3).fill("dash-bandwidth-measured"));
  });

  it("lit [[file.dash_expect]] d'une entrée fautive", () => {
    const d = dashLayout("dash_faults");
    expect(d.expects.length).toBeGreaterThan(0);
    expect(d.expects.every((x) => /^(dash|ott)-/.test(x.id) && x.count >= 1)).toBe(true);
  });

  it("chaque entrée de feature `dash` a son [file.dash] et ses Representations", () => {
    const dash = [...manifest().values()].filter((f) => f.features.includes("dash"));
    expect(dash.length).toBeGreaterThan(0);
    for (const f of dash) {
      const d = dashLayout(f.name);
      expect(f.file.endsWith(`/${d.mpd}`)).toBe(true);
      expect(d.representations.length).toBeGreaterThan(0);
    }
  });
});
