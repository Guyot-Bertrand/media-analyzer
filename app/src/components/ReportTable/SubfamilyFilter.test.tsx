// Menu des sous-familles de la famille Vidéo (UI.CONF.REPORT.01).
import type { ReportFilter } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticReportEngine, syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { renderWithApp } from "../../test/render";
import { ReportTable } from "./ReportTable";

const ready = { sessionId: 1, session: syntheticReadySession(1) };
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

// Hauteur visible de la liste (jsdom ne calcule aucune mise en page) : 20 lignes.
beforeEach(() => void vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(440));
afterEach(() => vi.restoreAllMocks());

/** Messages Vidéo par sous-famille du moteur, une erreur chacun. */
const SUBS = ["order", "profile", "level", "level", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"];
const kept = (f: ReportFilter | undefined): string[] => (f?.sub_families === undefined ? SUBS : SUBS.filter((s) => f.sub_families?.includes(s)));

function engine() {
  return syntheticReportEngine({
    rowsOf: (f) => ({
      count: kept(f).length,
      row: (r) => syntheticReportRow(r, { family: "video", sub_family: kept(f)[r] ?? "", indicator: null, tr_priority: null }),
    }),
  });
}

function open(locale: "fr" | "en" = "fr") {
  const { transport } = engine();
  const view = renderWithApp(<ReportTable />, { transport, state: ready, locale });
  fireEvent.click(screen.getByTestId("report-group"));
  fireEvent.change(screen.getByTestId("report-family"), { target: { value: "video" } });
  const button = screen.getByTestId("report-subfamily-menu");
  const last = (method: string): ReportFilter | undefined =>
    (transport.calls.filter((c) => c.method === method).at(-1)?.request as { filter?: ReportFilter } | undefined)?.filter;
  return { ...view, transport, button, last };
}
const box = (name: string | RegExp): HTMLInputElement => within(screen.getByTestId("report-subfamily-list")).getByRole("checkbox", { name });

describe("sub-families of the Video family", () => {
  test("a menu of check boxes replaces the free field for the Video family only", async () => {
    covers("UI.CONF.REPORT.01");
    const { button } = open();
    expect(screen.queryByTestId("report-subfamily")).toBeNull();
    expect(plain(button.textContent)).toBe("Toutes");
    fireEvent.click(button);
    const names = within(screen.getByTestId("report-subfamily-list")).getAllByRole("checkbox").map((b) => plain(b.closest("label")?.querySelector(".rp-sub-name")?.textContent));
    expect(names).toEqual(["Toutes", "Ordre des unités", "Profil", "Niveau", "Ordre de sortie", "Systèmes (AUD et descripteur)", "DVB", "HDR", "Autres"]);
    fireEvent.change(screen.getByTestId("report-family"), { target: { value: "tr101290" } });
    expect(screen.queryByTestId("report-subfamily-menu")).toBeNull();
    expect(screen.getByTestId("report-subfamily")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByTestId("report-total")).toHaveTextContent("11 messages"));
  });

  test("a box unchecked hides its messages, in the list, the counts and the export", async () => {
    covers("UI.CONF.REPORT.01");
    const { button, last } = open();
    await waitFor(() => expect(last("report_counts")).toEqual({ families: ["video"] }));
    fireEvent.click(button);
    fireEvent.click(box(/^Niveau/));
    // Le moteur reçoit ses propres noms ; « Autres » couvre l'indexation, le MP4 et le déroulement du contrôle.
    const filter = { families: ["video"], sub_families: ["order", "profile", "output", "systems", "dvb", "hdr", "index", "mp4", "pass"] };
    await waitFor(() => expect(last("report_page")).toEqual(filter));
    expect(plain(button.textContent)).toBe("7 / 8");
    await waitFor(() => expect(screen.getByTestId("report-total")).toHaveTextContent("9 messages"));
    expect(screen.getByTestId("report-chip-error")).toHaveTextContent("9");
    fireEvent.click(screen.getByTestId("report-export"));
    expect(await screen.findByRole("dialog")).toHaveTextContent("9");
  });

  test("each box has the number of messages it holds, checked or not", async () => {
    const { button } = open();
    fireEvent.click(button);
    const count = (name: RegExp): string => plain(box(name).closest("label")?.querySelector(".rp-sub-n")?.textContent);
    await waitFor(() => expect(count(/^Autres/)).toBe("3"));
    expect([count(/^Niveau/), count(/^DVB/), count(/^Toutes/)]).toEqual(["2", "1", "11"]);
    fireEvent.click(box(/^Niveau/));
    await waitFor(() => expect(screen.getByTestId("report-total")).toHaveTextContent("9 messages"));
    expect(count(/^Niveau/)).toBe("2");
  });

  test("no box checked: nothing is listed, and the reason is said", async () => {
    const { button, last, transport } = open();
    fireEvent.click(button);
    fireEvent.click(box(/^Toutes/));
    expect(plain(button.textContent)).toBe("Aucune");
    const empty = await screen.findByTestId("report-empty");
    expect(plain(empty.textContent)).toContain("Aucune sous-famille cochée");
    expect(transport.calls.some((c) => c.method === "report_counts" && JSON.stringify(c.request).includes('"sub_families":[""]'))).toBe(true);
    fireEvent.click(box(/^HDR/));
    expect(box(/^Toutes/).indeterminate).toBe(true);
    await waitFor(() => expect(last("report_page")).toEqual({ families: ["video"], sub_families: ["hdr"] }));
    fireEvent.click(box(/^Toutes/));
    expect(plain(button.textContent)).toBe("Toutes");
    await waitFor(() => expect(last("report_page")).toEqual({ families: ["video"] }));
  });

  test("keyboard: down arrow opens, arrows move, Escape gives the focus back", () => {
    const { button } = open();
    act(() => button.focus());
    fireEvent.keyDown(button, { key: "ArrowDown" });
    expect(button).toHaveAttribute("aria-expanded", "true");
    expect(box(/^Toutes/)).toHaveFocus();
    fireEvent.keyDown(box(/^Toutes/), { key: "ArrowDown" });
    expect(box(/^Ordre des unités/)).toHaveFocus();
    fireEvent.keyDown(box(/^Ordre des unités/), { key: "Escape" });
    expect(screen.queryByTestId("report-subfamily-list")).toBeNull();
    expect(button).toHaveFocus();
  });

  test("the column and the free field use the labels, in both languages", async () => {
    covers("UI.CONF.REPORT.01");
    for (const [locale, label] of [["fr", "Profil"], ["en", "Profile"]] as const) {
      const { transport, unmount, last } = open(locale);
      await waitFor(() => expect(screen.getAllByTestId("report-row").map((r) => within(r).getAllByRole("gridcell")[2]?.textContent)).toContain(label));
      fireEvent.change(screen.getByTestId("report-family"), { target: { value: "" } });
      fireEvent.change(screen.getByTestId("report-subfamily"), { target: { value: label } });
      // Même libellé dans la famille DASH.
      await waitFor(() => expect(last("report_page")).toEqual({ families: ["video", "dash"], sub_families: ["profile", "Profile"] }));
      expect(transport.calls.length).toBeGreaterThan(0);
      unmount();
    }
  });
});
