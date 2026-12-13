import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { Structure } from "@contract";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticOpeningSession, syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { syntheticTree } from "../../test/fixtures/syntheticTree";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { AppShell } from "../AppShell/AppShell";
import { ReportTable } from "../ReportTable/ReportTable";
import { StructureTree } from "./StructureTree";
import { useStructure } from "./useStructure";

/** Arbre branché sur sa lecture, comme dans la coque. */
function Harness(): JSX.Element {
  const query = useStructure();
  return <StructureTree query={query} />;
}

const READY = { sessionId: 1, session: syntheticReadySession(1) };

function treeTransport(structure: (session: number) => Structure = () => syntheticTree()): FakeTransport {
  return new FakeTransport()
    .on("structure", (r) => ({ type: "ready", session: r.session, value: structure(r.session) }))
    .on("select_video", (r) => ({ session: r.session, value: null }));
}

const rows = (): HTMLElement[] => screen.getAllByTestId("tree-row");
const row = (node: string): HTMLElement => {
  const r = rows().find((el) => el.dataset["node"] === node);
  if (r === undefined) throw new Error(`ligne ${node} absente`);
  return r;
};
const structureCalls = (t: FakeTransport): number => t.calls.filter((c) => c.method === "structure").length;

describe("structure tree", () => {
  test("rows show the engine nodes with their pids, pcr carriers, greyed streams and leds", async () => {
    renderWithApp(<Harness />, { transport: treeTransport(), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(9));
    // Ordre du moteur ; la ligne du PCR dédié suit les flux de son programme.
    expect(rows().map((r) => r.dataset["node"])).toEqual([
      "ts",
      "pat",
      "prog:1",
      "pid:256",
      "pid:257",
      "pid:500",
      "prog:1/pcr",
      "prog:2",
      "pid:513",
    ]);
    const label = (node: string): string => within(row(node)).getByTestId("tree-label").textContent ?? "";
    const hex = (node: string): string => within(row(node)).getByTestId("tree-pid-hex").textContent ?? "";
    const dec = (node: string): string => within(row(node)).getByTestId("tree-pid-dec").textContent ?? "";
    expect(label("ts")).toBe("Transport Stream");
    expect(label("prog:1")).toBe("Programme 1 «\u00a0Synthétique\u00a0»");
    expect(label("prog:2")).toBe("Programme 2");
    expect(label("pid:256")).toBe("Vidéo H.264");
    expect(label("pid:257")).toBe("Audio MPEG audio");
    expect(label("pid:500")).toBe("SCTE-35 — non analysé");
    expect([hex("pat"), dec("pat")]).toEqual(["0x0000", "0"]);
    expect([hex("prog:1"), dec("prog:1")]).toEqual(["0x1000", "4096"]);
    expect([hex("pid:500"), dec("pid:500")]).toEqual(["0x01F4", "500"]);
    expect([hex("prog:1/pcr"), dec("prog:1/pcr")]).toEqual(["0x01FF", "511"]);
    // PCR : badge sur le PID dédié et sur le flux qui le porte, pas ailleurs.
    const badged = rows().filter((r) => within(r).queryByTestId("tree-pcr") !== null).map((r) => r.dataset["node"]);
    expect(badged).toEqual(["prog:1/pcr", "pid:513"]);
    expect(within(row("prog:1")).getByTestId("tree-info").textContent).toContain("PCR_PID 0x01FF");
    // Flux non analysé : grisé ; LED éteinte sans message.
    expect(row("pid:500")).toHaveClass("st-na");
    expect(row("pid:500")).toHaveAttribute("data-led", "off");
    expect(row("pid:256")).not.toHaveClass("st-na");
    // LED de l'état agrégé du moteur.
    expect(row("pid:257")).toHaveAttribute("data-led", "err");
    expect(row("prog:1")).toHaveAttribute("data-led", "err");
    expect(row("ts")).toHaveAttribute("data-led", "err");
    expect(row("pid:513")).toHaveAttribute("data-led", "ok");
    expect(row("pid:257").getAttribute("data-tip")).toBe("2 erreurs");
    expect(screen.getByTestId("tree-footer").textContent).toBe("2 programmes · 4 flux élémentaires · 1 table");
  });

  test("hex option applies to tree pids", async () => {
    covers("SET.DISPLAY.01");
    const settings = syntheticSettings();
    const { store } = renderWithApp(<Harness />, {
      transport: treeTransport(),
      state: { ...READY, settings: { ...settings, ui: { ...settings.ui, hex_uppercase: false } } },
    });
    await waitFor(() => expect(within(row("pid:500")).getByTestId("tree-pid-hex")).toHaveTextContent("0x01f4"));
    expect(within(row("prog:1/pcr")).getByTestId("tree-pid-hex")).toHaveTextContent("0x01ff");
    expect(within(row("prog:1")).getByTestId("tree-info").textContent).toContain("PCR_PID 0x01ff");
    act(() => store.setState({ settings }));
    expect(within(row("pid:500")).getByTestId("tree-pid-hex")).toHaveTextContent("0x01F4");
    expect(within(row("prog:1/pcr")).getByTestId("tree-pid-hex")).toHaveTextContent("0x01FF");
  });

  test("structure is reloaded only when the generation differs", async () => {
    let generation = 4;
    const transport = treeTransport(() => syntheticTree(generation));
    const { store } = renderWithApp(<Harness />, { transport, state: { ...READY, generation: 4 } });
    await waitFor(() => expect(rows()).toHaveLength(9));
    expect(structureCalls(transport)).toBe(1);
    // Même génération : rien n'est relu.
    act(() => transport.emit({ type: "structure_changed", session: 1, generation: 4 }));
    expect(store.getState().generation).toBe(4);
    expect(structureCalls(transport)).toBe(1);
    // Génération plus petite (elle boucle) : différente, donc relue.
    generation = 0;
    act(() => transport.emit({ type: "structure_changed", session: 1, generation: 0 }));
    await waitFor(() => expect(structureCalls(transport)).toBe(2));
    // Événement d'une autre session : ignoré.
    act(() => transport.emit({ type: "structure_changed", session: 9, generation: 12 }));
    expect(structureCalls(transport)).toBe(2);
  });

  test("tree states are reread when the report counts change", async () => {
    const transport = treeTransport();
    renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(structureCalls(transport)).toBe(1));
    act(() =>
      transport.emit({
        type: "report_counts",
        session: 1,
        counts: { errors: 3, warnings: 0, infos: 0, muted: 0, runs: [1] },
      }),
    );
    await waitFor(() => expect(structureCalls(transport)).toBe(2));
  });

  test("aggregated state note appears while a text search is active", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    renderWithApp(
      <>
        <Harness />
        <ReportTable />
      </>,
      { transport: treeTransport(), state: READY },
    );
    await waitFor(() => expect(rows()).toHaveLength(9));
    expect(screen.queryByTestId("tree-search-note")).toBeNull();
    fireEvent.change(screen.getByTestId("report-search"), { target: { value: "continuity" } });
    expect(await screen.findByTestId("tree-search-note")).toHaveTextContent("L’état des nœuds ignore la recherche du rapport");
    // Des espaces seuls ne sont pas une recherche.
    fireEvent.change(screen.getByTestId("report-search"), { target: { value: "   " } });
    await waitFor(() => expect(screen.queryByTestId("tree-search-note")).toBeNull());
    error.mockRestore();
  });

  test("keyboard moves the active row and enter selects the stream with one tab stop", async () => {
    const { store } = renderWithApp(<Harness />, { transport: treeTransport(), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(9));
    const tree = screen.getByRole("tree");
    expect(tree).toHaveAttribute("tabindex", "0");
    expect(rows().every((r) => !r.hasAttribute("tabindex"))).toBe(true);
    tree.focus();
    const active = (): string | undefined =>
      rows().find((r) => r.id === tree.getAttribute("aria-activedescendant"))?.dataset["node"];
    expect(active()).toBe("ts");
    fireEvent.keyDown(tree, { key: "End" });
    expect(active()).toBe("pid:513");
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(store.getState().selection).toEqual({ pid: 0x0201, video: null });
    expect(row("pid:513")).toHaveAttribute("aria-selected", "true");
    // Gauche : parent ; gauche encore : repli du programme ; droite : dépli.
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(active()).toBe("prog:2");
    fireEvent.keyDown(tree, { key: "ArrowLeft" });
    expect(row("prog:2")).toHaveAttribute("aria-expanded", "false");
    expect(rows().some((r) => r.dataset["node"] === "pid:513")).toBe(false);
    fireEvent.keyDown(tree, { key: "ArrowRight" });
    expect(row("prog:2")).toHaveAttribute("aria-expanded", "true");
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    expect(active()).toBe("prog:1/pcr");
    // Clic sur la vidéo : sélection de la piste et image 0 courante.
    fireEvent.click(row("pid:256"));
    expect(store.getState().selection).toEqual({ pid: 0x0100, video: 0x0100 });
    expect(store.getState().current).toEqual({ video: 0x0100, presIdx: 0 });
  });

  test("a failed structure read is shown in the panel and can be retried", async () => {
    let fail = true;
    const transport = new FakeTransport().on("structure", (r) =>
      fail ? { type: "io", kind: "other" } : { type: "ready", session: r.session, value: syntheticTree() },
    );
    renderWithApp(<Harness />, { transport, state: READY });
    const retry = await screen.findByRole("button", { name: "Réessayer" });
    expect(screen.queryByTestId("tree-row")).toBeNull();
    expect(screen.queryByText("Aucun fichier ouvert")).toBeNull();
    fail = false;
    fireEvent.click(retry);
    await waitFor(() => expect(rows()).toHaveLength(9));
  });

  test("an opening file shows the tree as loading, never as no file", () => {
    renderWithApp(<Harness />, {
      transport: treeTransport(),
      state: { sessionId: 2, session: syntheticOpeningSession(2) },
    });
    expect(screen.getByRole("status")).toHaveTextContent("Chargement en cours…");
    expect(screen.queryByText("Aucun fichier ouvert")).toBeNull();
  });

  test("a structure reply of a replaced session is never shown", async () => {
    let release: (() => void) | null = null;
    const transport = new FakeTransport().on("structure", (r) =>
      r.session === 1
        ? new Promise((resolve) => {
            release = () => resolve({ type: "ready", session: 1, value: syntheticTree() });
          })
        : { type: "ready", session: r.session, value: { generation: 1, root: { ...syntheticTree().root, children: [] } } },
    );
    const { store } = renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(release).not.toBeNull());
    act(() => store.setState({ sessionId: 2, session: syntheticReadySession(2) }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    act(() => release?.());
    await act(async () => Promise.resolve());
    expect(rows()).toHaveLength(1);
  });
});

describe("structure rail", () => {
  let restoreGeometry: () => void = () => undefined;
  beforeEach(() => {
    restoreGeometry = installPanelGeometry();
  });
  afterEach(() => restoreGeometry());

  test("collapsed tree becomes a rail and an icon selects its stream", async () => {
    covers("STRUCT.TREE.08");
    // jsdom n'a pas WebGL2 : la vue Vidéo le signale (journal attendu).
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const { store } = renderWithApp(<AppShell />, {
      transport: treeTransport(),
      prefs: { hidden: { structure: false, data: true, report: true } },
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(9));
    fireEvent.click(screen.getByRole("button", { name: "Masquer" }));
    expect(screen.queryByTestId("panel-structure")).toBeNull();
    const rail = screen.getByTestId("rail-structure");
    const icons = within(rail).getAllByTestId("rail-stream");
    expect(icons.map((b) => b.dataset["pid"])).toEqual(["256", "257", "500", "513"]);
    // Une seule icône atteignable à la tabulation.
    expect(icons.filter((b) => b.tabIndex === 0)).toHaveLength(1);
    fireEvent.click(icons[1] as HTMLElement);
    expect(store.getState().selection).toEqual({ pid: 0x0101, video: null });
    expect(icons[1]).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(icons[0] as HTMLElement);
    expect(store.getState().selection).toEqual({ pid: 0x0100, video: 0x0100 });
    expect(store.getState().current).toEqual({ video: 0x0100, presIdx: 0 });
    // LED de l'état agrégé sur l'icône du flux en erreur.
    expect(within(icons[1] as HTMLElement).getByRole("img")).toHaveAttribute("data-state", "err");
    // Le bouton du rail déplie l'arbre.
    fireEvent.click(within(rail).getByRole("button", { name: "Afficher le panneau Structure" }));
    expect(screen.getByTestId("panel-structure")).toBeInTheDocument();
    error.mockRestore();
  });
});
