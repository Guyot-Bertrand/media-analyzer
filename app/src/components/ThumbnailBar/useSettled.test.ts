import { renderHook } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { useSettled } from "./useThumbnailRequests";

describe("useSettled", () => {
  test("settled_request_respects_defer_and_hold_at_mount", () => {
    // Montage pendant une navigation (ou la lecture d'une nouvelle fenêtre) : rien d'appliqué.
    const deferred = renderHook(({ defer }) => useSettled("k1", 1, defer, false), { initialProps: { defer: true } });
    expect(deferred.result.current).toBeNull();
    deferred.rerender({ defer: false });
    expect(deferred.result.current).toEqual({ key: "k1", req: 1 });
    const held = renderHook(() => useSettled("k1", 1, false, true));
    expect(held.result.current).toBeNull();
    // Au repos : appliquée aussitôt.
    const idle = renderHook(() => useSettled("k1", 1, false, false));
    expect(idle.result.current).toEqual({ key: "k1", req: 1 });
    // Puis gardée telle quelle pendant une navigation.
    const kept = renderHook(({ key, defer }) => useSettled(key, key, defer, false), { initialProps: { key: "a", defer: false } });
    kept.rerender({ key: "b", defer: true });
    expect(kept.result.current).toEqual({ key: "a", req: "a" });
    kept.rerender({ key: "b", defer: false });
    expect(kept.result.current).toEqual({ key: "b", req: "b" });
  });
});
