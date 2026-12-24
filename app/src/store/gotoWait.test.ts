// Attente d'une image pas encore indexée (Tâche 0b de M8c, PERF.OPEN.01) : seule une action de
// l'utilisateur la retire sans message ; une image courante automatique ou un état de session
// passager ne la retirent pas, la fermeture du fichier la finit avec sa cause (`stopped`).
import type { NavTarget } from "@contract";
import { describe, expect, test, vi } from "vitest";
import { EngineClient } from "../api/client";
import { covers } from "../test/covers";
import { FakeTransport } from "../test/fakeTransport";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../test/fixtures/syntheticEngine";
import { createAppStore } from "./app";
import { beginNavigation, markAutomaticCurrent } from "./goto";
import { waitForIndexedFrame, type GotoWaitEnd } from "./gotoWait";
import { DEFAULT_PREFS, memoryPrefs } from "./prefs";

const frameTarget = (p: number): NavTarget => ({ type: "frame", pres_idx: p });
const unknownTarget: NavTarget = { type: "unknown" };
const req = { session: 1, video: SYNTHETIC_VIDEO, presIdx: 61_000 };

function setup() {
  const transport = new FakeTransport();
  const idx = { known: 100 };
  transport.on("goto_frame", (r) => ({
    session: r.session,
    value: {
      video: r.video,
      pres_idx: r.pres_idx,
      target: r.pres_idx < idx.known ? frameTarget(r.pres_idx) : unknownTarget,
    },
  }));
  const client = new EngineClient(transport);
  const store = createAppStore(client, memoryPrefs(DEFAULT_PREFS));
  store.setState({
    sessionId: 1,
    session: syntheticReadySession(1),
    selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
    current: { video: SYNTHETIC_VIDEO, presIdx: 5 },
    published: [{ video: SYNTHETIC_VIDEO, published: 100 }],
    index: { bytes_done: 100, bytes_total: 1000, complete: false, cancelled: false },
  });
  const go = vi.fn((p: number) => store.getState().setCurrent(p));
  const end = vi.fn<(e: GotoWaitEnd) => void>();
  const publish = (known: number): void => {
    idx.known = known;
    store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: known }] });
  };
  const state = (s: "ready" | "opening" | "closed"): void =>
    store.setState({ session: { ...syntheticReadySession(1), state: s } });
  return { store, client, go, end, publish, state };
}

const settle = (): Promise<void> => new Promise((r) => setTimeout(r, 10));

describe("waiting for an indexed frame", () => {
  test("a transient session state keeps the wait", async () => {
    covers("PERF.OPEN.01");
    const { store, client, go, end, publish, state } = setup();
    waitForIndexedFrame(store, client, req, beginNavigation(store), { go, end });
    await settle();
    state("opening");
    expect(store.getState().gotoPending?.presIdx).toBe(61_000);
    // Index publié pendant l'état passager : demandé au retour de l'état prêt.
    publish(62_000);
    await settle();
    expect(go).not.toHaveBeenCalled();
    state("ready");
    await settle();
    expect(go).toHaveBeenCalledWith(61_000);
    expect(end).not.toHaveBeenCalled();
  });

  test("closing the file stops the wait with its cause", async () => {
    covers("PERF.OPEN.01");
    const { store, client, go, end, state } = setup();
    waitForIndexedFrame(store, client, req, beginNavigation(store), { go, end });
    await settle();
    state("closed");
    expect(store.getState().gotoPending).toBeNull();
    expect(end).toHaveBeenCalledWith({ type: "stopped" });
    expect(go).not.toHaveBeenCalled();
  });

  test("a failed session stops the wait with its cause", async () => {
    covers("PERF.OPEN.01");
    const { store, client, go, end } = setup();
    waitForIndexedFrame(store, client, req, beginNavigation(store), { go, end });
    await settle();
    store.setState({ session: { ...syntheticReadySession(1), state: "failed" } });
    expect(store.getState().gotoPending).toBeNull();
    expect(end).toHaveBeenCalledWith({ type: "stopped" });
    expect(go).not.toHaveBeenCalled();
  });

  test("automatic current frames in a row keep the navigation", async () => {
    covers("PERF.OPEN.01");
    const { store, client, go, end, publish } = setup();
    const holds = beginNavigation(store);
    for (let i = 0; i < 2; i++) {
      const next = { video: SYNTHETIC_VIDEO, presIdx: 0 };
      markAutomaticCurrent(next, store.getState().current);
      store.setState({ current: next });
    }
    expect(holds()).toBe(true);
    waitForIndexedFrame(store, client, req, holds, { go, end });
    await settle();
    expect(store.getState().gotoPending?.presIdx).toBe(61_000);
    publish(62_000);
    await settle();
    expect(go).toHaveBeenCalledWith(61_000);
    // Un geste de l'utilisateur ensuite (image courante posée par `setCurrent`) l'invalide.
    const later = beginNavigation(store);
    store.getState().setCurrent(7);
    expect(later()).toBe(false);
  });
});
