import type { Event, StructureRequest } from "@contract";
import { act, screen, waitFor } from "@testing-library/react";
import type * as React from "react";
import { describe, expect, test, vi } from "vitest";
import { DataPanel } from "../components/DataPanel/DataPanel";
import { VideoView } from "../components/VideoView/VideoView";
import { FakeTransport } from "../test/fakeTransport";
import { syntheticDataEngine } from "../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "../test/fixtures/syntheticEngine";
import { syntheticPlanes } from "../test/fixtures/syntheticFrames";
import { SYNTHETIC_NAV_FRAMES } from "../test/fixtures/syntheticNav";
import { renderWithApp } from "../test/render";
import { useEngineQuery } from "./useEngineQuery";

/** Laisse passer les promesses en attente (microtâches), sans délai d'horloge. */
async function flush(): Promise<void> {
  await act(async () => {
    for (let i = 0; i < 20; i += 1) {
      await Promise.resolve();
    }
  });
}

/** Rend l'état de la requête `structure` : statut, génération courante et précédente. */
function Probe({
  request,
  refreshOn,
}: {
  request: StructureRequest | null;
  refreshOn?: (e: Event) => boolean;
}): React.JSX.Element {
  const q = useEngineQuery("structure", request, refreshOn === undefined ? {} : { refreshOn });
  let text: string = q.status;
  if (q.status === "ready") text += ` ${q.value.generation}`;
  if (q.status === "loading" || q.status === "error") {
    text += ` prev=${q.previous?.generation ?? "none"}`;
  }
  if (q.status === "error") text += ` ${q.error.name}`;
  return <span data-testid="q">{text}</span>;
}

/** Transport dont chaque `structure` est différée (tâche 10, 11…) et finie par le test. */
function deferredStructure(): { t: FakeTransport; finish: (job: number, session?: number) => void } {
  let next = 10;
  const t = new FakeTransport()
    .on("structure", (r) => ({ type: "deferred", session: r.session, job: next++ }))
    .on("job_result", (r) => ({
      session: r.session,
      value: { type: "structure", value: syntheticStructure(r.job) },
    }))
    .on("cancel_job", () => null);
  return {
    t,
    finish: (job, session = 1) => {
      t.emit({
        type: "job",
        job: {
          job,
          session,
          kind: "query",
          priority: "interactive",
          state: "done",
          progress: null,
          step: null,
          runs: [],
          error: null,
        },
      });
    },
  };
}

describe("useEngineQuery", () => {
  test("query keeps the previous value while the next one loads", async () => {
    const { t, finish } = deferredStructure();
    const refreshOn = (e: Event): boolean => e.type === "structure_changed";
    const { rerender } = renderWithApp(<Probe request={null} refreshOn={refreshOn} />, {
      transport: t,
    });
    expect(screen.getByTestId("q")).toHaveTextContent("idle");

    rerender(<Probe request={{ session: 1 }} refreshOn={refreshOn} />);
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=none");
    await flush();
    act(() => finish(10));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 10");

    // Même session : la valeur précédente reste montrée pendant le chargement.
    act(() => t.emit({ type: "structure_changed", session: 1, generation: 2 }));
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=10");
    await flush();
    act(() => finish(11));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 11");

    // Autre session (autre fichier) : rien de l'ancienne n'est montré.
    rerender(<Probe request={{ session: 2 }} refreshOn={refreshOn} />);
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=none");
    await flush();
    act(() => finish(12, 2));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 12");

    // Même requête, objet neuf : pas de nouvel appel.
    const before = t.calls.length;
    rerender(<Probe request={{ session: 2 }} refreshOn={refreshOn} />);
    await flush();
    expect(t.calls.length).toBe(before);
    expect(screen.getByTestId("q")).toHaveTextContent("ready 12");
  });

  test("unmounting a view aborts its query", async () => {
    const { t } = deferredStructure();
    const { unmount } = renderWithApp(<Probe request={{ session: 1 }} />, { transport: t });
    await flush();
    unmount();
    await flush();
    expect(t.calls.filter((c) => c.method === "cancel_job").map((c) => c.request)).toEqual([
      { session: 1, job: 10 },
    ]);
  });

  test("an error in another session shows no previous value", async () => {
    let fail = false;
    const t = new FakeTransport().on("structure", (r) =>
      fail
        ? { type: "not_ready", reason: "opening" }
        : { type: "ready", session: r.session, value: syntheticStructure(1) },
    );
    const { rerender } = renderWithApp(<Probe request={{ session: 1 }} />, { transport: t });
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 1");
    fail = true;
    rerender(<Probe request={{ session: 2 }} />);
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("error prev=none EngineFailure");
  });

  test("a session closed during the read is not an error: the read waits for the next session", async () => {
    const { t, finish } = deferredStructure();
    t.on("session", () => syntheticReadySession(1));
    const { rerender } = renderWithApp(<Probe request={{ session: 1 }} />, { transport: t });
    await flush();
    act(() => t.emit({ type: "session", session: 1, state: "closed", error: null }));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=none");
    act(() => t.emit({ type: "session", session: 2, state: "opening", error: null }));
    rerender(<Probe request={{ session: 2 }} />);
    await flush();
    act(() => finish(11, 2));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 11");
  });

  test("changing the request aborts the previous query", async () => {
    const { t, finish } = deferredStructure();
    const { rerender } = renderWithApp(<Probe request={{ session: 1 }} />, { transport: t });
    await flush();
    rerender(<Probe request={{ session: 2 }} />);
    await flush();
    expect(t.calls.filter((c) => c.method === "cancel_job").map((c) => c.request)).toEqual([
      { session: 1, job: 10 },
    ]);
    act(() => finish(11, 2));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 11");
    // La fin tardive de la tâche abandonnée ne change rien.
    act(() => finish(10, 1));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 11");
    expect(t.calls.filter((c) => c.method === "job_result")).toHaveLength(1);
  });

  test("query error keeps the previous value and refreshOn reruns the query", async () => {
    let fail = false;
    let generation = 1;
    const t = new FakeTransport().on("structure", (r) =>
      fail
        ? { type: "not_ready", reason: "opening" }
        : { type: "ready", session: r.session, value: syntheticStructure(generation) },
    );
    const refreshOn = (e: Event): boolean => e.type === "structure_changed";
    renderWithApp(<Probe request={{ session: 1 }} refreshOn={refreshOn} />, { transport: t });
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 1");

    generation = 2;
    act(() => t.emit({ type: "lifecycle", message: { seq: 1, severity: "info", message: { id: "x", params: [] } } }));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 1");
    act(() => t.emit({ type: "structure_changed", session: 1, generation: 2 }));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 2");

    fail = true;
    act(() => t.emit({ type: "structure_changed", session: 1, generation: 3 }));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("error prev=2 EngineFailure");
  });

  test("refresh events never abort the read in flight and are read once after it", async () => {
    const { t, finish } = deferredStructure();
    const refreshOn = (e: Event): boolean => e.type === "report_counts";
    renderWithApp(<Probe request={{ session: 1 }} refreshOn={refreshOn} />, { transport: t });
    await flush();
    expect(t.calls.filter((c) => c.method === "structure")).toHaveLength(1);
    // Progression pendant la lecture (tâche 10) : ni abandon ni nouvelle lecture.
    for (let i = 0; i < 5; i += 1) {
      act(() =>
        t.emit({ type: "report_counts", session: 1, counts: { errors: i, warnings: 0, infos: 0, muted: 0, runs: [] } }),
      );
    }
    await flush();
    expect(t.calls.filter((c) => c.method === "cancel_job")).toHaveLength(0);
    expect(t.calls.filter((c) => c.method === "structure")).toHaveLength(1);
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=none");
    // La lecture aboutit, puis une seule relecture rattrape les cinq événements.
    act(() => finish(10));
    await flush();
    expect(t.calls.filter((c) => c.method === "structure")).toHaveLength(2);
    expect(screen.getByTestId("q")).toHaveTextContent("loading prev=10");
    act(() => finish(11));
    await flush();
    expect(screen.getByTestId("q")).toHaveTextContent("ready 11");
    expect(t.calls.filter((c) => c.method === "structure")).toHaveLength(2);
    expect(t.calls.filter((c) => c.method === "cancel_job")).toHaveLength(0);
  });

  test("video view and data panel read frame data once", async () => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 800, height: 450 }));
    try {
      const { transport } = syntheticDataEngine();
      const bytes = new Map<number, ArrayBuffer>();
      let ticket = 0;
      transport.on("request_frame", (r) => {
        const { pres_idx, out_width, out_height } = r.request;
        const planes = syntheticPlanes("planar10", out_width, out_height, { full: { width: 1280, height: 720 }, pres_idx, decode_idx: pres_idx });
        const id = ++ticket;
        bytes.set(id, planes.bytes);
        void Promise.resolve().then(() =>
          transport.emit({ type: "frame", session: 1, ticket: id, outcome: { type: "ready", descriptor: { ...planes.descriptor, ticket: id } } }),
        );
        return { session: 1, value: id };
      });
      transport.onBytes((_m, r) => bytes.get((r as { ticket: number }).ticket) ?? null);
      const { store } = renderWithApp(
        <>
          <VideoView createRenderer={() => ({ draw: () => undefined, dispose: () => undefined })} />
          <DataPanel />
        </>,
        {
          transport,
          state: {
            sessionId: 1,
            session: syntheticReadySession(1),
            selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
            current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
            published: [{ video: SYNTHETIC_VIDEO, published: SYNTHETIC_NAV_FRAMES }],
          },
        },
      );
      const reads = (decode: number): number =>
        transport.calls.filter((c) => c.method === "frame_data" && (c.request as { decode_idx: number }).decode_idx === decode).length;
      const shown = async (pres: number): Promise<void> => {
        await waitFor(() => expect(screen.getByTestId("video-info")).toHaveAttribute("data-pres", String(pres)));
        await waitFor(() => expect(document.querySelector('[data-key="data-poc"] [data-testid="kv-text"]')).toHaveTextContent(String(pres)));
        await flush();
      };
      await shown(12);
      expect(reads(12)).toBe(1);
      act(() => store.getState().setCurrent(13));
      await shown(13);
      expect(reads(13)).toBe(1);
    } finally {
      vi.restoreAllMocks();
    }
  });
});
