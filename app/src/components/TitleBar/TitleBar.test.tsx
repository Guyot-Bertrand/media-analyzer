import type { JobInfo } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { FileStat, HostInfo } from "../../api/types";
import type { AppState } from "../../store/app";
import type { RecentFile } from "../../store/prefs";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticJob, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { BUTTON_KEYS } from "../ThumbnailBar/NavButton";
import { TitleBar } from "./TitleBar";

function renderBar(
  info: HostInfo | null,
  o: { recent?: RecentFile[]; stat?: (p: string) => Promise<FileStat | null>; onOpenRecent?: (p: string) => void; state?: Partial<AppState>; transport?: FakeTransport } = {},
) {
  return renderWithApp(
    <TitleBar
      compact={false}
      hidden={{ structure: false, report: false, data: false }}
      onTogglePanel={() => undefined}
      onOpen={() => undefined}
      onOpenUrl={() => undefined}
      onOpenRecent={o.onOpenRecent ?? (() => undefined)}
      onCloseFile={() => undefined}
      onSettings={() => undefined}
      file={null}
      navigation={null}
    />,
    {
      state: { hostInfo: info, ...o.state },
      prefs: { recent: o.recent ?? [] },
      host: { ...fakeHost, stat: o.stat ?? (() => Promise.resolve(null)) },
      ...(o.transport === undefined ? {} : { transport: o.transport }),
    },
  );
}

function fileMenuEntries(): string[] {
  fireEvent.click(screen.getByRole("button", { name: "Fichier" }));
  return screen.getAllByRole("menuitem").map((e) => e.querySelector(".menu-item-label")?.textContent ?? "");
}

describe("quit entry of the file menu", () => {
  test.each(["foreground", "window"] as const)("present in %s mode", (mode) => {
    renderBar({ version: "0.6.0", mode, token: false });
    expect(fileMenuEntries()).toEqual(["Ouvrir…", "Ouvrir une URL…", "Exporter un diagnostic…", "Quitter l’application"]);
  });

  test.each(["serve", "dev"] as const)("absent in %s mode", (mode) => {
    renderBar({ version: "0.6.0", mode, token: false });
    expect(fileMenuEntries()).toEqual(["Ouvrir…", "Ouvrir une URL…", "Exporter un diagnostic…"]);
  });

  test("absent while the mode is unknown", () => {
    renderBar(null);
    expect(fileMenuEntries()).toEqual(["Ouvrir…", "Ouvrir une URL…", "Exporter un diagnostic…"]);
  });
});

const recent = (path: string): RecentFile => ({ path, size: 10, modifiedMs: 5, openedAt: 1 });
const present = (): Promise<FileStat | null> => Promise.resolve({ isFile: true, size: 10, modifiedMs: 5 });
const absent = (): Promise<FileStat | null> => Promise.resolve(null);

describe("recent files button", () => {
  test("is inactive and says why without any recent file", () => {
    renderBar(null);
    const button = screen.getByRole("button", { name: "Récents" });
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveAttribute("data-tip", "Aucun fichier récent");
    fireEvent.click(button);
    expect(screen.queryByTestId("recent-list")).toBeNull();
  });

  test("opens the list under the button, escape closes it and gives the focus back", async () => {
    renderBar(null, { recent: [recent("/data/a.ts"), recent("/data/b.ts")], stat: present });
    const button = screen.getByRole("button", { name: "Récents" });
    expect(button).not.toHaveAttribute("aria-disabled");
    fireEvent.click(button);
    const list = await screen.findByRole("listbox", { name: "Fichiers récents" });
    expect(within(list).getAllByTestId("recent-row")).toHaveLength(2);
    expect(list).toHaveFocus();
    fireEvent.keyDown(list, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(button).toHaveFocus();
  });

  test("enter opens the chosen file and closes the list", async () => {
    const onOpenRecent = vi.fn();
    renderBar(null, { recent: [recent("/data/a.ts"), recent("/data/b.ts")], stat: present, onOpenRecent });
    fireEvent.click(screen.getByRole("button", { name: "Récents" }));
    const list = await screen.findByRole("listbox");
    fireEvent.keyDown(list, { key: "ArrowDown" });
    fireEvent.keyDown(list, { key: "Enter" });
    expect(onOpenRecent).toHaveBeenCalledWith("/data/b.ts");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  test("says a file removed from the disk is missing and does not open it", async () => {
    const onOpenRecent = vi.fn();
    renderBar(null, { recent: [recent("/data/gone.ts")], stat: absent, onOpenRecent });
    fireEvent.click(screen.getByRole("button", { name: "Récents" }));
    await waitFor(() => expect(screen.getByTestId("recent-row")).toHaveAttribute("data-state", "missing"));
    expect(screen.getByTestId("recent-state")).toHaveTextContent("Introuvable");
    expect(screen.getByTestId("recent-info")).toHaveTextContent("Fichier introuvable");
    // Entrée et clic : rien n'est ouvert, le panneau reste ouvert sur l'explication.
    fireEvent.keyDown(screen.getByTestId("recent-list"), { key: "Enter" });
    fireEvent.click(screen.getByTestId("recent-row"));
    expect(onOpenRecent).not.toHaveBeenCalled();
    expect(screen.getByTestId("recent-list")).toBeInTheDocument();
    expect(screen.getByRole("banner")).toBeInTheDocument();
  });
});

const READY: Partial<AppState> = { sessionId: 1, session: syntheticReadySession(1) };
const job = (n: number, kind: JobInfo["kind"], state: JobInfo["state"]): JobInfo => ({ ...syntheticJob(n, state), kind });

function analysisMenu(): Record<string, boolean> {
  fireEvent.click(screen.getByRole("button", { name: "Analyse" }));
  return Object.fromEntries(
    screen.getAllByRole("menuitem").map((e) => [e.querySelector(".menu-item-label")?.textContent ?? "", e.getAttribute("aria-disabled") !== "true"]),
  );
}

const transportOf = (): FakeTransport =>
  new FakeTransport().on("start_analysis", (r) => ({ session: r.session, value: { jobs: [] } })).on("cancel_job", () => null);

describe("analysis menu", () => {
  test("every entry is inactive without a ready session", () => {
    renderBar(null);
    expect(analysisMenu()).toEqual({
      "Lancer TR 101 290 et débits": false,
      "Contrôler la syntaxe": false,
      Interrompre: false,
    });
  });

  test("launches the transport pass and the syntax check like the view buttons", async () => {
    const transport = transportOf();
    renderBar(null, { state: READY, transport });
    expect(analysisMenu()).toEqual({
      "Lancer TR 101 290 et débits": true,
      "Contrôler la syntaxe": true,
      Interrompre: false,
    });
    fireEvent.click(screen.getByRole("menuitem", { name: /Lancer TR 101 290 et débits/ }));
    await waitFor(() => expect(transport.calls.map((c) => c.method)).toEqual(["start_analysis"]));
    expect(transport.calls[0]?.request).toEqual({ session: 1, kinds: ["tr101290", "bitrate"] });
    fireEvent.click(screen.getByRole("button", { name: "Analyse" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /Contrôler la syntaxe/ }));
    await waitFor(() => expect(transport.calls).toHaveLength(2));
    expect(transport.calls[1]?.request).toEqual({ session: 1, kinds: ["syntax"] });
  });

  test("a running transport pass can only be interrupted, not launched again", async () => {
    const transport = transportOf();
    renderBar(null, { state: { ...READY, jobs: { 7: job(7, "transport", "running") } }, transport });
    expect(analysisMenu()).toEqual({
      "Lancer TR 101 290 et débits": false,
      "Contrôler la syntaxe": true,
      Interrompre: true,
    });
    // Entrée inactive : ni action, ni fermeture.
    fireEvent.click(screen.getByRole("menuitem", { name: /Lancer TR 101 290 et débits/ }));
    expect(transport.calls).toHaveLength(0);
    fireEvent.click(screen.getByRole("menuitem", { name: /Interrompre/ }));
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    expect(transport.calls[0]).toEqual({ method: "cancel_job", request: { session: 1, job: 7 } });
  });

  test("interrupt also stops a running syntax check, and only then is it active", async () => {
    const transport = transportOf();
    const { store } = renderBar(null, { state: { ...READY, jobs: { 3: job(3, "syntax_check", "running") } }, transport });
    expect(analysisMenu()["Interrompre"]).toBe(true);
    fireEvent.click(screen.getByRole("menuitem", { name: /Interrompre/ }));
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    expect(transport.calls[0]).toEqual({ method: "cancel_job", request: { session: 1, job: 3 } });
    // Les deux tâches vivantes : chacune est interrompue.
    act(() => store.setState({ jobs: { 3: job(3, "syntax_check", "running"), 7: job(7, "transport", "pending") } }));
    fireEvent.click(screen.getByRole("button", { name: "Analyse" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /Interrompre/ }));
    await waitFor(() => expect(transport.calls).toHaveLength(3));
    expect(transport.calls.slice(1).map((c) => (c.request as { job: number }).job).sort()).toEqual([3, 7]);
    // Plus aucune analyse vivante : inactif.
    act(() => store.setState({ jobs: { 3: job(3, "syntax_check", "done") } }));
    expect(analysisMenu()["Interrompre"]).toBe(false);
  });

  test("a refused action of the menu is said in an error dialog", async () => {
    const transport = new FakeTransport().on("start_analysis", () => ({ type: "io", kind: "not_found" }));
    renderBar(null, { state: READY, transport });
    analysisMenu();
    fireEvent.click(screen.getByRole("menuitem", { name: /Contrôler la syntaxe/ }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Fichier ou dossier introuvable.");
    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
  });

  test("the syntax check follows the state of its last job", () => {
    const { store } = renderBar(null, { state: { ...READY, jobs: { 3: job(3, "syntax_check", "running") } } });
    const syntax = (): boolean | undefined => analysisMenu()["Contrôler la syntaxe"];
    expect(syntax()).toBe(false);
    for (const [state, enabled] of [["done", false], ["failed", true], ["cancelled", true]] as const) {
      fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
      act(() => store.setState({ jobs: { 3: job(3, "syntax_check", state) } }));
      expect(syntax(), state).toBe(enabled);
    }
  });
});

describe("help menu and tools menu", () => {
  test("there is no tools menu", () => {
    renderBar(null);
    expect(screen.queryByRole("button", { name: "Outils" })).toBeNull();
    expect(screen.getByRole("button", { name: "Aide" })).toBeInTheDocument();
  });

  test("lists the shortcuts from the code constants", () => {
    renderBar({ version: "0.6.0", mode: "dev", token: false });
    fireEvent.click(screen.getByRole("button", { name: "Aide" }));
    expect(screen.getAllByRole("menuitem").map((e) => e.querySelector(".menu-item-label")?.textContent)).toEqual([
      "Raccourcis clavier",
      "Exporter un diagnostic…",
      "À propos",
    ]);
    fireEvent.click(screen.getByRole("menuitem", { name: /Raccourcis clavier/ }));
    const dialog = screen.getByRole("dialog", { name: "Raccourcis clavier" });
    const text = dialog.textContent ?? "";
    // Une ligne par bouton de navigation, dans l'ordre de `BUTTON_KEYS`.
    expect(within(dialog).getAllByRole("listitem").slice(0, Object.keys(BUTTON_KEYS).length).map((li) => li.querySelector("kbd")?.textContent)).toEqual([
      "Début",
      "Ctrl+←",
      "←",
      "→",
      "Ctrl+→",
      "Fin",
    ]);
    for (const keys of ["Ctrl+G", "F8", "Maj+F8", "Ctrl+O", "Ctrl+,", "Ctrl+1", "Alt+1"]) expect(text).toContain(keys);
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Aide" })).toHaveFocus();
  });

  test("about gives the version of the host", () => {
    renderBar({ version: "0.6.0", mode: "dev", token: false });
    fireEvent.click(screen.getByRole("button", { name: "Aide" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /À propos/ }));
    const dialog = screen.getByRole("dialog", { name: "À propos" });
    expect(dialog).toHaveTextContent("0.6.0");
  });
});
