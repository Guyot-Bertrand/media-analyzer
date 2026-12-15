import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import {
  SYNTHETIC_VIDEO,
  syntheticReadySession,
  syntheticSettings,
  syntheticStructure,
} from "../../test/fixtures/syntheticEngine";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { TabBar } from "../Tabs/Tabs";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { AppShell } from "./AppShell";
import { layoutFor } from "./layout";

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
      // Un premier choix fixe les trois panneaux à partir de l'état affiché.
      fireEvent.keyDown(document.body, ctrl(1));
      expect(store.getState().prefs.hidden).toEqual({ structure: false, data: true, report: true });
    } finally {
      window.innerWidth = width;
    }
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
    expect(names()).toEqual(["Vidéo", "Syntaxe", "Transport", "Débits"]);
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
    // Débits ⇒ TR 101 290 (Ctrl+,), Syntaxe ⇒ Affichage.
    fireEvent.click(viewTabs().getByRole("tab", { name: "Débits" }));
    fireEvent.keyDown(document.body, { key: ",", ctrlKey: true });
    expect(await section()).toBe("TS / TR 101 290");
    fireEvent.keyDown(screen.getByRole("dialog", { name: "Réglages" }), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    fireEvent.click(viewTabs().getByRole("tab", { name: "Syntaxe" }));
    fireEvent.keyDown(document.body, { key: ",", ctrlKey: true });
    expect(await section()).toBe("Affichage");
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
    // « Bientôt » sans raccourci (comme les menus vides) : rien qui promette une action absente.
    expect(screen.getByRole("tooltip")).toHaveTextContent("Rouvrir un fichier récent (bientôt)");
    expect(screen.getByRole("tooltip")).not.toHaveTextContent("Ctrl");
    fireEvent.mouseLeave(recent);
    act(() => recent.focus());
    expect(screen.getByRole("tooltip")).toHaveTextContent("Rouvrir un fichier récent (bientôt)");
    act(() => recent.blur());
    const exportView = screen.getByRole("button", { name: "Exporter la vue" });
    expect(exportView).toHaveAttribute("aria-disabled", "true");
    fireEvent.mouseEnter(exportView);
    expect(screen.getByRole("tooltip")).toHaveTextContent("(bientôt)");
    expect(screen.getByRole("tooltip")).not.toHaveTextContent("Ctrl");
    fireEvent.mouseLeave(exportView);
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
