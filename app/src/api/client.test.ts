import type { FrameData, JobInfo, JobResult, JobState, ReportPage, ReportPageRequest } from "@contract";
import { describe, expect, expectTypeOf, test, vi } from "vitest";
import { FakeTransport } from "../test/fakeTransport";
import { syntheticFrameData } from "../test/fixtures/syntheticData";
import { EngineClient } from "./client";
import { EngineFailure, TransportFailure, isAbort } from "./errors";
import type { AnswerMethod, AnswerValue, ReplyMethod, ReplyValue } from "./types";

const page: ReportPage = { first_row: 0, rows: [], runs: [0], total: 0 };
const request = (session = 1): ReportPageRequest => ({
  session,
  from: { type: "start" },
  limit: 50,
});

const job = (id: number, state: JobState, session = 1): JobInfo => ({
  job: id,
  session,
  kind: "query",
  priority: "interactive",
  state,
  progress: null,
  step: null,
  runs: [],
  error: null,
});

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function settle(): Promise<void> {
  for (let i = 0; i < 10; i += 1) {
    await Promise.resolve();
  }
}

/** Promesse observée : son état se lit sans l'attendre. */
function observe<T>(p: Promise<T>): { state: () => "pending" | "resolved" | "rejected" } {
  let state: "pending" | "resolved" | "rejected" = "pending";
  p.then(
    () => (state = "resolved"),
    () => (state = "rejected"),
  );
  return { state: () => state };
}

function deferredTransport(jobId: number): FakeTransport {
  return new FakeTransport()
    .on("report_page", (r) => ({ type: "deferred", session: r.session, job: jobId }))
    .on("job_result", (r) => ({ session: r.session, value: { type: "report_page", value: page } }));
}

describe("EngineClient", () => {
  test("method families come from the contract", () => {
    expectTypeOf<"report_page">().toExtend<ReplyMethod>();
    expectTypeOf<"jobs">().not.toExtend<ReplyMethod>();
    expectTypeOf<"jobs">().toExtend<AnswerMethod>();
    expectTypeOf<"open">().not.toExtend<AnswerMethod>();
    expectTypeOf<ReplyValue<"report_page">>().toEqualTypeOf<ReportPage>();
    expectTypeOf<AnswerValue<"select_video">>().toEqualTypeOf<null>();
    // Chaque méthode à `Reply` a sa variante de `JobResult`, nommée comme elle.
    expectTypeOf<Exclude<ReplyMethod, JobResult["type"]>>().toEqualTypeOf<never>();
  });

  test("ready reply resolves its value", async () => {
    const t = new FakeTransport().on("report_page", (r) => ({
      type: "ready",
      session: r.session,
      value: page,
    }));
    const client = new EngineClient(t);
    await expect(client.query("report_page", request())).resolves.toEqual(page);
  });

  test("ready reply from another session rejects session_closed", async () => {
    const t = new FakeTransport().on("report_page", () => ({
      type: "ready",
      session: 2,
      value: page,
    }));
    const client = new EngineClient(t);
    const err: unknown = await client.query("report_page", request(1)).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(EngineFailure);
    expect((err as EngineFailure).error).toEqual({ type: "session_closed", session: 1 });
  });

  test("deferred reply resolves through job_result", async () => {
    const t = deferredTransport(4);
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    expect(t.calls.map((c) => c.method)).toEqual(["report_page"]);
    t.emit({ type: "job", job: job(4, "done") });
    await expect(p).resolves.toEqual(page);
    expect(t.calls).toContainEqual({ method: "job_result", request: { session: 1, job: 4 } });
  });

  test("final job event before the deferred reply still resolves", async () => {
    const t = new FakeTransport()
      .on("report_page", async (r) => {
        // La fin de la tâche arrive par le fil des événements avant la réponse.
        t.emit({ type: "job", job: job(5, "done") });
        await Promise.resolve();
        return { type: "deferred", session: r.session, job: 5 };
      })
      .on("job_result", (r) => ({ session: r.session, value: { type: "report_page", value: page } }));
    const client = new EngineClient(t);
    await expect(client.query("report_page", request())).resolves.toEqual(page);
  });

  test("cancelled job rejects cancelled", async () => {
    const t = deferredTransport(6);
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "job", job: job(6, "cancelled") });
    await expect(p).rejects.toMatchObject({ error: { type: "cancelled" } });
    expect(t.calls.map((c) => c.method)).not.toContain("job_result");
  });

  test("failed job rejects with the job_result error", async () => {
    const t = new FakeTransport()
      .on("report_page", (r) => ({ type: "deferred", session: r.session, job: 7 }))
      .on("job_result", () => ({ type: "io", kind: "truncated" }));
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "job", job: job(7, "failed") });
    await expect(p).rejects.toMatchObject({ error: { type: "io", kind: "truncated" } });
  });

  test("resync resolves pending deferred queries from jobs", async () => {
    const t = deferredTransport(4)
      .on("session", () => ({ session: 1, state: "ready", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }))
      .on("jobs", (r) => ({ session: r.session, value: { jobs: [job(4, "done")] } }));
    const client = new EngineClient(t);
    const snapshots: unknown[] = [];
    client.onSnapshot((s) => snapshots.push(s));
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "resync" });
    await expect(p).resolves.toEqual(page);
    expect(snapshots).toHaveLength(1);
  });

  test("resync with the job missing rejects unknown_job", async () => {
    const t = deferredTransport(4)
      .on("session", () => ({ session: 1, state: "ready", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }))
      .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }));
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "resync" });
    await expect(p).rejects.toMatchObject({ error: { type: "unknown_job", job: 4 } });
  });

  test("a resync refused by the engine fails the deferred queries it could not check", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const t = deferredTransport(4)
      .on("session", () => ({ type: "internal", message: { id: "x", params: [] } }))
      .on("lifecycle", () => ({ messages: [] }));
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "resync" });
    await expect(p).rejects.toMatchObject({ error: { type: "internal" } });
    await settle();
    expect(logged).toHaveBeenCalledWith("engine client resync failed", expect.any(EngineFailure));
    logged.mockRestore();
  });

  test("a resync that finds the session closed settles its queries still awaiting a reply", async () => {
    const t = new FakeTransport()
      .on("report_page", () => new Promise(() => undefined))
      .on("session", () => ({ session: 1, state: "closed", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }))
      .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }));
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    // Fermeture manquée pendant une coupure : la relecture la voit et clôt la requête.
    t.emit({ type: "resync" });
    await expect(p).rejects.toMatchObject({ error: { type: "session_closed", session: 1 } });
  });

  test("reconnection publishes a snapshot and resolves finished jobs", async () => {
    const t = deferredTransport(4)
      .on("session", () => ({ session: 1, state: "ready", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }))
      .on("jobs", (r) => ({ session: r.session, value: { jobs: [job(4, "done")] } }));
    const client = new EngineClient(t);
    const snapshots: unknown[] = [];
    client.onSnapshot((s) => snapshots.push(s));
    const p = client.query("report_page", request());
    await settle();
    t.connect(true);
    await settle();
    expect(snapshots).toHaveLength(0);
    t.connect(false);
    t.connect(true);
    await expect(p).resolves.toEqual(page);
    expect(snapshots).toHaveLength(1);
  });

  test("snapshot reads session, jobs and lifecycle", async () => {
    const t = new FakeTransport()
      .on("session", () => ({ session: null, state: "idle", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }));
    const client = new EngineClient(t);
    await expect(client.snapshot()).resolves.toEqual({
      session: { session: null, state: "idle", file: null, error: null, suggested: null },
      jobs: null,
      lifecycle: { messages: [] },
    });
    expect(t.calls.map((c) => c.method)).not.toContain("jobs");
  });

  test("query in flight rejects session_closed when the session changes", async () => {
    const t = deferredTransport(4);
    const client = new EngineClient(t);
    const p = client.query("report_page", request(1));
    await settle();
    t.emit({ type: "session", session: 2, state: "opening", error: null });
    await expect(p).rejects.toMatchObject({ error: { type: "session_closed", session: 1 } });
    t.emit({ type: "job", job: job(4, "done") });
    await settle();
    expect(t.calls.map((c) => c.method)).not.toContain("job_result");
  });

  test("late close event of the previous session leaves the new session's queries alone", async () => {
    const t = deferredTransport(4);
    const client = new EngineClient(t);
    t.emit({ type: "session", session: 2, state: "opening", error: null });
    const p = client.query("report_page", request(2));
    const seen = observe(p);
    await settle();
    // Fin de la session 1 livrée en retard par le fil des événements, puis retour à l'état vide.
    t.emit({ type: "session", session: 1, state: "closed", error: null });
    t.emit({ type: "session", session: null, state: "idle", error: null });
    await settle();
    expect(seen.state()).toBe("pending");
    t.emit({ type: "job", job: job(4, "done", 2) });
    await expect(p).resolves.toEqual(page);
    // Une session plus ancienne qui échoue ne touche pas non plus à la session 2.
    const q = client.query("report_page", request(1));
    t.emit({ type: "session", session: 1, state: "failed", error: null });
    await expect(q).rejects.toMatchObject({ error: { type: "session_closed", session: 1 } });
  });

  test("deferred reply after its session failed sends no cancel_job", async () => {
    let release: () => void = () => undefined;
    const t = new FakeTransport().on(
      "report_page",
      (r) =>
        new Promise((resolve) => {
          release = () => resolve({ type: "deferred", session: r.session, job: 12 });
        }),
    );
    const client = new EngineClient(t);
    t.emit({ type: "session", session: 2, state: "ready", error: null });
    const p = client.query("report_page", request(3));
    await settle();
    // La session 3 échoue avant la réponse différée : sa tâche n'est plus à annuler.
    t.emit({ type: "session", session: 3, state: "failed", error: null });
    await expect(p).rejects.toMatchObject({ error: { type: "session_closed" } });
    release();
    await settle();
    expect(t.calls.map((c) => c.method)).not.toContain("cancel_job");
  });

  test("closed session rejects queries whose reply is still in flight", async () => {
    let release: () => void = () => undefined;
    const t = new FakeTransport().on(
      "report_page",
      (r) =>
        new Promise((resolve) => {
          release = () => resolve({ type: "ready", session: r.session, value: page });
        }),
    );
    const client = new EngineClient(t);
    const p = client.query("report_page", request(1));
    await settle();
    t.emit({ type: "session", session: 1, state: "closed", error: null });
    release();
    await expect(p).rejects.toMatchObject({ error: { type: "session_closed", session: 1 } });
  });

  test("aborted query sends cancel_job and never resolves", async () => {
    const t = deferredTransport(9);
    const client = new EngineClient(t);
    const ctrl = new AbortController();
    const p = client.query("report_page", request(), { signal: ctrl.signal });
    const seen = observe(p);
    await settle();
    ctrl.abort();
    const err: unknown = await p.catch((e: unknown) => e);
    expect(isAbort(err)).toBe(true);
    expect(t.calls).toContainEqual({ method: "cancel_job", request: { session: 1, job: 9 } });
    t.emit({ type: "job", job: job(9, "done") });
    await settle();
    expect(seen.state()).toBe("rejected");
    expect(t.calls.map((c) => c.method)).not.toContain("job_result");
  });

  test("abort before the deferred reply cancels the job once it is known", async () => {
    let release: () => void = () => undefined;
    const t = new FakeTransport().on(
      "report_page",
      (r) =>
        new Promise((resolve) => {
          release = () => resolve({ type: "deferred", session: r.session, job: 11 });
        }),
    );
    const client = new EngineClient(t);
    const ctrl = new AbortController();
    const p = client.query("report_page", request(), { signal: ctrl.signal });
    await settle();
    ctrl.abort();
    expect(isAbort(await p.catch((e: unknown) => e))).toBe(true);
    release();
    await settle();
    expect(t.calls).toContainEqual({ method: "cancel_job", request: { session: 1, job: 11 } });
  });

  test("already aborted signal rejects without calling the engine", async () => {
    const t = deferredTransport(9);
    const client = new EngineClient(t);
    const p = client.query("report_page", request(), { signal: AbortSignal.abort() });
    expect(isAbort(await p.catch((e: unknown) => e))).toBe(true);
    expect(t.calls).toEqual([]);
  });

  test("job_result variant must match the method", async () => {
    const t = new FakeTransport()
      .on("report_page", (r) => ({ type: "deferred", session: r.session, job: 4 }))
      .on("job_result", (r) => ({
        session: r.session,
        value: { type: "report_counts", value: { errors: 0, warnings: 0, infos: 0, muted: 0, runs: [] } },
      }));
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    t.emit({ type: "job", job: job(4, "done") });
    const err: unknown = await p.catch((e: unknown) => e);
    expect(err).toBeInstanceOf(TransportFailure);
    expect((err as TransportFailure).kind).toBe("bad_request");
  });

  test("answer checks the session of the answer", async () => {
    const t = new FakeTransport()
      .on("decode_mode", () => ({ session: 3, value: "software" }))
      .on("analyses", (r) => ({ session: r.session, value: { analyses: [] } }));
    const client = new EngineClient(t);
    await expect(client.answer("analyses", { session: 1 })).resolves.toEqual({ analyses: [] });
    await expect(client.answer("decode_mode", { session: 1 })).rejects.toMatchObject({
      error: { type: "session_closed", session: 1 },
    });
  });

  test("engine errors reach the caller as EngineFailure", async () => {
    const t = new FakeTransport().on("structure", () => ({ type: "no_session" }));
    const client = new EngineClient(t);
    const err: unknown = await client.call("structure", { session: 1 }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(EngineFailure);
    expect((err as EngineFailure).error).toEqual({ type: "no_session" });
  });

  test("events reach listeners after internal handling", async () => {
    const t = deferredTransport(4);
    const client = new EngineClient(t);
    const p = client.query("report_page", request(1));
    await settle();
    let askedWhenHeard: string[] = [];
    const off = client.onEvent((e) => {
      if (e.type === "job") {
        askedWhenHeard = t.calls.map((c) => c.method);
      }
    });
    t.emit({ type: "job", job: job(4, "done") });
    // Le client a déjà demandé le résultat quand l'auditeur entend la fin de la tâche.
    expect(askedWhenHeard).toEqual(["report_page", "job_result"]);
    await expect(p).resolves.toEqual(page);
    const heard: string[] = [];
    off();
    client.onEvent((e) => heard.push(e.type));
    t.emit({ type: "lifecycle", message: { seq: 1, severity: "info", message: { id: "x", params: [] } } });
    expect(heard).toEqual(["lifecycle"]);
    expect(askedWhenHeard).toEqual(["report_page", "job_result"]);
  });

  test("a throwing listener does not stop the others", () => {
    const t = new FakeTransport();
    const client = new EngineClient(t);
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const heard: string[] = [];
    client.onEvent(() => {
      throw new Error("listener bug");
    });
    client.onEvent((e) => heard.push(e.type));
    t.emit({ type: "resync" });
    expect(heard).toEqual(["resync"]);
    expect(error).toHaveBeenCalled();
    error.mockRestore();
  });

  test("dispose rejects queries in flight", async () => {
    const t = deferredTransport(4);
    const client = new EngineClient(t);
    const p = client.query("report_page", request());
    await settle();
    client.dispose();
    await expect(p).rejects.toMatchObject({ kind: "disconnected" });
    expect(t.disposed).toBe(true);
    const before = t.calls.length;
    await expect(client.query("report_page", request())).rejects.toMatchObject({ kind: "disconnected" });
    await expect(client.call("session", {})).rejects.toMatchObject({ kind: "disconnected" });
    await expect(client.answer("analyses", { session: 1 })).rejects.toMatchObject({ kind: "disconnected" });
    expect(t.calls.length).toBe(before);
  });

  test("connection listeners learn the last state, then each change", () => {
    const t = new FakeTransport();
    const client = new EngineClient(t);
    const early: boolean[] = [];
    client.onConnection((up) => early.push(up));
    t.connect(true);
    const late: boolean[] = [];
    const off = client.onConnection((up) => late.push(up));
    t.connect(false);
    off();
    t.connect(true);
    expect(early).toEqual([true, false, true]);
    expect(late).toEqual([true, false]);
  });

  test("connection listeners learn the takeover by another tab, early or late", () => {
    const t = new FakeTransport();
    const client = new EngineClient(t);
    const early: [boolean, string | undefined][] = [];
    client.onConnection((up, reason) => early.push([up, reason]));
    t.connect(true);
    t.connect(false, "taken-over");
    const late: [boolean, string | undefined][] = [];
    client.onConnection((up, reason) => late.push([up, reason]));
    expect(early).toEqual([
      [true, undefined],
      [false, "taken-over"],
    ]);
    expect(late).toEqual([[false, "taken-over"]]);
  });

  test("reconnect is handed to the transport", async () => {
    const t = new FakeTransport();
    const client = new EngineClient(t);
    await expect(client.reconnect()).resolves.toBe(true);
    t.reconnectResult = false;
    await expect(client.reconnect()).resolves.toBe(false);
    expect(t.reconnects).toBe(2);
    client.dispose();
    await expect(client.reconnect()).resolves.toBe(false);
    expect(t.reconnects).toBe(2);
  });
});

describe("EngineClient shared queries", () => {
  const frame = (decode_idx: number, session = 1) => ({ session, video: 256, decode_idx });
  const count = (t: FakeTransport, method: string): number => t.calls.filter((c) => c.method === method).length;
  /** Chaque `frame_data` répond aussitôt ; `size` : rang de l'appel (valeur propre à chaque lecture). */
  const readyFrames = (): FakeTransport => {
    let call = 0;
    return new FakeTransport().on("frame_data", (r) => ({
      type: "ready",
      session: r.session,
      value: { ...syntheticFrameData(r.decode_idx, r.video), size: ++call },
    }));
  };
  /** Chaque `frame_data` est différée (tâches 10, 11…), finie par le test ; `size` : numéro de tâche. */
  const deferredFrames = (): FakeTransport => {
    let next = 10;
    return new FakeTransport()
      .on("frame_data", (r) => ({ type: "deferred", session: r.session, job: next++ }))
      .on("job_result", (r) => ({
        session: r.session,
        value: { type: "frame_data", value: { ...syntheticFrameData(0, 256), size: r.job } },
      }))
      .on("cancel_job", () => null);
  };
  const sizeOf = (p: Promise<FrameData>): Promise<number> => p.then((v) => v.size);

  test("shared query sends one call for two readers", async () => {
    const t = readyFrames();
    const client = new EngineClient(t);
    const both = await Promise.all([client.queryShared("frame_data", frame(3)), client.queryShared("frame_data", frame(3))]);
    expect(both.map((v) => [v.entry.decode_idx, v.size])).toEqual([[3, 1], [3, 1]]);
    await expect(sizeOf(client.queryShared("frame_data", frame(3)))).resolves.toBe(1);
    expect(count(t, "frame_data")).toBe(1);
  });

  test("another request, video, session or method never gets the shared value", async () => {
    const t = readyFrames().on("report_page", (r) => ({ type: "ready", session: r.session, value: page }));
    const client = new EngineClient(t);
    // En même temps (lecture en vol), puis l'une après l'autre (valeur gardée).
    const first = client.queryShared("frame_data", frame(3));
    await expect(sizeOf(client.queryShared("frame_data", frame(4)))).resolves.toBe(2);
    await expect(sizeOf(first)).resolves.toBe(1);
    await expect(sizeOf(client.queryShared("frame_data", { ...frame(3), video: 257 }))).resolves.toBe(3);
    await expect(sizeOf(client.queryShared("frame_data", frame(3, 2)))).resolves.toBe(4);
    await expect(client.queryShared("report_page", request())).resolves.toEqual(page);
  });

  test("one reader leaving keeps the other's answer", async () => {
    const t = deferredFrames();
    const client = new EngineClient(t);
    const [a, b] = [new AbortController(), new AbortController()];
    const first = client.queryShared("frame_data", frame(0), { signal: a.signal });
    const second = client.queryShared("frame_data", frame(0), { signal: b.signal });
    await settle();
    a.abort();
    expect(isAbort(await first.catch((e: unknown) => e))).toBe(true);
    t.emit({ type: "job", job: job(10, "done") });
    await expect(sizeOf(second)).resolves.toBe(10);
    expect(count(t, "cancel_job")).toBe(0);
    expect(count(t, "frame_data")).toBe(1);

    // Les deux abandonnent : la lecture est annulée.
    const [c, d] = [new AbortController(), new AbortController()];
    const gone = [c, d].map((ctrl) => client.queryShared("frame_data", frame(1), { signal: ctrl.signal }).catch((e: unknown) => e));
    await settle();
    c.abort();
    expect(count(t, "cancel_job")).toBe(0);
    d.abort();
    expect((await Promise.all(gone)).map(isAbort)).toEqual([true, true]);
    expect(t.calls.filter((x) => x.method === "cancel_job").map((x) => x.request)).toEqual([{ session: 1, job: 11 }]);
  });

  test("a reader arriving right after the shared read was dropped starts its own", async () => {
    const t = deferredFrames();
    const client = new EngineClient(t);
    const a = new AbortController();
    const first = client.queryShared("frame_data", frame(0), { signal: a.signal }).catch((e: unknown) => e);
    await settle();
    a.abort();
    const second = client.queryShared("frame_data", frame(0));
    expect(isAbort(await first)).toBe(true);
    expect(count(t, "frame_data")).toBe(2);
    // Fin de la tâche abandonnée, après coup : sans effet sur la nouvelle lecture.
    t.emit({ type: "job", job: job(10, "cancelled") });
    t.emit({ type: "job", job: job(11, "done") });
    await expect(sizeOf(second)).resolves.toBe(11);
  });

  test("every reader of a read replaced by the engine reads again, once", async () => {
    // Le moteur annule une lecture différée quand une autre image est demandée : ni celui qui l'a
    // lancée ni ceux qui l'ont rejointe n'en héritent tant qu'ils ne l'ont pas abandonnée.
    const t = deferredFrames();
    const client = new EngineClient(t);
    const starter = client.queryShared("frame_data", frame(0));
    await settle();
    const joined = [client.queryShared("frame_data", frame(0)), client.queryShared("frame_data", frame(0))];
    t.emit({ type: "job", job: job(10, "cancelled") });
    await settle();
    expect(count(t, "frame_data")).toBe(2);
    t.emit({ type: "job", job: job(11, "done") });
    await expect(Promise.all([starter, ...joined].map(sizeOf))).resolves.toEqual([11, 11, 11]);
    expect(count(t, "frame_data")).toBe(2);
  });

  test("a starter replaced by a read of another frame reads again and gets its frame", async () => {
    // Pas rapides : le panneau lance F, la vue relit l'image précédente et le moteur annule F.
    const t = deferredFrames();
    const client = new EngineClient(t);
    const panel = client.queryShared("frame_data", frame(5));
    await settle();
    const view = client.queryShared("frame_data", frame(4));
    await settle();
    t.emit({ type: "job", job: job(10, "cancelled") });
    await settle();
    const asked = t.calls.filter((c) => c.method === "frame_data");
    expect(asked.map((c) => (c.request as { decode_idx: number }).decode_idx)).toEqual([5, 4, 5]);
    t.emit({ type: "job", job: job(11, "done") });
    t.emit({ type: "job", job: job(12, "done") });
    await expect(sizeOf(view)).resolves.toBe(11);
    await expect(sizeOf(panel)).resolves.toBe(12);
  });

  test("a read replaced twice in a row gives the failure to its readers", async () => {
    const t = deferredFrames();
    const client = new EngineClient(t);
    const starter = client.queryShared("frame_data", frame(0)).catch((e: unknown) => e);
    await settle();
    const joined = client.queryShared("frame_data", frame(0)).catch((e: unknown) => e);
    t.emit({ type: "job", job: job(10, "cancelled") });
    await settle();
    t.emit({ type: "job", job: job(11, "cancelled") });
    expect(await starter).toMatchObject({ error: { type: "cancelled" } });
    expect(await joined).toMatchObject({ error: { type: "cancelled" } });
    expect(count(t, "frame_data")).toBe(2);
  });

  test("a reader that joined a read whose result was dropped by the engine reads again", async () => {
    const t = deferredFrames();
    let dropped = true;
    t.on("job_result", (r) => {
      if (dropped) {
        dropped = false;
        return { type: "unknown_job", job: r.job };
      }
      return { session: r.session, value: { type: "frame_data", value: { ...syntheticFrameData(0, 256), size: r.job } } };
    });
    const client = new EngineClient(t);
    const starter = client.queryShared("frame_data", frame(0));
    const joined = client.queryShared("frame_data", frame(0));
    await settle();
    t.emit({ type: "job", job: job(10, "done") });
    await settle();
    t.emit({ type: "job", job: job(11, "done") });
    await expect(sizeOf(starter)).resolves.toBe(11);
    await expect(sizeOf(joined)).resolves.toBe(11);
  });

  test("a shared failure is not kept", async () => {
    let fail = true;
    const t = new FakeTransport().on("frame_data", (r) =>
      fail
        ? { type: "not_ready", reason: "index_incomplete" }
        : { type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, r.video) },
    );
    const client = new EngineClient(t);
    const failed = [client.queryShared("frame_data", frame(5)), client.queryShared("frame_data", frame(5))];
    for (const p of failed) await expect(p).rejects.toMatchObject({ error: { type: "not_ready" } });
    expect(count(t, "frame_data")).toBe(1);
    fail = false;
    await expect(client.queryShared("frame_data", frame(5))).resolves.toMatchObject({ entry: { decode_idx: 5 } });
    expect(count(t, "frame_data")).toBe(2);
  });

  test("shared values are bounded", async () => {
    const t = readyFrames();
    const client = new EngineClient(t);
    for (const i of [1, 2, 3]) await client.queryShared("frame_data", frame(i));
    await client.queryShared("frame_data", frame(2));
    expect(count(t, "frame_data")).toBe(3);
    await client.queryShared("frame_data", frame(1));
    expect(count(t, "frame_data")).toBe(4);
  });

  test("closing or replacing a session forgets its shared values", async () => {
    for (const next of [
      { type: "session", session: 1, state: "closed", error: null },
      { type: "session", session: 1, state: "failed", error: null },
      { type: "session", session: 2, state: "opening", error: null },
    ] as const) {
      const t = readyFrames();
      const client = new EngineClient(t);
      await client.queryShared("frame_data", frame(3));
      t.emit(next);
      await client.queryShared("frame_data", frame(3));
      // Réponse d'une session close : jamais gardée non plus.
      await client.queryShared("frame_data", frame(3));
      expect(count(t, "frame_data"), JSON.stringify(next)).toBe(3);
    }
  });

  test("closing the session rejects every reader of a shared read", async () => {
    const t = deferredFrames();
    const client = new EngineClient(t);
    const readers = [client.queryShared("frame_data", frame(0)), client.queryShared("frame_data", frame(0))];
    await settle();
    t.emit({ type: "session", session: 1, state: "closed", error: null });
    for (const p of readers) await expect(p).rejects.toMatchObject({ error: { type: "session_closed", session: 1 } });
    expect(count(t, "frame_data")).toBe(1);
  });

  test("a resync that finds another session forgets the shared values of the previous one", async () => {
    const t = readyFrames()
      .on("session", () => ({ session: 2, state: "ready", file: null, error: null, suggested: null }))
      .on("lifecycle", () => ({ messages: [] }))
      .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }));
    const client = new EngineClient(t);
    await client.queryShared("frame_data", frame(3));
    t.emit({ type: "resync" });
    await settle();
    await client.queryShared("frame_data", frame(3));
    expect(count(t, "frame_data")).toBe(2);
  });

  test("a lost connection forgets shared values and reads in flight", async () => {
    // Un moteur relancé recommence ses numéros de session : la même requête peut viser un autre fichier.
    const t = readyFrames();
    const client = new EngineClient(t);
    t.connect(true);
    await client.queryShared("frame_data", frame(3));
    t.connect(false);
    await expect(sizeOf(client.queryShared("frame_data", frame(3)))).resolves.toBe(2);

    const before = client.queryShared("frame_data", frame(4));
    t.connect(false);
    const after = client.queryShared("frame_data", frame(4));
    await expect(Promise.all([sizeOf(before), sizeOf(after)])).resolves.toEqual([3, 4]);
    // La lecture d'avant la coupure, arrivée la première, n'est pas la valeur gardée.
    await expect(sizeOf(client.queryShared("frame_data", frame(4)))).resolves.toBe(4);
  });

  test("already aborted signal rejects a shared query without calling the engine", async () => {
    const t = readyFrames();
    const client = new EngineClient(t);
    const p = client.queryShared("frame_data", frame(3), { signal: AbortSignal.abort() });
    expect(isAbort(await p.catch((e: unknown) => e))).toBe(true);
    expect(t.calls).toEqual([]);
    // Même règle quand la valeur est gardée.
    await client.queryShared("frame_data", frame(3));
    const q = client.queryShared("frame_data", frame(3), { signal: AbortSignal.abort() });
    expect(isAbort(await q.catch((e: unknown) => e))).toBe(true);
  });

  test("dispose rejects shared queries, in flight, kept or new", async () => {
    const t = readyFrames();
    const client = new EngineClient(t);
    await client.queryShared("frame_data", frame(3));
    const p = client.queryShared("frame_data", frame(4));
    client.dispose();
    await expect(p).rejects.toMatchObject({ kind: "disconnected" });
    await expect(client.queryShared("frame_data", frame(3))).rejects.toMatchObject({ kind: "disconnected" });
  });
});
