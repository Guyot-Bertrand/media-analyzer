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
import { SETTINGS_ATTEMPTS, createAppStore, firstVideo } from "./app";
import { syntheticCmafTree, syntheticMp4Tree } from "../test/fixtures/syntheticTree";
import { useApp } from "./context";
import { beginNavigation } from "./goto";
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
  test("what the Manifest view of an MPD shows survives the sessions of its analyses, nothing else does", async () => {
    covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
    const { t, state } = engine(syntheticReadySession(1));
    let answers: number[] = [2, 3];
    t.on("analyze_variant", () => answers.shift() ?? 0);
    const store = makeStore(t);
    // Ordre du moteur : `closed` de la session remplacée, puis `opening` de la nouvelle.
    const opened = async (session: number, as: "opening" | "ready" | "failed"): Promise<void> => {
      const old = store.getState().sessionId;
      if (as === "opening" && old !== null) t.emit({ type: "session", session: old, state: "closed", error: null });
      state.session = syntheticReadySession(session);
      t.emit({ type: "session", session, state: as, error: as === "failed" ? { type: "io", message: "" } as never : null });
      await settle();
    };
    await opened(1, "ready");
    const master = { type: "master" } as const;
    store.getState().showManifest(master, null, null, { type: "variant", variant: 1 });
    store.getState().showManifest(master, 7, "MPD/Period[0]");
    const shown = store.getState().manifestTarget;
    store.getState().keepMpdView(1, () => ({ served: 1, folded: new Set([4]) }));
    const view = store.getState().mpdView;
    // Analyse, échec, retour : la même demande, au même numéro (ni perdue, ni rejouée).
    await store.getState().analyzeVariant(1, { kind: "variant", index: 0 });
    await opened(2, "opening");
    expect(store.getState().manifestTarget).toBe(shown);
    await opened(2, "failed");
    await store.getState().leaveFailedVariant();
    await opened(3, "opening");
    await opened(3, "ready");
    expect(store.getState().manifestTarget).toBe(shown);
    expect(store.getState().mpdView).toBe(view);
    // Session ouverte par l'utilisateur ; la demande suivante reste nouvelle pour la vue.
    await opened(4, "opening");
    expect(store.getState().manifestTarget).toBeNull();
    expect(store.getState().mpdView).toBeNull();
    // La vue du manifeste d'avant n'y écrit plus rien.
    store.getState().keepMpdView(1, () => ({ served: 9 }));
    expect(store.getState().mpdView).toBeNull();
    store.getState().keepMpdView(4, () => ({ served: 1 }));
    store.getState().showManifest(master, null, null, { type: "variant", variant: 1 });
    expect(store.getState().manifestTarget?.nonce).toBeGreaterThan(shown?.nonce ?? 0);
    // Ouverte pendant qu'une demande attend sa réponse : la réponse dit que ce n'est pas la sienne.
    let answer: (id: number) => void = () => undefined;
    t.on("analyze_variant", () => new Promise<number>((resolve) => (answer = resolve)));
    const asked = store.getState().analyzeVariant(1, null);
    await opened(6, "opening");
    answer(5);
    await asked;
    expect(store.getState().manifestTarget).toBeNull();
    expect(store.getState().mpdView).toBeNull();
    // HLS : la vue suit la variante analysée, comme avant.
    answers = [7];
    t.on("analyze_variant", () => answers.shift() ?? 0);
    await opened(6, "ready");
    store.getState().showManifest(master, 7);
    await store.getState().analyzeVariant(1, null);
    store.getState().keepHlsView(6, () => ({ showRecon: false }));
    await opened(7, "opening");
    expect(store.getState().manifestTarget).toBeNull();
    expect(store.getState().hlsView).toBeNull();
    // Fermée par l'utilisateur : plus rien de gardé, ni écrit par la vue qui se retire.
    await opened(7, "ready");
    store.getState().keepHlsView(7, () => ({ showRecon: false }));
    expect(store.getState().hlsView?.showRecon).toBe(false);
    t.emit({ type: "session", session: 7, state: "closed", error: null });
    store.getState().keepHlsView(7, () => ({ showRecon: false }));
    expect(store.getState().hlsView).toBeNull();
  });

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

  test("resync snapshot merges session jobs and lifecycle", async () => {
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
    // Rien de ce que les événements ont appris n'est perdu (C-I1) : union des tâches et du journal.
    expect(Object.keys(store.getState().jobs)).toEqual(["1", "2"]);
    expect(store.getState().lifecycle.map((m) => m.seq)).toEqual([1, 5]);
    expect(store.getState().sessionId).toBe(1);
  });

  test("a snapshot older than the events never moves the session backwards", () => {
    const { t } = engine();
    const store = makeStore(t);
    const opening = syntheticOpeningSession(1);
    store.setState({ sessionId: 1, session: { ...syntheticReadySession(), file: null } });
    t.emit({ type: "job", job: syntheticJob(3, "done") });
    t.emit({
      type: "index_progress",
      session: 1,
      index: { bytes_done: 100, bytes_total: 100, complete: true, cancelled: false },
      frames: [{ video: SYNTHETIC_VIDEO, published: 25 }],
    });
    const stale = syntheticReadySession();
    if (stale.file === null) throw new Error("fichier absent");
    stale.file.index = { bytes_done: 40, bytes_total: 100, complete: false, cancelled: false };
    stale.file.videos = [{ ...stale.file.videos[0]!, published: 9 }];
    store.getState().applySnapshot({
      session: { ...stale, state: opening.state },
      jobs: { jobs: [syntheticJob(3, "running")] },
      lifecycle: { messages: [] },
    });
    const s = store.getState();
    expect(s.session?.state).toBe("ready");
    expect(s.session?.file?.name).toBe("one_program.ts");
    expect(s.index?.complete).toBe(true);
    expect(s.published).toEqual([{ video: SYNTHETIC_VIDEO, published: 25 }]);
    expect(s.jobs[3]?.state).toBe("done");
  });

  test("events heard during the first snapshot are replayed after it", async () => {
    const { t } = engine();
    let answer: ((s: Session) => void) | null = null;
    t.on("session", () => new Promise<Session>((r) => (answer = r)));
    const store = makeStore(t);
    t.connect(true);
    await settle();
    // Page rechargée pendant l'indexation : la session 1 n'est connue que par la relecture.
    t.emit({
      type: "index_progress",
      session: 1,
      index: { bytes_done: 100, bytes_total: 100, complete: true, cancelled: false },
      frames: [{ video: SYNTHETIC_VIDEO, published: 30 }],
    });
    t.emit({ type: "job", job: syntheticJob(4, "done") });
    const before = syntheticReadySession();
    if (before.file === null) throw new Error("fichier absent");
    before.file.index = { bytes_done: 50, bytes_total: 100, complete: false, cancelled: false };
    t.on("jobs", (r) => ({ session: r.session, value: { jobs: [syntheticJob(4, "running")] } }));
    if (answer === null) throw new Error("relecture non demandée");
    (answer as (s: Session) => void)(before);
    await settle();
    const s = store.getState();
    expect(s.sessionId).toBe(1);
    expect(s.index?.complete).toBe(true);
    expect(s.published).toEqual([{ video: SYNTHETIC_VIDEO, published: 30 }]);
    expect(s.jobs[4]?.state).toBe("done");
  });

  test("early_events_replay_before_first_session_event", async () => {
    const { t } = engine();
    const answers: ((s: Session) => void)[] = [];
    t.on("session", () => new Promise<Session>((r) => answers.push(r)));
    const store = makeStore(t);
    t.connect(true);
    await settle();
    // Pendant la relecture initiale : un événement ancien de la session 1 (encore inconnue),
    // puis l'événement `session` qui la fait connaître, puis un événement plus récent.
    t.emit({ type: "analysis_available", session: 1, kinds: ["tr101290", "bitrate"] });
    t.emit({ type: "session", session: 1, state: "ready", error: null });
    t.emit({ type: "analysis_available", session: 1, kinds: ["syntax"] });
    t.emit({ type: "structure_changed", session: 1, generation: 7 });
    await settle();
    // L'ancien événement est rejoué dès l'événement `session`, avant les suivants.
    expect(store.getState().analysisAvailable).toEqual(["syntax"]);
    // Réponses : la relecture initiale, puis la relecture de la session (`refreshSession`).
    expect(answers.length).toBeGreaterThan(0);
    for (const answer of answers) answer(syntheticReadySession());
    await settle();
    // La fin de la relecture ne réécrit rien avec l'ancien événement.
    const s = store.getState();
    expect(s.analysisAvailable).toEqual(["syntax"]);
    expect(s.generation).toBe(7);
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

  test("first video of an mp4, a local fMP4 and an fMP4 variant is its first video track", () => {
    expect(firstVideo(syntheticMp4Tree().root)).toEqual({ pid: 1, video: 1 });
    expect(firstVideo(syntheticMp4Tree({ kind: "fragmented", fragments: 500 }).root)).toEqual({ pid: 1, video: 1 });
    expect(firstVideo(syntheticCmafTree().root)).toEqual({ pid: 1, video: 1 });
    // Piste sans vidéo indexée (audio) : jamais choisie.
    const audioOnly = syntheticMp4Tree();
    const moov = audioOnly.root.children[0]!;
    moov.children = moov.children.slice(1);
    expect(firstVideo(audioOnly.root)).toBeNull();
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

  test("a takeover by another tab is its own connection state, left by reconnect", async () => {
    const { t } = engine();
    const store = makeStore(t);
    t.connect(true);
    await settle();
    t.connect(false, "taken-over");
    expect(store.getState().connection).toBe("taken-over");
    t.reconnectResult = null;
    const back = store.getState().reconnect();
    expect(store.getState().connection).toBe("connecting");
    t.connect(true);
    t.settleReconnect(true);
    await expect(back).resolves.toBe(true);
    expect(store.getState().connection).toBe("up");
    await settle();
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

  test("automatic first video does not cancel a navigation the user asked for", async () => {
    const { t } = engine();
    const store = makeStore(t);
    store.setState({ sessionId: 1, current: { video: 0x0300, presIdx: 5 } });
    const holds = beginNavigation(store);
    t.emit({ type: "session", session: 1, state: "ready", error: null });
    await settle();
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 0 });
    expect(holds()).toBe(true);
    // Une vraie action de l'utilisateur, elle, annule.
    store.getState().setCurrent(3, SYNTHETIC_VIDEO);
    expect(holds()).toBe(false);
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
      { settings: { ...onEngine, ui: { ...onEngine.ui, language: "en" } }, expected: onEngine },
    ]);
    expect(store.getState().settings?.formats.extensions).toEqual({ xyz: "ts" });
    await store.getState().reloadSettings();
    expect(store.getState().settings).toEqual(onEngine);
  });

  test("a settings write is abandoned and reported when the read fails", async () => {
    const { t } = engine();
    t.on("settings", () => ({ type: "internal", message: { id: "api-internal", params: [] } }) as const);
    t.on("set_settings", (r) => r.settings);
    const store = makeStore(t);
    await expect(store.getState().saveSettings((fresh) => fresh)).rejects.toMatchObject({
      name: "EngineFailure",
      error: { type: "internal" },
    });
    expect(t.calls.filter((c) => c.method === "set_settings")).toEqual([]);
    expect(store.getState().settings).toBeNull();
  });

  test("a write refused as stale is redone on the settings read again", async () => {
    const { t } = engine();
    const first = syntheticSettings();
    // Extension mémorisée par le moteur entre la première lecture et l'écriture.
    const second = { ...first, formats: { extensions: { xyz: "ts" } } } as const;
    const reads = [first, second];
    t.on("settings", () => reads.shift() ?? second);
    t.on("set_settings", (r) =>
      r.expected?.formats.extensions["xyz"] === undefined ? ({ type: "settings_changed" } as const) : r.settings,
    );
    const store = makeStore(t);
    await store.getState().saveSettings((fresh) => ({ ...fresh, ui: { ...fresh.ui, theme: "light" } }));
    expect(t.calls.map((c) => c.method)).toEqual(["settings", "set_settings", "settings", "set_settings"]);
    expect(t.calls[3]?.request).toEqual({ settings: { ...second, ui: { ...second.ui, theme: "light" } }, expected: second });
    expect(store.getState().settings?.formats.extensions).toEqual({ xyz: "ts" });
    expect(store.getState().settings?.ui.theme).toBe("light");
  });

  test("a write still refused after the last attempt reports the failure", async () => {
    const { t } = engine();
    t.on("set_settings", () => ({ type: "settings_changed" }) as const);
    const store = makeStore(t);
    await expect(store.getState().saveSettings((fresh) => fresh)).rejects.toMatchObject({
      name: "EngineFailure",
      error: { type: "settings_changed" },
    });
    expect(t.calls.filter((c) => c.method === "set_settings")).toHaveLength(SETTINGS_ATTEMPTS);
    expect(store.getState().settings).toBeNull();
  });

  test("settings reads and writes run one at a time in call order", async () => {
    const { t } = engine();
    const old = syntheticSettings();
    const written = { ...old, ui: { ...old.ui, language: "en" } } as const;
    let onEngine: typeof old = old;
    /** Réponses de `settings` en attente, réglées par le test. */
    const pending: (() => void)[] = [];
    t.on("settings", () => {
      const value = onEngine;
      return new Promise((resolve) => pending.push(() => resolve(value)));
    });
    t.on("set_settings", (r) => {
      onEngine = r.settings;
      return r.settings;
    });
    const store = makeStore(t);
    // Relecture en vol, puis écriture : la lecture de l'écriture attend la fin de la relecture.
    const reload = store.getState().reloadSettings();
    const save = store.getState().saveSettings((fresh) => ({ ...fresh, ui: { ...fresh.ui, language: "en" } }));
    // Relecture demandée pendant l'écriture : elle part après l'écriture, jamais avant.
    const late = store.getState().reloadSettings();
    await settle();
    expect(t.calls.map((c) => c.method)).toEqual(["settings"]);
    pending.shift()?.();
    await reload;
    await settle();
    expect(t.calls.map((c) => c.method)).toEqual(["settings", "settings"]);
    pending.shift()?.();
    await save;
    expect(store.getState().settings).toEqual(written);
    await settle();
    expect(t.calls.map((c) => c.method)).toEqual(["settings", "settings", "set_settings", "settings"]);
    pending.shift()?.();
    await late;
    expect(store.getState().settings).toEqual(written);
  });

  test("a failed write does not block the settings that follow", async () => {
    const { t } = engine();
    let fail = true;
    t.on("set_settings", (r) => (fail ? ({ type: "io", kind: "other" } as const) : r.settings));
    const store = makeStore(t);
    await expect(store.getState().saveSettings((fresh) => fresh)).rejects.toMatchObject({ name: "EngineFailure" });
    fail = false;
    await store.getState().saveSettings((fresh) => ({ ...fresh, video: { ...fresh.video, jump_gops: 2 } }));
    expect(store.getState().settings?.video.jump_gops).toBe(2);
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

    storage.setItem("ma.prefs.v1", JSON.stringify({ density: "comfortable" }));
    const old = localPrefs(storage).load();
    expect(old.density).toBe("comfortable");
    expect(old.openShowAll).toBe(false);
    expect(old.openShowHidden).toBe(false);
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
