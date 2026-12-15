import type { FrameDescriptor } from "@contract";
import { describe, expect, test } from "vitest";
import { EngineClient } from "../api/client";
import { TransportFailure } from "../api/errors";
import { FakeTransport } from "../test/fakeTransport";
import { syntheticPlanes } from "../test/fixtures/syntheticFrames";
import { FrameFeed } from "./feed";

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function flush(): Promise<void> {
  for (let i = 0; i < 20; i += 1) await Promise.resolve();
}

const REQUEST = { video: 0x0100, pres_idx: 0, region: null, out_width: 16, out_height: 8 };

function descriptor(ticket: number): FrameDescriptor {
  return { ...syntheticPlanes("planar8", 16, 8).descriptor, ticket };
}

describe("frame feed", () => {
  test("an evicted frame outcome is read again by wait_frame", async () => {
    const transport = new FakeTransport();
    const planes = syntheticPlanes("planar8", 16, 8);
    // 65 issues arrivent avant la réponse du ticket 1 : la sienne est évincée (64 gardées).
    transport.on("request_frame", (r) => {
      for (let t = 1; t <= 65; t++) {
        transport.emit({ type: "frame", session: 1, ticket: t, outcome: { type: "ready", descriptor: descriptor(t) } });
      }
      return { session: r.session, value: 1 };
    });
    transport.on("wait_frame", (r) => ({ session: r.session, value: descriptor(r.ticket) }));
    transport.onBytes(() => planes.bytes);
    const client = new EngineClient(transport);
    const feed = new FrameFeed(client);
    const detach = feed.attach();
    const result = await feed.request(1, REQUEST);
    expect(result.type).toBe("ready");
    expect(transport.calls.filter((c) => c.method === "wait_frame")).toHaveLength(1);
    detach();
  });

  test("an evicted ticket unknown to the engine fails instead of waiting forever", async () => {
    const transport = new FakeTransport();
    transport.on("request_frame", (r) => {
      for (let t = 1; t <= 65; t++) {
        transport.emit({ type: "frame", session: 1, ticket: t, outcome: { type: "ready", descriptor: descriptor(t) } });
      }
      return { session: r.session, value: 1 };
    });
    transport.on("wait_frame", () => ({ type: "invalid_request", field: "ticket" }));
    const feed = new FrameFeed(new EngineClient(transport));
    const detach = feed.attach();
    expect(await feed.request(1, REQUEST)).toEqual({
      type: "failed",
      error: { type: "invalid_request", field: "ticket" },
    });
    detach();
  });

  test("a frame event after the reply settles the request without wait_frame", async () => {
    const transport = new FakeTransport();
    const planes = syntheticPlanes("planar8", 16, 8);
    transport.on("request_frame", (r) => {
      void Promise.resolve().then(() =>
        transport.emit({ type: "frame", session: 1, ticket: 9, outcome: { type: "ready", descriptor: descriptor(9) } }),
      );
      return { session: r.session, value: 9 };
    });
    transport.onBytes(() => planes.bytes);
    const feed = new FrameFeed(new EngineClient(transport));
    const detach = feed.attach();
    const result = await feed.request(1, REQUEST);
    expect(result.type === "ready" ? result.planes.descriptor.ticket : null).toBe(9);
    expect(transport.calls.some((c) => c.method === "wait_frame")).toBe(false);
    detach();
  });

  test("an evicted ticket whose reread fails on the transport rejects with that failure", async () => {
    const transport = new FakeTransport();
    transport.on("request_frame", (r) => {
      for (let t = 1; t <= 65; t++) {
        transport.emit({ type: "frame", session: 1, ticket: t, outcome: { type: "ready", descriptor: descriptor(t) } });
      }
      return { session: r.session, value: 1 };
    });
    // Sans gestionnaire de `wait_frame` : échec du transport (jamais une erreur du moteur).
    const feed = new FrameFeed(new EngineClient(transport));
    const detach = feed.attach();
    await expect(feed.request(1, REQUEST)).rejects.toBeInstanceOf(TransportFailure);
    detach();
  });

  test("a late event of an older session never closes the waits of a newer one", async () => {
    const transport = new FakeTransport();
    const planes = syntheticPlanes("planar8", 16, 8);
    transport.on("request_frame", (r) => ({ session: r.session, value: 5 }));
    transport.onBytes(() => planes.bytes);
    const feed = new FrameFeed(new EngineClient(transport));
    const detach = feed.attach();
    transport.emit({ type: "session", session: 2, state: "ready", error: null });
    const pending = feed.request(2, REQUEST);
    await flush();
    // Événement tardif de la session 1 (remplacée) : la demande de la session 2 attend toujours.
    transport.emit({ type: "session", session: 1, state: "closed", error: null });
    transport.emit({ type: "frame", session: 2, ticket: 5, outcome: { type: "ready", descriptor: descriptor(5) } });
    expect((await pending).type).toBe("ready");
    // Une session plus récente clôt, elle, les attentes de la session 2.
    const later = feed.request(2, REQUEST);
    await flush();
    transport.emit({ type: "session", session: 3, state: "opening", error: null });
    expect(await later).toEqual({ type: "failed", error: { type: "session_closed", session: 2 } });
    detach();
  });
});
