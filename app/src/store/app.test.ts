import type { MsgRef, Session } from "@contract";
import { act, screen } from "@testing-library/react";
import { createElement } from "react";
import { describe, expect, test, vi } from "vitest";
import { EngineClient } from "../api/client";
import { covers } from "../test/covers";
import { FakeTransport } from "../test/fakeTransport";
import {
  SYNTHETIC_VIDEO,
  syntheticJob,
  syntheticOpeningSession,
  syntheticReadySession,
  syntheticSettings,
  syntheticStructure,
} from "../test/fixtures/syntheticEngine";
import { renderWithApp } from "../test/render";
import { createAppStore, firstVideo } from "./app";
import { useApp } from "./context";
import { DEFAULT_PREFS, type UiPrefs, localPrefs, memoryPrefs } from "./prefs";

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function settle(): Promise<void> {
  for (let i = 0; i < 20; i += 1) {
    await Promise.resolve();
  }
}

/** Moteur factice dont la session courante est `engine.session`. */
function engine(session: Session = syntheticReadySession()): {
  t: FakeTransport;
  state: { session: Session };
} {
  const state = { session };
  const t = new FakeTransport()
    .on("session", () => state.session)
    .on("lifecycle", () => ({ messages: [] }))
    .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }))
    .on("settings", () => syntheticSettings())
    .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
    .on("select_video", (r) => ({ session: r.session, value: null }));
  return { t, state };
}

function makeStore(t: FakeTransport): ReturnType<typeof createAppStore> {
  return createAppStore(new EngineClient(t), memoryPrefs());
}

/** Fausse `Storage` en mémoire. */
function memoryStorage(): Storage {
  const m = new Map<string, string>();
  return {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k) => m.get(k) ?? null,
    key: (i) => [...m.keys()][i] ?? null,
    removeItem: (k) => void m.delete(k),
    setItem: (k, v) => void m.set(k, v),
  };
}

describe("app store", () => {
  test("events from another session are ignored", async () => {
    const { t } = engine(syntheticOpeningSession(2));
    const store = makeStore(t);
    t.emit({ type: "session", session: 2, state: "opening", error: null });
    await settle();
    expect(store.getState().sessionId).toBe(2);

    t.emit({ type: "job", job: syntheticJob(7, "running", 1) });
    t.emit({
      type: "index_progress",
      session: 1,
      index: { bytes_done: 1, bytes_total: 2, complete: false, cancelled: false },
      frames: [{ video: SYNTHETIC_VIDEO, published: 3 }],
    });
    t.emit({ type: "report_counts", session: 1, counts: { errors: 1, warnings: 0, infos: 0, muted: 0, runs: [0] } });
    t.emit({ type: "session", session: 1, state: "closed", error: null });
    await settle();
    const s = store.getState();
    expect(s.sessionId).toBe(2);
    expect(s.session?.state).toBe("opening");
    expect(s.jobs).toEqual({});
    expect(s.index).toBeNull();
    expect(s.published).toEqual([]);
    expect(s.reportCounts).toBeNull();

    t.emit({ type: "job", job: syntheticJob(8, "running", 2) });
    t.emit({ type: "decode_mode", session: 2, video: SYNTHETIC_VIDEO, mode: "software" });
    expect(Object.keys(store.getState().jobs)).toEqual(["8"]);
    expect(store.getState().decodeMode).toEqual({ [SYNTHETIC_VIDEO]: "software" });
  });

  test("software fallbacks of the current session are kept and reset by a new session", () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1 });
    const reason: MsgRef = { id: "decode-fallback", params: [["detail", { type: "text", value: "vaapi" }]] };
    t.emit({ type: "decode", session: 0, video: SYNTHETIC_VIDEO, notice: { type: "fell_back_to_software", pres_idx: 4, reason } });
    t.emit({ type: "decode", session: 1, video: SYNTHETIC_VIDEO, notice: { type: "corrupt_frames", count: 2, first_decode_idx: 3 } });
    t.emit({ type: "decode", session: 1, video: SYNTHETIC_VIDEO, notice: { type: "fell_back_to_software", pres_idx: 7, reason } });
    expect(store.getState().fallbacks).toEqual([{ video: SYNTHETIC_VIDEO, presIdx: 7, reason }]);
    t.emit({ type: "session", session: 2, state: "opening", error: null });
    expect(store.getState().fallbacks).toEqual([]);
  });

  test("generation is compared for equality only", () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1 });
    t.emit({ type: "structure_changed", session: 1, generation: 4294967295 });
    expect(store.getState().generation).toBe(4294967295);
    t.emit({ type: "structure_changed", session: 1, generation: 0 });
    expect(store.getState().generation).toBe(0);
    const heard = vi.fn();
    const off = store.subscribe(heard);
    t.emit({ type: "structure_changed", session: 1, generation: 0 });
    off();
    expect(heard).not.toHaveBeenCalled();
  });

  test("resync snapshot replaces session jobs and lifecycle", async () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1, session: syntheticReadySession() });
    t.emit({ type: "job", job: syntheticJob(1, "running") });
    t.emit({
      type: "lifecycle",
      message: { seq: 1, severity: "info", message: { id: "lifecycle-opened", params: [] } },
    });
    expect(Object.keys(store.getState().jobs)).toEqual(["1"]);
    expect(store.getState().lifecycle.map((m) => m.seq)).toEqual([1]);

    t.on("jobs", (r) => ({ session: r.session, value: { jobs: [syntheticJob(2, "done")] } }));
    t.on("lifecycle", () => ({
      messages: [{ seq: 5, severity: "warning", message: { id: "lifecycle-x", params: [] } }],
    }));
    t.emit({ type: "resync" });
    await settle();
    expect(Object.keys(store.getState().jobs)).toEqual(["2"]);
    expect(store.getState().lifecycle.map((m) => m.seq)).toEqual([5]);
    expect(store.getState().sessionId).toBe(1);
  });

  test("current frame is shared and reset by a new session", async () => {
    covers("UI.SYNC.01");
    const { t, state } = engine();
    function Probe({ id }: { id: string }): React.JSX.Element {
      const current = useApp((s) => s.current);
      return createElement(
        "span",
        { "data-testid": id },
        current === null ? "none" : `${current.video}:${current.presIdx}`,
      );
    }
    const { store } = renderWithApp(
      createElement("div", null, createElement(Probe, { id: "a" }), createElement(Probe, { id: "b" })),
      { transport: t, state: { sessionId: 1, session: syntheticReadySession() } },
    );
    act(() => store.getState().setCurrent(42, SYNTHETIC_VIDEO));
    expect(screen.getByTestId("a")).toHaveTextContent(`${SYNTHETIC_VIDEO}:42`);
    expect(screen.getByTestId("b")).toHaveTextContent(`${SYNTHETIC_VIDEO}:42`);
    act(() => store.getState().setCurrent(7));
    expect(screen.getByTestId("b")).toHaveTextContent(`${SYNTHETIC_VIDEO}:7`);

    state.session = syntheticOpeningSession(2);
    await act(async () => {
      t.emit({ type: "session", session: 2, state: "opening", error: null });
      await settle();
    });
    expect(screen.getByTestId("a")).toHaveTextContent("none");
    expect(screen.getByTestId("b")).toHaveTextContent("none");
    expect(store.getState().selection).toEqual({ video: null, pid: null });
  });

  test("first video stream is selected when the session is ready", async () => {
    covers("STRUCT.TREE.06");
    const { t, state } = engine(syntheticOpeningSession(1));
    const store = makeStore(t);
    t.emit({ type: "session", session: 1, state: "opening", error: null });
    await settle();
    expect(store.getState().selection.pid).toBeNull();
    state.session = syntheticReadySession(1);
    t.emit({ type: "session", session: 1, state: "ready", error: null });
    await settle();
    const s = store.getState();
    expect(s.selection).toEqual({ pid: 0x0100, video: 0x0100 });
    expect(s.current).toEqual({ video: 0x0100, presIdx: 0 });
    expect(s.session?.file?.name).toBe("one_program.ts");
    expect(s.generation).toBe(1);
  });

  test("first video is the first stream the engine says is indexed", () => {
    const tree = syntheticStructure();
    const prog = tree.root.children[1];
    if (prog === undefined) throw new Error("programme absent");
    // Vidéo de codec connu mais transport seul (pas dans l'index) : jamais choisie.
    const transportOnly = {
      ...prog.children[1],
      id: "pid:255",
      kind: {
        type: "stream" as const,
        pid: 0x00ff,
        stream_type: 0x1b,
        kind: { type: "video" as const },
        codec: "h264" as const,
        carries_pcr: false,
        analyzed: false,
        video: 0x00ff,
        analysis: "transport" as const,
      },
      state: "ok" as const,
      errors: 0,
      warnings: 0,
      children: [],
    };
    prog.children = [transportOnly, ...prog.children];
    expect(firstVideo(tree.root)).toEqual({ pid: 0x0100, video: 0x0100 });
  });

  test("first connection loads the snapshot and settings", async () => {
    const { t } = engine();
    const store = makeStore(t);
    expect(store.getState().connection).toBe("connecting");
    t.connect(true);
    await settle();
    const s = store.getState();
    expect(s.connection).toBe("up");
    expect(s.sessionId).toBe(1);
    expect(s.settings?.ui.language).toBe("fr");
    expect(s.published).toEqual([{ video: SYNTHETIC_VIDEO, published: 25 }]);
    expect(s.selection.pid).toBe(SYNTHETIC_VIDEO);

    t.connect(false);
    expect(store.getState().connection).toBe("down");
  });

  test("reconnect shows connecting until the attempt ends", async () => {
    const { t } = engine();
    const store = makeStore(t);
    t.connect(false);
    t.reconnectResult = null;
    const failed = store.getState().reconnect();
    expect(store.getState().connection).toBe("connecting");
    t.settleReconnect(false);
    await expect(failed).resolves.toBe(false);
    expect(store.getState().connection).toBe("down");

    const succeeded = store.getState().reconnect();
    expect(store.getState().connection).toBe("connecting");
    t.connect(true);
    expect(store.getState().connection).toBe("up");
    t.settleReconnect(true);
    await expect(succeeded).resolves.toBe(true);
    expect(store.getState().connection).toBe("up");
    expect(t.reconnects).toBe(2);
    await settle();
  });

  test("automatic first video also moves the current frame to it", async () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ current: { video: 0x0300, presIdx: 5 } });
    t.emit({ type: "session", session: 1, state: "ready", error: null });
    await settle();
    expect(store.getState().selection.video).toBe(SYNTHETIC_VIDEO);
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 0 });
  });

  test("a disposed store no longer follows the engine", () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1 });
    store.dispose();
    t.emit({ type: "structure_changed", session: 1, generation: 9 });
    t.connect(true);
    expect(store.getState().generation).toBeNull();
    expect(store.getState().connection).toBe("connecting");
  });

  test("selecting another stream moves the current frame to its first image", async () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1, session: syntheticReadySession() });
    store.getState().setCurrent(12, SYNTHETIC_VIDEO);
    store.getState().selectStream(0x0101, null);
    expect(store.getState().selection).toEqual({ pid: 0x0101, video: null });
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 12 });
    store.getState().selectStream(0x0200, 0x0200);
    expect(store.getState().current).toEqual({ video: 0x0200, presIdx: 0 });
    await settle();
    expect(t.calls.filter((c) => c.method === "select_video").map((c) => c.request)).toEqual([
      { session: 1, video: 0x0200 },
    ]);
  });

  test("saved settings are those the engine returns", async () => {
    const { t } = engine();
    const applied = { ...syntheticSettings(), ui: { language: "en", theme: "light", hex_uppercase: false } } as const;
    t.on("settings", () => syntheticSettings()).on("set_settings", () => applied);
    const store = makeStore(t);
    await store.getState().saveSettings((fresh) => fresh);
    expect(store.getState().settings).toEqual(applied);
    t.on("set_settings", () => ({ type: "invalid_request", detail: "jump_gops" }) as never);
    await expect(store.getState().saveSettings((fresh) => fresh)).rejects.toMatchObject({
      name: "EngineFailure",
    });
    expect(store.getState().settings).toEqual(applied);
  });

  test("a settings change applies to the settings read just before writing", async () => {
    const { t } = engine();
    // Le moteur a mémorisé une extension depuis la dernière lecture : le store est périmé.
    const stale = syntheticSettings();
    const onEngine = { ...stale, formats: { extensions: { xyz: "ts" } } } as const;
    t.on("settings", () => onEngine).on("set_settings", (r) => r.settings);
    const store = makeStore(t);
    store.setState({ settings: stale });
    await store.getState().saveSettings((fresh) => ({ ...fresh, ui: { ...fresh.ui, language: "en" } }));
    expect(t.calls.filter((c) => c.method === "set_settings").map((c) => c.request)).toEqual([
      { settings: { ...onEngine, ui: { ...onEngine.ui, language: "en" } } },
    ]);
    expect(store.getState().settings?.formats.extensions).toEqual({ xyz: "ts" });
    await store.getState().reloadSettings();
    expect(store.getState().settings).toEqual(onEngine);
  });

  test("prefs survive a reload and bad storage falls back to defaults", () => {
    const storage = memoryStorage();
    const { t } = engine();
    const store = createAppStore(new EngineClient(t), localPrefs(storage));
    expect(store.getState().prefs).toEqual(DEFAULT_PREFS);
    const recent = Array.from({ length: 12 }, (_, i) => ({
      path: `/f${i}.ts`,
      size: i,
      modifiedMs: 500 + i,
      openedAt: 1000 + i,
    }));
    store.getState().updatePrefs({ density: "comfortable", recent });
    const reloaded = localPrefs(storage).load();
    expect(reloaded.density).toBe("comfortable");
    expect(reloaded.recent).toHaveLength(10);
    expect(reloaded.recent[0]).toEqual({ path: "/f0.ts", size: 0, modifiedMs: 500, openedAt: 1000 });
    expect(storage.getItem("ma.prefs.v1")).not.toBeNull();

    storage.setItem("ma.prefs.v1", "{not json");
    expect(localPrefs(storage).load()).toEqual(DEFAULT_PREFS);
    storage.setItem("ma.prefs.v1", JSON.stringify({ density: "huge", layout: { structure: 30, data: 20, report: 25 } }));
    const partial: UiPrefs = localPrefs(storage).load();
    expect(partial.density).toBe(DEFAULT_PREFS.density);
    expect(partial.layout).toEqual({ structure: 30, data: 20, report: 25 });
    storage.setItem(
      "ma.prefs.v1",
      JSON.stringify({
        layout: { structure: 40, data: 40, report: 30 },
        recent: [
          { path: "/a.ts", size: 1, openedAt: 3 },
          { path: "/b.ts", size: 2, modifiedMs: 7, openedAt: 2 },
          { path: "/a.ts", size: 1, openedAt: 1 },
          { path: "/c.ts", size: 3, modifiedMs: "yesterday", openedAt: 0 },
        ],
      }),
    );
    const odd = localPrefs(storage).load();
    expect(odd.layout).toEqual(DEFAULT_PREFS.layout);
    // Date de modification absente (préférences plus anciennes) : inconnue ; illisible : entrée rejetée.
    expect(odd.recent).toEqual([
      { path: "/a.ts", size: 1, modifiedMs: null, openedAt: 3 },
      { path: "/b.ts", size: 2, modifiedMs: 7, openedAt: 2 },
    ]);
    expect(Object.isFrozen(DEFAULT_PREFS.layout)).toBe(true);
    expect(Object.isFrozen(DEFAULT_PREFS.recent)).toBe(true);
    const throwing = { ...memoryStorage(), getItem: () => { throw new Error("denied"); } } as Storage;
    expect(localPrefs(throwing).load()).toEqual(DEFAULT_PREFS);
  });
});
