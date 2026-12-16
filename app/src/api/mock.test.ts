import { API_VERSION, type Event } from "@contract";
import { readdirSync } from "node:fs";
import { resolve } from "node:path";
import { beforeAll, describe, expect, test } from "vitest";
import { EngineClient } from "./client";
import { EngineFailure, TransportFailure } from "./errors";
import { MockTransport, canonicalJson, loadRecordings, mockHost, type Recording } from "./mock";

let recordings: Map<string, Recording>;

beforeAll(async () => {
  recordings = await loadRecordings();
});

function recording(name: string): Recording {
  const rec = recordings.get(name);
  if (rec === undefined) {
    throw new Error(`enregistrement ${name} absent`);
  }
  return rec;
}

describe("MockTransport", () => {
  test("recordings match the contract version", () => {
    // Vitest tourne depuis `app/` (racine de Vite).
    const dir = resolve(process.cwd(), "../contract/recordings");
    const names = readdirSync(dir)
      .filter((f) => f.endsWith(".json"))
      .map((f) => f.slice(0, -".json".length))
      .sort();
    expect(names.length).toBeGreaterThan(0);
    expect([...recordings.keys()]).toEqual(names);
    for (const r of recordings.values()) expect(r.api_version).toBe(API_VERSION);
  });

  test("canonical json sorts keys and drops absent values", () => {
    expect(canonicalJson({ b: 1, a: { d: null, c: [2, null] }, e: undefined })).toBe(
      '{"a":{"c":[2,null]},"b":1}',
    );
  });

  test("mock replays recorded calls by canonical request", async () => {
    const t = new MockTransport(recording("mpts_3prog"));
    // Ordre des clés indifférent, champ `null` retiré.
    await expect(t.call("open", { path: "mpts_3prog.ts" })).resolves.toBe(1);
    const reply = await t.call("tr_histogram", { points: 64, indicator: "1.4", session: 1 });
    expect(reply).toMatchObject({ type: "ready", session: 1 });
    await expect(
      t.call("goto_frame", { video: 256, session: 1, pres_idx: 10 }),
    ).resolves.toMatchObject({ session: 1, value: { pres_idx: 10, video: 256 } });
  });

  test("mock replays repeated requests in recorded order", async () => {
    const t = new MockTransport(recording("es_h264"));
    await expect(t.call("open", { path: "es_h264.h264", format: null })).resolves.toBe(1);
    await expect(t.call("open", { path: "es_h264.h264" })).resolves.toBe(2);
    // Au-delà, la dernière réponse enregistrée se répète.
    await expect(t.call("open", { path: "es_h264.h264" })).resolves.toBe(2);
  });

  test("mock rejects an unrecorded request with mock_miss", async () => {
    const t = new MockTransport(recording("ts_ref"));
    const err: unknown = await t
      .call("structure", { session: 42 })
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(TransportFailure);
    expect((err as TransportFailure).kind).toBe("mock_miss");
    expect((err as TransportFailure).message).toContain("structure");
    expect((err as TransportFailure).message).toContain('{"session":42}');
  });

  test("mock replays recorded errors as EngineFailure", async () => {
    const t = new MockTransport(recording("es_h264"));
    const err: unknown = await t
      .call("bitrate_stats", { session: 1, window_ms: 1000 })
      .catch((e: unknown) => e);
    expect(err).toBeInstanceOf(EngineFailure);
    expect((err as EngineFailure).error).toEqual({ type: "unsupported", reason: "no_transport" });
  });

  test("recordings start with the idle session read before any open", async () => {
    for (const [name, rec] of recordings) {
      expect(rec.calls[0], name).toEqual({
        method: "session",
        request: {},
        response: { error: null, file: null, session: null, state: "idle", suggested: null },
      });
      // Première relecture de l'état : aucune session (accueil) ; après l'ouverture, la session.
      const t = new MockTransport(rec);
      await expect(t.call("session", {})).resolves.toMatchObject({ session: null, state: "idle" });
      await expect(t.call("session", {})).resolves.toMatchObject({ session: 1, state: "ready" });
    }
  });

  test("mock emits recorded events after open", async () => {
    const rec = recording("es_h264");
    const t = new MockTransport(rec);
    const heard: Event[] = [];
    t.onEvent((e) => heard.push(e));
    await t.call("set_settings", rec.calls.find((c) => c.method === "set_settings")?.request as never);
    expect(heard).toEqual([]);
    const forFirst = rec.events.filter((e) => sessionOf(e) === 1 || sessionOf(e) === null);
    const all = new Promise<void>((resolve) => {
      t.onEvent(() => {
        if (heard.length === forFirst.length) resolve();
      });
    });
    await expect(t.call("open", { path: "es_h264.h264" })).resolves.toBe(1);
    await all;
    expect(heard).toEqual(forFirst);
    expect(heard[0]).toEqual({ type: "session", session: 1, state: "opening", error: null });
  });

  test("mock completes a recorded deferred query through EngineClient", async () => {
    for (const [name, rec] of recordings) {
      const deferred = rec.calls.find(
        (c) => (c.response as { type?: string } | undefined)?.type === "deferred",
      );
      expect(deferred, name).toBeDefined();
      if (deferred === undefined) continue;
      const { job, session } = deferred.response as { job: number; session: number };
      const result = rec.calls.find(
        (c) => c.method === "job_result" && canonicalJson(c.request) === canonicalJson({ job, session }),
      );
      const client = new EngineClient(new MockTransport(rec));
      const value = await client.query("report_page", deferred.request as never);
      expect(value, name).toEqual((result?.response as { value: { value: unknown } }).value.value);
      client.dispose();
    }
  });

  test("recorded call without response or error is a miss", async () => {
    const t = new MockTransport({
      api_version: API_VERSION,
      file: "synthetic.ts",
      calls: [{ method: "close", request: { session: 1 } }],
      events: [],
    });
    await expect(t.call("close", { session: 1 })).rejects.toMatchObject({ kind: "mock_miss" });
  });

  test("mock never invents bytes", async () => {
    const t = new MockTransport(recording("ts_ref"));
    await expect(t.bytes("frame_pixels", { session: 1, ticket: 1 })).rejects.toMatchObject({
      kind: "mock_miss",
    });
  });

  test("mock host knows no file", async () => {
    expect(mockHost.kind).toBe("mock");
    expect(mockHost.canDropFiles).toBe(false);
    await expect(mockHost.stat("/x")).resolves.toBeNull();
    await expect(mockHost.complete("/")).resolves.toEqual([]);
  });

  test("mock host runs in dev mode, without a token, and cannot quit", async () => {
    await expect(mockHost.info()).resolves.toMatchObject({ mode: "dev", token: false });
    // Revue finale (paquets 0.6) I2 : en mock, versions de l'hôte et de l'interface identiques.
    expect((await mockHost.info()).version).toBe(__APP_VERSION__);
    expect(__APP_VERSION__).toMatch(/^\d+\.\d+\.\d+/);
    await expect(mockHost.quit()).rejects.toBeInstanceOf(TransportFailure);
  });

  test("mock host lists a fixed tree", async () => {
    await expect(mockHost.home()).resolves.toBe("/home/demo");
    const home = await mockHost.list("/home/demo");
    expect(home.ok && home.listing.entries.map((e) => e.name).sort()).toEqual([".cache", "corpus", "notes.txt"]);
    const corpus = await mockHost.list("/home/demo/corpus");
    expect(corpus.ok && corpus.listing.entries.map((e) => e.name).sort()).toEqual(
      [...recordings.values()].map((r) => r.file).sort(),
    );
    await expect(mockHost.list("/nowhere")).resolves.toEqual({
      ok: false,
      reason: "missing",
    });
    // Propriétés héritées d'un objet : pas des dossiers.
    for (const name of ["constructor", "toString", "__proto__"]) {
      await expect(mockHost.list(name)).resolves.toEqual({ ok: false, reason: "missing" });
    }
  });

  test("mock open accepts a full path whose basename is the recorded file", async () => {
    const t = new MockTransport(recording("ts_ref"));
    const id = await t.call("open", {
      path: "/home/demo/corpus/ts_ref.ts",
    });
    expect(id).toBe(1);
  });

  test("mock open of a full path with an unknown basename is a miss", async () => {
    const t = new MockTransport(recording("ts_ref"));
    await expect(t.call("open", { path: "/home/demo/corpus/nope.ts" })).rejects.toMatchObject({ kind: "mock_miss" });
  });
});

function sessionOf(e: Event): number | null {
  if (e.type === "job") return e.job.session;
  if ("session" in e) return e.session;
  return null;
}
