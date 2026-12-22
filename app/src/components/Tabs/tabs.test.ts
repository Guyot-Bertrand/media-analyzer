import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { MVP_TABS, tabsFor, type TabRule } from "./tabs";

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

test("a manifest shows Variantes alone until a variant is analyzed, then Segments and Variantes after the stream tabs", () => {
  covers("UI.SEG.TAB.01");
  expect(ids(tabsFor({ kind: "ts" }, MVP_TABS, { analyzed: false }))).toEqual(["variants"]);
  expect(ids(tabsFor({ kind: null }, MVP_TABS, { analyzed: false }))).toEqual(["variants"]);
  expect(ids(tabsFor({ kind: "video" }, MVP_TABS, { analyzed: true }))).toEqual([
    "video",
    "syntax",
    "transport",
    "bitrate",
    "segments",
    "variants",
  ]);
  expect(ids(tabsFor({ kind: "audio" }, MVP_TABS, { analyzed: true }))).toEqual(["transport", "bitrate", "segments", "variants"]);
  expect(tabsFor({ kind: "video" }, MVP_TABS, { analyzed: true }).every((t) => t.available)).toBe(true);
  // Fichier local : jamais Segments ni Variantes.
  expect(ids(tabsFor({ kind: "video" }))).not.toContain("segments");
});
