import type { FrameDescriptor } from "@contract";
import { describe, expect, test } from "vitest";
import { EngineClient } from "../api/client";
import { FakeTransport } from "../test/fakeTransport";
import { syntheticPlanes } from "../test/fixtures/syntheticFrames";
import { FrameFeed } from "./feed";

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
});
