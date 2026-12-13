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

    boot.transport.reconnect();
    await settle();
    expect(select).toHaveBeenCalledTimes(2);
    inner.connect(true);
    expect(states).toEqual([false, true]);
    await expect(boot.transport.call("lifecycle", {})).resolves.toEqual({ messages: [] });
    expect(boot.host.kind).toBe("mock");
    expect(boot.host.canDropFiles).toBe(true);
    await expect(boot.host.complete("/")).resolves.toEqual([{ name: "a.ts", isDir: false }]);

    boot.transport.reconnect();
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
    boot.transport.reconnect();
    pending.resolve({ transport: inner, host });
    await expect(call).resolves.toEqual({ messages: [] });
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
});
