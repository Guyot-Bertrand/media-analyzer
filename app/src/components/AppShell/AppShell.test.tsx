import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import {
  SYNTHETIC_VIDEO,
  syntheticJob,
  syntheticReadySession,
  syntheticSettings,
  syntheticStructure,
} from "../../test/fixtures/syntheticEngine";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { TabBar } from "../Tabs/Tabs";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { syntheticFrameItem } from "../../test/fixtures/syntheticNav";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { syntheticCmafTree, syntheticMp4Tree } from "../../test/fixtures/syntheticTree";
import { syntheticBox, syntheticDetail } from "../../test/fixtures/syntheticBoxes";
import type { AnalysisKind, AnalysisRef, ExportViewRequest, ReportCountsRequest, RunState } from "@contract";
import { shortcutGroups } from "../ShortcutsDialog/shortcuts";
import type { UiPrefs } from "../../store/prefs";
import { syntheticReportRow } from "../../test/fixtures/syntheticReport";
import { revealInReport } from "../ReportTable/reveal";
import { AppShell, viewToExport } from "./AppShell";
import { afterUserResize, chosenSizes, layoutFor, shownHidden, shownLayout } from "./layout";

// Touches passées à `useShortcuts` par toutes les vues montées (test des raccourcis de l'aide).
const bound = vi.hoisted(() => new Set<string>());
vi.mock("../../hooks/useShortcuts", async (orig) => {
  const m = await orig<typeof import("../../hooks/useShortcuts")>();
  return {
    ...m,
    useShortcuts: (...args: Parameters<typeof m.useShortcuts>) => {
      for (const s of args[0]) bound.add(s.keys);
      m.useShortcuts(...args);
    },
  };
});

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

/** Coque sous le fournisseur de l'ouverture (dialogues communs aux deux écrans). */
function Shell(): JSX.Element {
  return (
    <OpenFlowProvider>
      <SettingsFlowProvider>
        <AppShell />
      </SettingsFlowProvider>
    </OpenFlowProvider>
  );
}

const SHOWN = { structure: false, data: false, report: false };
const LAYOUT = { structure: 20, data: 25, report: 30 };

/** Taille (`flex-grow`) d'un panneau rendue par la bibliothèque des panneaux. */
function panelSize(id: string): string {
  const el = document.querySelector<HTMLElement>(`[data-panel][id="${id}"]`);
  if (el === null) throw new Error(`panneau ${id} absent`);
  return el.style.flexGrow;
}

const ctrl = (digit: number) => ({ key: String(digit), code: `Digit${digit}`, ctrlKey: true });
const alt = (digit: number) => ({ key: String(digit), code: `Digit${digit}`, altKey: true });

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plainText = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Analyse rendue par `analyses` (numéro 1, tâche 3). */
function analysisRef(kind: AnalysisKind, state: RunState): AnalysisRef {
  return { kind, run: 1, state, bytes_done: 100, bytes_total: 100, job: 3 };
}

/** Onglets de la vue centrale (le panneau Données a les siens). */
const viewTabs = () => within(screen.getByRole("tablist", { name: "Vues d’analyse" }));

describe("app shell", () => {
  let restoreGeometry: () => void = () => undefined;
  beforeEach(() => {
    restoreGeometry = installPanelGeometry();
  });
  afterEach(() => restoreGeometry());

  test("hiding and showing a panel restores its size", () => {
    covers("UI.LAYOUT.02");
    const { store, unmount } = renderWithApp(<Shell />, {
      prefs: { layout: LAYOUT, hidden: SHOWN },
    });
    const before = panelSize("data");
    expect(Number(before)).toBeGreaterThan(0);
    expect(screen.queryByTestId("rail-data")).toBeNull();
    // Ctrl+3 : panneau Données masqué (réduit à son rail), sa taille gardée dans les préférences.
    fireEvent.keyDown(document.body, ctrl(3));
    expect(Number(panelSize("data"))).toBe(0);
    expect(screen.getByTestId("rail-data")).toBeInTheDocument();
    expect(store.getState().prefs.hidden).toEqual({ ...SHOWN, data: true });
    expect(store.getState().prefs.layout).toEqual(LAYOUT);
    fireEvent.keyDown(document.body, ctrl(3));
    expect(panelSize("data")).toBe(before);
    expect(screen.queryByTestId("rail-data")).toBeNull();
    // Ctrl+1 et Ctrl+2 : structure et rapport.
    fireEvent.keyDown(document.body, ctrl(1));
    fireEvent.keyDown(document.body, ctrl(2));
    expect(store.getState().prefs.hidden).toEqual({ structure: true, data: false, report: true });
    // Remontage avec les préférences gardées : même disposition.
    const prefs = store.getState().prefs;
    unmount();
    renderWithApp(<Shell />, { prefs });
    expect(Number(panelSize("structure"))).toBe(0);
    expect(Number(panelSize("report"))).toBe(0);
    expect(panelSize("data")).toBe(before);
    expect(screen.getByTestId("rail-structure")).toBeInTheDocument();
    expect(screen.getByTestId("rail-report")).toBeInTheDocument();
  });

  test("panel toggles and rails show the hidden panels again", () => {
    const { store } = renderWithApp(<Shell />, { prefs: { layout: LAYOUT, hidden: SHOWN } });
    const toggle = screen.getByRole("button", { name: "Panneau Structure" });
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    expect(store.getState().prefs.hidden?.structure).toBe(true);
    fireEvent.click(screen.getByTestId("rail-structure").querySelector("button") as HTMLElement);
    expect(store.getState().prefs.hidden?.structure).toBe(false);
  });

  test("panels start hidden on a narrow window until chosen", () => {
    expect(layoutFor(LAYOUT, { structure: true, data: false, report: true })).toEqual({
      horizontal: { structure: 0, center: 75, data: 25 },
      vertical: { main: 100, report: 0 },
    });
    const width = window.innerWidth;
    try {
      window.innerWidth = 1366;
      const { store } = renderWithApp(<Shell />);
      expect(store.getState().prefs.hidden).toBeNull();
      expect(screen.getByTestId("rail-structure")).toBeInTheDocument();
      expect(screen.getByTestId("rail-data")).toBeInTheDocument();
      expect(screen.getByTestId("rail-report")).toBeInTheDocument();
      // Un choix ne vaut que pour son panneau.
      fireEvent.keyDown(document.body, ctrl(1));
      expect(store.getState().prefs.hidden).toEqual({ structure: false });
      expect(screen.getByTestId("rail-report")).toBeInTheDocument();
    } finally {
      window.innerWidth = width;
    }
  });

  test("the report starts folded in the syntax tab of a low window, until chosen", async () => {
    covers("UI.LAYOUT.02", "UI.SHEET.01");
    const none = { structure: false, data: false, report: false };
    const low = { narrow: false, low: true };
    expect(shownHidden(null, "syntax", low)).toEqual({ ...none, report: true });
    expect(shownHidden(null, "video", low)).toEqual(none);
    expect(shownHidden(null, "syntax", { narrow: false, low: false })).toEqual(none);
    expect(shownHidden(none, "syntax", low)).toEqual(none);
    // Un choix par panneau : celui de Structure ne dit rien du rapport.
    expect(shownHidden({ structure: true }, "syntax", low)).toEqual({ ...none, structure: true, report: true });
    expect(shownHidden({ structure: true }, "video", low)).toEqual({ ...none, structure: true });
    const { innerWidth, innerHeight } = window;
    try {
      window.innerWidth = 1920;
      window.innerHeight = 880;
      const transport = new FakeTransport().on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
      const { store } = renderWithApp(<Shell />, {
        transport,
        state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } },
      });
      const syntax = await viewTabs().findByRole("tab", { name: /Syntaxe/ });
      expect(screen.getByTestId("panel-report")).toBeInTheDocument();
      fireEvent.click(syntax);
      expect(await screen.findByTestId("rail-report")).toBeInTheDocument();
      expect(store.getState().prefs.hidden).toBeNull();
      // Un autre onglet le retrouve ; un clic sur le rail le rouvre, et ce choix est gardé.
      fireEvent.click(viewTabs().getByRole("tab", { name: /Vidéo/ }));
      expect(await screen.findByTestId("panel-report")).toBeInTheDocument();
      fireEvent.click(viewTabs().getByRole("tab", { name: /Syntaxe/ }));
      fireEvent.click((await screen.findByTestId("rail-report")).querySelector("button") as HTMLElement);
      expect(screen.getByTestId("panel-report")).toBeVisible();
      expect(store.getState().prefs.hidden).toEqual({ report: false });
      // L'export du rapport, demandé alors qu'il est replié, le montre d'abord.
      act(() => store.getState().updatePrefs({ hidden: null }));
      expect(await screen.findByTestId("rail-report")).toBeInTheDocument();
      expect(screen.queryByTestId("export-dialog")).toBeNull();
      fireEvent.keyDown(window, { key: "R", code: "KeyR", ctrlKey: true, shiftKey: true });
      expect(screen.getByTestId("panel-report")).toBeVisible();
      expect(store.getState().prefs.hidden).toEqual({ report: false });
      expect(screen.queryByTestId("export-dialog")).toBeNull();
      // Un lien vers un message le rouvre aussi.
      act(() => store.getState().updatePrefs({ hidden: null }));
      expect(screen.getByTestId("rail-report")).toBeInTheDocument();
      act(() => revealInReport(store, syntheticReportRow(0)));
      expect(screen.getByTestId("panel-report")).toBeVisible();
    } finally {
      Object.assign(window, { innerWidth, innerHeight });
    }
  });

  /** Coque d'une vidéo prête, dans une fenêtre de cette taille ; `run` puis taille d'origine. */
  const inWindow = async (width: number, height: number, run: (store: ReturnType<typeof renderWithApp>["store"]) => Promise<void>): Promise<void> => {
    const { innerWidth, innerHeight } = window;
    try {
      Object.assign(window, { innerWidth: width, innerHeight: height });
      const transport = new FakeTransport().on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
      const { store } = renderWithApp(<Shell />, {
        transport,
        state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } },
      });
      await viewTabs().findByRole("tab", { name: /Syntaxe/ });
      await run(store);
    } finally {
      Object.assign(window, { innerWidth, innerHeight });
    }
  };
  const goTab = (name: RegExp): void => void fireEvent.click(viewTabs().getByRole("tab", { name }));

  test("another panel's choice never keeps the report's default", async () => {
    covers("UI.LAYOUT.02", "UI.SHEET.01");
    await inWindow(1920, 880, async (store) => {
      goTab(/Syntaxe/);
      await screen.findByTestId("rail-report");
      fireEvent.keyDown(document.body, ctrl(1));
      expect(store.getState().prefs.hidden).toEqual({ structure: true });
      // Toujours replié ici, montré ailleurs, replié au retour.
      expect(screen.getByTestId("rail-report")).toBeInTheDocument();
      goTab(/Vidéo/);
      expect(screen.queryByTestId("rail-report")).toBeNull();
      expect(screen.getByTestId("panel-report")).toBeVisible();
      fireEvent.keyDown(document.body, ctrl(1));
      goTab(/Syntaxe/);
      expect(screen.getByTestId("rail-report")).toBeInTheDocument();
      expect(store.getState().prefs.hidden).toEqual({ structure: false });
    });
    // Séparateurs : seul un panneau replié ou rouvert par le geste est un choix.
    const shown = { structure: false, data: false, report: true };
    expect(afterUserResize(LAYOUT, null, shown, { structure: 30, data: 25 })).toEqual({ layout: { ...LAYOUT, structure: 30 }, hidden: null });
    expect(afterUserResize(LAYOUT, null, shown, { structure: 0, data: 25 }).hidden).toEqual({ structure: true });
    expect(afterUserResize(LAYOUT, { structure: true }, shown, { report: 12 })).toEqual({ layout: { ...LAYOUT, report: 12 }, hidden: { structure: true, report: false } });
  });

  test("the report folded by default keeps its filters, and gives its focus to the view", async () => {
    covers("UI.LAYOUT.02", "UI.SHEET.01");
    await inWindow(1920, 880, async () => {
      fireEvent.change(await screen.findByTestId("report-family"), { target: { value: "tr101290" } });
      const panel = screen.getByTestId("panel-report");
      const chip = within(panel).getAllByRole("button", { pressed: false })[0] as HTMLElement;
      fireEvent.click(chip);
      chip.focus();
      fireEvent.keyDown(chip, { key: "2", code: "Digit2", altKey: true });
      expect(await screen.findByTestId("rail-report")).toBeInTheDocument();
      expect(panel).not.toBeVisible();
      expect(panel).toHaveAttribute("inert");
      expect(screen.getByTestId("view")).toHaveFocus();
      goTab(/Vidéo/);
      expect(screen.getByTestId("panel-report")).toBe(panel);
      expect(panel).toBeVisible();
      expect(panel).not.toHaveAttribute("inert");
      expect(screen.getByTestId("report-family")).toHaveValue("tr101290");
      expect(chip).toHaveAttribute("aria-pressed", "true");
    });
  });

  test("the default follows the height of the window", async () => {
    covers("UI.SHEET.01");
    await inWindow(1920, 1000, async (store) => {
      goTab(/Syntaxe/);
      await screen.findByTestId("syntax-hex-toggle");
      const state = (): [boolean, string | null] => [
        screen.queryByTestId("rail-report") !== null,
        screen.getByTestId("syntax-hex-toggle").getAttribute("aria-pressed"),
      ];
      const resize = (h: number): void =>
        act(() => {
          window.innerHeight = h;
          window.dispatchEvent(new Event("resize"));
        });
      expect(state()).toEqual([false, "true"]);
      resize(899);
      expect(state()).toEqual([true, "false"]);
      resize(900);
      expect(state()).toEqual([false, "true"]);
      expect(store.getState().prefs.hidden).toBeNull();
    });
  });

  test("the structure panel is wider by default on a narrow window, never over the user's choice", () => {
    covers("UI.LAYOUT.02", "UI.LAYOUT.03");
    const hidden = { structure: false, data: true, report: true };
    const width = window.innerWidth;
    const shown = (inner: number, prefs: Partial<UiPrefs>): number => {
      window.innerWidth = inner;
      const { unmount } = renderWithApp(<Shell />, { prefs: { hidden, ...prefs } });
      const size = Number(panelSize("structure"));
      unmount();
      return size;
    };
    try {
      const wide = shown(1920, {});
      const ratio = shown(1366, {}) / wide;
      expect(ratio).toBeCloseTo(21 / 15, 1);
      expect(shown(1366, { layout: { structure: 12, data: 16, report: 20 } }) / wide).toBeCloseTo(12 / 15, 1);
    } finally {
      window.innerWidth = width;
    }
  });

  test("resizing another panel on a narrow window does not keep the adapted structure width", () => {
    covers("UI.LAYOUT.02");
    const unset = { structure: 15, data: 16, report: 20 };
    expect(shownLayout(unset, true).structure).toBe(21);
    expect(shownLayout(unset, false)).toEqual(unset);
    expect(chosenSizes(unset, { structure: 21.01, data: 30 }, true)).toEqual({ data: 30 });
    expect(chosenSizes(unset, { structure: 27, data: 16 }, true)).toEqual({ structure: 27, data: 16 });
    expect(chosenSizes(unset, { structure: 21, data: 16 }, false)).toEqual({ structure: 21, data: 16 });
  });

  test("tabs follow the selected stream and alt+2 opens syntax", async () => {
    covers("UI.TABS.01");
    const transport = new FakeTransport().on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticStructure(),
    }));
    const { store } = renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      },
    });
    const names = () => viewTabs().getAllByRole("tab").map((t) => t.textContent);
    expect(names()).toEqual(["Vidéo", "Syntaxe", "Transport", "Débits", "Timing"]);
    expect(viewTabs().getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(document.body, alt(2));
    expect(viewTabs().getByRole("tab", { name: "Syntaxe" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tabpanel", { name: "Syntaxe" })).toHaveAttribute("data-tab", "syntax");
    // Flux audio sélectionné : Vidéo et Syntaxe masqués, l'onglet actif retombe sur Transport.
    act(() => store.setState({ selection: { video: null, pid: 0x0101 } }));
    await waitFor(() => expect(names()).toEqual(["Transport", "Débits"]));
    expect(viewTabs().getByRole("tab", { name: "Transport" })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(document.body, alt(2));
    expect(viewTabs().getByRole("tab", { name: "Débits" })).toHaveAttribute("aria-selected", "true");
  });

  test("an mp4, a local fMP4 and an fMP4 variant select their video track on opening, from an empty selection", async () => {
    const base = syntheticReadySession(1);
    const cases = [
      ["mp4", syntheticMp4Tree(), ["Vidéo", "Syntaxe", "Transport", "Débits", "Timing", "Boîtes"], "video"],
      ["fragmented", syntheticMp4Tree({ kind: "fragmented", fragments: 500 }), ["Vidéo", "Syntaxe", "Transport", "Débits", "Timing", "Segments", "Boîtes"], "video"],
      ["cmaf", syntheticCmafTree(), ["Vidéo", "Syntaxe", "Transport", "Débits", "Timing", "Segments", "Manifeste", "Variantes"], "video"],
    ] as const;
    for (const [kind, tree, expected, first] of cases) {
      const session = {
        ...base,
        file: base.file === null ? null : { ...base.file, root: kind === "cmaf" ? base.file.root : { type: "bmff" as const, kind } },
      };
      const transport = new FakeTransport()
        .on("session", () => session)
        .on("lifecycle", () => ({ messages: [] }))
        .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }))
        .on("settings", () => syntheticSettings())
        .on("select_video", (r) => ({ session: r.session, value: null }))
        .on("structure", (r) => ({ type: "ready", session: r.session, value: tree }))
        .on("mp4_summary", (r) => ({ type: "ready", session: r.session, value: { kind: "mp4", tracks: [], fragments: null, untracked: null } }));
      const { store, unmount } = renderWithApp(<Shell />, {
        transport,
        prefs: { hidden: SHOWN },
        state: { sessionId: 1, session },
      });
      expect(store.getState().selection).toEqual({ pid: null, video: null });
      act(() => transport.emit({ type: "session", session: 1, state: "ready", error: null }));
      await waitFor(() => expect(store.getState().selection).toEqual({ pid: 1, video: 1 }));
      expect(store.getState().current).toEqual({ video: 1, presIdx: 0 });
      await waitFor(() => expect(viewTabs().getAllByRole("tab").map((t) => t.textContent)).toEqual(expected));
      await waitFor(() => expect(screen.getByTestId("view")).toHaveAttribute("data-tab", first));
      // En-tête du flux : le track_ID de la piste, jamais un PID de TS.
      expect(plainText(screen.getByTestId("stream-head").textContent)).toBe("track 1 · avc1");
      unmount();
    }
  });

  test("settings open on the section of the current tab over an inert shell", async () => {
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("settings", () => syntheticSettings());
    renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      },
    });
    const section = async (): Promise<string | null> => {
      const d = await screen.findByRole("dialog", { name: "Réglages" });
      return within(d).getByRole("tab", { selected: true }).textContent;
    };
    // Vidéo ⇒ Vidéo (bouton de la barre d'outils).
    fireEvent.click(screen.getByTestId("toolbar-settings"));
    expect(await section()).toBe("Vidéo");
    expect(screen.getByTestId("shell")).toHaveAttribute("inert");
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Réglages" }), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByTestId("shell")).not.toHaveAttribute("inert");
    // Débits ⇒ TR 101 290 (Ctrl+,), Syntaxe (la fiche) ⇒ Conformité vidéo.
    fireEvent.click(viewTabs().getByRole("tab", { name: "Débits" }));
    fireEvent.keyDown(document.body, { key: ",", ctrlKey: true });
    expect(await section()).toBe("TS / TR 101 290");
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Réglages" }), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(viewTabs().getByRole("tab", { name: "Syntaxe" }));
    fireEvent.keyDown(document.body, { key: ",", ctrlKey: true });
    expect(await section()).toBe("Conformité vidéo");
  });

  test("a tab added by its spec shows in the tab bar", () => {
    let picked = "";
    renderWithApp(
      <TabBar
        tabs={[
          { id: "transport", labelId: "tab-transport", available: true },
          { id: "loudness", labelId: "tab-loudness", available: true },
        ]}
        active="transport"
        onSelect={(id) => (picked = id)}
      />,
    );
    const tab = viewTabs().getByRole("tab", { name: "tab-loudness" });
    // Flèche droite : onglet suivant, activé et focalisé (tabulation itinérante).
    act(() => viewTabs().getByRole("tab", { name: "Transport" }).focus());
    fireEvent.keyDown(viewTabs().getByRole("tab", { name: "Transport" }), { key: "ArrowRight" });
    expect(picked).toBe("loudness");
    expect(tab).toHaveFocus();
  });

  test("inactive controls keep their tooltip and do nothing", () => {
    const { store } = renderWithApp(<Shell />, { prefs: { hidden: SHOWN } });
    // Sans fichier : onglets inactifs, mais focalisables (le premier) et à infobulle.
    const tabs = viewTabs().getAllByRole("tab");
    for (const tab of tabs) {
      expect(tab).toHaveAttribute("aria-disabled", "true");
      expect(tab).not.toBeDisabled();
    }
    expect(tabs[0]).toHaveAttribute("tabindex", "0");
    act(() => tabs[0]?.focus());
    expect(screen.getByRole("tooltip")).toHaveTextContent("Aucun fichier ouvert");
    fireEvent.keyDown(tabs[0] as HTMLElement, { key: "ArrowRight" });
    expect(tabs[1]).toHaveFocus();
    fireEvent.click(tabs[1] as HTMLElement);
    expect(tabs[1]).toHaveAttribute("aria-selected", "false");
    // Bouton inactif de la barre d'outils : infobulle au survol et au focus, aucune action.
    const recent = screen.getByRole("button", { name: "Récents" });
    expect(recent).toHaveAttribute("aria-disabled", "true");
    fireEvent.mouseEnter(recent);
    // Sans fichier récent : l'infobulle le dit, sans raccourci.
    expect(screen.getByRole("tooltip")).toHaveTextContent("Aucun fichier récent");
    expect(screen.getByRole("tooltip")).not.toHaveTextContent("Ctrl");
    fireEvent.mouseLeave(recent);
    act(() => recent.focus());
    expect(screen.getByRole("tooltip")).toHaveTextContent("Aucun fichier récent");
    act(() => recent.blur());
    // Export sans fichier : inactif, l'infobulle dit pourquoi.
    const exportView = screen.getByRole("button", { name: "Exporter la vue" });
    expect(exportView).toHaveAttribute("aria-disabled", "true");
    fireEvent.mouseEnter(exportView);
    expect(screen.getByRole("tooltip")).toHaveTextContent("aucun fichier ouvert");
    expect(screen.getByRole("tooltip")).not.toHaveTextContent("Ctrl");
    fireEvent.mouseLeave(exportView);
    fireEvent.click(exportView);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(recent);
    expect(store.getState().prefs.recent).toEqual([]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  test("open button and ctrl+o show the open window over an inert shell", async () => {
    const transport = new FakeTransport().on("open", () => 2);
    renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN } });
    fireEvent.click(screen.getByRole("button", { name: "Ouvrir…" }));
    const dialog = screen.getByRole("dialog", { name: "Ouvrir un fichier" });
    expect(screen.getByTestId("shell")).toHaveAttribute("inert");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByTestId("shell")).not.toHaveAttribute("inert");
    fireEvent.keyDown(document.body, { key: "o", code: "KeyO", ctrlKey: true });
    const field = screen.getByTestId("open-path");
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "/synthetic/one_program.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    // L'état du chemin lu par l'hôte (un fichier), il s'ouvre.
    await waitFor(() =>
      expect(transport.calls).toContainEqual({ method: "open", request: { path: "/synthetic/one_program.ts" } }),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

/** Moteur de l'export des vues : arbre, image courante (rang de décodage = présentation + 100), export. */
function exportEngine(): FakeTransport {
  const t: FakeTransport = new FakeTransport();
  t
    .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
    .on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(r.pres_idx, { decode_idx: r.pres_idx + 100 })] },
    }))
    .on("export_view", (r) => ({ session: r.session, value: { job: 8 + viewExports(t).length } }));
  return t;
}

/** Tâche d'export `job` finie, puis dialogue fermé. */
async function finishExport(transport: FakeTransport, job: number): Promise<void> {
  const dialog = screen.getByTestId("export-dialog");
  await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
  act(() =>
    transport.emit({
      type: "job",
      job: { job, session: 1, kind: "export", priority: "background", state: "done", progress: 1, step: "writing", runs: [], error: null },
    }),
  );
  fireEvent.click(within(dialog).getByTestId("export-close"));
  await waitFor(() => expect(screen.queryByTestId("export-dialog")).toBeNull());
}

const viewExports = (t: FakeTransport): ExportViewRequest[] =>
  t.calls.filter((c) => c.method === "export_view").map((c) => c.request as ExportViewRequest);

/** Entrées du menu d'export, ouvert par le bouton de la barre d'outils. */
function exportMenu(): string[] {
  fireEvent.click(screen.getByRole("button", { name: "Exporter la vue" }));
  const menu = screen.getByRole("menu");
  return within(menu)
    .getAllByRole("menuitem")
    .map((e) => e.querySelector(".menu-item-label")?.textContent ?? "");
}

function pickExport(label: string): void {
  fireEvent.click(within(screen.getByRole("menu")).getByRole("menuitem", { name: label }));
}

describe("view export", () => {
  let restoreGeometry: () => void = () => undefined;
  beforeEach(() => {
    restoreGeometry = installPanelGeometry();
  });
  afterEach(() => restoreGeometry());

  const ready = {
    sessionId: 1,
    session: syntheticReadySession(1),
    selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
    current: { video: SYNTHETIC_VIDEO, presIdx: 12 },
    published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
  };

  test("viewToExport names the content of each view", () => {
    covers("RPT.EXPORT.01");
    const ctx = { frame: { video: SYNTHETIC_VIDEO, decodeIdx: 7 }, trPids: [0x0100, 0x0101], bitrateWindowMs: 100 };
    expect(viewToExport("syntax", ctx)).toEqual({ type: "syntax_tree", video: SYNTHETIC_VIDEO, decode_idx: 7 });
    expect(viewToExport("transport", ctx)).toEqual({ type: "tr_summary", pids: [0x0100, 0x0101] });
    expect(viewToExport("bitrate", ctx)).toEqual({ type: "bitrates", window_ms: 100 });
    expect(viewToExport("video", ctx)).toBeNull();
    // Timing : la fenêtre de l'onglet ; tout le fichier sans elle.
    expect(viewToExport("timing", ctx)).toBeNull();
    const timing = { video: SYNTHETIC_VIDEO, audio: 0x0101, window: [10, 20] as const };
    expect(viewToExport("timing", { ...ctx, timing })).toEqual({ type: "timing", video: SYNTHETIC_VIDEO, audio: 0x0101, from: 10, to: 20 });
    expect(viewToExport("timing", { ...ctx, timing: { video: SYNTHETIC_VIDEO, audio: null, window: null } })).toEqual({ type: "timing", video: SYNTHETIC_VIDEO });
    // Sans image courante, la syntaxe n'a rien à exporter.
    expect(viewToExport("syntax", { ...ctx, frame: null })).toBeNull();
  });

  test("export button is inactive on the video view and says why", () => {
    covers("RPT.EXPORT.01");
    renderWithApp(<Shell />, { transport: exportEngine(), prefs: { hidden: SHOWN }, state: ready });
    expect(viewTabs().getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
    const button = screen.getByRole("button", { name: "Exporter la vue" });
    expect(button).toHaveAttribute("aria-disabled", "true");
    fireEvent.mouseEnter(button);
    expect(screen.getByRole("tooltip")).toHaveTextContent("La vue Vidéo n’a pas de contenu à exporter");
    fireEvent.mouseLeave(button);
    fireEvent.click(button);
    expect(screen.queryByRole("menu")).toBeNull();
    // Syntaxe : actif ; le menu propose aussi la structure et les données de l'image.
    fireEvent.click(viewTabs().getByRole("tab", { name: "Syntaxe" }));
    expect(button).not.toHaveAttribute("aria-disabled");
    expect(exportMenu()).toEqual(["Vue Syntaxe…", "Structure du fichier…", "Données de l’image…"]);
  });

  test("exported frame is the one named in the dialog", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine();
    const { store } = renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Syntaxe" }));
    exportMenu();
    pickExport("Vue Syntaxe…");
    const dialog = await screen.findByTestId("export-dialog");
    const scope = within(dialog).getByTestId("export-scope");
    expect(scope).toHaveTextContent("Syntaxe de l’image 12 (rang de décodage 112)");
    // L'image courante change pendant que le dialogue attend : l'export garde celle qu'il annonce.
    act(() => store.getState().setCurrent(13));
    await act(async () => new Promise((r) => setTimeout(r, 0)));
    expect(scope).toHaveTextContent("Syntaxe de l’image 12 (rang de décodage 112)");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    await waitFor(() => expect(viewExports(transport)).toHaveLength(1));
    expect(viewExports(transport)[0]?.export.view).toEqual({ type: "syntax_tree", video: SYNTHETIC_VIDEO, decode_idx: 112 });
  });

  test("frame read in flight keeps the dialog waiting on the frame it names", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine();
    // Lecture de l'image 12 demandée après `hold` (celle de l'export) tenue à la main ; les autres
    // répondent tout de suite.
    let hold = false;
    let release = null as (() => void) | null;
    transport.on("frames_window", (r) => {
      const value = { video: r.video, mode: r.mode, published: 25, items: [syntheticFrameItem(r.pres_idx, { decode_idx: r.pres_idx + 100 })] };
      const answer = { type: "ready" as const, session: r.session, value };
      if (!hold || r.pres_idx !== 12) return answer;
      return new Promise((resolve) => {
        release = () => resolve(answer);
      });
    });
    const { store } = renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Syntaxe" }));
    hold = true;
    exportMenu();
    pickExport("Vue Syntaxe…");
    // Dialogue ouvert tout de suite, sur l'image choisie ; export inactif tant que son rang n'est pas lu.
    const dialog = screen.getByTestId("export-dialog");
    const scope = within(dialog).getByTestId("export-scope");
    expect(scope).toHaveTextContent("Syntaxe de l’image 12 (rang de décodage en lecture…)");
    const start = within(dialog).getByTestId("export-start");
    expect(start).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(start);
    expect(viewExports(transport)).toHaveLength(0);
    // L'image courante change avant la réponse : le dialogue garde l'image 12.
    await waitFor(() => expect(release).not.toBeNull());
    act(() => store.getState().setCurrent(13));
    await act(async () => new Promise((r) => setTimeout(r, 0)));
    expect(scope).toHaveTextContent("Syntaxe de l’image 12 (rang de décodage en lecture…)");
    act(() => release?.());
    await waitFor(() => expect(scope).toHaveTextContent("Syntaxe de l’image 12 (rang de décodage 112)"));
    expect(start).toHaveAttribute("aria-disabled", "false");
    fireEvent.click(start);
    await waitFor(() => expect(viewExports(transport)).toHaveLength(1));
    expect(viewExports(transport)[0]?.export.view).toEqual({ type: "syntax_tree", video: SYNTHETIC_VIDEO, decode_idx: 112 });
  });

  test("an unreadable frame rank is said in the dialog", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine().on("frames_window", (r) => ({ type: "session_closed", session: r.session }));
    renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Transport" }));
    exportMenu();
    pickExport("Données de l’image…");
    const dialog = screen.getByTestId("export-dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Rang de décodage de l’image 12 illisible");
    expect(dialog).toHaveAttribute("data-state", "failed");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    expect(viewExports(transport)).toHaveLength(0);
  });

  test("a frame missing from the index is said in the dialog", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine().on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: [] },
    }));
    renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Transport" }));
    exportMenu();
    pickExport("Données de l’image…");
    const dialog = screen.getByTestId("export-dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Image 12 absente de l’index");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    expect(viewExports(transport)).toHaveLength(0);
  });

  test("structure and frame data are offered by the export menu", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine();
    renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Transport" }));
    exportMenu();
    pickExport("Données de l’image…");
    let dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).getByTestId("export-scope")).toHaveTextContent("Données de l’image 12 (rang de décodage 112)");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    await waitFor(() => expect(viewExports(transport)).toHaveLength(1));
    expect(viewExports(transport)[0]?.export.view).toEqual({ type: "frame_data", video: SYNTHETIC_VIDEO, decode_idx: 112 });
    await finishExport(transport, 9);
    exportMenu();
    pickExport("Structure du fichier…");
    dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).getByTestId("export-scope")).toHaveTextContent("Structure du fichier");
    expect(within(dialog).getByTestId("export-path")).toHaveValue("/synthetic/one_program-arbre.csv");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    await waitFor(() => expect(viewExports(transport)).toHaveLength(2));
    expect(viewExports(transport)[1]?.export.view).toEqual({ type: "structure" });
  });

  test("transport filter and bitrate window come from the views", async () => {
    covers("RPT.EXPORT.01");
    const transport = exportEngine();
    const { store } = renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    fireEvent.click(viewTabs().getByRole("tab", { name: "Transport" }));
    fireEvent.change(await screen.findByTestId("tr-filter-pid"), { target: { value: String(0x0101) } });
    expect(store.getState().trFilter).toEqual({ by: "pid", value: 0x0101 });
    exportMenu();
    pickExport("Vue Transport…");
    let dialog = await screen.findByTestId("export-dialog");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    await waitFor(() => expect(viewExports(transport)).toHaveLength(1));
    expect(viewExports(transport)[0]?.export.view).toEqual({ type: "tr_summary", pids: [0x0101] });
    await finishExport(transport, 9);
    fireEvent.click(viewTabs().getByRole("tab", { name: "Débits" }));
    fireEvent.change(await screen.findByTestId("br-window"), { target: { value: "100" } });
    expect(store.getState().bitrateWindowMs).toBe(100);
    exportMenu();
    pickExport("Vue Débits…");
    dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).getByTestId("export-scope")).toHaveTextContent("fenêtre de 100 ms");
    fireEvent.click(within(dialog).getByTestId("export-start"));
    await waitFor(() => expect(viewExports(transport)).toHaveLength(2));
    expect(viewExports(transport)[1]?.export.view).toEqual({ type: "bitrates", window_ms: 100 });
  });
  test("transport and bitrate exports say their content is partial while the transport analysis runs", async () => {
    const transport = exportEngine();
    const { store } = renderWithApp(<Shell />, { transport, prefs: { hidden: SHOWN }, state: ready });
    const job = (state: "running" | "done") => ({ ...syntheticJob(3, state, 1), kind: "transport" as const });
    act(() => store.setState({ jobs: { 3: job("running") } }));
    fireEvent.click(viewTabs().getByRole("tab", { name: "Transport" }));
    exportMenu();
    pickExport("Vue Transport…");
    let dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).getByTestId("export-partial")).toHaveTextContent("Analyse du transport en cours");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("export-dialog")).toBeNull());
    fireEvent.click(viewTabs().getByRole("tab", { name: "Débits" }));
    exportMenu();
    pickExport("Vue Débits…");
    dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).getByTestId("export-partial")).toBeInTheDocument();
    // Passe finie pendant que le dialogue est ouvert : l'avis disparaît.
    act(() => store.setState({ jobs: { 3: job("done") } }));
    expect(within(dialog).queryByTestId("export-partial")).toBeNull();
    // Structure : jamais dite partielle.
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("export-dialog")).toBeNull());
    act(() => store.setState({ jobs: { 3: job("running") } }));
    exportMenu();
    pickExport("Structure du fichier…");
    dialog = await screen.findByTestId("export-dialog");
    expect(within(dialog).queryByTestId("export-partial")).toBeNull();
  });

  test("missing recent file keeps the main screen", async () => {
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("open", () => ({ type: "io", kind: "not_found" }));
    const gone = { path: "/data/gone.ts", size: 10, modifiedMs: 5, openedAt: 1 };
    renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN, recent: [gone] },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      },
    });
    // La liste dit le fichier introuvable (le disque ne l'a plus).
    fireEvent.click(screen.getByRole("button", { name: "Récents" }));
    await waitFor(() => expect(screen.getByTestId("recent-row")).toHaveAttribute("data-state", "missing"));
    // Entrée sur un fichier introuvable : le moteur fermerait le fichier courant pour un échec
    // annoncé, rien n'est donc ouvert ; l'écran principal garde son fichier et reste utilisable.
    fireEvent.keyDown(screen.getByTestId("recent-list"), { key: "Enter" });
    expect(transport.calls.filter((c) => c.method === "open")).toEqual([]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByTestId("recent-list")).toBeInTheDocument();
    fireEvent.keyDown(screen.getByTestId("recent-list"), { key: "Escape" });
    expect(screen.queryByTestId("recent-list")).toBeNull();
    expect(screen.getByTestId("shell")).not.toHaveAttribute("inert");
    expect(screen.getByTestId("panel-structure")).toBeInTheDocument();
    expect(viewTabs().getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("button", { name: "Récents" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "Analyse" }));
    expect(screen.getAllByRole("menuitem")).toHaveLength(3);
  });

  test("shortcuts dialog lists exactly the keys bound by the views", async () => {
    bound.clear();
    renderWithApp(<Shell />, {
      transport: new FakeTransport().on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() })),
      prefs: { hidden: SHOWN },
      state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } },
    });
    // Vidéo montée d'office ; Syntaxe ensuite (Alt+2) : chaque vue câble ses touches à son montage.
    fireEvent.keyDown(document.body, alt(2));
    cleanup();
    // Onglet Boîtes d'un MP4 (6e onglet d'une piste vidéo : Alt+6), touches de la vue.
    renderWithApp(<Shell />, {
      transport: new FakeTransport()
        .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticMp4Tree() }))
        .on("boxes", (r) => ({ type: "ready", session: r.session, value: { boxes: [], truncated: false } }))
        .on("box_groups", (r) => ({ type: "ready", session: r.session, value: { groups: [] } })),
      prefs: { hidden: SHOWN },
      state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: 1, pid: 1 } },
    });
    await waitFor(() => expect(viewTabs().getByRole("tab", { name: "Boîtes" })).toBeInTheDocument());
    fireEvent.keyDown(document.body, alt(6));
    expect(screen.getByTestId("boxes-view")).toBeInTheDocument();
    const listed = new Set(shortcutGroups().flatMap((g) => g.rows.flatMap((r) => r.keys)));
    expect([...bound].filter((k) => !listed.has(k))).toEqual([]);
    // Touches de la ligne qui a le focus : liées par elle, pas par `useShortcuts`.
    const ofRow = shortcutGroups().flatMap((g) => g.rows.filter((r) => r.ofRow === true).flatMap((r) => r.keys));
    expect(ofRow).toEqual(["Enter", "Ctrl+Enter"]);
    expect([...listed].filter((k) => !bound.has(k) && !ofRow.includes(k))).toEqual([]);
  });

  test("a lone fragment's report position opens the Boxes tab on the box (file scope, no Segments tab)", async () => {
    covers("MP4.CHECK.01");
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticMp4Tree({ kind: "fragment" }) }))
      .on("boxes", (r) => ({
        type: "ready",
        session: r.session,
        value: { boxes: r.path.length === 0 ? [syntheticBox("moof", [0], 0, 400), syntheticBox("mdat", [1], 400, 9_000)] : [], truncated: false },
      }))
      .on("box_detail", (r) => ({ type: "ready", session: r.session, value: syntheticDetail("moof", 0, 400) }))
      .on("box_goto", (r) => ({ type: "ready", session: r.session, value: { path: [0], offset: 0, fragment: 0 } }));
    const base = syntheticReadySession(1);
    const session = { ...base, file: base.file === null ? null : { ...base.file, root: { type: "bmff" as const, kind: "fragment" as const } } };
    const { store } = renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: { sessionId: 1, session, selection: { video: 1, pid: 1 } },
    });
    await waitFor(() => expect(viewTabs().getAllByRole("tab").map((t) => t.textContent)).toEqual(["Vidéo", "Syntaxe", "Boîtes"]));
    act(() => store.getState().showBox({ type: "file" }, 0x10));
    await waitFor(() => expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "boxes"));
    // Boîte trouvée et montrée dans le détail (jsdom ne mesure pas l'arbre : pas de test de ligne).
    await waitFor(() => expect(screen.getByTestId("box-detail-head")).toHaveTextContent("moof"));
    expect(transport.calls.filter((c) => c.method === "box_goto").at(-1)?.request).toMatchObject({ scope: { type: "file" }, target: { type: "offset", offset: 0x10 } });
    expect(store.getState().boxTarget).toBeNull();
  });

  test("tab leds show the state and the counters the engine renders", async () => {
    const tr: RunState[] = ["running"];
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("analyses", (r) => ({
        session: r.session,
        value: {
          analyses: [
            { kind: "tr101290", available: true, current: analysisRef("tr101290", tr[0] ?? "running"), auto: true },
            { kind: "bitrate", available: true, current: null, auto: true },
            { kind: "syntax", available: true, current: analysisRef("syntax", "complete"), auto: true },
          ],
          videos: [{ video: SYNTHETIC_VIDEO, pass: { type: "done" }, unjudged: [] }],
        },
      }))
      .on("report_counts", (r) => {
        const families = r.filter?.families ?? [];
        const warnings = families.includes("tr101290") && tr[0] === "complete" ? 2 : 0;
        return { type: "ready", session: r.session, value: { errors: 0, warnings, infos: 0, muted: 0, runs: [0] } };
      });
    const { store } = renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
      },
    });
    const led = (name: string) => viewTabs().getByRole("tab", { name }).querySelector(".led");
    await waitFor(() => expect(led("Syntaxe")).toHaveAttribute("data-state", "ok"));
    expect(led("Transport")).toHaveAttribute("data-state", "run");
    expect(led("Vidéo")).toBeNull();
    expect(led("Débits")).toBeNull();
    // Compteurs lus par famille : syntaxe et vidéo, puis TR 101 290 et transport.
    const filters = transport.calls
      .filter((c) => c.method === "report_counts")
      .map((c) => (c.request as ReportCountsRequest).filter?.families);
    expect(filters).toContainEqual(["syntax", "video"]);
    expect(filters).toContainEqual(["tr101290", "transport"]);
    // Un pas d'image ne relit rien.
    const reads = (): number => transport.calls.filter((c) => c.method === "report_counts" || c.method === "analyses").length;
    const before = reads();
    act(() => store.getState().setCurrent(1));
    act(() => store.getState().setCurrent(2));
    await act(async () => Promise.resolve());
    expect(reads()).toBe(before);
    // Passe finie avec deux avertissements : relue sur l'état de la tâche et les compteurs.
    tr[0] = "complete";
    act(() => transport.emit({ type: "job", job: { ...syntheticJob(3, "done", 1), kind: "transport" } }));
    act(() => transport.emit({ type: "report_counts", session: 1, counts: { errors: 0, warnings: 2, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(led("Transport")).toHaveAttribute("data-state", "warn"));
  });

  test("a cancelled transport analysis leaves its tab led inactive", async () => {
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("analyses", (r) => ({
        session: r.session,
        value: {
          analyses: [
            { kind: "tr101290", available: true, current: analysisRef("tr101290", "cancelled"), auto: true },
            { kind: "bitrate", available: true, current: null, auto: true },
            { kind: "syntax", available: true, current: null, auto: false },
          ],
        },
      }))
      .on("report_counts", (r) => ({ type: "ready", session: r.session, value: { errors: 0, warnings: 0, infos: 0, muted: 0, runs: [0] } }));
    renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: { sessionId: 1, session: syntheticReadySession(1), selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO } },
    });
    await waitFor(() => expect(transport.calls.some((c) => c.method === "analyses")).toBe(true));
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "report_counts").length).toBeGreaterThanOrEqual(2));
    await act(async () => Promise.resolve());
    const tab = viewTabs().getByRole("tab", { name: "Transport" });
    expect(tab.querySelector(".led")).toHaveAttribute("data-state", "off");
    expect(viewTabs().getByRole("tab", { name: "Syntaxe" }).querySelector(".led")).toHaveAttribute("data-state", "off");
  });

  test("view header gives codec and definition next to the pid once read", async () => {
    // Lectures de l'image 0 gardées (en-tête, panneau Données) : réglées ensemble par le test.
    const held: (() => void)[] = [];
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("frame_data", (r) =>
        r.decode_idx === 0
          ? new Promise((resolve) => {
              held.push(() => resolve({ type: "ready", session: r.session, value: syntheticFrameData(0, SYNTHETIC_VIDEO) }));
            })
          : { type: "ready", session: r.session, value: syntheticFrameData(r.decode_idx, SYNTHETIC_VIDEO) },
      );
    const { store } = renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
      },
    });
    const head = screen.getByTestId("stream-head");
    // Définition pas encore lue : codec (de l'arbre) et PID seuls.
    await waitFor(() => expect(plainText(head.textContent)).toBe("0x0100 · H.264"));
    await waitFor(() => expect(held.length).toBeGreaterThan(0));
    act(() => held.splice(0).forEach((f) => f()));
    await waitFor(() => expect(plainText(head.textContent)).toBe("0x0100 · H.264 Main 10 · 1280 × 720p50"));
    // Un pas d'image ne relit pas la définition.
    const reads = (): number => transport.calls.filter((c) => c.method === "frame_data" && (c.request as { decode_idx: number }).decode_idx === 0).length;
    const before = reads();
    act(() => store.getState().setCurrent(1));
    await act(async () => Promise.resolve());
    expect(reads()).toBe(before);
    // Flux audio de codec inconnu : son PID seul.
    act(() => store.setState({ selection: { video: null, pid: 0x0101 } }));
    await waitFor(() => expect(plainText(screen.getByTestId("stream-head").textContent)).toBe("0x0101"));
  });

  // Retour du porteur : « PID · codec profil · L × H » + balayage + cadence (EBU : « 1080i50 »).
  test.each([
    ["progressive 50 fps", { codec: "hevc", scan: "progressive", frame_rate: { num: 50, den: 1 }, width: 3840, height: 2160 }, "0x0100 · H.264 Main 10 · 3840 × 2160p50"],
    ["interlaced 25 images/s h264 shows 50 fields", { codec: "h264", scan: "interlaced", frame_rate: { num: 25, den: 1 }, width: 1920, height: 1080 }, "0x0100 · H.264 Main 10 · 1920 × 1080i50"],
    ["interlaced 25 images/s hevc shows 50 fields", { codec: "hevc", scan: "interlaced", frame_rate: { num: 25, den: 1 }, width: 1920, height: 540 }, "0x0100 · H.264 Main 10 · 1920 × 540i50"],
    ["ntsc rate with a decimal comma", { codec: "h264", scan: "progressive", frame_rate: { num: 30000, den: 1001 }, width: 1280, height: 720 }, "0x0100 · H.264 Main 10 · 1280 × 720p29,97"],
    ["no frame rate", { codec: "hevc", scan: "progressive", frame_rate: null, width: 1280, height: 720 }, "0x0100 · H.264 Main 10 · 1280 × 720p"],
    ["no profile", { codec: "hevc", scan: "progressive", frame_rate: { num: 25, den: 1 }, width: 1280, height: 720, profile: { type: "name", name: "" } }, "0x0100 · H.264 · 1280 × 720p25"],
  ] as const)("view header composes the stream line: %s", async (_name, seqOverride, expected) => {
    const transport = new FakeTransport()
      .on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }))
      .on("frame_data", (r) => {
        const d = syntheticFrameData(r.decode_idx, SYNTHETIC_VIDEO);
        return { type: "ready", session: r.session, value: { ...d, sequence: d.sequence === null ? null : ({ ...d.sequence, ...seqOverride }) } };
      });
    renderWithApp(<Shell />, {
      transport,
      prefs: { hidden: SHOWN },
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
        current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
      },
    });
    await waitFor(() => expect(plainText(screen.getByTestId("stream-head").textContent)).toBe(expected));
  });
});
