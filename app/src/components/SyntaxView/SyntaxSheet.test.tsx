// Onglet Syntaxe : la fiche en vue principale, la vue brute à droite, et leurs liens (« Champ »,
// « Message ») vers l'arbre et vers le rapport.
import type { JobInfo, ReportFilter, ReportRow, SyntaxFrame, VideoCheck, VideoSequences, VideoSheet as Sheet } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { AppState } from "../../store/app";
import type { UiPrefs } from "../../store/prefs";
import { covers } from "../../test/covers";
import type { FakeTransport } from "../../test/fakeTransport";
import { sheetHdr10, sheetLevelRate, sheetOnDemand } from "../../test/fixtures/engineSheets";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession, syntheticSettings, syntheticSettingsFor } from "../../test/fixtures/syntheticEngine";
import { syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { syntheticSyntaxEngine, syntheticSyntaxFrame } from "../../test/fixtures/syntheticSyntax";
import { syntheticTimingView } from "../../test/fixtures/syntheticTiming";
import { renderWithApp } from "../../test/render";
import { ReportTable } from "../ReportTable/ReportTable";
import { SheetProvider } from "../VideoSheet/SheetProvider";
import { SyntaxView } from "./SyntaxView";

const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

const HEIGHTS: Record<string, number> = { "syntax-tree-params": 2_000, "syntax-tree-au": 2_000, "report-scroller": 400 };
beforeEach(() => {
  window.innerHeight = 1080;
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(1300);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (this: HTMLElement) {
    return HEIGHTS[this.dataset["testid"] ?? ""] ?? 0;
  });
});
afterEach(() => vi.restoreAllMocks());

const TWO: VideoSequences = {
  video: SYNTHETIC_VIDEO,
  sequences: [
    { index: 0, first: 0, last: 11 },
    { index: 1, first: 12, last: 24 },
  ],
  truncated: false,
};

/** Fiche en erreur de niveau, son profil pris au SPS 0 de l'image `from`. */
function sheet(from = 0, over: Partial<Sheet> = {}): Sheet {
  const s = sheetLevelRate();
  return {
    ...s,
    ...over,
    rows: s.rows.map((r) =>
      r.fact === "profile" ? { ...r, target: { decode_idx: from, kind: "sps" as const, id: 0, field: "profile_idc" } } : r,
    ),
  };
}

/** Rapport de 40 messages ; celui de rang 30 est le message de niveau de la fiche. */
const REPORT: ReportRow[] = Array.from({ length: 40 }, (_, i) =>
  i === 30
    ? syntheticReportRow(30, { family: "video", sub_family: "level", pid: SYNTHETIC_VIDEO, description: { id: "vid-level-bitrate", params: [] } })
    : syntheticReportRow(i, { severity: "warning" }),
);
const kept = (f: ReportFilter | undefined): ReportRow[] => REPORT.filter((r) => f?.severities === undefined || f.severities.length === 0 || f.severities.includes(r.severity));

function engine(o: { sequences?: VideoSequences; sheet?: (sequence: number) => Sheet; frame?: (f: SyntaxFrame) => SyntaxFrame; ofFrame?: (decode: number) => ReportRow[] } = {}): FakeTransport {
  const { transport } = syntheticSyntaxEngine();
  const { frame } = o;
  if (frame !== undefined) {
    transport.on("syntax_frame", (r) => ({ type: "ready", session: r.session, value: frame(syntheticSyntaxFrame(r.decode_idx, r.video)) }));
  }
  return transport
    .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: o.sequences ?? TWO }))
    .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: { ...(o.sheet?.(r.sequence) ?? sheet()), sequence: r.sequence } }))
    .on("report_counts", (r) => {
      const rows = kept(r.filter);
      const n = (s: string): number => rows.filter((x) => x.severity === s).length;
      return { type: "ready", session: r.session, value: { errors: n("error"), warnings: n("warning"), infos: n("info"), muted: 0, runs: [0, 1] } };
    })
    .on("report_groups", (r) => ({ type: "ready", session: r.session, value: { groups: [], truncated: false, runs: [0, 1] } }))
    .on("report_page", (r) => {
      const rows = kept(r.filter);
      const from = r.from;
      const first = from.type === "row" ? from.row : from.type === "after" ? rows.findIndex((x) => x.seq > from.seq) : 0;
      return { type: "ready", session: r.session, value: { rows: first < 0 ? [] : rows.slice(first, first + r.limit), total: rows.length, first_row: Math.max(0, first), runs: [0, 1] } };
    })
    .on("report_of_frame", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, decode_idx: r.decode_idx, rows: o.ofFrame?.(r.decode_idx) ?? [], more: false },
    }));
}

function show(transport = engine(), o: { state?: Partial<AppState>; prefs?: Partial<UiPrefs>; report?: boolean } = {}) {
  const session = syntheticReadySession(1);
  return renderWithApp(
    <SheetProvider>
      <SyntaxView />
      {o.report === true && <ReportTable />}
    </SheetProvider>,
    {
      transport,
      ...(o.prefs === undefined ? {} : { prefs: o.prefs }),
      state: {
        sessionId: 1,
        session,
        index: { bytes_done: 10, bytes_total: 10, complete: true, cancelled: false },
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 3 },
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        settings: syntheticSettings(),
        ...o.state,
      },
    },
  );
}

const sheetRow = (fact: string): Promise<HTMLElement> => screen.findByTestId(`sheet-row-${fact}`);
const selected = (p: "params" | "au"): string[] =>
  within(screen.getByTestId(`syntax-tree-${p}`))
    .queryAllByTestId("syntax-row")
    .filter((r) => r.getAttribute("aria-selected") === "true")
    .map((r) => plain(within(r).getByTestId("syntax-el").textContent));

describe("syntax tab with the sheet", () => {
  test("field_from_p_picture_opens_active_params", async () => {
    covers("UI.SHEET.02");
    // Image 3 (P), vue brute fermée.
    const { store } = show(engine(), { prefs: { syntaxRaw: false } });
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    await waitFor(() => expect(selected("params")).toEqual(["profile_idc"]));
    expect(store.getState().prefs.syntaxRaw).toBe(true);
    // Le jeu est en vigueur pour l'image courante : elle n'a pas bougé.
    expect(store.getState().current?.presIdx).toBe(3);
    expect(store.getState().syntaxTarget).toBeNull();
    expect(screen.getByTestId("syntax-tree-params")).toHaveFocus();
  });

  test("a folded active params section opens for its field", async () => {
    covers("UI.SHEET.02");
    show();
    fireEvent.click(await screen.findByTestId("syntax-params-fold"));
    expect(screen.queryByTestId("syntax-tree-params")).toBeNull();
    fireEvent.keyDown(await sheetRow("profile"), { key: "Enter" });
    await waitFor(() => expect(selected("params")).toEqual(["profile_idc"]));
  });

  test("a field out of the current picture goes to its picture", async () => {
    covers("UI.SHEET.02");
    // Jeu en vigueur seulement à partir de l'image 12.
    const t = engine({ sheet: () => sheet(12), frame: (f) => (f.decode_idx < 12 ? { ...f, active: [] } : f) });
    t.on("frame_data", (r) => ({ type: "ready", session: r.session, value: { video: r.video, entry: { pres_idx: r.decode_idx } } as never }));
    const { store } = show(t);
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(12));
    await waitFor(() => expect(selected("params")).toEqual(["profile_idc"]));
  });

  test("a field missing from its picture is said", async () => {
    covers("UI.SHEET.02");
    const t = engine({ sheet: () => sheet(3), frame: (f) => ({ ...f, active: [] }) });
    const { store } = show(t);
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    expect(plain((await screen.findByTestId("syntax-link-note")).textContent)).toContain("« profile_idc »");
    expect(store.getState().current?.presIdx).toBe(3);
  });

  test("message_revealed_despite_filter", async () => {
    covers("UI.SHEET.02");
    const s = sheet();
    const level = { ...s, rows: s.rows.map((r) => (r.fact === "level" ? { ...r, first_message: 30 } : r)) };
    show(engine({ sheet: () => level }), { report: true });
    // Filtré sur les avertissements : l'erreur de niveau est cachée.
    fireEvent.click(await screen.findByTestId("report-group"));
    fireEvent.click(screen.getByTestId("report-chip-warning"));
    await waitFor(() => expect(plain(screen.getByTestId("report-total").textContent)).toContain("39"));
    const row = await sheetRow("level");
    row.focus();
    fireEvent.keyDown(row, { key: "Enter", ctrlKey: true });
    await waitFor(() => {
      const on = screen.getAllByTestId("report-row").filter((r) => r.getAttribute("aria-selected") === "true");
      expect(on.map((r) => r.dataset["seq"])).toEqual(["30"]);
    });
    expect(screen.getByTestId("report-chip-warning")).toHaveAttribute("aria-pressed", "false");
  });

  test("a message gone from the report is said", async () => {
    covers("UI.SHEET.02");
    const s = sheet();
    show(engine({ sheet: () => ({ ...s, rows: s.rows.map((r) => (r.fact === "level" ? { ...r, first_message: 99 } : r)) }) }));
    fireEvent.click(within(await sheetRow("level")).getByTestId("sheet-message"));
    expect(plain((await screen.findByTestId("syntax-link-note")).textContent)).toContain("n'est plus dans le rapport");
  });

  test("sequence_follows_current_picture", async () => {
    covers("UI.SHEET.01");
    const { store } = show();
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toContain("1 / 2"));
    act(() => store.getState().setCurrent(12));
    await waitFor(() => expect(plain(screen.getByTestId("sheet-sequence").textContent)).toContain("2 / 2"));
  });

  test("raw and hexadecimal toggles are remembered", async () => {
    covers("UI.SHEET.01");
    const { store } = show();
    await screen.findByTestId("syntax-tree-au");
    fireEvent.click(screen.getByTestId("syntax-raw-toggle"));
    expect(screen.queryByTestId("syntax-tree-au")).toBeNull();
    expect(await sheetRow("profile")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("syntax-hex-toggle"));
    expect(store.getState().prefs).toMatchObject({ syntaxRaw: false, syntaxHexPanel: false });
    fireEvent.keyDown(document.body, { key: "b", ctrlKey: true });
    expect(await screen.findByTestId("syntax-tree-au")).toBeInTheDocument();
    // Déc. / Hex. dans l'en-tête de la vue brute.
    expect(within(screen.getByTestId("syntax-raw")).getByTestId("syntax-base-hex")).toBeInTheDocument();
  });

  test("bytes start folded in a low window, never over the user's choice", async () => {
    covers("UI.SHEET.01");
    const pressed = (): string | null => screen.getByTestId("syntax-hex-toggle").getAttribute("aria-pressed");
    const start = async (height: number, prefs: Partial<UiPrefs> = {}) => {
      window.innerHeight = height;
      const r = show(engine(), { prefs });
      await sheetRow("profile");
      return r;
    };
    // Défaut : d'après la hauteur, sans rien enregistrer.
    const low = await start(899);
    expect(pressed()).toBe("false");
    expect(low.store.getState().prefs.syntaxHexPanel).toBeNull();
    // Un clic les rouvre, et ce choix est gardé.
    fireEvent.click(screen.getByTestId("syntax-hex-toggle"));
    expect(pressed()).toBe("true");
    expect(low.store.getState().prefs.syntaxHexPanel).toBe(true);
    low.unmount();
    const high = await start(900);
    expect(pressed()).toBe("true");
    high.unmount();
    const opened = await start(768, { syntaxHexPanel: true });
    expect(pressed()).toBe("true");
    opened.unmount();
    await start(1080, { syntaxHexPanel: false });
    expect(pressed()).toBe("false");
  });

  test("a field asked in a low window shows its bytes, without keeping them as a choice", async () => {
    covers("UI.SHEET.01", "UI.SHEET.02");
    window.innerHeight = 768;
    const { store } = show(engine({ sheet: () => sheet(3) }));
    const field = within(await sheetRow("profile")).getByTestId("sheet-field");
    expect(screen.getByTestId("syntax-hex-toggle")).toHaveAttribute("aria-pressed", "false");
    fireEvent.click(field);
    await waitFor(() => expect(screen.getByTestId("syntax-hex-toggle")).toHaveAttribute("aria-pressed", "true"));
    expect(selected("params")).toContain("profile_idc");
    expect(store.getState().prefs.syntaxHexPanel).toBeNull();
    // Refermés à la main : un choix, qu'un champ demandé ensuite respecte.
    fireEvent.click(screen.getByTestId("syntax-hex-toggle"));
    expect(store.getState().prefs.syntaxHexPanel).toBe(false);
    fireEvent.click(field);
    await waitFor(() => expect(store.getState().syntaxTarget).toBeNull());
    expect(screen.getByTestId("syntax-hex-toggle")).toHaveAttribute("aria-pressed", "false");
  });

  test("a search opens the raw view", async () => {
    covers("UI.SHEET.01");
    show(engine(), { prefs: { syntaxRaw: false } });
    await sheetRow("profile");
    await waitFor(() => {
      fireEvent.change(screen.getByTestId("syntax-search"), { target: { value: "" } });
      fireEvent.change(screen.getByTestId("syntax-search"), { target: { value: "level_idc" } });
      expect(selected("params")).toEqual(["level_idc"]);
    });
  });

  test("the sheet stays when the picture cannot be read", async () => {
    covers("UI.SHEET.01");
    const t = engine();
    t.on("syntax_frame", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }));
    show(t);
    expect(await sheetRow("profile")).toBeInTheDocument();
    expect(await within(screen.getByTestId("syntax-raw")).findByRole("alert")).toBeInTheDocument();
  });

  test("a faulty raw row leads to its message with ctrl enter", async () => {
    covers("UI.SHEET.02");
    const fault = REPORT[30] as ReportRow;
    const t = engine({ ofFrame: () => [{ ...fault, description: { id: "syn-h264-sps-reserved-zero", params: [] } }] });
    const { store } = show(t);
    fireEvent.change(await screen.findByTestId("syntax-search"), { target: { value: "reserved_zero_2bits" } });
    await waitFor(() => expect(selected("params")).toEqual(["reserved_zero_2bits"]));
    fireEvent.keyDown(screen.getByTestId("syntax-tree-params"), { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(store.getState().reportReveal?.seq).toBe(30));
  });

  test("a raw fault without message says why and offers the check", async () => {
    covers("UI.SHEET.02");
    const t = engine({ sheet: () => ({ ...sheet(), pass: { type: "off" }, wait: "on_demand" }) });
    const asked: unknown[] = [];
    t.on("start_analysis", (r) => {
      asked.push(r.kinds);
      return { session: r.session, value: { jobs: [7] } };
    });
    show(t, { state: { settings: syntheticSettingsFor("on_demand") } });
    fireEvent.change(await screen.findByTestId("syntax-search"), { target: { value: "reserved_zero_2bits" } });
    await waitFor(() => expect(selected("params")).toEqual(["reserved_zero_2bits"]));
    fireEvent.keyDown(screen.getByTestId("syntax-tree-params"), { key: "Enter", ctrlKey: true });
    const note = await screen.findByTestId("syntax-link-note");
    expect(plain(note.textContent)).toContain("Contrôle pas lancé : les analyses sont réglées sur « À la demande »");
    fireEvent.click(within(note).getByRole("button", { name: "Lancer le contrôle" }));
    await waitFor(() => expect(asked).toEqual([["syntax"]]));
  });

  test("the report says why the video is not checked and launches the check", async () => {
    covers("UI.SHEET.01");
    const t = engine({ sheet: () => sheetOnDemand() });
    const asked: unknown[] = [];
    t.on("start_analysis", (r) => {
      asked.push(r.kinds);
      return { session: r.session, value: { jobs: [7] } };
    });
    show(t, { report: true, state: { settings: syntheticSettingsFor("on_demand") } });
    const note = await screen.findByTestId("report-check");
    expect(plain(note.textContent)).toContain("Contrôle pas lancé : les analyses sont réglées sur « À la demande ».");
    fireEvent.click(within(note).getByRole("button", { name: "Lancer le contrôle" }));
    await waitFor(() => expect(asked).toEqual([["syntax"]]));
  });

  test("a finished check leaves the report without notice", async () => {
    covers("UI.SHEET.01");
    show(engine(), { report: true, state: { jobs: { 7: { ...syntheticJob(7, "done"), kind: "syntax_check" } } } });
    await sheetRow("profile");
    expect(screen.queryByTestId("report-check")).toBeNull();
  });

  const NONE: VideoSequences = { ...TWO, sequences: [] };
  const checkJob = (state: JobInfo["state"], progress: number | null = null): Partial<AppState> => ({ jobs: { 7: { ...syntheticJob(7, state), kind: "syntax_check", progress } } });
  /** Sélectionne l'élément en faute de l'arbre et demande son message. */
  const askFault = async (): Promise<void> => {
    fireEvent.change(await screen.findByTestId("syntax-search"), { target: { value: "reserved_zero_2bits" } });
    await waitFor(() => expect(selected("params")).toEqual(["reserved_zero_2bits"]));
    fireEvent.keyDown(screen.getByTestId("syntax-tree-params"), { key: "Enter", ctrlKey: true });
  };

  test("an unchecked video without parameters is never clean in the report", async () => {
    covers("UI.SHEET.03");
    show(engine({ sequences: NONE }), { report: true, state: { settings: syntheticSettingsFor("on_demand") } });
    const note = await screen.findByTestId("report-check");
    expect(plain(note.textContent)).toContain("Contrôle pas lancé");
    expect(within(note).getByRole("button", { name: "Lancer le contrôle" })).toBeInTheDocument();
  });

  test("a sheet that cannot be read leaves the state of the check in the report", async () => {
    covers("UI.SHEET.03");
    const t = engine();
    t.on("video_sheet", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }));
    show(t, { report: true, state: checkJob("cancelled", 0.4) });
    expect(plain((await screen.findByTestId("report-check")).textContent)).toContain("Contrôle interrompu à 40 %");
  });

  test("a raw fault without a sheet never blames another picture", async () => {
    covers("UI.SHEET.02", "UI.SHEET.03");
    show(engine({ sequences: NONE }), { state: { settings: syntheticSettingsFor("on_demand") } });
    await askFault();
    const note = await screen.findByTestId("syntax-link-note");
    expect(plain(note.textContent)).not.toContain("autre image");
    expect(plain(note.textContent)).toContain("Contrôle pas lancé");
  });

  test("the note of a link follows the check then goes", async () => {
    covers("UI.SHEET.02", "UI.SHEET.03");
    let now: Sheet = { ...sheet(), pass: { type: "off" }, wait: "on_demand" };
    const t = engine({ sheet: () => now });
    show(t, { state: { settings: syntheticSettingsFor("on_demand") } });
    await askFault();
    expect(plain((await screen.findByTestId("syntax-link-note")).textContent)).toContain("Contrôle pas lancé");
    now = { ...now, pass: { type: "running", percent: 3 }, wait: null };
    act(() => t.emit({ type: "resync" }));
    await waitFor(() => expect(plain(screen.getByTestId("syntax-link-note").textContent)).toContain("en cours"));
    expect(plain(screen.getByTestId("syntax-link-note").textContent)).not.toContain("pas lancé");
    now = { ...now, pass: { type: "done" } };
    act(() => t.emit({ type: "resync" }));
    await waitFor(() => expect(screen.queryByTestId("syntax-link-note")).toBeNull());
  });

  test("the note of a link goes with its picture", async () => {
    covers("UI.SHEET.02");
    const { store } = show(engine({ sheet: () => sheet(3), frame: (f) => ({ ...f, active: [] }) }));
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    await screen.findByTestId("syntax-link-note");
    act(() => store.getState().setCurrent(4));
    expect(screen.queryByTestId("syntax-link-note")).toBeNull();
  });

  test("a field asked is dropped when the view closes or the video changes", async () => {
    covers("UI.SHEET.02");
    const never = (): FakeTransport => {
      const t = engine({ sheet: () => sheet(12), frame: (f) => (f.decode_idx < 12 ? { ...f, active: [] } : f) });
      t.on("frame_data", () => new Promise(() => undefined) as never);
      return t;
    };
    const one = show(never());
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    expect(one.store.getState().syntaxTarget).not.toBeNull();
    one.unmount();
    expect(one.store.getState().syntaxTarget).toBeNull();
    const two = show(never());
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    act(() => two.store.setState({ current: { video: 999, presIdx: 0 } }));
    await waitFor(() => expect(two.store.getState().syntaxTarget).toBeNull());
  });

  test("a field whose picture cannot be read is dropped with the reason", async () => {
    covers("UI.SHEET.02");
    const t = engine({ sheet: () => sheet(3) });
    t.on("frame_data", (r) => ({ type: "ready", session: r.session, value: { video: r.video, entry: { pres_idx: r.decode_idx } } as never }));
    t.on("syntax_frame", () => ({ type: "internal", message: { id: "err-internal-x", params: [] } }));
    const { store } = show(t);
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    await waitFor(() => expect(store.getState().syntaxTarget).toBeNull());
    expect(await screen.findByTestId("syntax-link-note")).toBeInTheDocument();
  });

  test("closing the raw view gives the focus to its toggle", async () => {
    covers("UI.SHEET.01");
    show();
    (await screen.findByTestId("syntax-tree-au")).focus();
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "b", ctrlKey: true });
    expect(screen.getByTestId("syntax-raw-toggle")).toHaveFocus();
  });

  test("the field shown by a link is not covered by a tooltip", async () => {
    covers("UI.SHEET.02");
    show();
    fireEvent.keyDown(await sheetRow("profile"), { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("syntax-tree-params")).toHaveFocus());
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  test("an empty report is green only once the video is judged", async () => {
    covers("UI.SHEET.03");
    const rowsAs = (verdict: Sheet["rows"][number]["verdict"]): Sheet["rows"] => sheet().rows.map((r) => ({ ...r, verdict }));
    for (const [over, state] of [
      [{ rows: rowsAs("not_applicable") }, "info"],
      [{ rows: [], facts: "unread" }, "info"],
      [{ rows: rowsAs("error") }, "info"],
      [{ rows: rowsAs("ok") }, "ok"],
    ] as [Partial<Sheet>, string][]) {
      const t = engine({ sheet: () => ({ ...sheet(), errors: 0, warnings: 0, ...over, rows: over.rows ?? [] }) });
      t.on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 0, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
      t.on("report_page", (r) => ({ type: "ready", session: r.session, value: { rows: [], total: 0, first_row: 0, runs: [0, 1] } }));
      t.on("timing_view", (r) => ({ type: "ready", session: r.session, value: syntheticTimingView({ video: r.video, verdict: "ok", episodes: [], episodes_total: 0, buffers: { type: "done" }, buffers_wait: null }) }));
      t.on("analyses", (r) => ({ session: r.session, value: { analyses: [], timings: [{ video: SYNTHETIC_VIDEO, job: 4 }] } }));
      const view = show(t, { report: true });
      // Fiche lue.
      await screen.findByTestId("sheet-sequence");
      const empty = await screen.findByTestId("report-empty");
      await waitFor(() => expect(empty.querySelector(".led")).toHaveAttribute("data-state", state));
      view.unmount();
    }
  });

  test("the keys of a row are given by its buttons and by the list of shortcuts", async () => {
    covers("UI.SHEET.02");
    show();
    const row = await sheetRow("level");
    for (const [id, keys] of [
      ["sheet-field", "Entrée"],
      ["sheet-message", "Ctrl+Entrée"],
    ] as const) {
      fireEvent.mouseEnter(within(row).getByTestId(id));
      expect(screen.getAllByRole("tooltip").map((x) => x.querySelector(".tooltip-keys")?.textContent)).toContain(keys);
      fireEvent.mouseLeave(within(row).getByTestId(id));
    }
  });

  test("a check that ends before the answer is told as ended", async () => {
    covers("UI.SHEET.02", "UI.SHEET.03");
    let now: Sheet = { ...sheet(), pass: { type: "running", percent: 90 } };
    let answer: () => void = () => undefined;
    const t = engine({ sheet: () => now });
    t.on("report_of_frame", (r) => new Promise((ok) => {
      answer = () => ok({ type: "ready", session: r.session, value: { video: r.video, decode_idx: r.decode_idx, rows: [], more: false } });
    }) as never);
    show(t, { state: checkJob("running", 0.9) });
    await askFault();
    // Fiche lue, contrôle en cours : sans elle, le bandeau manque aussi, et ne dirait pas que le contrôle est fini.
    await screen.findByTestId("sheet-banner");
    await waitFor(() => expect(t.calls.some((c) => c.method === "report_of_frame")).toBe(true));
    now = { ...now, pass: { type: "done" } };
    act(() => t.emit({ type: "resync" }));
    await waitFor(() => expect(screen.queryByTestId("sheet-banner")).toBeNull());
    answer();
    expect(plain((await screen.findByTestId("syntax-link-note")).textContent)).toContain("Le rapport n'a pas de message");
  });

  test("a field asked then left behind does not move the picture", async () => {
    covers("UI.SHEET.02");
    let answer: () => void = () => undefined;
    const t = engine({ sheet: () => sheet(12), frame: (f) => (f.decode_idx < 12 ? { ...f, active: [] } : f) });
    t.on("frame_data", (r) => new Promise((ok) => {
      answer = () => ok({ type: "ready", session: r.session, value: { video: r.video, entry: { pres_idx: 12 } } });
    }) as never);
    const view = show(t);
    fireEvent.click(within(await sheetRow("profile")).getByTestId("sheet-field"));
    await waitFor(() => expect(t.calls.some((c) => c.method === "frame_data")).toBe(true));
    view.unmount();
    await act(async () => {
      answer();
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(view.store.getState().current?.presIdx).toBe(3);
  });
});

describe("two videos", () => {
  const OTHER = SYNTHETIC_VIDEO + 1;
  const done: VideoCheck = { video: SYNTHETIC_VIDEO, pass: { type: "done" }, unjudged: [] };
  /** `root` : conteneur du fichier. */
  const two = (over: Partial<AppState> = {}, mp4 = false): Partial<AppState> => {
    const session = syntheticReadySession(1);
    const file = session.file;
    const first = file?.videos[0];
    if (file != null && first !== undefined) {
      file.videos = [first, { ...first, video: OTHER }];
      if (mp4) file.root = { type: "bmff", kind: "mp4" };
    }
    return { session, selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO }, ...over };
  };

  test("the frames of the report are read again once the engine has taken the chosen video", async () => {
    covers("RPT.VIDEO.01");
    let chosen = SYNTHETIC_VIDEO;
    let take: () => void = () => undefined;
    const t = engine();
    // Message sans vidéo : le moteur le situe sur l'image de la vidéo choisie.
    const at = (): ReportRow["frame"] => ({ video: chosen, decode_idx: chosen === OTHER ? 9 : 4, pres_idx: chosen === OTHER ? 9 : 4 });
    t.on("report_page", (r) => ({ type: "ready", session: r.session, value: { rows: [syntheticReportRow(0, { frame: at() })], total: 1, first_row: 0, runs: [0, 1] } }))
      .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 1, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }))
      .on("select_video", (r) => new Promise((ok) => (take = () => ((chosen = r.video), ok({ session: r.session, value: null })))));
    const { store } = show(t, { report: true, state: two() });
    fireEvent.click(screen.getByTestId("report-group"));
    const pres = (): (string | undefined)[] => screen.queryAllByTestId("report-row").map((r) => r.dataset["pres"]);
    await waitFor(() => expect(pres()).toEqual(["4"]));
    const ofFrame = (): number => t.calls.filter((c) => c.method === "report_of_frame").length;
    act(() => store.getState().selectStream(OTHER, OTHER));
    await waitFor(() => expect(t.calls.some((c) => c.method === "report_of_frame" && (c.request as { video: number }).video === OTHER)).toBe(true));
    const before = ofFrame();
    await act(async () => {
      take();
      await Promise.resolve();
    });
    await waitFor(() => expect(pres()).toEqual(["9"]));
    await waitFor(() => expect(ofFrame()).toBeGreaterThan(before));
  });

  test("a check stopped before the other video is said, and the empty report is not green", async () => {
    covers("VCONF.RUN.01");
    for (const [state, text] of [["cancelled", "interrompu"], ["failed", "échec"]] as const) {
      const clean = { ...sheetHdr10(), video: SYNTHETIC_VIDEO };
      const t = engine({ sheet: () => clean })
        .on("analyses", (r) => ({ session: r.session, value: { analyses: [], videos: [done, { video: OTHER, pass: { type: state, percent: 10 } }] } }))
        .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 0, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
      const view = show(t, { report: true, state: two({ jobs: { 7: { ...syntheticJob(7, state), kind: "syntax_check", progress: 0.5 } } }) });
      const note = await screen.findByTestId("report-check");
      expect(plain(note.textContent)).toContain(text);
      expect(plain(note.textContent)).toContain("1 vidéo sur 2");
      expect(within(note).getByRole("button", { name: "Relancer le contrôle" })).toBeInTheDocument();
      expect(screen.getByTestId("report-empty").querySelector(".led")).not.toHaveAttribute("data-state", "ok");
      view.unmount();
    }
  });

  test("the track of a message is shown when an MP4 has several videos", async () => {
    const t = engine();
    t.on("report_page", (r) => ({ type: "ready", session: r.session, value: { rows: [syntheticReportRow(0, { frame: { video: 2, decode_idx: 12, pres_idx: 12 } })], total: 1, first_row: 0, runs: [0, 1] } }));
    show(t, { report: true, state: two({}, true) });
    fireEvent.click(screen.getByTestId("report-group"));
    await waitFor(() => expect(plain(document.querySelector('[data-testid="report-row"] .rp-c-img')?.textContent)).toBe("12 · piste 2"));
  });

  test("launching from the report keeps the keyboard focus in it", async () => {
    const t = engine({ sheet: () => sheetOnDemand() }).on("start_analysis", (r) => ({ session: r.session, value: { jobs: [7] } }));
    show(t, { report: true, state: { settings: syntheticSettingsFor("on_demand") } });
    const button = within(await screen.findByTestId("report-check")).getByRole("button", { name: "Lancer le contrôle" });
    act(() => button.focus());
    fireEvent.click(button);
    expect(document.activeElement).toHaveAttribute("data-check-focus");
    // Ce qui prend le focus reste quand l'encart s'en va.
    expect(document.activeElement?.closest('[data-testid="report-check"]')).toBeNull();
  });
});
