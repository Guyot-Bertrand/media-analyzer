import type { VideoCheck } from "@contract";
import { expect, test } from "vitest";
import { covers } from "../../test/covers";
import { allJudged } from "../VideoSheet/check";
import { tabLed } from "./tabLed";

const NONE = { errors: 0, warnings: 0 };

test("errors come first then warnings once an analysis was launched", () => {
  for (const run of ["running", "complete", "cancelled", "failed"] as const) {
    expect(tabLed("syntax", run, { errors: 2, warnings: 5 })).toBe("err");
    expect(tabLed("transport", run, { errors: 1, warnings: 0 })).toBe("err");
    expect(tabLed("syntax", run, { errors: 0, warnings: 3 })).toBe("warn");
    expect(tabLed("transport", run, { errors: 0, warnings: 1 })).toBe("warn");
  }
});

test("a running analysis without fault is shown running", () => {
  expect(tabLed("syntax", "running", NONE)).toBe("run");
  expect(tabLed("transport", "running", NONE)).toBe("run");
  // Compteurs pas encore lus : l'analyse tourne quand même.
  expect(tabLed("transport", "running", null)).toBe("run");
});

test("a never launched analysis is inactive even with indexing messages", () => {
  // Spec M7 §2 n°4 : pas encore analysé = inactive (les messages de l'indexation n'y changent rien).
  for (const tab of ["syntax", "transport"] as const) {
    expect(tabLed(tab, null, { errors: 3, warnings: 1 })).toBe("off");
    expect(tabLed(tab, null, { errors: 0, warnings: 2 })).toBe("off");
  }
});

test("never launched cancelled or failed analysis is never green", () => {
  for (const tab of ["syntax", "transport"] as const) {
    expect(tabLed(tab, null, NONE)).toBe("off");
    expect(tabLed(tab, "cancelled", NONE)).toBe("off");
    expect(tabLed(tab, "failed", NONE)).toBe("off");
    expect(tabLed(tab, null, null)).toBe("off");
  }
});

test("a complete syntax analysis is green only when every video was judged", () => {
  covers("UI.CONF.STATUS.01");
  expect(tabLed("syntax", "complete", NONE, true)).toBe("ok");
  // Syntaxe seule, règles non jugées, paramètres illisibles : rien ne dit la vidéo conforme.
  expect(tabLed("syntax", "complete", NONE, false)).toBe("info");
  expect(tabLed("syntax", "complete", NONE)).toBe("info");
  expect(tabLed("syntax", "complete", { errors: 1, warnings: 0 }, false)).toBe("err");
});

test("every video must be judged", () => {
  const done: VideoCheck = { video: 1, pass: { type: "done" }, unjudged: [] };
  expect(allJudged([done, { ...done, video: 2 }])).toBe(true);
  expect(allJudged([done, { video: 2, pass: { type: "off" }, wait: "no_rule" }])).toBe(false);
  expect(allJudged([done, { ...done, unjudged: [{ rule: null, why: "no_facts", partial: false }] }])).toBe(false);
  expect(allJudged([])).toBe(false);
  expect(allJudged(null)).toBe(false);
});

test("a complete transport analysis without fault is info", () => {
  // Des indicateurs TR 101 290 peuvent être non évaluables : jamais « conforme ».
  expect(tabLed("transport", "complete", NONE)).toBe("info");
});

test("unread counters never make a complete analysis green", () => {
  expect(tabLed("syntax", "complete", null)).toBe("off");
  expect(tabLed("transport", "complete", null)).toBe("off");
});

test("the timing tab shows its faults, and is green only when everything is judged", () => {
  covers("UI.TIMING.01");
  expect(tabLed("timing", "complete", { errors: 1, warnings: 2 }, true)).toBe("err");
  expect(tabLed("timing", "complete", { errors: 0, warnings: 2 }, true)).toBe("warn");
  expect(tabLed("timing", "complete", NONE, true)).toBe("ok");
  expect(tabLed("timing", "complete", NONE, false)).toBe("info");
  expect(tabLed("timing", "running", NONE, true)).toBe("run");
  expect(tabLed("timing", null, { errors: 1, warnings: 0 })).toBe("off");
});
