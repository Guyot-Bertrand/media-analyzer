import { describe, expect, test, vi } from "vitest";
import { createAppStore } from "./app";
import { attachVideoView, isPainted, notePainted, whenPainted } from "./painted";
import { EngineClient } from "../api/client";
import { FakeTransport } from "../test/fakeTransport";
import { DEFAULT_PREFS, memoryPrefs } from "./prefs";

const frame = { session: 1, video: 256, presIdx: 40 };

function store() {
  return createAppStore(new EngineClient(new FakeTransport()), memoryPrefs(DEFAULT_PREFS));
}

describe("painted frames", () => {
  test("without a video view the wait ends at once", async () => {
    const s = store();
    const done = vi.fn();
    whenPainted(s, frame, done);
    await Promise.resolve();
    expect(done).toHaveBeenCalledTimes(1);
  });

  test("with a video view the wait ends when its frame is painted or the view goes", () => {
    const s = store();
    const detach = attachVideoView(s);
    const done = vi.fn();
    whenPainted(s, frame, done);
    notePainted(s, { ...frame, presIdx: 39 });
    expect(done).not.toHaveBeenCalled();
    notePainted(s, frame);
    expect(done).toHaveBeenCalledTimes(1);
    const other = vi.fn();
    whenPainted(s, frame, other);
    detach();
    expect(other).toHaveBeenCalledTimes(1);
  });

  test("an abandoned wait is never called back", async () => {
    const s = store();
    const done = vi.fn();
    whenPainted(s, frame, done)();
    await Promise.resolve();
    expect(done).not.toHaveBeenCalled();
  });

  test("the last painted frame is known until the view goes", () => {
    const s = store();
    // Sans vue montée, aucune image n'est à attendre.
    expect(isPainted(s, frame)).toBe(true);
    const detach = attachVideoView(s);
    expect(isPainted(s, frame)).toBe(false);
    notePainted(s, frame);
    expect(isPainted(s, frame)).toBe(true);
    expect(isPainted(s, { ...frame, presIdx: 41 })).toBe(false);
    notePainted(s, { ...frame, presIdx: 41 });
    expect(isPainted(s, frame)).toBe(false);
    detach();
    const again = attachVideoView(s);
    expect(isPainted(s, { ...frame, presIdx: 41 })).toBe(false);
    again();
  });
});
