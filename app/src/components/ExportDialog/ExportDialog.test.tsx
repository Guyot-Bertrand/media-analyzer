import type { ExportReportRequest, JobInfo } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import type { Host } from "../../api/types";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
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
});
