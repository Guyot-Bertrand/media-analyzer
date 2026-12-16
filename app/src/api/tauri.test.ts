// Transport de l'application à fenêtre : IPC simulé (`mockIPC`) et `fetch` simulé pour `frame://`.
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { afterEach, describe, expect, test, vi } from "vitest";
import { EngineFailure, TransportFailure } from "./errors";
import { selectBackend } from "./select";
import { TauriTransport, isTauri, tauriHost } from "./tauri";

afterEach(() => {
  clearMocks();
  // `mockIPC` pose `__TAURI_INTERNALS__` sur la fenêtre : retiré pour les tests suivants.
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
  vi.unstubAllGlobals();
});

/** Réponse de `frame://` : toujours 200, l'état dans `x-ma-status`. */
function frame(status: "ok" | "not-ready" | "error", body: BodyInit | null = null): Response {
  return new Response(body, { status: 200, headers: { "x-ma-status": status } });
}

describe("tauri transport", () => {
  test("call_maps_engine_error_to_EngineFailure", async () => {
    mockIPC(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw { error: { type: "no_session" } };
    });
    const err = await new TauriTransport().call("session", {}).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(EngineFailure);
    expect((err as EngineFailure).error).toEqual({ type: "no_session" });
  });

  test("call_maps_bridge_error_to_TransportFailure", async () => {
    mockIPC(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw { bridge_error: { kind: "unknown_method", detail: "méthode inconnue" } };
    });
    const err = await new TauriTransport().call("session", {}).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(TransportFailure);
    expect(err).toMatchObject({ kind: "unknown_method", detail: "méthode inconnue" });
  });

  test("call_failure_body_is_type_checked", async () => {
    const failure = async (thrown: unknown): Promise<unknown> => {
      mockIPC(() => {
        throw thrown;
      });
      return new TauriTransport().call("session", {}).catch((e: unknown) => e);
    };
    // `error` qui n'est pas une `ApiError` (objet à `type`) : jamais une erreur du moteur.
    for (const error of ["texte", 42, null, { kind: "no_session" }]) {
      const e = await failure({ error });
      expect(e, JSON.stringify(error)).toBeInstanceOf(TransportFailure);
      expect(e).toMatchObject({ kind: "other" });
    }
    // `bridge_error` mal formé : genre inconnu ou absent ⇒ `other`, détail non textuel remplacé.
    const unknown = await failure({ bridge_error: { kind: "inconnu", detail: 3 } });
    expect(unknown).toBeInstanceOf(TransportFailure);
    expect(unknown).toMatchObject({ kind: "other", detail: "inconnu" });
    for (const bridgeError of ["texte", { detail: "x" }]) {
      const e = await failure({ bridge_error: bridgeError });
      expect(e, JSON.stringify(bridgeError)).toBeInstanceOf(TransportFailure);
      expect(e).toMatchObject({ kind: "other" });
    }
    // `missing` et `denied` ne viennent que de `host_list` (lus par `list`) : ailleurs, `other`.
    expect(await failure({ bridge_error: { kind: "missing", detail: "x" } })).toMatchObject({ kind: "other" });
    mockIPC(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw { kind: "denied", detail: "x" };
    });
    const stat = await tauriHost().stat("/x").catch((e: unknown) => e);
    expect(stat).toBeInstanceOf(TransportFailure);
    expect(stat).toMatchObject({ kind: "other" });
  });

  // Revue de la Tâche 10 de M6b : un échec mal formé n'a jamais le détail « [object Object] », mais
  // un message fixe, comme le pont.
  test("malformed_failure_detail_is_fixed", async () => {
    const malformed: unknown[] = [{ error: { kind: "no_session" } }, { error: null }, { bridge_error: "texte" }, { autre: 1 }, [1, 2]];
    for (const thrown of malformed) {
      mockIPC(() => {
        throw thrown;
      });
      const e = await new TauriTransport().call("session", {}).catch((x: unknown) => x);
      expect(e, JSON.stringify(thrown)).toBeInstanceOf(TransportFailure);
      expect(e, JSON.stringify(thrown)).toMatchObject({ kind: "other", detail: "réponse illisible" });
    }
    // Un texte ou une `Error` gardent leur message.
    const readable: [unknown, string][] = [
      ["texte", "texte"],
      [new Error("cassé"), "cassé"],
    ];
    for (const [thrown, detail] of readable) {
      mockIPC(() => {
        throw thrown;
      });
      const e = await new TauriTransport().call("session", {}).catch((x: unknown) => x);
      expect(e).toMatchObject({ kind: "other", detail });
    }
  });

  test("call passes method and request to engine_call", async () => {
    const seen: unknown[] = [];
    mockIPC((cmd, args) => {
      seen.push([cmd, args]);
      return { ok: 1 };
    });
    await expect(new TauriTransport().call("session", {})).resolves.toEqual({ ok: 1 });
    expect(seen).toEqual([["engine_call", { method: "session", request: {} }]]);
  });

  test("bytes_not_ready_is_null", async () => {
    const f = vi.fn().mockResolvedValue(frame("not-ready"));
    vi.stubGlobal("fetch", f);
    const req = { session: 1, ticket: 2 };
    await expect(new TauriTransport().bytes("frame_pixels", req)).resolves.toBeNull();
    expect(f.mock.calls[0]?.[0]).toBe(`frame://localhost/frame_pixels?q=${encodeURIComponent(JSON.stringify(req))}`);
  });

  test("bytes ok returns the body", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(frame("ok", new Uint8Array([1, 2, 3]))));
    const buf = await new TauriTransport().bytes("frame_pixels", { session: 1, ticket: 2 });
    expect(new Uint8Array(buf as ArrayBuffer)).toEqual(new Uint8Array([1, 2, 3]));
  });

  test("bytes_error_is_typed_never_load_failed", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(frame("error", JSON.stringify({ type: "no_session" }))));
    const t = new TauriTransport();
    const a = await t.bytes("frame_pixels", { session: 1, ticket: 2 }).catch((e: unknown) => e);
    expect(a).toBeInstanceOf(EngineFailure);
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValueOnce(frame("error", JSON.stringify({ kind: "bad_request", detail: "x" }))),
    );
    const b = await t.bytes("frame_pixels", { session: 1, ticket: 2 }).catch((e: unknown) => e);
    expect(b).toMatchObject({ kind: "bad_request", detail: "x" });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(frame("error", "n'importe quoi")));
    const c = await t.bytes("frame_pixels", { session: 1, ticket: 2 }).catch((e: unknown) => e);
    expect(c).toBeInstanceOf(TransportFailure);
    expect(c).toMatchObject({ kind: "other" });
    vi.stubGlobal("fetch", vi.fn().mockRejectedValueOnce(new TypeError("Load failed")));
    const d = await t.bytes("frame_pixels", { session: 1, ticket: 2 }).catch((e: unknown) => e);
    expect(d).toBeInstanceOf(TransportFailure);
    expect((d as TransportFailure).kind).not.toBe("load_failed");
  });

  test("events_reach_listeners", async () => {
    mockIPC(() => undefined, { shouldMockEvents: true });
    const t = new TauriTransport();
    const got: unknown[] = [];
    const off = t.onEvent((e) => got.push(e));
    await vi.waitFor(async () => {
      await emit("ma-engine", { type: "stopped" });
      expect(got.length).toBeGreaterThan(0);
    });
    expect(got[0]).toEqual({ type: "stopped" });
    off();
    t.dispose();
  });

  test("connection is up once and reconnect is true", async () => {
    const t = new TauriTransport();
    const seen: boolean[] = [];
    t.onConnection((up) => seen.push(up));
    expect(seen).toEqual([true]);
    await expect(t.reconnect()).resolves.toBe(true);
    expect(seen).toEqual([true]);
  });
});

describe("tauri host", () => {
  test("maps the host commands onto Host", async () => {
    mockIPC((cmd) => {
      switch (cmd) {
        case "host_stat":
          return { is_file: true, size: 3, modified_ms: 4 };
        case "host_complete":
          return [{ name: "a", is_dir: true }];
        case "host_list":
          return { entries: [{ name: "a", is_dir: false, size: 1, modified_ms: null }], truncated: false };
        case "host_home":
          return "/home/u";
        case "host_info":
          return { version: "1.0.0", mode: "window", token: false };
        default:
          return undefined;
      }
    });
    const h = tauriHost();
    expect(h.kind).toBe("tauri");
    expect(h.canDropFiles).toBe(true);
    await expect(h.stat("/x")).resolves.toEqual({ isFile: true, size: 3, modifiedMs: 4 });
    await expect(h.complete("/")).resolves.toEqual([{ name: "a", isDir: true }]);
    await expect(h.list("/x")).resolves.toEqual({
      ok: true,
      listing: { entries: [{ name: "a", isDir: false, size: 1, modifiedMs: null }], truncated: false },
    });
    await expect(h.home()).resolves.toBe("/home/u");
    await expect(h.info()).resolves.toEqual({ version: "1.0.0", mode: "window", token: false });
    await expect(h.quit()).resolves.toBeUndefined();
  });

  test("list maps missing and denied", async () => {
    mockIPC(() => {
      // eslint-disable-next-line @typescript-eslint/only-throw-error
      throw { kind: "denied", detail: "dossier illisible" };
    });
    await expect(tauriHost().list("/x")).resolves.toEqual({ ok: false, reason: "denied" });
  });

  test("relative paths are not sent", async () => {
    const f = vi.fn();
    mockIPC(f);
    await expect(tauriHost().stat("rel")).resolves.toBeNull();
    await expect(tauriHost().complete("rel")).resolves.toEqual([]);
    expect(f).not.toHaveBeenCalled();
  });
});

describe("select", () => {
  test("select_prefers_tauri_inside_the_window", async () => {
    expect(isTauri(window)).toBe(false);
    mockIPC(() => undefined);
    expect(isTauri(window)).toBe(true);
    const { host } = await selectBackend(window.location, import.meta.env);
    expect(host.kind).toBe("tauri");
  });

  test("host_info_mode_window_hides_takeover_and_token_ui", async () => {
    // Pas de connexion à perdre : jamais `false`, donc ni prise de main ni jeton à saisir.
    mockIPC(() => undefined);
    const { transport } = await selectBackend(window.location, import.meta.env);
    const seen: [boolean, string | undefined][] = [];
    transport.onConnection((up, reason) => seen.push([up, reason]));
    expect(seen).toEqual([[true, undefined]]);
  });
});
