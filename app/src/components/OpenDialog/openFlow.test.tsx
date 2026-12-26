import type { ApiError, Session, SessionId, Settings } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

/** Règle une promesse du test et laisse ses suites s'exécuter, sous `act`. */
async function settle(resolve: () => void): Promise<void> {
  await act(async () => {
    resolve();
    await Promise.resolve();
  });
}

const CTRL_O = { key: "o", code: "KeyO", ctrlKey: true };

function failed(session: number, error: ApiError): Session {
  return { session, state: "failed", file: null, error, suggested: null };
}

/** Saisie d'un chemin dans la fenêtre d'ouverture affichée, puis Entrée. */
function enterPath(path: string): void {
  const field = screen.getByTestId("open-path");
  fireEvent.change(field, { target: { value: path } });
  fireEvent.keyDown(field, { key: "Enter" });
}

function renderApp(transport: FakeTransport, host: Host = fakeHost) {
  return renderWithApp(<App />, { transport, host, state: { settings: syntheticSettings() } });
}

describe("open flow", () => {
  test("open errors leave the application usable", async () => {
    const modified = new Date(2026, 11, 1, 10, 0).getTime();
    const host: Host = {
      ...fakeHost,
      stat: (path) =>
        Promise.resolve(path === "/synthetic/one_program.ts" ? { isFile: true, size: 4096, modifiedMs: modified } : null),
    };
    const replies: (SessionId | ApiError)[] = [{ type: "io", kind: "not_found" }, 2, 3];
    const transport = new FakeTransport().on("open", () => replies.shift() ?? { type: "internal", message: { id: "x", params: [] } });
    const { store } = renderApp(transport, host);
    const welcome = screen.getByTestId("welcome");

    // `open` rejeté : dialogue d'erreur avec le message traduit, accueil inerte, raccourcis muets.
    fireEvent.click(screen.getByTestId("welcome-open"));
    enterPath("  /data/absent.ts ");
    const missing = await screen.findByRole("alertdialog", { name: "Impossible de lire ce fichier" });
    expect(missing).toHaveTextContent("/data/absent.ts");
    expect(missing).toHaveTextContent("Fichier ou dossier introuvable.");
    expect(transport.calls[0]).toEqual({ method: "open", request: { path: "/data/absent.ts" } });
    expect(welcome).toHaveAttribute("inert");
    fireEvent.keyDown(document.body, CTRL_O);
    expect(screen.queryByTestId("open-dialog")).toBeNull();

    // « Choisir un autre fichier… » : saisie reprise, à corriger.
    fireEvent.click(within(missing).getByRole("button", { name: "Choisir un autre fichier…" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    const field = screen.getByTestId("open-path");
    expect(field).toHaveValue("/data/absent.ts");
    expect(field).toHaveFocus();

    // Session ouverte puis en échec (format non reconnu) : dit de même ; « Fermer » rend l'accueil.
    enterPath("/data/text.ts");
    await waitFor(() => expect(screen.queryByTestId("open-dialog")).toBeNull());
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("Ouverture de /data/text.ts…");
    await waitFor(() => expect(transport.calls).toHaveLength(2));
    act(() => store.setState({ sessionId: 2, session: failed(2, { type: "unsupported", reason: "unrecognized" }) }));
    const unsupported = await screen.findByRole("alertdialog", { name: "Format non pris en charge pour l’instant" });
    expect(unsupported).toHaveTextContent("/data/text.ts");
    expect(unsupported).toHaveTextContent("Format non reconnu ou non pris en charge.");
    expect(screen.queryByTestId("welcome-opening")).toBeNull();
    fireEvent.click(within(unsupported).getByRole("button", { name: "Fermer" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(welcome).not.toHaveAttribute("inert");
    expect(screen.getByTestId("welcome-open")).toHaveFocus();
    expect(screen.getByTestId("session")).toHaveAttribute("data-state", "failed");

    // L'application reste utilisable : Ctrl+O, un fichier s'ouvre, l'écran principal paraît et le
    // fichier rejoint les récents avec la taille et la date lues par l'hôte.
    fireEvent.keyDown(document.body, CTRL_O);
    enterPath("/synthetic/one_program.ts");
    await waitFor(() => expect(transport.calls).toHaveLength(3));
    act(() => store.setState({ sessionId: 3, session: syntheticReadySession(3) }));
    expect(await screen.findByTestId("shell")).toBeInTheDocument();
    expect(screen.queryByTestId("welcome")).toBeNull();
    expect(screen.getByTestId("session")).toHaveAttribute("data-session", "3");
    await waitFor(() =>
      expect(store.getState().prefs.recent).toEqual([
        { path: "/synthetic/one_program.ts", size: 4096, modifiedMs: modified, openedAt: expect.any(Number) as number },
      ]),
    );
  });

  test("a remembered format survives a later language change", async () => {
    // Réglages tenus par le moteur : `open … remember` y mémorise l'extension, `set_settings`
    // remplace le tout.
    let onEngine: Settings = syntheticSettings();
    const transport = new FakeTransport()
      .on("settings", () => onEngine)
      .on("set_settings", (r) => (onEngine = r.settings))
      .on("open", (r) => {
        if (r.format === undefined || r.format === null) return 2;
        if (r.remember === true) onEngine = { ...onEngine, formats: { extensions: { xyz: r.format } } };
        return 3;
      });
    const { store } = renderApp(transport);
    fireEvent.click(screen.getByTestId("welcome-open"));
    enterPath("/data/clip.xyz");
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    act(() =>
      store.setState({ sessionId: 2, session: { session: 2, state: "needs_format", file: null, error: null, suggested: "ts" } }),
    );
    const dialog = await screen.findByTestId("format-dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Ouvrir" }));
    await waitFor(() =>
      expect(transport.calls.at(-1)).toEqual({
        method: "open",
        request: { path: "/data/clip.xyz", format: "ts", remember: true },
      }),
    );
    act(() => store.setState({ connection: "up", sessionId: 3, session: syntheticReadySession(3) }));
    // Fichier prêt : réglages relus, l'association est connue du store.
    await waitFor(() => expect(store.getState().settings?.formats.extensions).toEqual({ xyz: "ts" }));
    fireEvent.click(screen.getByRole("button", { name: "EN" }));
    await waitFor(() => expect(onEngine.ui.language).toBe("en"));
    expect(onEngine.formats.extensions).toEqual({ xyz: "ts" });
    expect(store.getState().settings?.formats.extensions).toEqual({ xyz: "ts" });
  });

  test("a late open answer is ignored after another open or a newer session", async () => {
    const pending: ((v: SessionId) => void)[] = [];
    const transport = new FakeTransport().on(
      "open",
      () =>
        new Promise<SessionId>((resolve) => {
          pending.push(resolve);
        }),
    );
    const { store } = renderApp(transport);
    fireEvent.click(screen.getByTestId("welcome-open"));
    enterPath("/data/a.ts");
    // Chemin validé : la fenêtre se ferme une fois l'état du chemin lu (un fichier s'ouvre).
    await waitFor(() => expect(screen.queryByTestId("open-dialog")).toBeNull());
    fireEvent.click(screen.getByTestId("welcome-open"));
    enterPath("/data/b.ts");
    await waitFor(() => expect(pending).toHaveLength(2));
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("Ouverture de /data/b.ts…");
    // Réponse de la seconde ouverture, puis celle de la première, arrivée trop tard : ignorée.
    await settle(() => pending[1]?.(5));
    await settle(() => pending[0]?.(4));
    act(() => store.setState({ sessionId: 4, session: failed(4, { type: "io", kind: "not_found" }) }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    act(() => store.setState({ sessionId: 5, session: failed(5, { type: "io", kind: "access_denied" }) }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("/data/b.ts");
    expect(dialog).toHaveTextContent("Accès refusé : droits insuffisants sur le fichier ou son dossier.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Fermer" }));

    // Une session plus récente est apparue avant la réponse : celle-ci ne vaut plus.
    fireEvent.keyDown(document.body, CTRL_O);
    enterPath("/data/c.ts");
    await waitFor(() => expect(pending).toHaveLength(3));
    act(() => store.setState({ sessionId: 9, session: failed(9, { type: "io", kind: "other" }) }));
    await settle(() => pending[2]?.(8));
    expect(screen.queryByTestId("welcome-opening")).toBeNull();
    act(() => store.setState({ sessionId: 8, session: failed(8, { type: "io", kind: "not_found" }) }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  test("hls_copy_close_keeps_url", async () => {
    // Ruling 38 m11 de M8c : fermer la fenêtre de copie HLS rend « Ouvrir une URL » avec l'URL
    // saisie et la case cochée (l'utilisateur peut la décocher et ouvrir directement).
    covers("NET.DL.02");
    const url = "https://cdn.lab/v/index.m3u8";
    const transport = new FakeTransport().on("download_plan", () => ({
      variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 12 }],
      estimate_bytes: 0,
      free_bytes: 1e9,
      live: false,
    }));
    renderApp(transport);
    fireEvent.keyDown(document.body, { key: "u", code: "KeyU", ctrlKey: true });
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: url } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    fireEvent.click(screen.getByTestId("open-url-open"));
    const copy = await screen.findByTestId("hls-copy-dialog");
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    fireEvent.keyDown(copy, { key: "Escape" });
    expect(screen.queryByTestId("hls-copy-dialog")).toBeNull();
    expect(await screen.findByTestId("open-url-dialog")).toBeInTheDocument();
    expect(screen.getByTestId("open-url-field")).toHaveValue(url);
    expect(screen.getByTestId("open-url-download")).toBeChecked();
    expect(transport.calls.filter((c) => c.method === "download_start")).toEqual([]);
  });

  const dashPlan = {
    reps: [{ key: { period: 0, aset: 0, rep: 0 }, id: "v", kind: "video" as const, bandwidth: null, resolution: null, lang: null, chosen: true }],
    estimate_bytes: 0,
    free_bytes: 1e9,
    live: false,
    mpd_rewritten: false,
    xlinks: 0,
    online: 0,
  };
  const playlist = (kind: string): ApiError => ({
    type: "download",
    message: { id: "download-is-playlist", params: [["kind", { type: "text", value: kind }]] },
  });
  /** « Ouvrir une URL », case cochée, `url` lancée. */
  const downloadThenOpen = (url: string): void => {
    fireEvent.keyDown(document.body, { key: "u", code: "KeyU", ctrlKey: true });
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: url } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    expect(screen.queryByTestId("open-url-direct-warn")).toBeNull();
    fireEvent.click(screen.getByTestId("open-url-open"));
  };

  test("checked_dash_goes_to_copy", async () => {
    covers("NET.DL.03");
    const url = "https://cdn.lab/vod/manifest.mpd";
    const transport = new FakeTransport().on("download_plan_dash", () => dashPlan).on("download_start", () => 7);
    renderApp(transport);
    downloadThenOpen(url);
    const copy = await screen.findByTestId("dash-copy-dialog");
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    await waitFor(() => expect(within(copy).getByTestId("dash-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(copy).getByTestId("dash-copy-start"));
    expect(await screen.findByTestId("download-panel")).toHaveTextContent("Copie locale DASH");
    const dash = { reps: null, audio: false, text: false, images: false };
    expect(transport.calls.at(-1)).toEqual({ method: "download_start", request: { request: { url, dest: "workspace", dash } } });
  });

  test("dash_read_then_checked_goes_to_copy", async () => {
    covers("NET.DL.03");
    const url = "https://cdn.lab/vod/flux";
    const transport = new FakeTransport().on("download_start", () => playlist("dash")).on("download_plan_dash", () => dashPlan);
    renderApp(transport);
    downloadThenOpen(url);
    expect(await screen.findByTestId("dash-copy-dialog")).toBeInTheDocument();
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    expect(screen.queryByTestId("hls-copy-dialog")).toBeNull();
  });

  test("dash_copy_close_keeps_url", async () => {
    covers("NET.DL.03");
    const url = "https://cdn.lab/vod/manifest.mpd";
    const transport = new FakeTransport().on("download_plan_dash", () => dashPlan);
    renderApp(transport);
    downloadThenOpen(url);
    fireEvent.keyDown(await screen.findByTestId("dash-copy-dialog"), { key: "Escape" });
    expect(screen.queryByTestId("dash-copy-dialog")).toBeNull();
    expect(await screen.findByTestId("open-url-dialog")).toBeInTheDocument();
    expect(screen.getByTestId("open-url-field")).toHaveValue(url);
    expect(screen.getByTestId("open-url-download")).toBeChecked();
    expect(transport.calls.filter((c) => c.method === "download_start")).toEqual([]);
  });

  test("closing the file goes back to the welcome screen", async () => {
    const transport = new FakeTransport().on("close", () => null);
    const { store } = renderWithApp(<App />, {
      transport,
      state: { settings: syntheticSettings(), sessionId: 1, session: syntheticReadySession(1) },
    });
    expect(screen.getByTestId("shell")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Fichier" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /Fermer le fichier/ }));
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "close", request: { session: 1 } }));
    act(() =>
      store.setState({ session: { session: 1, state: "closed", file: null, error: null, suggested: null } }),
    );
    expect(screen.getByTestId("welcome")).toBeInTheDocument();
    expect(screen.queryByTestId("shell")).toBeNull();
  });

  test("opening another file from the main screen keeps it until the outcome", async () => {
    let next = 2;
    const transport = new FakeTransport().on("open", () => next++);
    const { store } = renderWithApp(<App />, {
      transport,
      state: { settings: syntheticSettings(), sessionId: 1, session: syntheticReadySession(1) },
    });
    const opens = () => transport.calls.filter((c) => c.method === "open");
    const shell = screen.getByTestId("shell");
    fireEvent.click(screen.getByTestId("toolbar-open"));
    enterPath("/synthetic/other.ts");
    await waitFor(() => expect(opens()).toHaveLength(1));
    // Ouverture dite dans la barre de titre, à la place du fichier précédent.
    expect(screen.getByTestId("titlebar-opening")).toHaveTextContent("Ouverture de /synthetic/other.ts…");
    // Texte coupé par points de suspension s'il déborde : porté par son propre élément.
    expect(screen.getByTestId("titlebar-opening").querySelector(".titlebar-opening-text")).not.toBeNull();
    // Pendant l'ouverture, le menu Fichier ne propose pas de fermer le fichier qui va être remplacé.
    fireEvent.click(screen.getByRole("button", { name: "Fichier" }));
    expect(screen.getByRole("menuitem", { name: /^Ouvrir…/ })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: /Fermer le fichier/ })).toBeNull();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    // Ancien fichier fermé, nouveau en cours d'ouverture, puis prêt : même écran principal.
    act(() => store.setState({ session: { session: 1, state: "closed", file: null, error: null, suggested: null } }));
    expect(screen.getByTestId("shell")).toBe(shell);
    const before = transport.calls.length;
    act(() => store.setState({ sessionId: 2, session: { session: 2, state: "opening", file: null, error: null, suggested: null } }));
    expect(screen.getByTestId("shell")).toBe(shell);
    expect(screen.getByTestId("titlebar-opening")).toHaveTextContent("Ouverture de /synthetic/other.ts…");
    // Session `opening` : aucune vue ne l'interroge, aucune n'affiche d'erreur.
    await act(async () => {
      await Promise.resolve();
    });
    expect(transport.calls.slice(before)).toEqual([]);
    expect(within(shell).queryByRole("alert")).toBeNull();
    expect(shell.querySelector('[data-state="error"]')).toBeNull();
    act(() => store.setState({ session: syntheticReadySession(2) }));
    expect(screen.getByTestId("shell")).toBe(shell);
    expect(screen.queryByTestId("titlebar-opening")).toBeNull();
    // Ouverture suivante en échec : accueil et dialogue d'erreur.
    fireEvent.click(screen.getByTestId("toolbar-open"));
    enterPath("/synthetic/broken.ts");
    await waitFor(() => expect(opens()).toHaveLength(2));
    act(() => store.setState({ sessionId: 3, session: failed(3, { type: "unsupported", reason: "empty_file" }) }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Le fichier est vide");
    expect(screen.getByTestId("welcome")).toBeInTheDocument();
    expect(screen.queryByTestId("shell")).toBeNull();
  });
});
