import type { ExportReportRequest, JobInfo } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { describe, expect, test } from "vitest";
import type { Host } from "../../api/types";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { ExportDialog, withExtension } from "./ExportDialog";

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
    renderWithApp(<ExportDialog session={1} filter={{}} count={3} onClose={() => {}} />, { state });
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-rapport.txt");
    expect(screen.getByTestId("export-format-text")).toBeChecked();
    // Format changé : l'extension suit.
    fireEvent.click(screen.getByTestId("export-format-csv"));
    expect(screen.getByTestId("export-path")).toHaveValue("/work/logs/one_program-rapport.csv");
    expect(withExtension("/a/b.TXT", "csv")).toBe("/a/b.csv");
    expect(withExtension("/a/b", "csv")).toBe("/a/b");
  });

  test("without a work folder the file folder is proposed", () => {
    renderWithApp(<ExportDialog session={1} filter={{}} count={3} onClose={() => {}} />, {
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
    renderWithApp(<ExportDialog session={1} filter={{}} count={3} onClose={() => {}} />, { state, host });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "/tmp/ex" } });
    expect(asked).toEqual(["/tmp/ex"]);
    const list = document.getElementById(screen.getByTestId("export-path").getAttribute("list") ?? "");
    await waitFor(() =>
      expect([...(list?.querySelectorAll("option") ?? [])].map((o) => o.value)).toEqual(["/tmp/exports/", "/tmp/ex.csv"]),
    );
  });

  test("relative path is refused before any request", () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} filter={{}} count={3} onClose={() => {}} />, { state, transport });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "rapport.csv" } });
    fireEvent.click(screen.getByTestId("export-start"));
    expect(screen.getByTestId("export-invalid")).toBeInTheDocument();
    expect(exportRequest(transport)).toBeUndefined();
  });

  test("export shows its progress and can be cancelled", async () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} filter={{ severities: ["error"] }} count={6} onClose={() => {}} />, {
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
    renderWithApp(<ExportDialog session={1} filter={{}} count={6} onClose={() => {}} />, { state, transport });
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
    renderWithApp(<ExportDialog session={1} filter={{}} count={6} onClose={() => {}} />, { state, transport });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "job", job: exportJob({ state: "done", progress: 1 }) }));
    expect(screen.getByTestId("export-message")).toHaveTextContent("/work/logs/one_program-rapport.txt");
  });

  test("nothing to export is said and starts no request", () => {
    const transport = engine();
    renderWithApp(<ExportDialog session={1} filter={{}} count={0} onClose={() => {}} />, { state, transport, locale: "en" });
    expect(screen.getByTestId("export-scope")).toHaveTextContent("No message to export");
    expect(screen.getByTestId("export-start")).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(screen.getByTestId("export-start"));
    expect(exportRequest(transport)).toBeUndefined();
  });

  test("a running analysis announces a partial export", () => {
    renderWithApp(<ExportDialog session={1} filter={{}} count={4} running onClose={() => {}} />, { state, locale: "en" });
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
    renderWithApp(<ExportDialog session={1} filter={{}} count={6} onClose={() => {}} />, { state, transport });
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

  test("a running export of a replaced file ends on file closed", async () => {
    const transport = engine();
    const view = renderWithApp(<ExportDialog session={1} filter={{}} count={6} onClose={() => {}} />, { state, transport, locale: "en" });
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "running"));
    act(() => view.store.setState({ sessionId: 2 }));
    expect(screen.getByTestId("export-dialog")).toHaveAttribute("data-state", "failed");
  });

  test("an idle dialog closes when another file is opened", () => {
    const closed: number[] = [];
    const view = renderWithApp(<ExportDialog session={1} filter={{}} count={6} onClose={() => closed.push(1)} />, { state });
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
        <ExportDialog session={1} filter={{}} count={6} onClose={() => {}} />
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
    renderWithApp(<ExportDialog session={1} filter={{}} count={0} onClose={() => {}} />, { state, locale: "en" });
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "rapport.csv" } });
    fireEvent.click(screen.getByTestId("export-start"));
    expect(screen.queryByTestId("export-invalid")).toBeNull();
    expect(screen.getByTestId("export-scope")).toHaveTextContent("No message to export");
  });
});
