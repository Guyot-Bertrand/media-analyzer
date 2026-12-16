import { describe, expect, test, vi } from "vitest";
import { FakeTransport } from "../test/fakeTransport";
import { bootBackend } from "./boot";
import { TransportFailure } from "./errors";
import type { Host } from "./types";

const host: Host = {
  kind: "mock",
  canDropFiles: true,
  stat: () => Promise.resolve({ isFile: true, size: 3, modifiedMs: 0 }),
  complete: () => Promise.resolve([{ name: "a.ts", isDir: false }]),
  list: () => Promise.resolve({ ok: false, reason: "missing" }),
  home: () => Promise.resolve(null),
  info: () => Promise.resolve({ version: "0.6.0", mode: "foreground", token: false }),
  quit: () => Promise.resolve(),
};

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function settle(): Promise<void> {
  for (let i = 0; i < 10; i += 1) {
    await Promise.resolve();
  }
}

function controlled<T>(): { promise: Promise<T>; resolve(v: T): void; reject(e: unknown): void } {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("bootBackend", () => {
  test("a missing or refused token reports down with the token reason, without console error", async () => {
    const select = vi
      .fn<() => Promise<{ transport: FakeTransport; host: Host }>>()
      .mockRejectedValueOnce(new TransportFailure("token", "jeton absent"));
    const boot = bootBackend(select);
    const states: [boolean, string | undefined][] = [];
    boot.transport.onConnection((up, reason) => states.push([up, reason]));
    await settle();
    expect(states).toEqual([[false, "token"]]);
  });

  test("failed backend selection reports down and is retried by reconnect", async () => {
    const inner = new FakeTransport().on("lifecycle", () => ({ messages: [] }));
    const select = vi
      .fn<() => Promise<{ transport: FakeTransport; host: Host }>>()
      .mockRejectedValueOnce(new TransportFailure("disconnected", "pont absent"))
      .mockResolvedValueOnce({ transport: inner, host });
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const boot = bootBackend(select);
    const states: boolean[] = [];
    boot.transport.onConnection((up) => states.push(up));
    await settle();
    expect(states).toEqual([false]);
    expect(error).toHaveBeenCalledTimes(1);
    error.mockRestore();
    await expect(boot.transport.call("lifecycle", {})).rejects.toMatchObject({
      kind: "disconnected",
    });
    expect(boot.host.kind).toBe("bridge");
    await expect(boot.host.stat("/x")).rejects.toMatchObject({ kind: "disconnected" });

    await expect(boot.transport.reconnect()).resolves.toBe(true);
    expect(select).toHaveBeenCalledTimes(2);
    inner.connect(true);
    expect(states).toEqual([false, true]);
    await expect(boot.transport.call("lifecycle", {})).resolves.toEqual({ messages: [] });
    expect(boot.host.kind).toBe("mock");
    expect(boot.host.canDropFiles).toBe(true);
    await expect(boot.host.complete("/")).resolves.toEqual([{ name: "a.ts", isDir: false }]);

    inner.reconnectResult = false;
    await expect(boot.transport.reconnect()).resolves.toBe(false);
    expect(select).toHaveBeenCalledTimes(2);
    expect(inner.reconnects).toBe(1);
  });

  test("calls and listeners made during the selection reach the selected transport", async () => {
    const inner = new FakeTransport().on("lifecycle", () => ({ messages: [] }));
    const pending = controlled<{ transport: FakeTransport; host: Host }>();
    const boot = bootBackend(() => pending.promise);
    const events: string[] = [];
    boot.transport.onEvent((e) => events.push(e.type));
    const off = boot.transport.onEvent(() => events.push("removed"));
    off();
    const call = boot.transport.call("lifecycle", {});
    // Choix en cours : partagé, pas relancé.
    const retried = boot.transport.reconnect();
    pending.resolve({ transport: inner, host });
    await expect(call).resolves.toEqual({ messages: [] });
    await expect(retried).resolves.toBe(true);
    inner.emit({ type: "resync" });
    expect(events).toEqual(["resync"]);
    expect(inner.reconnects).toBe(0);
  });

  test("dispose reaches the selected transport, even one still being selected", async () => {
    const inner = new FakeTransport();
    const pending = controlled<{ transport: FakeTransport; host: Host }>();
    const boot = bootBackend(() => pending.promise);
    boot.transport.dispose();
    pending.resolve({ transport: inner, host });
    await settle();
    expect(inner.disposed).toBe(true);
    await expect(boot.transport.call("lifecycle", {})).rejects.toMatchObject({
      kind: "disconnected",
    });
    await expect(
      boot.transport.bytes("syntax_bytes", { session: 1, video: 256, decode_idx: 0 }),
    ).rejects.toMatchObject({ kind: "disconnected" });
  });

  test("online or a visible page retries a failed selection until one succeeds", async () => {
    const inner = new FakeTransport();
    const select = vi
      .fn<() => Promise<{ transport: FakeTransport; host: Host }>>()
      .mockRejectedValueOnce(new TransportFailure("disconnected", "pont absent"))
      .mockRejectedValueOnce(new TransportFailure("disconnected", "pont absent"))
      .mockResolvedValueOnce({ transport: inner, host });
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const win = new EventTarget() as unknown as Window;
    const doc = Object.assign(new EventTarget(), { visibilityState: "hidden" });
    bootBackend(select, { win, doc: doc as unknown as Document });
    await settle();
    expect(select).toHaveBeenCalledTimes(1);
    // Page cachée : pas de tentative.
    doc.dispatchEvent(new Event("visibilitychange"));
    expect(select).toHaveBeenCalledTimes(1);
    doc.visibilityState = "visible";
    doc.dispatchEvent(new Event("visibilitychange"));
    await settle();
    expect(select).toHaveBeenCalledTimes(2);
    win.dispatchEvent(new Event("online"));
    await settle();
    expect(select).toHaveBeenCalledTimes(3);
    // Choisi : les auditeurs de réveil sont retirés.
    win.dispatchEvent(new Event("online"));
    await settle();
    expect(select).toHaveBeenCalledTimes(3);
    expect(inner.reconnects).toBe(0);
    // Un journal par choix refusé (deux), aucun pour le choix réussi.
    expect(error).toHaveBeenCalledTimes(2);
    expect(error).toHaveBeenCalledWith("engine backend unavailable", expect.any(TransportFailure));
    error.mockRestore();
  });

  test("host info and quit wait for the chosen backend", async () => {
    const pending = controlled<{ transport: FakeTransport; host: Host }>();
    const quit = vi.fn(() => Promise.resolve());
    const boot = bootBackend(() => pending.promise);
    const info = boot.host.info();
    const quitting = boot.host.quit();
    await settle();
    expect(quit).not.toHaveBeenCalled();
    pending.resolve({ transport: new FakeTransport(), host: { ...host, quit } });
    await expect(info).resolves.toEqual({ version: "0.6.0", mode: "foreground", token: false });
    await expect(quitting).resolves.toBeUndefined();
    expect(quit).toHaveBeenCalledTimes(1);
  });

  test("dispose removes the wake listeners", async () => {
    const select = vi
      .fn<() => Promise<{ transport: FakeTransport; host: Host }>>()
      .mockRejectedValue(new TransportFailure("disconnected", "pont absent"));
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const win = new EventTarget() as unknown as Window;
    const doc = Object.assign(new EventTarget(), { visibilityState: "visible" });
    const boot = bootBackend(select, { win, doc: doc as unknown as Document });
    await settle();
    boot.transport.dispose();
    win.dispatchEvent(new Event("online"));
    await settle();
    expect(select).toHaveBeenCalledTimes(1);
    await expect(boot.transport.reconnect()).resolves.toBe(false);
    // Seul le premier choix, avant la fermeture, a été refusé et dit.
    expect(error).toHaveBeenCalledTimes(1);
    expect(error).toHaveBeenCalledWith("engine backend unavailable", expect.any(TransportFailure));
    error.mockRestore();
  });
});
