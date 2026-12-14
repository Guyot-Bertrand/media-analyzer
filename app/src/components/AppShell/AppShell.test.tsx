import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import {
  SYNTHETIC_VIDEO,
  syntheticReadySession,
  syntheticStructure,
} from "../../test/fixtures/syntheticEngine";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { TabBar } from "../Tabs/Tabs";
import { AppShell } from "./AppShell";
import { layoutFor } from "./layout";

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
    const { store, unmount } = renderWithApp(<AppShell />, {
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
    renderWithApp(<AppShell />, { prefs });
    expect(Number(panelSize("structure"))).toBe(0);
    expect(Number(panelSize("report"))).toBe(0);
    expect(panelSize("data")).toBe(before);
    expect(screen.getByTestId("rail-structure")).toBeInTheDocument();
    expect(screen.getByTestId("rail-report")).toBeInTheDocument();
  });

  test("panel toggles and rails show the hidden panels again", () => {
    const { store } = renderWithApp(<AppShell />, { prefs: { layout: LAYOUT, hidden: SHOWN } });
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
      const { store } = renderWithApp(<AppShell />);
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
    // jsdom n'a pas WebGL2 : la vue Vidéo le signale (journal attendu).
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const transport = new FakeTransport().on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: syntheticStructure(),
    }));
    const { store } = renderWithApp(<AppShell />, {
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
    expect(error).toHaveBeenCalledWith("video renderer unavailable", expect.any(Error));
    error.mockRestore();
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
    const { store } = renderWithApp(<AppShell />, { prefs: { hidden: SHOWN } });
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
    expect(screen.getByRole("tooltip")).toHaveTextContent("Fichiers récents");
    fireEvent.mouseLeave(recent);
    act(() => recent.focus());
    expect(screen.getByRole("tooltip")).toHaveTextContent("Fichiers récents");
    fireEvent.click(recent);
    expect(store.getState().prefs.recent).toEqual([]);
    expect(screen.getByTestId("session")).toHaveAttribute("data-state", "idle");
  });

  test("path field opens the file and the session witness follows the store", async () => {
    const transport = new FakeTransport().on("open", () => 1);
    const { store } = renderWithApp(<AppShell />, { transport, prefs: { hidden: SHOWN } });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "  /synthetic/one_program.ts " } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() =>
      expect(transport.calls).toContainEqual({ method: "open", request: { path: "/synthetic/one_program.ts" } }),
    );
    // Ouverture lancée : le focus quitte le champ pour la vue (raccourcis actifs).
    await waitFor(() => expect(screen.getByTestId("view")).toHaveFocus());
    act(() => store.setState({ sessionId: 1, session: syntheticReadySession(1) }));
    expect(screen.getByTestId("session")).toHaveAttribute("data-state", "ready");
    // Nom du fichier dans la barre de titre et dans la barre d'état.
    expect(screen.getAllByText("one_program.ts")).toHaveLength(2);
    expect(screen.getByTestId("status-file")).toHaveTextContent("one_program.ts");
    // Ctrl+O : focus dans le champ du chemin.
    act(() => (document.activeElement as HTMLElement | null)?.blur());
    fireEvent.keyDown(document.body, { key: "o", code: "KeyO", ctrlKey: true });
    expect(field).toHaveFocus();
  });

  test("a failed open shows the error dialog, never a system code", async () => {
    const transport = new FakeTransport().on("open", () => ({ type: "io", kind: "not_found" }));
    renderWithApp(<AppShell />, { transport, prefs: { hidden: SHOWN } });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/synthetic/absent.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Fichier ou dossier introuvable.");
    expect(dialog).toHaveTextContent("/synthetic/absent.ts");
    // Coque inerte derrière le dialogue.
    expect(screen.getByTestId("shell")).toHaveAttribute("inert");
    fireEvent.click(screen.getByRole("button", { name: "Choisir un autre fichier…" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByTestId("shell")).not.toHaveAttribute("inert");
    expect(field).toHaveFocus();
  });

  test("an unexpected open rejection shows a generic message", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const transport = new FakeTransport().on("open", () => {
      throw new Error("boom");
    });
    renderWithApp(<AppShell />, { transport, prefs: { hidden: SHOWN } });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/synthetic/a.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Échec de la communication avec le moteur.");
    expect(dialog.textContent).not.toMatch(/boom/);
    expect(error).toHaveBeenCalledWith("open failed", expect.any(Error));
    error.mockRestore();
  });

  test("a session that fails after opening shows its error", async () => {
    const transport = new FakeTransport().on("open", () => 2);
    const { store } = renderWithApp(<AppShell />, { transport, prefs: { hidden: SHOWN } });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/synthetic/x.mxf" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
    act(() =>
      store.setState({
        sessionId: 2,
        session: {
          session: 2,
          state: "failed",
          file: null,
          suggested: null,
          error: { type: "unsupported", reason: "unrecognized" },
        },
      }),
    );
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveAccessibleName("Format non pris en charge pour l’instant");
    expect(screen.getByTestId("session")).toHaveAttribute("data-state", "failed");
  });
});
