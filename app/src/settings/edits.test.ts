import type { Settings } from "@contract";
import { describe, expect, test } from "vitest";
import { syntheticSettings } from "../test/fixtures/syntheticEngine";
import { applyEdits, mergeEdits, sameValue } from "./edits";

describe("applyEdits", () => {
  test("only the fields edited in the dialog replace the settings read again", () => {
    const base = syntheticSettings();
    const edited = { ...base, ui: { ...base.ui, theme: "light" as const } };
    // Lus à nouveau : extension mémorisée et langue changée depuis l'ouverture du dialogue.
    const fresh = { ...base, ui: { ...base.ui, language: "en" as const }, formats: { extensions: { xyz: "ts" as const } } };
    expect(applyEdits(base, edited, fresh)).toEqual({ ...fresh, ui: { ...fresh.ui, theme: "light" } });
  });

  test("extensions added and removed in the dialog keep those remembered meanwhile", () => {
    const base: Settings = { ...syntheticSettings(), formats: { extensions: { es: "h264", m2v: "mpeg2" } } };
    const edited: Settings = { ...base, formats: { extensions: { es: "hevc", mts: "ts" } } };
    const fresh: Settings = { ...base, formats: { extensions: { ...base.formats.extensions, xyz: "ts" } } };
    expect(applyEdits(base, edited, fresh).formats.extensions).toEqual({ es: "hevc", mts: "ts", xyz: "ts" });
  });

  test("lists and absent sections edited in the dialog are taken whole", () => {
    const base = syntheticSettings();
    const edited = {
      ...base,
      tr101290: { ...base.tr101290, enabled: base.tr101290.enabled.filter((c) => c !== "1.4") },
      logs: { work_dir: "/tmp/w", export_format: "csv" as const },
    };
    const fresh = { ...base, tr101290: { ...base.tr101290, enabled: [...base.tr101290.enabled, "2.6" as const] } };
    const out = applyEdits(base, edited, fresh);
    expect(out.tr101290.enabled).toEqual(edited.tr101290.enabled);
    expect(out.logs).toEqual({ work_dir: "/tmp/w", export_format: "csv" });
  });

  test("an extension edited in the dialog wins over its format remembered meanwhile and is reported", () => {
    // Le dialogue passe « es » à HEVC ; entre-temps, le moteur l'a mémorisée en MPEG-2 (ouverture
    // d'un fichier « .es » au format choisi) : le choix du dialogue gagne, et c'est dit.
    const base: Settings = { ...syntheticSettings(), formats: { extensions: { es: "h264", m2v: "mpeg2" } } };
    const edited: Settings = { ...base, formats: { extensions: { es: "hevc", m2v: "mpeg2" } } };
    const fresh: Settings = { ...base, formats: { extensions: { es: "mpeg2", m2v: "mpeg2", xyz: "ts" } } };
    const out = mergeEdits(base, edited, fresh);
    expect(out.value.formats.extensions).toEqual({ es: "hevc", m2v: "mpeg2", xyz: "ts" });
    expect(out.overridden).toEqual(["formats.extensions.es"]);
  });

  test("an edit equal to the change made meanwhile or on another field is not reported", () => {
    const base = syntheticSettings();
    const edited = { ...base, ui: { ...base.ui, theme: "light" as const }, video: { ...base.video, jump_gops: 3 } };
    const fresh = { ...base, ui: { ...base.ui, language: "en" as const }, video: { ...base.video, jump_gops: 3 } };
    expect(mergeEdits(base, edited, fresh).overridden).toEqual([]);
    // Extension retirée dans le dialogue, changée entre-temps : retrait appliqué, et dit.
    const b2: Settings = { ...base, formats: { extensions: { es: "h264" } } };
    const e2: Settings = { ...b2, formats: { extensions: {} } };
    const f2: Settings = { ...b2, formats: { extensions: { es: "hevc" } } };
    const out = mergeEdits(b2, e2, f2);
    expect(out.value.formats.extensions).toEqual({});
    expect(out.overridden).toEqual(["formats.extensions.es"]);
  });

  test("nothing edited gives the settings read again unchanged", () => {
    const base = syntheticSettings();
    const fresh = { ...base, video: { ...base.video, jump_gops: 3 } };
    expect(applyEdits(base, structuredClone(base), fresh)).toBe(fresh);
  });

  test("same value ignores key order but not values", () => {
    expect(sameValue({ a: 1, b: [1, 2] }, { b: [1, 2], a: 1 })).toBe(true);
    expect(sameValue({ a: 1 }, { a: 1, b: undefined })).toBe(false);
    expect(sameValue([1, 2], [2, 1])).toBe(false);
    expect(sameValue(null, {})).toBe(false);
  });
});
