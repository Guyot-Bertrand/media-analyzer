// Export de diagnostic (DIAG.EXPORT.01), dans l'application entière : menus Fichier et Aide, dialogue d'échec
// d'ouverture, nom proposé, image figée, issue de l'export.
import type { ExportDiagnosticRequest, JobInfo, Session } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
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

/** Hôte où les chemins `present` existent. */
const hostWith = (...present: string[]): Host => ({
  ...fakeHost,
  stat: (p) => Promise.resolve(present.includes(p) ? { isFile: true, size: 1, modifiedMs: 1 } : null),
});

function app(state: Partial<AppState>, o: { transport?: FakeTransport; host?: Host; locale?: RenderLocale } = {}) {
  const transport = o.transport ?? engine();
  const settings = { ...syntheticSettings(), logs: null };
  if (o.locale === "en") settings.ui = { ...settings.ui, language: "en" };
  return renderWithApp(<App />, { transport, host: o.host ?? fakeHost, state: { settings, ...state } });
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
async function failOpening(host: Host = fakeHost) {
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
    const view = app(ready, { host: hostWith("/synthetic/diagnostic.txt", "/synthetic/diagnostic-2.txt") });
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
    const host: Host = { ...fakeHost, stat: () => new Promise((resolve) => (answer = () => resolve(null))) };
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
    app({ ...ready, session: { ...session, file } }, { host: { ...fakeHost, home: () => Promise.resolve("/home/demo") } });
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
    expect(lines[2]).toHaveTextContent(/^Rien n'est envoyé/);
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
});
