// Onglet Manifeste au niveau de l'application (UI.MANIFEST.01, RPT.POS.01, HLS.RECON.07) : à côté de
// Variantes pour un manifeste seul (Alt+2) ; il suit la playlist choisie dans l'arbre ; un message du
// rapport qui porte une ligne de manifeste (« 1080p · ligne 5 ») y mène, onglet et ligne ; avec une
// variante analysée, les messages de ses segments reconstitués portent « R ». L'application suit la
// langue des réglages : anglais ici (aucun réglage lu).
import type { ReportPageRequest, ReportRow, Structure } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { TransportFailure } from "./api/errors";
import { covers } from "./test/covers";
import { FakeTransport } from "./test/fakeTransport";
import { syntheticReadySession, syntheticStructure } from "./test/fixtures/syntheticEngine";
import { syntheticAlignmentPage, syntheticManifestText, syntheticVariantsSummary } from "./test/fixtures/syntheticOtt";
import { syntheticReportRow } from "./test/fixtures/syntheticReport";
import { ottVariant, syntheticOttTree } from "./test/fixtures/syntheticTree";
import { installPanelGeometry } from "./test/panelGeometry";
import { renderWithApp } from "./test/render";
import { playlistKey } from "./components/ManifestView/manifest";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("./video/gl", () => import("./test/fakeGl"));

/** Transport dont les méthodes sans gestionnaire restent sans réponse (vues sans rapport avec le test). */
class QuietTransport extends FakeTransport {
  override async call<M extends Parameters<FakeTransport["call"]>[0]>(
    method: M,
    request: Parameters<FakeTransport["call"]>[1],
  ): ReturnType<FakeTransport["call"]> {
    try {
      return await super.call(method, request as never);
    } catch (e) {
      if (e instanceof TransportFailure && e.kind === "unknown_method") return new Promise(() => undefined);
      throw e;
    }
  }
}

const MASTER = {
  uri: "https://cdn.example/live/master.m3u8",
  lines: [
    { kind: { type: "original" as const, line: 1 }, text: "#EXTM3U", errors: 0, warnings: 0, infos: 0 },
    { kind: { type: "original" as const, line: 2 }, text: "#EXT-X-STREAM-INF:BANDWIDTH=6000000", errors: 0, warnings: 0, infos: 0 },
    { kind: { type: "original" as const, line: 3 }, text: "1080p/index.m3u8", errors: 0, warnings: 0, infos: 0 },
  ],
};

/** Message HLS de manifeste (playlist de la variante 1, ligne 5), ou d'un segment `segment`. */
function hlsRow(seq: number, over: Partial<ReportRow>): ReportRow {
  return syntheticReportRow(seq, {
    family: "hls",
    sub_family: "Playlist",
    indicator: null,
    tr_priority: null,
    frame: null,
    offset: null,
    description: { id: "hls-unknown-tag", params: [["tag", { type: "text", value: "#EXT-X-FOO" }]] },
    ...over,
  });
}

/** Moteur d'un manifeste ouvert (session 1 prête) : arbre, textes, synthèse et rapport donnés. */
function engine(structure: Structure, report: ReportRow[]): QuietTransport {
  const transport = new QuietTransport();
  transport
    .on("structure", (r) => ({ type: "ready", session: r.session, value: structure }))
    .on("session", () => syntheticReadySession(1))
    .on("variants", (r) => ({ type: "ready", session: r.session, value: syntheticVariantsSummary() }))
    .on("segment_alignment", (r) => ({ type: "ready", session: r.session, value: syntheticAlignmentPage() }))
    .on("manifest_text", (r) => ({
      type: "ready",
      session: r.session,
      value: playlistKey(r.playlist) === "master" ? MASTER : syntheticManifestText(),
    }))
    .on("report_counts", (r) => ({
      type: "ready",
      session: r.session,
      value: { errors: report.length, warnings: 0, infos: 0, muted: 0, runs: [0, 1] },
    }))
    .on("report_groups", (r) => ({ type: "ready", session: r.session, value: { groups: [], truncated: false, runs: [0, 1] } }))
    .on("report_page", (r) => ({
      type: "ready",
      session: r.session,
      value: { rows: r.from.type === "row" || r.from.type === "start" ? report : [], total: report.length, first_row: 0, runs: [0, 1] },
    }))
    .on("select_video", (r) => ({ session: r.session, value: null }));
  return transport;
}

let restoreGeometry: () => void = () => undefined;
let restoreHeight: () => void = () => undefined;
beforeEach(() => {
  restoreGeometry = installPanelGeometry();
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  // Listes virtualisées (rapport, texte du manifeste) : 20 lignes visibles.
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? 440 : 0;
    },
  });
  restoreHeight = () => {
    if (saved === undefined) Reflect.deleteProperty(proto, "clientHeight");
    else Object.defineProperty(proto, "clientHeight", saved);
  };
});
afterEach(() => {
  restoreGeometry();
  restoreHeight();
});

const PREFS = { layout: { structure: 20, data: 25, report: 30 }, hidden: { structure: false, data: false, report: false } };
const READY = { connection: "up" as const, sessionId: 1, session: syntheticReadySession(1) };

const tabIds = (): string[] =>
  screen
    .getAllByRole("tab")
    .filter((t) => t.closest(".tabbar") !== null)
    .map((t) => t.id.replace(/^tab-/, ""));
const activeLine = (): HTMLElement | null =>
  document.getElementById(screen.getByTestId("mf-text-area").getAttribute("aria-activedescendant") ?? "");

test("a manifest has Manifeste next to Variantes; it follows the tree, and a report message with a line leads to it", async () => {
  covers("UI.MANIFEST.01", "RPT.POS.01");
  const structure = syntheticOttTree([ottVariant(1), ottVariant(2, { resolution: [1280, 720] })]);
  const report = [hlsRow(10, { manifest: { playlist: { type: "variant", variant: 1 }, line: 5 } }), hlsRow(11, {})];
  renderWithApp(<App />, { transport: engine(structure, report), state: READY, prefs: PREFS });
  await screen.findByTestId("variants-summary");
  expect(tabIds()).toEqual(["variants", "manifest"]);
  // Alt+2 : Manifeste, la playlist maître par défaut (aucune variante analysée).
  fireEvent.keyDown(window, { key: "2", code: "Digit2", altKey: true });
  const view = await screen.findByTestId("manifest-view");
  expect(view).toHaveAttribute("data-playlist", "master");
  await waitFor(() => expect(screen.getAllByTestId("mf-line")).toHaveLength(3));
  // Variante choisie dans l'arbre : la vue la montre.
  const variantRow = screen.getAllByTestId("tree-row").find((r) => r.dataset["node"] === "variant:1");
  if (variantRow === undefined) throw new Error("variante absente de l'arbre");
  fireEvent.click(variantRow);
  await waitFor(() => expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "variant:1"));
  await waitFor(() => expect(screen.getAllByTestId("mf-line")).toHaveLength(14));
  // Retour à Variantes, puis message du rapport à ligne de manifeste : « 1080p · ligne 5 ».
  fireEvent.click(document.getElementById("tab-variants") as HTMLElement);
  await screen.findByTestId("variants-summary");
  fireEvent.click(screen.getByTestId("report-group"));
  const row = await waitFor(() => {
    const r = screen.getAllByTestId("report-row").find((x) => x.dataset["seq"] === "10");
    if (r === undefined) throw new Error("message absent");
    return r;
  });
  const position = within(row).getByTestId("report-pos-manifest");
  // L'application suit la langue des réglages (anglais sans réglage lu, comme ici).
  expect(position).toHaveTextContent("1080p · line 5");
  expect(position).toHaveAttribute("tabindex", "-1");
  // Un message sans position de manifeste n'a pas de lien.
  const other = screen.getAllByTestId("report-row").find((x) => x.dataset["seq"] === "11") as HTMLElement;
  expect(within(other).queryByTestId("report-pos-manifest")).toBeNull();
  // Entrée sur le message (clavier du rapport) : onglet Manifeste, ligne 5 active, focus gardé au rapport.
  const grid = screen.getByTestId("report-table");
  act(() => grid.focus());
  fireEvent.keyDown(grid, { key: "ArrowDown" });
  fireEvent.keyDown(grid, { key: "Enter" });
  await waitFor(() => expect(document.getElementById("tab-manifest")).toHaveAttribute("aria-selected", "true"));
  await waitFor(() => expect(activeLine()).toHaveAttribute("data-line", "5"));
  expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "variant:1");
  expect(grid).toHaveFocus();
  // Le lien fait de même depuis un autre onglet ; le focus revient au rapport, jamais sur body.
  fireEvent.click(document.getElementById("tab-variants") as HTMLElement);
  await screen.findByTestId("variants-summary");
  fireEvent.click(within(screen.getAllByTestId("report-row").find((x) => x.dataset["seq"] === "10") as HTMLElement).getByTestId("report-pos-manifest"));
  await waitFor(() => expect(document.getElementById("tab-manifest")).toHaveAttribute("aria-selected", "true"));
  await waitFor(() => expect(activeLine()).toHaveAttribute("data-line", "5"));
  expect(document.activeElement).not.toBe(document.body);
  expect(screen.getByTestId("report-table")).toHaveFocus();
});

test("with an analyzed variant, Manifeste is Alt+7 and messages of reconstructed segments carry R", async () => {
  covers("HLS.RECON.07", "UI.MANIFEST.01", "RPT.POS.01");
  const structure = syntheticOttTree([
    ottVariant(1, { analyzed: true, reconstructed: 3 }, "ok", syntheticStructure().root.children),
    ottVariant(2, { resolution: [1280, 720] }),
  ]);
  // Rangs 0, 1 et 4 reconstitués (texte synthétique), 2 listé.
  const report = [hlsRow(20, { segment: 0 }), hlsRow(21, { segment: 2 }), hlsRow(22, { segment: 4 }), hlsRow(23, {})];
  const transport = engine(structure, report);
  renderWithApp(<App />, { transport, state: READY, prefs: PREFS });
  // Session prête annoncée : sa première vidéo est sélectionnée.
  await act(async () => {
    transport.emit({ type: "session", session: 1, state: "ready", error: null });
    await Promise.resolve();
  });
  await waitFor(() => expect(tabIds()).toEqual(["video", "syntax", "transport", "bitrate", "timing", "segments", "manifest", "variants"]));
  fireEvent.click(screen.getByTestId("report-group"));
  await waitFor(() => expect(screen.getAllByTestId("report-row")).toHaveLength(4));
  const marked = (seq: number): boolean =>
    within(screen.getAllByTestId("report-row").find((x) => x.dataset["seq"] === String(seq)) as HTMLElement).queryByTestId("report-recon") !== null;
  await waitFor(() => expect(marked(20)).toBe(true));
  expect(marked(22)).toBe(true);
  expect(marked(21)).toBe(false);
  expect(marked(23)).toBe(false);
  const mark = within(screen.getAllByTestId("report-row").find((x) => x.dataset["seq"] === "20") as HTMLElement).getByTestId("report-recon");
  expect(mark).toHaveAccessibleName("reconstructed");
  expect(mark.getAttribute("data-tip")).toContain("reconstructed segment");
  // Alt+7 : Manifeste, la variante analysée par défaut.
  fireEvent.keyDown(window, { key: "7", code: "Digit7", altKey: true });
  await waitFor(() => expect(screen.getByTestId("manifest-view")).toHaveAttribute("data-playlist", "variant:1"));
});

test("a margin counter filters the report on its line, past 20 000 messages of a long live, and the pill removes it", async () => {
  covers("UI.MANIFEST.01", "RPT.POS.01");
  const structure = syntheticOttTree([ottVariant(1), ottVariant(2, { resolution: [1280, 720] })]);
  // Direct surveillé longtemps : 25 000 messages HLS, ceux de la ligne 5 de la variante 1 au-delà
  // des 20 000 premiers (la sélection plafonnée d'avant les manquait).
  const TOTAL = 25_000;
  const at5 = { playlist: { type: "variant" as const, variant: 1 }, line: 5 };
  const onLine = [hlsRow(21_000, { severity: "error", manifest: at5 }), hlsRow(24_500, { severity: "warning", manifest: at5 })];
  const rowAt = (k: number): ReportRow => onLine.find((r) => r.seq === k) ?? hlsRow(k, { severity: "info", manifest: { ...at5, line: 7 } });
  const transport = engine(structure, []);
  transport
    .on("report_counts", (r) => ({
      type: "ready",
      session: r.session,
      value:
        r.filter?.manifest != null
          ? { errors: 1, warnings: 1, infos: 0, muted: 0, runs: [0, 1] }
          : { errors: 1, warnings: 1, infos: TOTAL - 2, muted: 0, runs: [0, 1] },
    }))
    .on("report_page", (r) => {
      const m = r.filter?.manifest;
      if (m != null) {
        const rows = m.line === 5 && playlistKey(m.playlist) === "variant:1" ? onLine : [];
        return { type: "ready", session: r.session, value: { rows, total: rows.length, first_row: 0, runs: [0, 1] } };
      }
      const first = r.from.type === "row" ? r.from.row : 0;
      const rows = Array.from({ length: Math.max(0, Math.min(r.limit, TOTAL - first)) }, (_, i) => rowAt(first + i));
      return { type: "ready", session: r.session, value: { rows, total: TOTAL, first_row: first, runs: [0, 1] } };
    });
  renderWithApp(<App />, { transport, state: READY, prefs: PREFS });
  await screen.findByTestId("variants-summary");
  fireEvent.click(screen.getByTestId("report-group"));
  await waitFor(() => expect(screen.getAllByTestId("report-row").length).toBeGreaterThan(2));
  // Manifeste, playlist de la variante 1 choisie dans l'arbre.
  fireEvent.keyDown(window, { key: "2", code: "Digit2", altKey: true });
  await screen.findByTestId("manifest-view");
  const variantRow = screen.getAllByTestId("tree-row").find((r) => r.dataset["node"] === "variant:1");
  if (variantRow === undefined) throw new Error("variante absente de l'arbre");
  fireEvent.click(variantRow);
  await waitFor(() => expect(screen.getAllByTestId("mf-line")).toHaveLength(14));
  // Clic sur le compteur de la ligne 5 : le moteur filtre le rapport sur la ligne.
  const five = screen.getAllByTestId("mf-line").find((l) => l.dataset["line"] === "5") as HTMLElement;
  fireEvent.click(within(five).getByTestId("mf-count"));
  await waitFor(() => expect(screen.getAllByTestId("report-row").map((r) => r.dataset["seq"])).toEqual(["21000", "24500"]));
  const pages = transport.calls.filter((c) => c.method === "report_page").map((c) => c.request as ReportPageRequest);
  expect(pages.some((p) => p.filter?.manifest?.line === 5 && playlistKey(p.filter.manifest.playlist) === "variant:1")).toBe(true);
  // Aucune lecture plafonnée de la famille HLS par la vue.
  expect(pages.every((p) => p.filter?.manifest != null || p.filter?.families === undefined)).toBe(true);
  expect(screen.queryByTestId("report-empty")).toBeNull();
  expect(screen.getByTestId("report-chip-error")).toHaveTextContent("1");
  // Pastille : « line 5 of 1080p », un seul arrêt de tabulation, nom accessible du retrait.
  const pill = screen.getByTestId("report-line-filter");
  expect(pill).toHaveTextContent("line 5 of 1080p");
  expect(pill).toHaveAccessibleName("Remove the filter “line 5 of 1080p”");
  expect(pill.getAttribute("data-tip")).toContain("Delete");
  // Retirée au clavier : le rapport entier revient, le focus passe à la première pastille de gravité.
  act(() => pill.focus());
  fireEvent.keyDown(pill, { key: "Delete" });
  await waitFor(() => expect(screen.queryByTestId("report-line-filter")).toBeNull());
  expect(screen.getByTestId("report-chip-error")).toHaveFocus();
  await waitFor(() => expect(screen.getAllByTestId("report-row")[0]).toHaveAttribute("data-seq", "0"));
  expect(screen.getByTestId("report-chip-info")).toHaveTextContent("24,998");
});

test("the report filtered on a line names its muted occurrences, as many as the margin counts", async () => {
  covers("UI.MANIFEST.01", "RPT.MUTE.01");
  const structure = syntheticOttTree([ottVariant(1), ottVariant(2, { resolution: [1280, 720] })]);
  // Comme le moteur : la sourdine (clé identifiant et PID, sans ligne) a gardé 1 000 occurrences
  // d'un avertissement ; celles des lignes 5 (une sur deux) et 7 (toutes) sont en sourdine. La marge
  // compte toutes les occurrences, le rapport filtré les enregistrées plus `muted`.
  const at = (line: number) => ({ playlist: { type: "variant" as const, variant: 1 }, line });
  const lineCounts: Record<number, { stored: ReportRow[]; muted: number }> = {
    5: { stored: [hlsRow(400, { severity: "error", manifest: at(5) })], muted: 1 },
    7: { stored: [], muted: 3 },
  };
  const text = syntheticManifestText();
  text.lines = text.lines.map((l) => (l.kind.type === "original" && l.kind.line === 7 ? { ...l, warnings: 3 } : l));
  const transport = engine(structure, []);
  transport
    .on("manifest_text", (r) => ({ type: "ready", session: r.session, value: playlistKey(r.playlist) === "master" ? MASTER : text }))
    .on("report_counts", (r) => {
      const c = r.filter?.manifest != null ? lineCounts[r.filter.manifest.line] : undefined;
      const value =
        c === undefined
          ? { errors: 1, warnings: 999, infos: 0, muted: 4, runs: [0, 1] }
          : {
              errors: c.stored.filter((x) => x.severity === "error").length,
              warnings: c.stored.filter((x) => x.severity === "warning").length,
              infos: 0,
              muted: c.muted,
              runs: [0, 1],
            };
      return { type: "ready", session: r.session, value };
    })
    .on("report_page", (r) => {
      const c = r.filter?.manifest != null ? lineCounts[r.filter.manifest.line] : undefined;
      const rows = c?.stored ?? [];
      return { type: "ready", session: r.session, value: { rows, total: rows.length, first_row: 0, runs: [0, 1] } };
    });
  renderWithApp(<App />, { transport, state: READY, prefs: PREFS });
  await screen.findByTestId("variants-summary");
  fireEvent.click(screen.getByTestId("report-group"));
  fireEvent.keyDown(window, { key: "2", code: "Digit2", altKey: true });
  await screen.findByTestId("manifest-view");
  const variantRow = screen.getAllByTestId("tree-row").find((r) => r.dataset["node"] === "variant:1");
  if (variantRow === undefined) throw new Error("variante absente de l'arbre");
  fireEvent.click(variantRow);
  await waitFor(() => expect(screen.getAllByTestId("mf-line")).toHaveLength(14));
  const lineEl = (n: number): HTMLElement => screen.getAllByTestId("mf-line").find((l) => l.dataset["line"] === String(n)) as HTMLElement;
  // Ligne 5 : la marge dit 2 ; le rapport montre 1 message et 1 en sourdine.
  expect(within(lineEl(5)).getByTestId("mf-count")).toHaveTextContent("2");
  expect(within(lineEl(5)).getByTestId("mf-count").getAttribute("data-tip")).toContain("Muted occurrences included");
  fireEvent.click(within(lineEl(5)).getByTestId("mf-count"));
  await waitFor(() => expect(screen.getAllByTestId("report-row").map((r) => r.dataset["seq"])).toEqual(["400"]));
  expect(screen.getByTestId("report-total")).toHaveTextContent("1 message · 1 muted");
  // Ligne 7 : la marge dit 3, toutes en sourdine ; jamais « aucun message ».
  expect(within(lineEl(7)).getByTestId("mf-count")).toHaveTextContent("3");
  fireEvent.click(within(lineEl(7)).getByTestId("mf-count"));
  const empty = await screen.findByTestId("report-empty");
  await waitFor(() => expect(empty).toHaveTextContent("3 muted occurrences"));
  expect(empty).not.toHaveTextContent("No message");
  expect(screen.getByTestId("report-total")).toHaveTextContent("0 messages · 3 muted");
  expect(screen.getByTestId("report-line-filter")).toHaveTextContent("line 7 of 1080p");
});
