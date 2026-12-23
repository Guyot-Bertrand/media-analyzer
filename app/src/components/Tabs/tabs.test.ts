import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { MVP_TABS, defaultTabFor, tabsFor, type TabRule } from "./tabs";

const ids = (tabs: { id: string }[]): string[] => tabs.map((t) => t.id);

test("tabs depend on the kind of the selected stream", () => {
  expect(ids(tabsFor({ kind: "video" }))).toEqual(["video", "syntax", "transport", "bitrate"]);
  expect(ids(tabsFor({ kind: "audio" }))).toEqual(["transport", "bitrate"]);
  expect(ids(tabsFor({ kind: "data" }))).toEqual(["transport", "bitrate"]);
  expect(ids(tabsFor({ kind: "program" }))).toEqual(["transport", "bitrate"]);
  expect(ids(tabsFor({ kind: "ts" }))).toEqual(["transport", "bitrate"]);
  expect(tabsFor({ kind: "video" }).every((t) => t.available)).toBe(true);
  // Aucun fichier : les quatre onglets du MVP, indisponibles.
  const none = tabsFor({ kind: null });
  expect(ids(none)).toEqual(["video", "syntax", "transport", "bitrate"]);
  expect(none.every((t) => !t.available)).toBe(true);
});

test("a tab rule added to the registry extends the bar", () => {
  const loudness: TabRule = {
    spec: { id: "loudness", labelId: "tab-loudness", available: true },
    kinds: ["audio"],
  };
  const rules = [...MVP_TABS, loudness];
  expect(ids(tabsFor({ kind: "audio" }, rules))).toEqual(["transport", "bitrate", "loudness"]);
  expect(ids(tabsFor({ kind: "video" }, rules))).toEqual(["video", "syntax", "transport", "bitrate"]);
});

test("a manifest shows Variantes and Manifeste until a variant is analyzed, then Segments, Manifeste and Variantes after the stream tabs", () => {
  covers("UI.SEG.TAB.01", "UI.MANIFEST.01");
  expect(ids(tabsFor({ kind: "ts" }, MVP_TABS, { analyzed: false }))).toEqual(["variants", "manifest"]);
  expect(ids(tabsFor({ kind: null }, MVP_TABS, { analyzed: false }))).toEqual(["variants", "manifest"]);
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, { analyzed: true }))).toEqual([
    "video",
    "syntax",
    "transport",
    "bitrate",
    "segments",
    "manifest",
    "variants",
  ]);
  expect(ids(tabsFor({ kind: "audio" }, MVP_TABS, { analyzed: true }))).toEqual(["transport", "bitrate", "segments", "manifest", "variants"]);
  expect(tabsFor({ kind: "video" }, MVP_TABS, { analyzed: true }).every((t) => t.available)).toBe(true);
  // Fichier local : jamais Segments, Manifeste ni Variantes.
  expect(ids(tabsFor({ kind: "video" }))).not.toContain("segments");
  expect(ids(tabsFor({ kind: "video" }))).not.toContain("manifest");
});

test("tabs follow the source: an mp4 with Boxes and without Segments, a local fMP4 with Segments and Boxes, a lone fragment Video, Syntax and Boxes", () => {
  covers("UI.BOX.01");
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, null, "mp4"))).toEqual(["video", "syntax", "transport", "bitrate", "boxes"]);
  expect(ids(tabsFor({ kind: "audio" }, MVP_TABS, null, "mp4"))).toEqual(["transport", "bitrate", "boxes"]);
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, null, "fmp4"))).toEqual(["video", "syntax", "transport", "bitrate", "segments", "boxes"]);
  expect(ids(tabsFor({ kind: "ts" }, MVP_TABS, null, "fmp4"))).toEqual(["transport", "bitrate", "segments", "boxes"]);
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, null, "fragment"))).toEqual(["video", "syntax", "boxes"]);
  expect(ids(tabsFor({ kind: "ts" }, MVP_TABS, null, "fragment"))).toEqual(["video", "syntax", "boxes"]);
  expect(tabsFor({ kind: "video" }, MVP_TABS, null, "mp4").find((t) => t.id === "boxes")?.labelId).toBe("tab-boxes");
  expect(tabsFor({ kind: "video" }, MVP_TABS, null, "fmp4").every((t) => t.available)).toBe(true);
  // Variante fMP4 (CMAF) d'un manifeste : l'ordre de M8a, inchangé, sans Boîtes (arbre dans le
  // détail du segment).
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, { analyzed: true }, "cmaf"))).toEqual([
    "video",
    "syntax",
    "transport",
    "bitrate",
    "segments",
    "manifest",
    "variants",
  ]);
  expect(ids(tabsFor({ kind: "ts" }, MVP_TABS, { analyzed: false }, "cmaf"))).toEqual(["variants", "manifest"]);
  // Sans fichier : les onglets du MVP, indisponibles, quelle que soit la source.
  expect(tabsFor({ kind: null }, MVP_TABS, null, "mp4").every((t) => !t.available)).toBe(true);
});

test("an mp4 opens on Transport (Main.dc.html), everything else on the first tab", () => {
  expect(defaultTabFor("mp4")).toBe("transport");
  expect(defaultTabFor("fmp4")).toBe("transport");
  expect(defaultTabFor("fragment")).toBeNull();
  expect(defaultTabFor("cmaf")).toBeNull();
  expect(defaultTabFor(null)).toBeNull();
});
