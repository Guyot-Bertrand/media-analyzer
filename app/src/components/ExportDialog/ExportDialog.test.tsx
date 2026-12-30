import type { ExportReportRequest, ExportViewRequest, JobInfo } from "@contract";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { describe, expect, test } from "vitest";
import { TransportFailure } from "../../api/errors";
import type { Host } from "../../api/types";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { covers } from "../../test/covers";
import { TIMING_S, syntheticTimingView, timingEngine } from "../../test/fixtures/syntheticTiming";
import type { TimingView } from "@contract";
import { fakeHost, renderWithApp } from "../../test/render";
import { ExportDialog, withExtension } from "./ExportDialog";

/** Texte, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const settings = { ...syntheticSettings(), logs: { work_dir: "/work/logs/", export_format: "text" as const } };
const state = { sessionId: 1, session: syntheticReadySession(1), settings };

function exportJob(over: Partial<JobInfo>): JobInfo {
  return { job: 9, session: 1, kind: "export", priority: "background", state: "running", progress: 0, step: "writing", runs: [], error: null, ...over };
}

function engine(): FakeTransport {
  const t = new FakeTransport();
  t.on("export_report", (r) => ({ session: r.session, value: { job: 9 } }));
  t.on("cancel_job", () => null);
  return t;
}

const exportRequest = (t: FakeTransport): ExportReportRequest | undefined =>
  t.calls.find((c) => c.method === "export_report")?.request as ExportReportRequest | undefined;

describe("export dialog", () => {
  test("format and folder come from the log settings", () => {
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />, { state });
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-rapport.txt");
    expect(screen.getByTestId("export-format-text")).toBeChecked();
    // Format changé : l'extension suit.
    fireEvent.click(screen.getByTestId("export-format-csv"));
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-rapport.csv");
    expect(withExtension("/a/b.TXT", "csv")).toBe("/a/b.csv");
    expect(withExtension("/a/b", "csv")).toBe("/a/b");
  });

  test("without a work folder the file folder is proposed", () => {
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />, {
      state: { ...state, settings: { ...settings, logs: null } },
    });
    expect(screen.getByTestId("export-path")).toHaveValue("/synthetic/one_program-rapport.csv");
  });

  test("path completion asks the host", async () => {
    const asked: string[] = [];
    const host: Host = {
      kind: "mock",
      canDropFiles: false,
      stat: () => Promise.resolve(null),
      complete: (prefix) => {
        asked.push(prefix);
        return Promise.resolve([
          { name: "exports", isDir: true },
          { name: "ex.csv", isDir: false },
        ]);
      },
      list: () => Promise.resolve({ ok: false, reason: "missing" }),
      home: () => Promise.resolve(null),
      info: () => fakeHost.info(),
      quit: () => fakeHost.quit(),
    };
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />, { state, host });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "/tmp/ex" } });
    expect(asked).toEqual(["/tmp/ex"]);
    const list = document.getElementById(screen.getByTestId("export-path").getAttribute("list") ?? "");
    await waitFor(() =>
      expect([...(list?.querySelectorAll("option") ?? [])].map((o) => o.value)).toEqual(["/tmp/exports/", "/tmp/ex.csv"]),
    );
  });

  test("relative path is refused before any request", () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 3 }} onClose={() => {}} />, { state, transport });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "rapport.csv" } });
    fireEvent.click(screen.getByTestId("export-start"));
    expect(screen.getByTestId("export-invalid")).toBeInTheDocument();
    expect(exportRequest(transport)).toBeUndefined();
  });

  test("export shows its progress and can be cancelled", async () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: { severities: ["error"] }, count: 6 }} onClose={() => {}} />, {
      state,
      transport,
      locale: "en",
    });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    // Filtre de l'écran, langue de l'interface.
    expect(exportRequest(transport)?.export).toEqual({
      path: "/work/logs/one_program-report.txt",
      format: "text",
      filter: { severities: ["error"] },
      lang: "en",
    });
    act(() => transport.emit({ type: "job", job: exportJob({ progress: 0.5 }) }));
    expect(screen.getByTestId("export-progress")).toHaveTextContent("50%");
    fireEvent.click(screen.getByTestId("export-cancel"));
    expect(transport.calls.some((c) => c.method === "cancel_job")).toBe(true);
    act(() => transport.emit({ type: "job", job: exportJob({ state: "cancelled" }) }));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "cancelled");
    expect(screen.getByTestId("export-message")).toHaveTextContent("not written");
  });

  test("failed export is explained in the dialog", async () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />, { state, transport });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() =>
      transport.emit({ type: "job", job: exportJob({ state: "failed", error: { type: "io", kind: "is_directory" } }) }),
    );
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "failed");
    expect(screen.getByRole("alert")).toHaveTextContent(/Échec de l’export/);
  });

  test("done export names the written file", async () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />, { state, transport });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "job", job: exportJob({ state: "done", progress: 1 }) }));
    expect(screen.getByTestId("export-message")).toHaveTextContent("/work/logs/one_program-rapport.txt");
  });

  test("nothing to export is said and starts no request", () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 0 }} onClose={() => {}} />, { state, transport, locale: "en" });
    expect(screen.getByTestId("export-scope")).toHaveTextContent("No message to export");
    expect(screen.getByTestId("export-start")).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(screen.getByTestId("export-start"));
    expect(exportRequest(transport)).toBeUndefined();
  });

  test("a running analysis announces a partial export", () => {
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 4 }} running onClose={() => {}} />, { state, locale: "en" });
    expect(screen.getByTestId("export-partial")).toHaveTextContent("Analysis running");
  });

  test("cancel while the export starts cancels its job once known", async () => {
    const transport = new FakeTransport();
    let answer: ((job: number) => void) | null = null;
    transport.on(
      "export_report",
      (r) =>
        new Promise((resolve) => {
          answer = (job) => resolve({ session: r.session, value: { job } });
        }),
    );
    transport.on("cancel_job", () => null);
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />, { state, transport });
    fireEvent.click(screen.getByTestId("export-start"));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "starting");
    fireEvent.keyDown(screen.getByTestId("export-dialog"), { key: "Escape" });
    // Toujours ouvert : l'annulation attend le numéro de la tâche.
    expect(screen.getByTestId("export-dialog")).toBeInTheDocument();
    await waitFor(() => expect(answer).not.toBeNull());
    await act(async () => {
      answer?.(9);
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(transport.calls.filter((c) => c.method === "cancel_job").map((c) => c.request)).toEqual([{ session: 1, job: 9 }]),
    );
    act(() => transport.emit({ type: "job", job: exportJob({ state: "cancelled" }) }));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "cancelled");
  });

  test("a refused cancellation is said, can be asked again, and lets the dialog close", async () => {
    covers("RPT.EXPORT.01");
    const transport = engine();
    transport.on("cancel_job", () => {
      throw new TransportFailure("disconnected", "socket closed");
    });
    const closed: number[] = [];
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => closed.push(1)} />, { state, transport });
    const cancels = (): number => transport.calls.filter((c) => c.method === "cancel_job").length;
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    fireEvent.click(screen.getByTestId("export-cancel"));
    const said = await screen.findByRole("alert");
    expect(said).toHaveTextContent(/^.*Annulation non confirmée, l’export peut continuer/);
    expect(said).not.toHaveTextContent("Annulation demandée");
    expect(screen.getByTestId("export-close")).toBeInTheDocument();
    // Second essai, accepté cette fois.
    transport.on("cancel_job", () => null);
    fireEvent.click(screen.getByTestId("export-cancel"));
    expect(cancels()).toBe(2);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("export-message")).toHaveTextContent("Annulation demandée");
    expect(closed).toEqual([]);
  });

  test("a refused cancellation asked while the export starts is said too, and escape then closes", async () => {
    const transport = new FakeTransport();
    let answer: (() => void) | null = null;
    transport.on(
      "export_report",
      (r) =>
        new Promise((resolve) => {
          answer = () => resolve({ session: r.session, value: { job: 9 } });
        }),
    );
    transport.on("cancel_job", () => {
      throw new TransportFailure("disconnected", "socket closed");
    });
    const closed: number[] = [];
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => closed.push(1)} />, { state, transport });
    fireEvent.click(screen.getByTestId("export-start"));
    fireEvent.click(screen.getByTestId("export-cancel"));
    await waitFor(() => expect(answer).not.toBeNull());
    act(() => answer?.());
    expect(await screen.findByRole("alert")).toHaveTextContent("Annulation non confirmée");
    expect(screen.getByTestId("export-cancel")).toBeInTheDocument();
    // Un moteur injoignable ne retient pas le dialogue.
    fireEvent.keyDown(screen.getByTestId("export-dialog"), { key: "Escape" });
    expect(closed).toEqual([1]);
  });

  test("the focus stays in the dialog when « Annuler » goes away, so escape still closes", async () => {
    const transport = engine();
    transport.on("cancel_job", () => {
      throw new TransportFailure("disconnected", "socket closed");
    });
    const closed: number[] = [];
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => closed.push(1)} />, { state, transport });
    const dialog = screen.getByTestId("export-dialog");
    /** Au clavier : le bouton a le focus quand il est actionné. */
    const press = (): void => {
      const button = screen.getByTestId("export-cancel");
      button.focus();
      expect(document.activeElement).toBe(button);
      fireEvent.click(button);
    };
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    press();
    expect(document.activeElement).toBe(dialog);
    // Refus : « Annuler » revient, et repart à la demande suivante.
    await screen.findByRole("alert");
    transport.on("cancel_job", () => null);
    press();
    expect(screen.queryByTestId("export-cancel")).toBeNull();
    expect(document.activeElement).toBe(dialog);
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(closed).toEqual([1]);
  });

  test("an export that ends while « Annuler » has the focus leaves the focus in the dialog", async () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />, { state, transport });
    const dialog = screen.getByTestId("export-dialog");
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    screen.getByTestId("export-cancel").focus();
    act(() => transport.emit({ type: "job", job: exportJob({ state: "done", progress: 1 }) }));
    expect(document.activeElement).toBe(dialog);
  });

  test("a running export of a replaced file ends on file closed", async () => {
    const transport = engine();
    const view = renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />, { state, transport, locale: "en" });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => view.store.setState({ sessionId: 2 }));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "failed");
  });

  test("an idle dialog closes when another file is opened", () => {
    const closed: number[] = [];
    const view = renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => closed.push(1)} />, { state });
    act(() => view.store.setState({ sessionId: 2 }));
    expect(closed).toEqual([1]);
  });

  test("cancel while starting asks the engine once under strict mode", async () => {
    const transport = new FakeTransport();
    let answer: ((job: number) => void) | null = null;
    transport.on(
      "export_report",
      (r) =>
        new Promise((resolve) => {
          answer = (job) => resolve({ session: r.session, value: { job } });
        }),
    );
    transport.on("cancel_job", () => null);
    renderWithApp(
      <StrictMode>
        <ExportDialog session={1} source={{ kind: "report", filter: {}, count: 6 }} onClose={() => {}} />
      </StrictMode>,
      { state, transport },
    );
    fireEvent.click(screen.getByTestId("export-start"));
    fireEvent.click(screen.getByTestId("export-cancel"));
    await waitFor(() => expect(answer).not.toBeNull());
    await act(async () => {
      answer?.(9);
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    expect(transport.calls.filter((c) => c.method === "cancel_job")).toHaveLength(1);
  });

  test("nothing to export prevails over a bad path", () => {
    renderWithApp(<ExportDialog session={1} source={{ kind: "report", filter: {}, count: 0 }} onClose={() => {}} />, { state, locale: "en" });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "rapport.csv" } });
    fireEvent.click(screen.getByTestId("export-start"));
    expect(screen.queryByTestId("export-invalid")).toBeNull();
    expect(screen.getByTestId("export-scope")).toHaveTextContent("No message to export");
  });

  test("view export names its content and asks export_view", async () => {
    const transport = engine().on("export_view", (r) => ({ session: r.session, value: { job: 9 } }));
    renderWithApp(
      <ExportDialog session={1} source={{ kind: "view", view: { type: "tr_summary", pids: [0x0100, 0x0101] } }} onClose={() => {}} />,
      { state, transport, locale: "en" },
    );
    expect(screen.getByRole("dialog")).toHaveAccessibleName("Export the content of a view");
    expect(screen.getByTestId("export-scope")).toHaveTextContent("TR 101 290 summary, PID 0x0100, 0x0101");
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-tr-summary.txt");
    expect(screen.queryByTestId("export-partial")).toBeNull();
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    // Ni rapport ni filtre : la vue, dans la langue de l'interface.
    expect(transport.calls.some((c) => c.method === "export_report")).toBe(false);
    expect(transport.calls.find((c) => c.method === "export_view")?.request as ExportViewRequest).toEqual({
      session: 1,
      export: { path: "/work/logs/one_program-tr-summary.txt", format: "text", view: { type: "tr_summary", pids: [0x0100, 0x0101] }, lang: "en" },
    });
    act(() => transport.emit({ type: "job", job: exportJob({ state: "done", progress: 1 }) }));
    expect(screen.getByTestId("export-message")).toHaveTextContent("View exported: /work/logs/one_program-tr-summary.txt");
  });

  test("frame views name the frame by both ranks", () => {
    renderWithApp(
      <ExportDialog session={1} source={{ kind: "view", view: { type: "frame_data", video: 256, decode_idx: 1203 }, presIdx: 1201 }} onClose={() => {}} />,
      { state },
    );
    expect(plain(screen.getByTestId("export-scope").textContent)).toBe("Données de l’image 1 201 (rang de décodage 1 203)");
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-donnees-image.txt");
  });
});

describe("export of the timing tab", () => {
  const open = (view: Partial<TimingView>, window: { from: number; to: number } | Record<string, never> = {}) => {
    const transport = timingEngine(engine(), (video) => syntheticTimingView({ video, ...view }));
    transport.on("export_view", (r) => ({ session: r.session, value: { job: 9 } }));
    renderWithApp(<ExportDialog session={1} source={{ kind: "view", view: { type: "timing", video: 0x0100, ...window } }} onClose={() => {}} />, { state, transport });
    return transport;
  };
  const note = async (): Promise<string> => plain((await screen.findByTestId("export-timing-note")).textContent);

  test("says what it holds, and why the buffer columns stay empty", async () => {
    covers("EXP.TIMING.01");
    open({}, { from: 10 * TIMING_S, to: 20 * TIMING_S });
    expect(plain(screen.getByTestId("export-scope").textContent)).toContain("tous les défauts de la vidéo");
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-timing.txt");
    fireEvent.click(screen.getByTestId("export-format-csv"));
    const scope = plain(screen.getByTestId("export-scope").textContent);
    expect(scope).toContain("de 00:00:10.000 à 00:00:20.000");
    expect(await note()).toContain("Buffers pas contrôlés : leurs colonnes resteront vides");
  });

  test("waits for the running pass, and says it", async () => {
    open({ buffers: { type: "running", percent: 30 }, buffers_wait: null });
    fireEvent.click(await screen.findByTestId("export-format-csv"));
    expect(await note()).toContain("l'export attendra sa fin");
  });

  test("a pass that cannot run gives the reason, not an advice that would fail", async () => {
    covers("EXP.TIMING.01");
    open({ buffers: { type: "off" }, buffers_wait: "index_incomplete" });
    fireEvent.click(screen.getByTestId("export-format-csv"));
    const text = await note();
    expect(text).toContain("l'indexation s'est arrêtée avant la fin");
    expect(text).not.toContain("Lancez");
  });

  test("a stopped pass fills its columns up to where it went", async () => {
    open({ buffers: { type: "cancelled", percent: 30 }, buffers_wait: null });
    fireEvent.click(screen.getByTestId("export-format-csv"));
    expect(await note()).toContain("30 %");
  });

  test("a rewritten file asks to be opened again, whatever its pass", async () => {
    covers("EXP.TIMING.01");
    for (const type of ["done", "failed"] as const) {
      open({ stale: true, buffers: type === "done" ? { type } : { type, percent: 30 }, buffers_wait: null });
      fireEvent.click(screen.getByTestId("export-format-csv"));
      const text = await note();
      expect(text).toContain("Rouvrez-le");
      expect(text).not.toContain("Relancez");
      cleanup();
    }
  });

  test("a finished pass needs no note", async () => {
    const transport = open({ buffers: { type: "done" }, buffers_wait: null });
    fireEvent.click(screen.getByTestId("export-format-csv"));
    await waitFor(() => expect(transport.calls.some((c) => c.method === "timing_view")).toBe(true));
    expect(screen.queryByTestId("export-timing-note")).toBeNull();
  });
});
