import { expect, test } from "vitest";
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
