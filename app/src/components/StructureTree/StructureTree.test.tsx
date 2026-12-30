import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { JobInfo, Structure, StructureNode, VideoCheck, VideoSheet } from "@contract";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticJob, syntheticOpeningSession, syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { ottVariant, syntheticCmafTree, syntheticMp4Tree, syntheticOttTree, syntheticTree } from "../../test/fixtures/syntheticTree";
import { sheetHdr10 } from "../../test/fixtures/engineSheets";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { AppShell } from "../AppShell/AppShell";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { ReportTable } from "../ReportTable/ReportTable";
import { StructureTree } from "./StructureTree";
import { useStructure } from "./useStructure";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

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
/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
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
    expect(label("pid:257")).toBe("Audio MPEG");
    // Transport seul (dit par le moteur) : libellé générique, mention sur la ligne d'information.
    expect(label("pid:500")).toBe("SCTE-35");
    expect(within(row("pid:500")).getByTestId("tree-info").textContent).toBe("non analysé · stream_type 0x86");
    expect([hex("pat"), dec("pat")]).toEqual(["0x0000", "0"]);
    expect([hex("prog:1"), dec("prog:1")]).toEqual(["0x1000", "4096"]);
    expect([hex("pid:500"), dec("pid:500")]).toEqual(["0x01F4", "500"]);
    expect([hex("prog:1/pcr"), dec("prog:1/pcr")]).toEqual(["0x01FF", "511"]);
    // PCR : badge sur le PID dédié et sur le flux qui le porte, pas ailleurs.
    const badged = rows().filter((r) => within(r).queryByTestId("tree-pcr") !== null).map((r) => r.dataset["node"]);
    expect(badged).toEqual(["prog:1/pcr", "pid:513"]);
    expect(within(row("prog:1")).getByTestId("tree-info").textContent).toContain("PCR_PID 0x01FF");
    // Flux non analysé : grisé, mais la LED reste celle du moteur.
    expect(row("pid:500")).toHaveClass("st-na");
    expect(row("pid:500")).toHaveAttribute("data-led", "ok");
    expect(row("pid:256")).not.toHaveClass("st-na");
    expect(row("pid:257")).not.toHaveClass("st-na");
    // LED de l'état agrégé du moteur.
    expect(row("pid:257")).toHaveAttribute("data-led", "err");
    expect(row("prog:1")).toHaveAttribute("data-led", "err");
    expect(row("ts")).toHaveAttribute("data-led", "err");
    expect(row("pid:513")).toHaveAttribute("data-led", "ok");
    expect(row("pid:257").getAttribute("data-tip")).toBe("2 erreurs");
    // Flux porteur du PCR : la mention exacte suit le résumé dans la même infobulle.
    expect(row("pid:513").getAttribute("data-tip")).toBe(
      "Aucun message — Ce flux porte le PCR du programme (PCR_PID dans la PMT)",
    );
    expect(screen.getByTestId("tree-footer").textContent).toBe("2 programmes · 4 flux élémentaires · 1 table");
  });

  test("a pcr on the pmt pid or on another programme stream adds no row", async () => {
    // PCR_PID = PID de la PMT : badge sur le programme, pas de PMT en double.
    const first = renderWithApp(<Harness />, { transport: treeTransport(() => syntheticTree(1, 0x1000)), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(8));
    expect(rows().filter((r) => r.dataset["pid"] === "4096")).toHaveLength(1);
    expect(within(row("prog:1")).getByTestId("tree-pcr")).toHaveTextContent("PCR");
    // Une seule infobulle par ligne, qui dit aussi la place du PCR.
    expect(within(row("prog:1")).getByTestId("tree-pcr")).not.toHaveAttribute("data-tip");
    expect(row("prog:1").getAttribute("data-tip")).toContain("PID de sa PMT");
    first.unmount();
    // PCR_PID = flux 0x0201 du programme 2 : dit sur la ligne du programme 1, sans ligne ajoutée.
    renderWithApp(<Harness />, { transport: treeTransport(() => syntheticTree(1, 0x0201)), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(8));
    expect(rows().filter((r) => r.dataset["pid"] === "513")).toHaveLength(1);
    expect(within(row("prog:1")).getByTestId("tree-info").textContent).toContain("PCR_PID 0x0201, flux du programme 2");
    expect(within(row("prog:1")).queryByTestId("tree-pcr")).toBeNull();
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
    // Lignes montées par une réponse arrivée hors de `act` : leur abonnement au store (effet passif
    // de `useSyncExternalStore`) peut n'être posé qu'après ; le changement est alors rendu juste
    // après, d'où l'attente.
    await waitFor(() => expect(within(row("pid:500")).getByTestId("tree-pid-hex")).toHaveTextContent("0x01F4"));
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

  test("a read in flight finishes before the tree is reread once", async () => {
    const pending: (() => void)[] = [];
    const transport = new FakeTransport().on(
      "structure",
      (r) =>
        new Promise((resolve) => {
          pending.push(() => resolve({ type: "ready", session: r.session, value: syntheticTree() }));
        }),
    );
    renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(pending).toHaveLength(1));
    const counts = (errors: number) => ({
      type: "report_counts" as const,
      session: 1,
      counts: { errors, warnings: 0, infos: 0, muted: 0, runs: [1] },
    });
    // Deux changements pendant la lecture : elle n'est pas abandonnée, aucune autre n'est lancée.
    act(() => transport.emit(counts(1)));
    act(() => transport.emit(counts(2)));
    expect(structureCalls(transport)).toBe(1);
    act(() => pending[0]?.());
    await waitFor(() => expect(rows()).toHaveLength(9));
    // Puis une seule relecture, pour la dernière version.
    await waitFor(() => expect(structureCalls(transport)).toBe(2));
    act(() => pending[1]?.());
    await act(async () => Promise.resolve());
    expect(structureCalls(transport)).toBe(2);
  });

  test("tree is reread after a resync and not again when the store learns its generation", async () => {
    const transport = treeTransport(() => syntheticTree(6));
    const { store } = renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(9));
    expect(structureCalls(transport)).toBe(1);
    // Le store apprend la génération de l'arbre déjà affiché (ouverture) : pas de seconde lecture.
    act(() => store.setState({ generation: 6 }));
    await act(async () => Promise.resolve());
    expect(structureCalls(transport)).toBe(1);
    act(() => transport.emit({ type: "resync" }));
    await waitFor(() => expect(structureCalls(transport)).toBe(2));
  });

  test("a stale tree of the next session is reread even at a generation seen before", async () => {
    // Session 1 : arbre de génération 1 alors que le store est à 3 ⇒ relu (génération 1 « vue »),
    // puis 3. Session 2 : même suite ; sa génération 1 périmée doit être relue aussi.
    const gen: Record<number, number> = { 1: 1, 2: 1 };
    const transport = treeTransport((session) => syntheticTree(gen[session] ?? 0));
    const calls = (session: number): number =>
      transport.calls.filter((c) => c.method === "structure" && (c.request as { session: number }).session === session).length;
    const { store } = renderWithApp(<Harness />, { transport, state: { ...READY, generation: null } });
    await waitFor(() => expect(calls(1)).toBe(1));
    await act(async () => Promise.resolve());
    gen[1] = 3;
    act(() => store.setState({ generation: 3 }));
    await waitFor(() => expect(calls(1)).toBe(2));
    act(() => store.setState({ sessionId: 2, session: syntheticReadySession(2), generation: null }));
    await waitFor(() => expect(calls(2)).toBe(1));
    await act(async () => Promise.resolve());
    gen[2] = 3;
    act(() => store.setState({ generation: 3 }));
    await waitFor(() => expect(calls(2)).toBe(2));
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
  });

  test("keyboard moves the active row and enter selects the stream with one tab stop", async () => {
    const { store } = renderWithApp(<Harness />, { transport: treeTransport(), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(9));
    const tree = screen.getByRole("tree");
    expect(tree).toHaveAttribute("tabindex", "0");
    expect(rows().every((r) => !r.hasAttribute("tabindex"))).toBe(true);
    act(() => tree.focus());
    const active = (): string | undefined =>
      rows().find((r) => r.id === tree.getAttribute("aria-activedescendant"))?.dataset["node"];
    expect(active()).toBe("ts");
    // Ligne active décrite (messages) et visible tant que l'arbre a le focus.
    const desc = screen.getByTestId("tree-active-desc");
    expect(desc).toBeVisible();
    expect(row("ts")).toHaveAttribute("aria-describedby", desc.id);
    expect(desc).toHaveTextContent("État agrégé des nœuds enfants");
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    expect(active()).toBe("pid:257");
    expect(desc).toHaveTextContent("2 erreurs");
    expect(row("ts")).not.toHaveAttribute("aria-describedby");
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
    const { store } = renderWithApp(<OpenFlowProvider><SettingsFlowProvider><AppShell /></SettingsFlowProvider></OpenFlowProvider>, {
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
    // LED de l'état agrégé et résumé des messages sur l'icône du flux en erreur, comme l'arbre.
    expect(within(icons[1] as HTMLElement).getByRole("img")).toHaveAttribute("data-state", "err");
    expect(icons[1]?.getAttribute("data-tip")).toBe("Audio MPEG · 0x0101 — 2 erreurs");
    expect(icons[2]?.getAttribute("data-tip")).toBe("SCTE-35 · 0x01F4 — Aucun message · non analysé");
    // Le bouton du rail déplie l'arbre.
    fireEvent.click(within(rail).getByRole("button", { name: "Afficher le panneau Structure" }));
    expect(screen.getByTestId("panel-structure")).toBeInTheDocument();
  });
});

describe("state of a video not checked", () => {
  let restoreGeometry: () => void;
  beforeEach(() => {
    restoreGeometry = installPanelGeometry();
  });
  afterEach(() => restoreGeometry());

  test("a video without message is green only once its check is done", async () => {
    covers("STRUCT.TREE.08", "UI.CONF.STATUS.01");
    // Sans les fautes du flux audio : le programme et le TS seraient verts aussi.
    const clean = (): Structure => {
      const s = syntheticTree();
      const heal = (x: StructureNode): StructureNode => ({ ...x, state: "ok", errors: 0, warnings: 0, children: x.children.map(heal) });
      return { ...s, root: heal(s.root) };
    };
    for (const [pass, led, said] of [
      [{ type: "off" }, "off", "Conformité vidéo : pas contrôlée"],
      [{ type: "running", percent: 3 }, "run", "Conformité vidéo : contrôle en cours"],
      [{ type: "cancelled", percent: 3 }, "off", "Conformité vidéo : contrôle interrompu"],
      [{ type: "done" }, "ok", null],
    ] as const) {
      const transport = treeTransport(clean)
        .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: { video: r.video, sequences: [{ index: 0, first: 0, last: 24 }], truncated: false } }))
        .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: { ...sheetHdr10(), video: r.video, pass } }));
      const view = renderWithApp(<OpenFlowProvider><SettingsFlowProvider><AppShell /></SettingsFlowProvider></OpenFlowProvider>, {
        transport,
        prefs: { hidden: { structure: false, data: true, report: true } },
        state: READY,
      });
      await waitFor(() => expect(rows()).toHaveLength(9));
      await waitFor(() => expect(row("pid:256")).toHaveAttribute("data-led", led));
      for (const node of ["prog:1", "ts"]) expect(row(node), node).toHaveAttribute("data-led", led);
      expect(row("pid:257")).toHaveAttribute("data-led", "ok");
      if (said !== null) expect(plain(row("pid:256").getAttribute("data-tip"))).toContain(said);
      fireEvent.click(screen.getByRole("button", { name: "Masquer" }));
      const icon = within(screen.getByTestId("rail-structure")).getAllByTestId("rail-stream")[0] as HTMLElement;
      expect(icon.querySelector(".led")).toHaveAttribute("data-state", led);
      if (said !== null) expect(plain(icon.getAttribute("data-tip"))).toContain(said);
      view.unmount();
    }
  });

  /** Deux programmes, chacun sa vidéo (256 : la courante), et une vidéo que le moteur n'indexe pas (500). */
  const twoVideos = (): Structure => {
    const s = syntheticTree();
    const change = (x: StructureNode): StructureNode => {
      const kind =
        x.kind.type === "stream" && x.id === "pid:513"
          ? { ...x.kind, kind: { type: "video" as const }, codec: "h264" as const, video: 0x0201, analysis: "indexed" as const }
          : x.kind.type === "stream" && x.id === "pid:500"
            ? { ...x.kind, kind: { type: "video" as const } }
            : x.kind;
      return { ...x, kind, state: "ok", errors: 0, warnings: 0, children: x.children.map(change) };
    };
    return { ...s, root: change(s.root) };
  };

  async function twoPrograms(sheet: Partial<VideoSheet>, job: JobInfo["state"] | null, checks?: VideoCheck[]) {
    const transport = treeTransport(twoVideos)
      .on("video_sequences", (r) => ({ type: "ready", session: r.session, value: { video: r.video, sequences: [{ index: 0, first: 0, last: 24 }], truncated: false } }))
      .on("video_sheet", (r) => ({ type: "ready", session: r.session, value: { ...sheetHdr10(), ...sheet, video: r.video } }));
    if (checks !== undefined) transport.on("analyses", (r) => ({ session: r.session, value: { analyses: [], videos: checks } }));
    const view = renderWithApp(<OpenFlowProvider><SettingsFlowProvider><AppShell /></SettingsFlowProvider></OpenFlowProvider>, {
      transport,
      prefs: { hidden: { structure: false, data: true, report: true } },
      state: { ...READY, jobs: job === null ? {} : { 7: { ...syntheticJob(7, job), kind: "syntax_check" } } },
    });
    await waitFor(() => expect(transport.calls.some((c) => c.method === "video_sheet")).toBe(true));
    // Fiche lue : la barre d'état la résume.
    await screen.findByTestId("status-conformance");
    return view;
  }
  const state = (node: string): [string | undefined, string] => [row(node).dataset["led"], plain(row(node).getAttribute("data-tip"))];

  test("a video that is not the current one is never green, its check judged or not", async () => {
    covers("STRUCT.TREE.08", "UI.CONF.STATUS.01");
    for (const [sheet, job, led, said] of [
      // Passe de syntaxe seule : la fiche courante dit qu'aucune conformité n'est contrôlée.
      [{ pass: { type: "off" }, wait: "conformance_off" }, "done", "off", "pas contrôlée"],
      [{ pass: { type: "off" }, wait: "conformance_off" }, "running", "off", "pas contrôlée"],
      [{ pass: { type: "waiting" } }, "pending", "run", "contrôle en attente"],
      [{ pass: { type: "running", percent: 3 } }, "running", "run", "contrôle en cours"],
      [{ pass: { type: "cancelled", percent: 3 } }, "cancelled", "off", "contrôle interrompu"],
      [{ pass: { type: "failed", percent: 3 } }, "failed", "off", "contrôle en échec"],
      [{ pass: { type: "done" } }, "done", "off", "contrôle fini, résultat donné quand la vidéo est sélectionnée"],
    ] as [Partial<VideoSheet>, JobInfo["state"], string, string][]) {
      const view = await twoPrograms(sheet, job);
      for (const node of ["pid:513", "prog:2"]) {
        await waitFor(() => expect(state(node), `${node} ${said}`).toEqual([led, expect.stringContaining(`Conformité vidéo : ${said}`)]));
      }
      expect(state("ts")[0]).not.toBe("ok");
      // La courante, elle, est verte une fois jugée, et seulement là.
      expect(state("pid:256")[0]).toBe(sheet.pass?.type === "done" ? "ok" : led);
      fireEvent.click(screen.getByRole("button", { name: "Masquer" }));
      const icons = within(screen.getByTestId("rail-structure")).getAllByTestId("rail-stream");
      const other = icons.find((x) => x.dataset["pid"] === "513") as HTMLElement;
      expect(other.querySelector(".led")).toHaveAttribute("data-state", led);
      expect(plain(other.getAttribute("data-tip"))).toContain(said);
      view.unmount();
    }
  });

  test("a clean video is green without being selected, and so is the node above", async () => {
    covers("STRUCT.TREE.08", "UI.CONF.STATUS.01");
    const done: VideoCheck = { video: 0x0201, pass: { type: "done" }, unjudged: [] };
    for (const [check, led, said] of [
      [done, "ok", "Aucun"],
      [{ ...done, unjudged: [{ rule: "vid-level-rate", why: "damaged", partial: true }] }, "info", "1 règle non jugée (perte dans le flux)"],
      [{ video: 0x0201, pass: { type: "off" }, wait: "no_rule" }, "off", "pas contrôlée"],
    ] as [VideoCheck, string, string][]) {
      const view = await twoPrograms({ pass: { type: "done" } }, "done", [{ ...done, video: 256 }, check]);
      for (const node of ["pid:513", "prog:2"]) await waitFor(() => expect(state(node)).toEqual([led, expect.stringContaining(said)]));
      expect(state("pid:256")[0]).toBe("ok");
      view.unmount();
    }
  });

  test("a check that is done but judged nothing is not green, and says why", async () => {
    covers("STRUCT.TREE.08", "UI.CONF.STATUS.01");
    const rowsAs = (verdict: VideoSheet["rows"][number]["verdict"]): VideoSheet["rows"] => sheetHdr10().rows.map((r) => ({ ...r, verdict }));
    for (const [sheet, said] of [
      [{ rows: rowsAs("not_applicable") }, "séquence non jugée"],
      [{ rows: [], facts: "unread" }, "paramètres illisibles"],
      [{ rows: rowsAs("error") }, "faute de syntaxe"],
    ] as [Partial<VideoSheet>, string][]) {
      const view = await twoPrograms({ pass: { type: "done" }, errors: 0, warnings: 0, ...sheet }, "done");
      for (const node of ["pid:256", "prog:1", "ts"]) {
        await waitFor(() => expect(state(node), `${node} ${said}`).toEqual(["off", expect.stringContaining(`Conformité vidéo : ${said}`)]));
      }
      view.unmount();
    }
  });

  test("the current video is not green before its sheet is read, nor when it cannot be", async () => {
    covers("STRUCT.TREE.08", "UI.CONF.STATUS.01");
    for (const [sequences, led, said] of [
      [null, "run", "contrôle fini, résultat en cours de lecture"],
      [[], "off", "paramètres illisibles"],
    ] as const) {
      const transport = treeTransport(twoVideos).on("video_sequences", (r) =>
        sequences === null
          ? (new Promise(() => undefined) as never)
          : { type: "ready", session: r.session, value: { video: r.video, sequences: [], truncated: false } },
      );
      const view = renderWithApp(<OpenFlowProvider><SettingsFlowProvider><AppShell /></SettingsFlowProvider></OpenFlowProvider>, {
        transport,
        prefs: { hidden: { structure: false, data: true, report: true } },
        state: { ...READY, index: syntheticReadySession(1).file?.index ?? null, jobs: { 7: { ...syntheticJob(7, "done"), kind: "syntax_check" } } },
      });
      await waitFor(() => expect(rows()).toHaveLength(9));
      await waitFor(() => expect(state("pid:256")).toEqual([led, expect.stringContaining(said)]));
      view.unmount();
    }
  });

  test("a video stream that the engine does not read is not green", async () => {
    covers("STRUCT.TREE.08");
    await twoPrograms({ pass: { type: "done" } }, "done");
    await waitFor(() => expect(state("pid:256")[0]).toBe("ok"));
    expect(state("pid:500")).toEqual(["off", expect.stringContaining("Conformité vidéo : pas contrôlée")]);
    expect(state("prog:1")[0]).toBe("off");
  });
});

describe("OTT nodes", () => {
  const ott = (structure: Structure): FakeTransport =>
    new FakeTransport()
      .on("structure", (r) => ({
        type: "ready",
        session: r.session,
        value: structure,
      }))
      .on("analyze_variant", () => 2)
      .on("select_video", (r) => ({ session: r.session, value: null }));
  const label = (node: string): string =>
    within(row(node)).getByTestId("tree-label").textContent ?? "";

  test("a variant is labelled with its resolution, bitrate and codecs", async () => {
    covers("UI.OTT.TREE.01");
    renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([
          ottVariant(1),
          ottVariant(2, { resolution: null, bandwidth: 800_000, codecs: null }),
          ottVariant(3, { resolution: null, bandwidth: null, codecs: null }),
        ]),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(5));
    expect(label("variant:1")).toBe("1080p · 6 Mb/s · avc1.640028");
    expect(label("variant:2")).toBe("800 kb/s");
    expect(label("variant:3")).toBe("Variante 3");
    expect(label("rendition:0")).toBe("Audio fra · aud");
    expect(within(row("variant:1")).getByTestId("tree-info").textContent).toBe("1\u00a0min listée");
    expect(screen.getByTestId("tree-footer")).toHaveTextContent(
      "3 variantes · 1 rendu",
    );
  });

  test("an MPD shows its Periods, AdaptationSets and Representations by their element names", async () => {
    const node = (id: string, kind: StructureNode["kind"], children: StructureNode[] = []): StructureNode => ({
      id, kind, state: "ok", errors: 0, warnings: 0, children,
    });
    const set = { type: "adaptation_set", period: 0, codecs: null, addressing: null, lang: null, protected: false } as const;
    const tree: Structure = {
      generation: 1,
      root: node("manifest", { type: "manifest", format: "dash", live: false, encrypted: false, periods: 1 }, [
        node("period:0", { type: "period", period: 0, id: null, start_s: 0, duration_s: 12 }, [
          node("aset:0:0", { ...set, aset: 0, content: "video" }, [ottVariant(0)]),
          node("aset:0:1", { ...set, aset: 1, content: "text" }, [
            node("rep:0:1:0", { type: "dash_representation", period: 0, aset: 1, rep_id: "st", bandwidth: null, codecs: null }),
          ]),
          node("events:0:0", { type: "event_stream", period: 0, stream: 0, scheme: null, events: 2 }),
        ]),
      ]),
    };
    renderWithApp(<Harness />, { transport: ott(tree), state: READY });
    await waitFor(() => expect(rows().length).toBeGreaterThan(1));
    expect(label("manifest")).toMatch(/^DASH/);
    expect(label("period:0")).toBe("Period[0]");
    expect(label("aset:0:0")).toBe("AdaptationSet[0] · vidéo");
    expect(label("rep:0:1:0")).toBe("st");
    expect(label("events:0:0")).toBe("EventStream[0]");
  });

  test("a variant tells its listed and reconstructed durations, or its reconstructed segment count while unmeasured", async () => {
    covers("UI.OTT.TREE.01", "HLS.RECON.07");
    renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([
          ottVariant(1, { reconstructed: 45, reconstructed_s: 270 }),
          ottVariant(2, { reconstructed: 45 }),
          ottVariant(3, { reconstructed: 1 }),
          ottVariant(4, { reconstructed: 0 }),
        ]),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(6));
    const info = (n: number): string | null => within(row(`variant:${n}`)).getByTestId("tree-info").textContent;
    // Durée mesurée : « 1 min listée + 4 min 30 reconstituées » ; pas encore mesurée (le cas de M8a) :
    // le nombre de segments, au pluriel de Fluent ; jamais une estimation.
    expect(info(1)).toBe("1\u00a0min listée + 4\u00a0min\u00a030 reconstituées");
    expect(info(2)).toBe("1\u00a0min listée + 45 segments reconstitués");
    expect(info(3)).toBe("1\u00a0min listée + 1 segment reconstitué");
    expect(info(4)).toBe("1\u00a0min listée");
  });

  /**
   * Moteur d'une analyse de variante qui suit le contrat : `analyze_variant` rend tout de suite la
   * session 2, qui reste `opening` (arbre du manifeste sans variante analysée) jusqu'à `finish()`.
   */
  function variantEngine() {
    let phase: "opening" | "ready" = "opening";
    const transport = new FakeTransport()
      .on("structure", (r) => ({
        type: "ready",
        session: r.session,
        value: syntheticOttTree([
          ottVariant(1, { analyzed: r.session === 2 && phase === "ready" }),
          ottVariant(2),
        ]),
      }))
      .on("analyze_variant", () => 2)
      .on("session", () => (phase === "ready" ? syntheticReadySession(2) : syntheticOpeningSession(2)))
      .on("select_video", (r) => ({ session: r.session, value: null }))
      .on("close", () => null)
      .on("open_url", () => 3);
    const calls = (m: string): unknown[] => transport.calls.filter((c) => c.method === m).map((c) => c.request);
    return {
      transport,
      calls,
      begin: async () => {
        await act(async () => {
          transport.emit({ type: "session", session: 2, state: "opening", error: null });
          await Promise.resolve();
        });
      },
      finish: async () => {
        phase = "ready";
        await act(async () => {
          transport.emit({ type: "session", session: 2, state: "ready", error: null });
          await Promise.resolve();
        });
      },
    };
  }

  const pickVariant = (n: number): void => {
    fireEvent.click(row(`variant:${n}`));
  };

  test("the analysis waits visibly, unmarked, then marks the variant once its session is ready", async () => {
    covers("UI.OTT.TREE.01");
    const e = variantEngine();
    renderWithApp(<Harness />, { transport: e.transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(4));
    // Ligne d'action sous la variante choisie seulement, un seul arrêt de tabulation.
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    pickVariant(1);
    const button = screen.getByTestId("tree-analyze-variant");
    expect(button).toHaveTextContent("Analyser cette variante");
    expect(button).toHaveAttribute("tabindex", "-1");
    expect(row("variant:1").contains(button)).toBe(false);
    expect(button.getAttribute("data-tip")).toContain("Indexer cette variante");
    fireEvent.click(button);
    expect(e.calls("analyze_variant")).toEqual([{ session: 1, variant: 1 }]);
    // Le focus est rendu à l'arbre.
    expect(screen.getByTestId("tree")).toHaveFocus();
    // Le moteur a rendu la session 2, encore en ouverture : l'arbre du manifeste reste affiché.
    await e.begin();
    await waitFor(() => expect(row("variant:1")).toHaveAttribute("data-led", "run"));
    expect(row("variant:1")).not.toHaveAttribute("aria-current");
    expect(row("variant:1")).toHaveAttribute("aria-busy", "true");
    expect(within(row("variant:1")).getByTestId("tree-variant-state")).toHaveTextContent(
      "Analyse en attente de la reconstitution des segments",
    );
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    expect(screen.getByTestId("tree-analyze-cancel")).toHaveTextContent("Annuler");
    // Fin de la reconstitution : variante analysée, plus d'attente.
    await e.finish();
    await waitFor(() => expect(row("variant:1")).toHaveAttribute("aria-current", "true"));
    expect(row("variant:1")).not.toHaveAttribute("aria-busy");
    expect(screen.queryByTestId("tree-analyze-cancel")).toBeNull();
  });

  test("cancelling the wait returns to the manifest alone on the same session state, focus on the tree", async () => {
    covers("UI.OTT.TREE.01");
    const e = variantEngine();
    renderWithApp(<Harness />, { transport: e.transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(4));
    pickVariant(2);
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await e.begin();
    await waitFor(() => expect(screen.getByTestId("tree-analyze-cancel")).toBeInTheDocument());
    fireEvent.click(screen.getByTestId("tree-analyze-cancel"));
    expect(screen.getByTestId("tree")).toHaveFocus();
    await waitFor(() =>
      expect(e.calls("analyze_variant")).toEqual([
        { session: 1, variant: 2 },
        { session: 2, variant: null },
      ]),
    );
    expect(e.calls("close")).toEqual([]);
    expect(e.calls("open_url")).toEqual([]);
  });

  test("« Reconstituer les segments non listés » calls reconstruct on a VOD variant, waits visibly once, and cancels", async () => {
    covers("HLS.RECON.07", "UI.OTT.TREE.01");
    const e = variantEngine();
    e.transport.on("reconstruct", () => 2);
    renderWithApp(<Harness />, { transport: e.transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(4));
    pickVariant(1);
    const button = screen.getByTestId("tree-reconstruct");
    expect(button).toHaveTextContent("Reconstituer les segments non listés");
    // Atteignable au clavier (Tab depuis l'arbre), contrairement à « Analyser » (Entrée sur la ligne).
    expect(button).not.toHaveAttribute("tabindex", "-1");
    expect(button.getAttribute("data-tip")).toContain("absents de la playlist");
    fireEvent.click(button);
    expect(e.calls("reconstruct")).toEqual([{ session: 1, variant: 1 }]);
    expect(e.calls("analyze_variant")).toEqual([]);
    expect(screen.getByTestId("tree")).toHaveFocus();
    // Session 2 en ouverture : attente visible, sans second lancement possible.
    await e.begin();
    await waitFor(() => expect(row("variant:1")).toHaveAttribute("aria-busy", "true"));
    expect(row("variant:1")).toHaveAttribute("data-led", "run");
    expect(within(row("variant:1")).getByTestId("tree-variant-state")).toHaveTextContent("Reconstitution des segments non listés");
    expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
    pickVariant(2);
    expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    expect(e.calls("reconstruct")).toHaveLength(1);
    // Échap abandonne : retour au manifeste seul.
    const cancel = await screen.findByTestId("tree-analyze-cancel");
    expect(cancel.getAttribute("data-tip")).toContain("Abandonner la reconstitution");
    const tree = screen.getByTestId("tree");
    tree.focus();
    fireEvent.keyDown(tree, { key: "Escape" });
    await waitFor(() => expect(e.calls("analyze_variant")).toEqual([{ session: 2, variant: null }]));
    expect(document.activeElement).not.toBe(document.body);
  });

  test("reconstruction is offered only on a readable VOD variant not yet reconstructed", async () => {
    covers("HLS.RECON.07");
    const { unmount } = renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([ottVariant(1, { reconstructed: 3 }), ottVariant(2, { error: "404" }), ottVariant(3, { analyzed: true })]),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(5));
    pickVariant(1);
    expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
    pickVariant(2);
    expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
    // Variante analysée : la reconstitution reste proposée (elle est rouverte avec ses segments).
    pickVariant(3);
    expect(screen.getByTestId("tree-reconstruct")).toBeInTheDocument();
    unmount();
    // Direct : la reconstitution suit le contrôle (réglage), pas d'action.
    renderWithApp(<Harness />, { transport: ott(syntheticOttTree([ottVariant(1)], { live: true })), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(3));
    pickVariant(1);
    expect(screen.queryByTestId("tree-reconstruct")).toBeNull();
    expect(screen.getByTestId("tree-analyze-variant")).toBeInTheDocument();
  });

  test("Enter analyzes the focused variant, Space only selects, an analyzed variant selects its video", async () => {
    covers("UI.OTT.TREE.01");
    const e = variantEngine();
    const unreachable = ottVariant(3, { error: "HTTP 404", resolution: [640, 360] });
    e.transport.on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticOttTree([ottVariant(1), unreachable]),
    }));
    renderWithApp(<Harness />, { transport: e.transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(4));
    const tree = screen.getByTestId("tree");
    tree.focus();
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: " " });
    expect(e.calls("analyze_variant")).toEqual([]);
    // Variante injoignable : ni ligne d'action ni analyse.
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(e.calls("analyze_variant")).toEqual([]);
    fireEvent.keyDown(tree, { key: "ArrowUp" });
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(e.calls("analyze_variant")).toEqual([{ session: 1, variant: 1 }]);
  });

  test("Enter on an analyzed variant selects its first video stream", async () => {
    covers("UI.OTT.TREE.01");
    const video = syntheticTree().root.children[1]?.children[0];
    if (video === undefined) throw new Error("vidéo synthétique absente");
    const transport = new FakeTransport()
      .on("structure", (r) => ({
        type: "ready",
        session: r.session,
        value: syntheticOttTree([ottVariant(1, { analyzed: true }, "ok", [video])]),
      }))
      .on("select_video", (r) => ({ session: r.session, value: null }));
    const { store } = renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(4));
    const tree = screen.getByTestId("tree");
    tree.focus();
    fireEvent.keyDown(tree, { key: "ArrowDown" });
    fireEvent.keyDown(tree, { key: "Enter" });
    expect(store.getState().selection).toEqual({ pid: 0x0100, video: 0x0100 });
    expect(transport.calls.some((c) => c.method === "analyze_variant")).toBe(false);
  });

  test("a refused analysis is told with its reason", async () => {
    covers("UI.OTT.TREE.01");
    const transport = new FakeTransport()
      .on("structure", (r) => ({
        type: "ready",
        session: r.session,
        value: syntheticOttTree(),
      }))
      .on(
        "analyze_variant",
        () => ({ type: "invalid_request", field: "variant" }) as never,
      );
    renderWithApp(<Harness />, { transport, state: READY });
    await waitFor(() => expect(rows()).toHaveLength(3));
    pickVariant(1);
    fireEvent.click(screen.getByTestId("tree-analyze-variant"));
    await waitFor(() =>
      expect(
        within(row("variant:1")).getByTestId("tree-variant-state"),
      ).toHaveAttribute("data-state", "failed"),
    );
    expect(row("variant:1")).toHaveAttribute("data-led", "err");
    // La demande peut être refaite.
    expect(screen.getByTestId("tree-analyze-variant")).toBeInTheDocument();
  });

  test("the analyzed variant is marked", async () => {
    covers("UI.OTT.TREE.01");
    renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([ottVariant(1, { analyzed: true }), ottVariant(2)]),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(4));
    expect(row("variant:1")).toHaveAttribute("aria-current", "true");
    expect(row("variant:2")).not.toHaveAttribute("aria-current");
    // Ligne d'action : seulement sous une variante non analysée.
    pickVariant(1);
    expect(screen.queryByTestId("tree-analyze-variant")).toBeNull();
    pickVariant(2);
    expect(screen.getByTestId("tree-analyze-variant")).toBeInTheDocument();
  });

  test("a node the local copy only has a part of says so", async () => {
    covers("COPY.OPEN.01");
    const tree = syntheticTree();
    tree.root.children = tree.root.children.map((c) => ({ ...c, state: "partial", errors: 0, warnings: 0, children: [] }));
    renderWithApp(<Harness />, { transport: treeTransport(() => tree), state: READY });
    await waitFor(() => expect(rows().length).toBeGreaterThan(0));
    const node = row(tree.root.children[0]?.id ?? "");
    expect(node.dataset["led"]).toBe("info");
    expect(node.getAttribute("data-tip")).toContain("Copie locale incomplète");
  });

  test("an encrypted manifest and variant show a lock with its tooltip", async () => {
    covers("UI.OTT.TREE.01", "HLS.ENC.01");
    renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([ottVariant(1, { encrypted: true }), ottVariant(2)], {
          encrypted: true,
        }),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(4));
    const locks = screen.getAllByTestId("tree-lock");
    expect(locks).toHaveLength(2);
    expect(
      within(row("manifest")).getByTestId("tree-lock"),
    ).toBeInTheDocument();
    expect(
      within(row("variant:1")).getByTestId("tree-lock"),
    ).toBeInTheDocument();
    expect(within(row("variant:2")).queryByTestId("tree-lock")).toBeNull();
    expect(locks[0]).toHaveAttribute(
      "data-tip",
      "Contenu chiffré\u00a0: images indexées et navigables, jamais décodées",
    );
    expect(locks[0]).toHaveAccessibleName("Chiffré");
    // Le chiffrement n'est pas un état d'erreur.
    expect(row("variant:1")).toHaveAttribute("data-led", "ok");
  });

  test("no lock when nothing is encrypted", async () => {
    covers("HLS.ENC.01");
    renderWithApp(<Harness />, {
      transport: ott(syntheticOttTree()),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(screen.queryByTestId("tree-lock")).toBeNull();
  });

  test("an audio rendition says audio analysis comes with M9 once analyzed", async () => {
    covers("UI.OTT.TREE.01");
    const { unmount } = renderWithApp(<Harness />, {
      transport: ott(syntheticOttTree()),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(screen.queryByTestId("tree-m9")).toBeNull();
    unmount();
    renderWithApp(<Harness />, {
      transport: ott(syntheticOttTree([ottVariant(1)], {}, true)),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(within(row("rendition:0")).getByTestId("tree-m9")).toHaveTextContent(
      "analyse audio avec M9",
    );
    expect(row("rendition:0")).toHaveAttribute("aria-current", "true");
  });

  test("a failed variant has a red LED and its error in the tooltip, credentials shown as received", async () => {
    covers("UI.OTT.TREE.01");
    const error = "HTTP 404 sur https://user:secret@cdn.test/360p/index.m3u8";
    renderWithApp(<Harness />, {
      transport: ott(
        syntheticOttTree([
          ottVariant(1, { error, resolution: [640, 360], bandwidth: 800_000 }),
        ]),
      ),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(row("variant:1")).toHaveAttribute("data-led", "err");
    const tip = row("variant:1").getAttribute("data-tip") ?? "";
    expect(tip).toContain("Playlist de la variante injoignable");
    // Diagnostic (décision du porteur, M8b Tâche 0b) : l'URL est montrée telle que reçue.
    expect(tip).toContain("https://user:secret@cdn.test/360p/index.m3u8");
    expect(
      within(row("variant:1")).getByTestId("tree-variant-state"),
    ).toHaveTextContent("https://user:secret@cdn.test/360p/index.m3u8");
  });

  test("a rendition whose playlist is unreachable is said like a variant", async () => {
    covers("UI.OTT.TREE.01");
    const tree = syntheticOttTree([ottVariant(0)]);
    const node = tree.root.children.find((c) => c.kind.type === "rendition");
    if (node?.kind.type !== "rendition") throw new Error("rendu absent");
    node.kind.error = "404";
    const transport = new FakeTransport().on("structure", (r) => ({ type: "ready", session: r.session, value: tree }));
    renderWithApp(<Harness />, { transport, state: { connection: "up", sessionId: 1, session: syntheticReadySession(1) } });
    await waitFor(() => expect(screen.getAllByTestId("tree-row").length).toBeGreaterThan(2));
    const row = screen.getAllByTestId("tree-row").find((r) => r.dataset["node"]?.startsWith("rendition:")) as HTMLElement;
    expect(row).toHaveAttribute("data-led", "err");
    expect(within(row).getByTestId("tree-variant-state")).toHaveTextContent("Playlist injoignable : 404");
    expect(row.getAttribute("data-tip")).toContain("Playlist du rendu injoignable");
  });

  test("five variants of 1800 segments make only manifest, variant and rendition nodes", async () => {
    covers("UI.OTT.TREE.01");
    const variants = [1, 2, 3, 4, 5].map((n) =>
      ottVariant(n, { reconstructed: 1800, listed_s: 10800 }),
    );
    renderWithApp(<Harness />, {
      transport: ott(syntheticOttTree(variants)),
      state: READY,
    });
    await waitFor(() => expect(rows()).toHaveLength(7));
    expect(rows().map((r) => r.dataset["node"]?.split(":")[0])).toEqual([
      "manifest",
      "variant",
      "variant",
      "variant",
      "variant",
      "variant",
      "rendition",
    ]);
    expect(within(row("variant:1")).getByTestId("tree-info").textContent).toBe("3\u00a0h listée + 1\u202f800 segments reconstitués");
  });

  test("a manifest row names its format and file, and says when it is live", async () => {
    covers("UI.OTT.TREE.01");
    const base = syntheticReadySession(1);
    const session = {
      ...base,
      file: base.file === null ? null : { ...base.file, name: "master.m3u8" },
    };
    renderWithApp(<Harness />, {
      transport: ott(syntheticOttTree([ottVariant(1)], { live: true })),
      state: { sessionId: 1, session },
    });
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(label("manifest")).toBe("HLS · master.m3u8");
    expect(within(row("manifest")).getByTestId("tree-live")).toHaveTextContent(
      "DIRECT",
    );
  });
});

describe("MP4 nodes", () => {
  const mp4 = (structure: Structure): FakeTransport =>
    new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: structure }))
      .on("select_video", (r) => ({ session: r.session, value: null }));
  const label = (node: string): string => within(row(node)).getByTestId("tree-label").textContent ?? "";
  const named = (name: string) => {
    const base = syntheticReadySession(1);
    return { sessionId: 1, session: { ...base, file: base.file === null ? null : { ...base.file, name } } };
  };

  test("a track row reads track_ID · kind · codec · language, with its track_ID tip, lock, counters and LED", async () => {
    covers("UI.MP4.TREE.01");
    renderWithApp(<Harness />, { transport: mp4(syntheticMp4Tree({ encrypted: true })), state: named("film.mp4") });
    await waitFor(() => expect(rows()).toHaveLength(4));
    expect(rows().map((r) => r.dataset["node"])).toEqual(["bmff", "moov", "track:1", "track:2"]);
    expect(label("bmff")).toBe("MP4 · film.mp4");
    expect(label("moov")).toBe("moov");
    expect(label("track:1")).toBe("1 · vidéo · avc1 · und");
    expect(label("track:2")).toBe("2 · audio · mp4a · fra");
    // track_ID dans la colonne d'identifiant, avec son infobulle.
    const id = within(row("track:1")).getByTestId("tree-track-id");
    expect(id).toHaveTextContent("1");
    expect(id.getAttribute("data-tip")).toContain("track_ID");
    // Cadenas sur la piste chiffrée seulement, jamais une erreur.
    expect(within(row("track:2")).getByTestId("tree-lock")).toHaveAccessibleName("Chiffré");
    expect(within(row("track:1")).queryByTestId("tree-lock")).toBeNull();
    expect(row("track:2")).toHaveAttribute("data-led", "ok");
    // Compteurs des messages et LED de l'état agrégé du moteur.
    expect(plain(within(row("track:1")).getByTestId("tree-count").textContent)).toBe("2 ● 1 ▲");
    expect(within(row("track:2")).queryByTestId("tree-count")).toBeNull();
    expect(row("track:1")).toHaveAttribute("data-led", "err");
    expect(row("bmff")).toHaveAttribute("data-led", "err");
    expect(plain(within(row("track:2")).getByTestId("tree-info").textContent)).toContain("1 406 échantillons");
    expect(plain(screen.getByTestId("tree-footer").textContent)).toBe("2 pistes · non fragmenté");
  });

  test("a track row is in english too", async () => {
    renderWithApp(<Harness />, { transport: mp4(syntheticMp4Tree()), state: named("film.mp4"), locale: "en" });
    await waitFor(() => expect(rows()).toHaveLength(4));
    expect(label("track:1")).toBe("1 · video · avc1 · und");
    expect(plain(screen.getByTestId("tree-footer").textContent)).toBe("2 tracks · not fragmented");
  });

  test("an fMP4 of 500 fragments has only the bmff, moov and track nodes", async () => {
    covers("UI.MP4.TREE.01");
    renderWithApp(<Harness />, {
      transport: mp4(syntheticMp4Tree({ kind: "fragmented", fragments: 500 })),
      state: named("live.mp4"),
    });
    await waitFor(() => expect(rows()).toHaveLength(4));
    expect(rows().map((r) => r.dataset["node"])).toEqual(["bmff", "moov", "track:1", "track:2"]);
    expect(label("bmff")).toBe("fMP4 · live.mp4");
    expect(plain(within(row("bmff")).getByTestId("tree-info").textContent)).toContain("500 fragments");
    expect(plain(screen.getByTestId("tree-footer").textContent)).toBe("2 pistes · 500 fragments");
  });

  test("an fMP4 variant has its init segment under it and the tracks below", async () => {
    covers("UI.MP4.TREE.01");
    renderWithApp(<Harness />, { transport: mp4(syntheticCmafTree()), state: READY });
    await waitFor(() => expect(rows()).toHaveLength(6));
    expect(rows().map((r) => r.dataset["node"])).toEqual(["manifest", "variant:1", "init:0", "track:1", "track:2", "rendition:0"]);
    expect(row("init:0").getAttribute("aria-level")).toBe("3");
    expect(row("track:1").getAttribute("aria-level")).toBe("4");
    expect(label("init:0")).toBe("init.mp4");
    expect(label("track:1")).toBe("1 · vidéo · avc1 · und");
  });

  test("selecting a track selects its video", async () => {
    const { store } = renderWithApp(<Harness />, { transport: mp4(syntheticMp4Tree()), state: named("film.mp4") });
    await waitFor(() => expect(rows()).toHaveLength(4));
    fireEvent.click(row("track:1"));
    expect(store.getState().selection).toEqual({ pid: 1, video: 1 });
    expect(row("track:1")).toHaveAttribute("aria-selected", "true");
  });
});
