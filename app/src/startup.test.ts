import { afterEach, describe, expect, test, vi } from "vitest";
import { browserPrefs, startWhenReady } from "./startup";
import { DEFAULT_PREFS } from "./store/prefs";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("startup", () => {
  test("refused local storage falls back to prefs kept in memory", () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const win = {
      get localStorage(): Storage {
        throw new DOMException("refusé", "SecurityError");
      },
    };
    const prefs = browserPrefs(win);
    expect(prefs.load()).toEqual(DEFAULT_PREFS);
    prefs.save({ ...DEFAULT_PREFS, density: "comfortable" });
    expect(prefs.load().density).toBe("comfortable");
    expect(logged).toHaveBeenCalledOnce();
  });

  test("a failed startup load still renders the app without it", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const root = document.createElement("div");
    const render = vi.fn();
    await startWhenReady(root, Promise.reject(new Error("chunk absent")), render);
    expect(render).toHaveBeenCalledWith(false);
    expect(logged).toHaveBeenCalledOnce();
  });

  test("a render that throws shows its error instead of a blank page", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const root = document.createElement("div");
    await startWhenReady(root, Promise.resolve(), () => {
      throw new Error("rendu impossible");
    });
    expect(root.textContent).toBe("rendu impossible");
    expect(logged).toHaveBeenCalledOnce();
  });
});
