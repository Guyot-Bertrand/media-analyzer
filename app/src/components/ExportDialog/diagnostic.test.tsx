// Export de diagnostic (DIAG.EXPORT.01), dans l'application entière : menus Fichier et Aide, dialogue d'échec
// d'ouverture, nom proposé, image figée, issue de l'export.
import type { ExportDiagnosticRequest, JobInfo, RootInfo, Session } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host, ListResult } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { NAMING_MS } from "./diagnosticName";
import { installPanelGeometry } from "../../test/panelGeometry";
import { fakeHost, renderWithApp } from "../../test/render";
import type { RenderLocale } from "../../i18n/locale";
import type { AppState } from "../../store/app";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

const VIDEO = 0x100;
const ENTRY = "Exporter un diagnostic…";

let restore: () => void = () => undefined;
beforeEach(() => {
  restore = installPanelGeometry();
});
afterEach(() => restore());

function engine(): FakeTransport {
  return new FakeTransport()
    .on("export_diagnostic", (r) => ({ session: r.session, value: { job: 9 } }))
    .on("cancel_job", () => null);
}

const requests = (t: FakeTransport): ExportDiagnosticRequest[] =>
  t.calls.filter((c) => c.method === "export_diagnostic").map((c) => c.request as ExportDiagnosticRequest);

const ready: Partial<AppState> = {
  sessionId: 1,
  session: syntheticReadySession(1),
  selection: { video: VIDEO, pid: VIDEO },
  current: { video: VIDEO, presIdx: 12 },
  published: [{ video: VIDEO, published: 25 }],
};

const failedSession = (session: number): Session => ({
  session,
  state: "failed",
  file: null,
  error: { type: "unsupported", reason: "no_video" },
  suggested: null,
});

const listing = (names: string[], truncated = false): ListResult => ({
  ok: true,
  listing: { entries: names.map((name) => ({ name, isDir: false, size: 1, modifiedMs: 1 })), truncated },
});

/** Hôte dont chaque dossier contient `names`. */
const hostWith = (...names: string[]): Host => ({ ...fakeHost, list: () => Promise.resolve(listing(names)) });

/** Hôte au dossier personnel `/home/demo` ; `list` : réponse pour un dossier. */
const hostAtHome = (list: Host["list"]): Host => ({ ...fakeHost, list, home: () => Promise.resolve("/home/demo") });
const silent = <T,>(): Promise<T> => new Promise(() => undefined);

/** Session prête dont la source est `root`. */
function readyWith(root: RootInfo): Session {
  const s = syntheticReadySession(1);
  if (s.file === null) throw new Error("fichier attendu");
  return { ...s, file: { ...s.file, root } };
}

function app(state: Partial<AppState>, o: { transport?: FakeTransport; host?: Host; locale?: RenderLocale } = {}) {
  const transport = o.transport ?? engine();
  const settings = { ...syntheticSettings(), logs: null };
  if (o.locale === "en") settings.ui = { ...settings.ui, language: "en" };
  return renderWithApp(<App />, { transport, host: o.host ?? hostWith(), state: { settings, ...state } });
}

/** Entrée « Exporter un diagnostic… » du menu `menu`, ouvert. */
function entry(menu: string, label = ENTRY): HTMLElement {
  fireEvent.click(within(screen.getByRole("navigation")).getByRole("button", { name: menu }));
  return within(screen.getByRole("menu")).getByRole("menuitem", { name: label });
}

/** Nom libre trouvé : « Exporter » est actif. */
const named = (): Promise<void> => waitFor(() => expect(screen.getByTestId("export-start")).toHaveAttribute("aria-disabled", "false"));

function exportJob(over: Partial<JobInfo>): JobInfo {
  return { job: 9, session: 1, kind: "export", priority: "background", state: "running", progress: 0, step: "writing", runs: [], error: null, ...over };
}

/** Ouverture de `/data/capture.ts` qui échoue, session 2 comprise. */
async function failOpening(host: Host = hostWith()) {
  const transport = engine().on("open", () => 2);
  const view = app({}, { transport, host });
  fireEvent.click(screen.getByTestId("welcome-open"));
  fireEvent.change(screen.getByTestId("open-path"), { target: { value: "/data/capture.ts" } });
  fireEvent.keyDown(screen.getByTestId("open-path"), { key: "Enter" });
  await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
  act(() => view.store.setState({ sessionId: 2, session: failedSession(2) }));
  return { ...view, dialog: await screen.findByRole("alertdialog") };
}

describe("diagnostic export", () => {
  test("both_menus_open_it", async () => {
    covers("DIAG.EXPORT.01");
    app(ready);
    for (const menu of ["Fichier", "Aide"]) {
      fireEvent.click(entry(menu));
      expect(screen.getByRole("dialog")).toHaveAccessibleName("Exporter un diagnostic");
      // Un seul format : aucun choix.
      expect(within(screen.getByRole("dialog")).queryByRole("radiogroup")).toBeNull();
      await named();
      fireEvent.click(screen.getByTestId("export-close"));
      expect(screen.queryByTestId("export-dialog")).toBeNull();
      await waitFor(() => expect(screen.getByRole("button", { name: menu })).toHaveFocus());
    }
  });

  test("available_after_a_failed_open", async () => {
    covers("DIAG.EXPORT.01");
    const { transport, dialog } = await failOpening();
    fireEvent.click(within(dialog).getByRole("button", { name: ENTRY }));
    // Un dialogue à la fois ; le dossier est celui du fichier en échec.
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByTestId("export-path")).toHaveValue("/data/diagnostic.txt");
    await named();
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(requests(transport)).toEqual([{ session: 2, export: { path: "/data/diagnostic.txt", lang: "fr" } }]));
    act(() => transport.emit({ type: "job", job: exportJob({ session: 2, state: "done", progress: 1 }) }));
    fireEvent.click(await screen.findByTestId("export-close"));
    // L'échec revient, avec ses actions ; fermé, le menu de l'accueil sert encore.
    fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Fermer" }));
    fireEvent.click(entry("Aide"));
    expect(screen.getByTestId("export-path")).toHaveValue("/data/diagnostic.txt");
    await named();
  });

  test("a refused open has no session to describe", async () => {
    const transport = engine().on("open", () => ({ type: "io", kind: "not_found" }));
    app({}, { transport });
    fireEvent.click(screen.getByTestId("welcome-open"));
    fireEvent.change(screen.getByTestId("open-path"), { target: { value: "/data/absent.ts" } });
    fireEvent.keyDown(screen.getByTestId("open-path"), { key: "Enter" });
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).queryByRole("button", { name: ENTRY })).toBeNull();
  });

  test("inactive_without_session_says_why", () => {
    covers("DIAG.EXPORT.01");
    const { store } = app({});
    const inactive = (menu: string): void => {
      const item = entry(menu);
      expect(item).toHaveAttribute("aria-disabled", "true");
      fireEvent.mouseEnter(item);
      expect(screen.getByRole("tooltip")).toHaveTextContent("aucun fichier ouvert");
      fireEvent.mouseLeave(item);
      fireEvent.click(item);
      expect(screen.queryByTestId("export-dialog")).toBeNull();
      fireEvent.keyDown(item, { key: "Escape" });
    };
    inactive("Fichier");
    inactive("Aide");
    // Fichier fermé : le moteur n'a plus rien à décrire.
    act(() => store.setState({ sessionId: 1, session: { ...failedSession(1), state: "closed", error: null } }));
    inactive("Aide");
  });

  test("proposed_name_has_no_file_name", async () => {
    covers("DIAG.EXPORT.01", "DIAG.PRIV.01");
    const view = app(ready, { host: hostWith("diagnostic-2.txt", "diagnostic.txt") });
    fireEvent.click(entry("Fichier"));
    // Inactif tant que le nom libre n'est pas connu : rien n'est remplacé par une touche trop rapide.
    expect(screen.getByTestId("export-start")).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(screen.getByTestId("export-start"));
    await named();
    expect(screen.getByTestId("export-path")).toHaveValue("/synthetic/diagnostic-3.txt");
    expect(requests(view.transport)).toEqual([]);
  });

  test("a typed path is never replaced by the proposal", async () => {
    let answer: () => void = () => undefined;
    const host: Host = { ...fakeHost, list: () => new Promise((resolve) => (answer = () => resolve(listing([])))) };
    const { transport } = app(ready, { host });
    fireEvent.click(entry("Fichier"));
    fireEvent.change(screen.getByTestId("export-path"), { target: { value: "/tmp/cas.txt" } });
    // Le dossier du fichier peut ne pas répondre : un autre chemin saisi suffit à exporter.
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(requests(transport)[0]?.export.path).toBe("/tmp/cas.txt"));
    await act(async () => {
      answer();
      await Promise.resolve();
    });
    expect(screen.getByTestId("export-path")).toHaveValue("/tmp/cas.txt");
  });

  test("an address or an unknown folder falls back to the home folder", async () => {
    const session = syntheticReadySession(1);
    if (session.file === null) throw new Error("fichier attendu");
    const file = { ...session.file, path: "https://hote.example/direct/a.m3u8", name: "a.m3u8" };
    app({ ...ready, session: { ...session, file } }, { host: hostAtHome(() => Promise.resolve(listing([]))) });
    fireEvent.click(entry("Fichier"));
    await named();
    expect(screen.getByTestId("export-path")).toHaveValue("/home/demo/diagnostic.txt");
  });

  test("picture_is_frozen_and_named", async () => {
    covers("DIAG.EXPORT.01");
    const { store, transport } = app(ready);
    fireEvent.click(entry("Fichier"));
    const scope = screen.getByTestId("export-scope");
    expect(scope).toHaveTextContent("Image 12");
    act(() => store.getState().setCurrent(13));
    await named();
    expect(scope).toHaveTextContent("Image 12");
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(requests(transport)).toHaveLength(1));
    expect(requests(transport)[0]?.export.picture).toEqual({ video: VIDEO, pres_idx: 12 });
  });

  test("a lost picture is not promised packets of its own", async () => {
    covers("DIAG.EXPORT.01");
    app(ready);
    fireEvent.click(entry("Fichier"));
    // Une image perdue n'a aucun paquet : c'est sa position qui est décrite.
    expect(screen.getByTestId("export-scope")).toHaveTextContent("Image 12 : les paquets TS autour de sa position");
    expect(screen.getByTestId("export-scope")).not.toHaveTextContent("ses paquets");
    await named();
  });

  test.each<[string, RootInfo]>([
    ["mp4", { type: "bmff", kind: "mp4" }],
    ["raw stream", { type: "raw_es", codec: "h264" }],
  ])("%s: no TS packet is promised", async (_, root) => {
    app({ ...ready, session: readyWith(root) });
    fireEvent.click(entry("Fichier"));
    const dialog = screen.getByTestId("export-dialog");
    expect(dialog).not.toHaveTextContent(/paquets? TS/);
    expect(screen.getByTestId("export-scope")).toHaveTextContent(/^Image 12 : son entrée d’index et celles des images voisines/);
    expect(screen.getByTestId("export-diagnostic")).toHaveTextContent(/index des images/);
    await named();
  });

  test("a source that is not open promises neither tracks nor index", async () => {
    const { dialog } = await failOpening();
    fireEvent.click(within(dialog).getByRole("button", { name: ENTRY }));
    expect(screen.getByTestId("export-scope")).toHaveTextContent(/seulement si c’est un fichier TS local/);
    const [content] = within(screen.getByTestId("export-diagnostic")).getAllByRole("listitem");
    expect(content).toHaveTextContent(/état de l’ouverture/);
    expect(content).not.toHaveTextContent(/pistes|index|rapport/);
    await named();
  });

  test("while opening, the export is offered and never under the format dialog", async () => {
    const transport = engine().on("open", () => 2);
    const { store } = app({}, { transport });
    fireEvent.click(screen.getByTestId("welcome-open"));
    fireEvent.change(screen.getByTestId("open-path"), { target: { value: "/data/a.xyz" } });
    fireEvent.keyDown(screen.getByTestId("open-path"), { key: "Enter" });
    await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
    act(() => store.setState({ sessionId: 2, session: { ...failedSession(2), state: "opening", error: null } }));
    fireEvent.click(entry("Aide"));
    await named();
    act(() => store.setState({ session: { ...failedSession(2), state: "needs_format", error: null, suggested: "ts" } }));
    expect(screen.queryByTestId("format-dialog")).toBeNull();
    fireEvent.click(screen.getByTestId("export-close"));
    expect(screen.getByTestId("format-dialog")).toBeInTheDocument();
  });

  test("without a picture the start of the file is announced", async () => {
    app({ ...ready, selection: { video: null, pid: null }, current: null });
    fireEvent.click(entry("Fichier"));
    expect(screen.getByTestId("export-scope")).toHaveTextContent("Aucune image choisie");
    await named();
  });

  test("says_nothing_is_sent", async () => {
    covers("DIAG.EXPORT.01");
    app(ready);
    fireEvent.click(entry("Fichier"));
    const lines = within(screen.getByTestId("export-diagnostic")).getAllByRole("listitem");
    expect(lines).toHaveLength(3);
    expect(lines[0]).toHaveTextContent(/^Contenu.*en-têtes de paquets.*journal/);
    expect(lines[1]).toHaveTextContent(/^Absent.*image, son.*noms réels.*fichier-1/);
    expect(lines[2]).toHaveTextContent(/^Rien n’est envoyé/);
    await named();
  });

  test("the english text says the made-up names stay in french", async () => {
    app(ready, { locale: "en" });
    fireEvent.click(entry("File", "Export a diagnostic…"));
    const lines = within(screen.getByTestId("export-diagnostic")).getAllByRole("listitem");
    expect(lines[1]).toHaveTextContent(/in French.*hote-1/);
    expect(lines[2]).toHaveTextContent(/^Nothing is sent/);
    await named();
  });

  test("cancel_and_failure", async () => {
    covers("DIAG.EXPORT.01");
    const { transport } = app(ready);
    fireEvent.click(entry("Fichier"));
    await named();
    const dialog = screen.getByTestId("export-dialog");
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    // Le bouton désactivé a perdu le focus : il reste au dialogue, pour qu'Échap annule puis ferme.
    expect(dialog).toHaveFocus();
    fireEvent.click(screen.getByTestId("export-cancel"));
    expect(transport.calls.filter((c) => c.method === "cancel_job").map((c) => c.request)).toEqual([{ session: 1, job: 9 }]);
    act(() => transport.emit({ type: "job", job: exportJob({ state: "cancelled" }) }));
    expect(screen.getByTestId("export-message")).toHaveTextContent("le fichier n’a pas été écrit");

    transport.on("export_diagnostic", (r) => ({ session: r.session, value: { job: 10 } }));
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "job", job: exportJob({ job: 10, state: "failed", error: { type: "io", kind: "access_denied" } }) }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent(/Échec de l’export.*Accès refusé/);

    transport.on("export_diagnostic", (r) => ({ session: r.session, value: { job: 11 } }));
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    act(() => transport.emit({ type: "job", job: exportJob({ job: 11, state: "done", progress: 1 }) }));
    expect(screen.getByTestId("export-message")).toHaveTextContent("Diagnostic exporté : /synthetic/diagnostic.txt");
  });

  describe("a folder that gives no checked name", () => {
    beforeEach(() => {
      vi.useFakeTimers();
    });
    afterEach(() => {
      vi.useRealTimers();
    });
    const wait = (ms: number): Promise<void> =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
      });
    const start = (): HTMLElement => screen.getByTestId("export-start");

    test("a silent folder gives way to a free name of the home folder, and it is said", async () => {
      covers("DIAG.EXPORT.01");
      app(ready, { host: hostAtHome((dir) => (dir === "/home/demo/" ? Promise.resolve(listing(["diagnostic.txt"])) : silent())) });
      fireEvent.click(entry("Fichier"));
      await wait(NAMING_MS - 10);
      expect(start()).toHaveAttribute("aria-disabled", "true");
      await wait(20);
      expect(start()).toHaveAttribute("aria-disabled", "false");
      expect(screen.getByTestId("export-path")).toHaveValue("/home/demo/diagnostic-2.txt");
      expect(screen.getByTestId("export-name-note")).toHaveTextContent("dossier personnel");
    });

    test.each<[string, Host["list"]]>([
      ["unreadable", () => Promise.resolve({ ok: false, reason: "denied" })],
      ["cut short", () => Promise.resolve(listing([], true))],
      ["in error", () => Promise.reject(new Error("panne"))],
    ])("a folder %s is never read as empty", async (_, list) => {
      app(ready, { host: hostAtHome((dir) => (dir === "/home/demo/" ? Promise.resolve(listing([])) : list(dir))) });
      fireEvent.click(entry("Fichier"));
      await wait(0);
      expect(screen.getByTestId("export-path")).toHaveValue("/home/demo/diagnostic.txt");
    });

    test("no folder answers: the name is said unchecked, until another is typed", async () => {
      covers("DIAG.EXPORT.01");
      app(ready, { host: hostAtHome(() => silent()) });
      fireEvent.click(entry("Fichier"));
      await wait(NAMING_MS + 10);
      expect(start()).toHaveAttribute("aria-disabled", "true");
      await wait(NAMING_MS + 10);
      expect(start()).toHaveAttribute("aria-disabled", "false");
      expect(screen.getByTestId("export-path")).toHaveValue("/home/demo/diagnostic.txt");
      expect(screen.getByTestId("export-name-note")).toHaveTextContent("serait remplacé");
      fireEvent.change(screen.getByTestId("export-path"), { target: { value: "/tmp/cas.txt" } });
      expect(screen.queryByTestId("export-name-note")).toBeNull();
    });

    test("even the home folder unknown leaves a way out", async () => {
      app(ready, { host: { ...fakeHost, list: () => silent(), home: () => silent() } });
      fireEvent.click(entry("Fichier"));
      await wait(2 * NAMING_MS + 20);
      expect(screen.getByTestId("export-path")).toHaveValue("/synthetic/diagnostic.txt");
      expect(screen.getByTestId("export-name-note")).toHaveTextContent("serait remplacé");
    });
  });

  test("more than 100 names taken: the next one is free", async () => {
    app(ready, { host: hostWith("diagnostic.txt", ...Array.from({ length: 150 }, (_, i) => `diagnostic-${i + 2}.txt`)) });
    fireEvent.click(entry("Fichier"));
    await named();
    expect(screen.getByTestId("export-path")).toHaveValue("/synthetic/diagnostic-152.txt");
  });

  test("once cancelled, an export that does not stop no longer holds the dialog", async () => {
    covers("DIAG.EXPORT.01");
    const { transport } = app(ready);
    fireEvent.click(entry("Fichier"));
    await named();
    const dialog = screen.getByTestId("export-dialog");
    fireEvent.click(screen.getByTestId("export-start"));
    await waitFor(() => expect(dialog).toHaveAttribute("data-state", "running"));
    // Échap annule, puis ferme : la tâche, bloquée sur un partage muet, reste « en cours ».
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(transport.calls.filter((c) => c.method === "cancel_job")).toHaveLength(1);
    expect(screen.getByTestId("export-message")).toHaveTextContent("Annulation demandée");
    expect(screen.getByTestId("export-close")).toBeInTheDocument();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByTestId("export-dialog")).toBeNull();
    expect(transport.calls.filter((c) => c.method === "cancel_job")).toHaveLength(1);
  });
});
