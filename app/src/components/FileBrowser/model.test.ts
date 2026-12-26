import { covers } from "../../test/covers";
import { describe, expect, test } from "vitest";
import type { DirEntry } from "../../api/types";
import {
  crumbs,
  dirOfFile,
  isOpenable,
  joinPath,
  normDir,
  parentOf,
  sortEntries,
  typeAhead,
  visibleEntries,
} from "./model";

const file = (name: string, size: number | null = 1, modifiedMs: number | null = 1): DirEntry => ({
  name,
  isDir: false,
  size,
  modifiedMs,
});
const dir = (name: string): DirEntry => ({ name, isDir: true, size: null, modifiedMs: null });
const names = (es: DirEntry[]) => es.map((e) => e.name);

describe("FileBrowser model", () => {
  test("openable extensions include remembered ones", () => {
    expect(isOpenable("a.TS", [])).toBe(true);
    expect(isOpenable("clip.264", [])).toBe(true);
    expect(isOpenable("film.xyz", [])).toBe(false);
    expect(isOpenable("film.xyz", ["xyz"])).toBe(true);
    expect(isOpenable("film.xyz", [".XYZ"])).toBe(true);
    expect(isOpenable("noext", [])).toBe(false);
  });

  test("mp4_mov_fmp4_and_hls_are_openable_by_default", () => {
    covers("UI.OPEN.01");
    for (const name of ["film.mp4", "clip.MOV", "a.m4a", "b.m4v", "seg_042.m4s", "v.cmfv", "a.cmfa", "master.m3u8", "init.mp4"]) {
      expect(isOpenable(name, [])).toBe(true);
    }
  });

  test("open_filter_accepts_mpd", () => {
    covers("DASH.OPEN.01");
    expect(isOpenable("manifest.mpd", [])).toBe(true);
    expect(isOpenable("LIVE.MPD", [])).toBe(true);
    const shown = visibleEntries([file("a.mpd"), file("notes.txt")], { showAll: false, showHidden: false, remembered: [] });
    expect(names(shown)).toEqual(["a.mpd"]);
  });

  test("filter hides hidden and non openable files unless asked", () => {
    const es = [dir(".cache"), dir("b"), file("a.ts"), file("notes.txt"), file(".h.ts")];
    const base = { showAll: false, showHidden: false, remembered: [] };
    expect(names(visibleEntries(es, base))).toEqual(["b", "a.ts"]);
    expect(names(visibleEntries(es, { ...base, showAll: true }))).toEqual([
      "b",
      "a.ts",
      "notes.txt",
    ]);
    expect(names(visibleEntries(es, { ...base, showHidden: true }))).toEqual([
      ".cache",
      "b",
      "a.ts",
      ".h.ts",
    ]);
  });

  test("folders come first and names sort naturally", () => {
    const es = [file("b10.ts"), file("B2.ts"), dir("dir"), file("a.ts")];
    expect(names(sortEntries(es, { key: "name", descending: false }))).toEqual([
      "dir",
      "a.ts",
      "B2.ts",
      "b10.ts",
    ]);
    expect(names(sortEntries(es, { key: "name", descending: true }))).toEqual([
      "dir",
      "b10.ts",
      "B2.ts",
      "a.ts",
    ]);
  });

  test("unknown sizes and dates sort last", () => {
    const es = [file("n", null, null), file("big", 9, 9), file("small", 1, 1)];
    for (const key of ["size", "date"] as const) {
      expect(names(sortEntries(es, { key, descending: false }))).toEqual(["small", "big", "n"]);
      expect(names(sortEntries(es, { key, descending: true }))).toEqual(["big", "small", "n"]);
    }
  });

  test("equal keys fall back to the name", () => {
    const es = [file("b", 5), file("a", 5)];
    expect(names(sortEntries(es, { key: "size", descending: false }))).toEqual(["a", "b"]);
  });

  test("crumbs and parents", () => {
    expect(crumbs("/")).toEqual([{ label: "/", path: "/" }]);
    expect(crumbs("/home/demo")).toEqual([
      { label: "/", path: "/" },
      { label: "home", path: "/home" },
      { label: "demo", path: "/home/demo" },
    ]);
    expect(parentOf("/home")).toBe("/");
    expect(parentOf("/home/demo")).toBe("/home");
    expect(parentOf("/")).toBeNull();
    expect(joinPath("/", "a")).toBe("/a");
    expect(joinPath("/a", "b")).toBe("/a/b");
    expect(dirOfFile("/a/b.ts")).toBe("/a");
    expect(dirOfFile("/b.ts")).toBe("/");
  });

  test("folder paths are normalized, never above the root", () => {
    expect(normDir("/a/b/")).toBe("/a/b");
    expect(normDir("/")).toBe("/");
    expect(normDir("//a//b//")).toBe("/a/b");
    expect(normDir("/a/./b/.")).toBe("/a/b");
    expect(normDir("/a/b/../c")).toBe("/a/c");
    expect(normDir("/a/..")).toBe("/");
    expect(normDir("/../..")).toBe("/");
    expect(normDir("/../a/../../b")).toBe("/b");
    expect(normDir("/a/...")).toBe("/a/...");
    // Relatif (refusé par l'hôte) : seul le « / » final part.
    expect(normDir("a/../b/")).toBe("a/../b");
  });

  test("a bare .ts is a hidden openable file", () => {
    expect(isOpenable(".ts", [])).toBe(true);
    const base = { showAll: false, showHidden: false, remembered: [] };
    expect(names(visibleEntries([file(".ts")], base))).toEqual([]);
    expect(names(visibleEntries([file(".ts")], { ...base, showHidden: true }))).toEqual([".ts"]);
  });

  test("type-ahead wraps from the active entry", () => {
    const es = [dir("a1"), dir("b1"), dir("a2")];
    expect(typeAhead(es, "a", 1)).toBe(2);
    expect(typeAhead(es, "A", 0)).toBe(0);
    expect(typeAhead(es, "a", 3)).toBe(0);
    expect(typeAhead(es, "z", 0)).toBe(-1);
    expect(typeAhead([], "a", 0)).toBe(-1);
    expect(typeAhead(es, "", 0)).toBe(-1);
  });
});
