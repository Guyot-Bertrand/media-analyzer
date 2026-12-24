import type { ApiError, DownloadInfo } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host } from "../../api/types";
import { localPrefs, readPrefs, type RecentFile } from "../../store/prefs";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { stripUserinfo, urlParts, validateUrl } from "./url";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

const CTRL_U = { key: "u", code: "KeyU", ctrlKey: true };
const OPENED = new Date(2026, 11, 13, 14, 5).getTime();

function urlRecent(path: string): RecentFile {
  return { path, size: null, modifiedMs: null, openedAt: OPENED, kind: "url" };
}

function renderApp(transport: FakeTransport, o: { recent?: RecentFile[]; host?: Host; forgetUrlCredentials?: boolean } = {}) {
  return renderWithApp(<App />, {
    transport,
    host: o.host ?? fakeHost,
    state: { settings: syntheticSettings() },
    prefs: { recent: o.recent ?? [], forgetUrlCredentials: o.forgetUrlCredentials ?? false },
  });
}

describe("validateUrl", () => {
  test("http and https only, spaces trimmed", () => {
    covers("UI.URL.01");
    expect(validateUrl(" http://h/x.m3u8 ")).toEqual({ ok: true, url: "http://h/x.m3u8" });
    expect(validateUrl("HTTPS://h:8443/a?b=c")).toEqual({ ok: true, url: "https://h:8443/a?b=c" });
    // Forme normalisée du moteur ; mot de passe contenant « / », « ? » ou « # » : refusé.
    expect(validateUrl("HTTPS://CDN.Lab/x")).toEqual({ ok: true, url: "https://cdn.lab/x" });
    for (const bad of ["https://bob:pa/ss@cdn.lab/x.m3u8", "https://bob:p?w@cdn.lab/x", "https://bob:p#w@cdn.lab/x", "http://h:abc/x"]) {
      expect(validateUrl(bad)).toEqual({ ok: false, reason: "syntax" });
    }
    expect(validateUrl("ftp://h/x")).toEqual({ ok: false, reason: "scheme" });
    expect(validateUrl("file:///a.ts")).toEqual({ ok: false, reason: "scheme" });
    expect(validateUrl("http//")).toEqual({ ok: false, reason: "syntax" });
    expect(validateUrl("http://")).toEqual({ ok: false, reason: "syntax" });
    expect(validateUrl("http://u:p@/x")).toEqual({ ok: false, reason: "syntax" });
    expect(validateUrl("http://a b/x")).toEqual({ ok: false, reason: "syntax" });
    expect(validateUrl("master.m3u8")).toEqual({ ok: false, reason: "syntax" });
    expect(validateUrl("")).toEqual({ ok: false, reason: "empty" });
    expect(validateUrl("   ")).toEqual({ ok: false, reason: "empty" });
  });
});

// Décision du porteur (2026-12-22, M8b Tâche 0b) : l'outil sert au diagnostic, les identifiants
// d'URL (`user:pass@`) et les jetons de la chaîne de requête sont montrés et gardés dans les récents ;
// seul le réglage « Ne pas mémoriser les identifiants dans les récents » les retire des récents.
describe("credentials shown and kept", () => {
  test("stripUserinfo removes user and password, only in the authority (setting of the recents)", () => {
    covers("UI.URL.01");
    expect(stripUserinfo("https://bob:s3cret@host:8443/a/b.m3u8?x=y@z")).toBe("https://host:8443/a/b.m3u8?x=y@z");
    expect(stripUserinfo("http://bob@host/a")).toBe("http://host/a");
    expect(stripUserinfo("http://host/a@b")).toBe("http://host/a@b");
    expect(stripUserinfo("https://bob:p%40ss%2Fw@CDN.lab/a.m3u8")).toBe("https://cdn.lab/a.m3u8");
    expect(stripUserinfo("https://bob@cdn.lab")).toBe("https://cdn.lab/");
    expect(urlParts("https://bob:pw@h.lab:8443/v/index.m3u8?t=1")).toEqual({ name: "index.m3u8", host: "h.lab:8443" });
  });

  test("a stored URL keeps its credentials and query string when read and when written", () => {
    covers("UI.URL.01");
    const kept = { recent: [{ path: "http://u:p@h/a.m3u8?token=t0k", size: 5, modifiedMs: 1, openedAt: 1, kind: "url" }] };
    expect(readPrefs(kept).recent).toEqual([
      { path: "http://u:p@h/a.m3u8?token=t0k", size: null, modifiedMs: null, openedAt: 1, kind: "url" },
    ]);
    expect(readPrefs(kept).forgetUrlCredentials).toBe(false);
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    } as unknown as Storage;
    localPrefs(storage).save({ ...readPrefs({}), recent: [urlRecent("https://u:p@h/a.m3u8?token=t0k")] });
    expect([...store.values()].join("")).toContain("https://u:p@h/a.m3u8?token=t0k");
    expect(localPrefs(storage).load().recent[0]?.path).toBe("https://u:p@h/a.m3u8?token=t0k");
  });

  test("« don't remember credentials » removes user:pass@ before writing, keeps the query string", () => {
    covers("UI.URL.01");
    const stored = {
      forgetUrlCredentials: true,
      recent: [
        { path: "http://u:p@h/a.m3u8?token=t0k", size: null, modifiedMs: null, openedAt: 2, kind: "url" },
        { path: "/home/demo/u:p@x.ts", size: 1, modifiedMs: 1, openedAt: 1 },
      ],
    };
    const read = readPrefs(stored);
    expect(read.forgetUrlCredentials).toBe(true);
    expect(read.recent.map((r) => r.path)).toEqual(["http://h/a.m3u8?token=t0k", "/home/demo/u:p@x.ts"]);
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    } as unknown as Storage;
    localPrefs(storage).save({ ...readPrefs({}), forgetUrlCredentials: true, recent: [urlRecent("https://u:p@h/a.m3u8?token=t0k")] });
    const raw = [...store.values()].join("");
    expect(raw).not.toContain("u:p@");
    expect(raw).toContain("https://h/a.m3u8?token=t0k");
  });
});

describe("open URL dialog", () => {
  test("Ctrl+U opens it; Open stays disabled until the URL is valid, the reason is shown", () => {
    covers("UI.URL.01");
    renderApp(new FakeTransport());
    fireEvent.keyDown(document.body, CTRL_U);
    const dialog = screen.getByTestId("open-url-dialog");
    const open = within(dialog).getByTestId("open-url-open");
    expect(open).toHaveAttribute("aria-disabled", "true");
    expect(within(dialog).getByTestId("open-url-msg")).toHaveTextContent("Saisissez une URL");
    const field = within(dialog).getByTestId("open-url-field");
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "ftp://h/x" } });
    expect(within(dialog).getByTestId("open-url-msg")).toHaveTextContent("Seuls http:// et https:// sont acceptés");
    fireEvent.change(field, { target: { value: "http//" } });
    expect(within(dialog).getByTestId("open-url-msg")).toHaveTextContent("URL mal formée");
    expect(open).toHaveAttribute("aria-disabled", "true");
    fireEvent.change(field, { target: { value: " http://h/x.m3u8 " } });
    expect(within(dialog).getByTestId("open-url-msg")).toHaveTextContent("playlist HLS");
    expect(open).not.toHaveAttribute("aria-disabled");
  });

  test("the Fichier menu entry and the welcome button open it; Escape closes it", () => {
    covers("UI.URL.01");
    renderApp(new FakeTransport());
    fireEvent.click(screen.getByRole("button", { name: "Fichier" }));
    fireEvent.click(screen.getByRole("menuitem", { name: /Ouvrir une URL/ }));
    expect(screen.getByTestId("open-url-dialog")).toBeInTheDocument();
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Escape" });
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    fireEvent.click(screen.getByTestId("welcome-open-url"));
    expect(screen.getByTestId("open-url-dialog")).toBeInTheDocument();
  });

  test("an invalid URL is not sent; a valid one calls open_url and enters the recents as typed", async () => {
    covers("UI.URL.01");
    const stat = vi.fn(() => Promise.resolve(null));
    const transport = new FakeTransport().on("open_url", () => 4);
    const { store } = renderApp(transport, { host: { ...fakeHost, stat } });
    fireEvent.keyDown(document.body, CTRL_U);
    const field = screen.getByTestId("open-url-field");
    fireEvent.change(field, { target: { value: "ftp://h/x" } });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.click(screen.getByTestId("open-url-open"));
    expect(transport.calls).toHaveLength(0);

    fireEvent.change(field, { target: { value: " https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k " } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    // Le moteur reçoit l'URL saisie ; l'interface la montre et la garde telle quelle.
    expect(transport.calls[0]).toEqual({
      method: "open_url",
      request: { url: "https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k" },
    });
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k");
    act(() => store.setState({ connection: "up", sessionId: 4, session: syntheticReadySession(4) }));
    await waitFor(() => expect(store.getState().prefs.recent).toHaveLength(1));
    expect(store.getState().prefs.recent[0]).toEqual({
      path: "https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k",
      size: null,
      modifiedMs: null,
      openedAt: expect.any(Number) as number,
      kind: "url",
    });
    expect(stat).not.toHaveBeenCalled();
  });

  test("with « don't remember credentials », the recent loses user:pass@ but keeps the query string", async () => {
    covers("UI.URL.01");
    const transport = new FakeTransport().on("open_url", () => 4);
    const { store } = renderApp(transport, { forgetUrlCredentials: true });
    fireEvent.keyDown(document.body, CTRL_U);
    const field = screen.getByTestId("open-url-field");
    fireEvent.change(field, { target: { value: "https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    expect(transport.calls[0]).toEqual({
      method: "open_url",
      request: { url: "https://bob:s3cret@cdn.lab/live/master.m3u8?token=t0k" },
    });
    act(() => store.setState({ connection: "up", sessionId: 4, session: syntheticReadySession(4) }));
    await waitFor(() => expect(store.getState().prefs.recent).toHaveLength(1));
    expect(store.getState().prefs.recent[0]?.path).toBe("https://cdn.lab/live/master.m3u8?token=t0k");
    expect(JSON.stringify(store.getState().prefs.recent)).not.toContain("s3cret");
  });

  test("a network failure is shown by its kind with the URL", async () => {
    covers("UI.URL.01");
    const error: ApiError = {
      type: "io",
      kind: "other",
      net: { kind: "status", status: 404, url: "https://cdn.lab/live/master.m3u8" },
    };
    const transport = new FakeTransport().on("open_url", () => error);
    renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://cdn.lab/live/master.m3u8" } });
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    const alert = await screen.findByRole("alertdialog");
    expect(alert).toHaveTextContent("statut HTTP 404");
    expect(alert).toHaveTextContent("https://cdn.lab/live/master.m3u8");
  });

  test("the dialog lists recent URLs only; picking one fills the field", () => {
    covers("UI.URL.01");
    const file: RecentFile = { path: "/data/a.ts", size: 1, modifiedMs: 1, openedAt: OPENED };
    renderApp(new FakeTransport(), { recent: [file, urlRecent("http://h.lab:8080/v/index.m3u8")] });
    fireEvent.keyDown(document.body, CTRL_U);
    const rows = screen.getAllByTestId("open-url-recent");
    expect(rows).toHaveLength(1);
    expect(rows[0]).toHaveTextContent("index.m3u8");
    expect(rows[0]).toHaveTextContent("h.lab:8080");
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "ArrowDown" });
    expect(rows[0]).toHaveFocus();
    fireEvent.click(rows[0] as HTMLElement);
    expect(screen.getByTestId("open-url-field")).toHaveValue("http://h.lab:8080/v/index.m3u8");
  });
});

describe("failed URL open", () => {
  test("the URL is shown as typed, credentials included; the dialog action edits the typed URL", async () => {
    covers("UI.URL.01");
    const error: ApiError = { type: "io", kind: "other", net: { kind: "status", status: 404, url: "https://bob:p%40ss@cdn.lab/x.m3u8" } };
    const transport = new FakeTransport().on("open_url", () => error);
    renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://bob:p%40ss@CDN.lab/x.m3u8" } });
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("https://bob:p%40ss@cdn.lab/x.m3u8");
    const alert = await screen.findByRole("alertdialog");
    expect(alert).toHaveTextContent("https://bob:p%40ss@cdn.lab/x.m3u8");
    // « Modifier l'URL… » : la boîte revient avec la saisie, identifiants compris (champ seulement).
    fireEvent.click(within(alert).getByRole("button", { name: "Modifier l’URL…" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByTestId("open-url-field")).toHaveValue("https://bob:p%40ss@cdn.lab/x.m3u8");
    expect(screen.queryByTestId("open-dialog")).toBeNull();
  });
});

describe("URL in the recents", () => {
  test("shown by its name and host, never read by stat, reopened by open_url without retyping", async () => {
    covers("UI.URL.01");
    const stat = vi.fn(() => Promise.resolve(null));
    const full = "https://u:p@cdn.lab/a/master.m3u8?token=t0k";
    const transport = new FakeTransport().on("open_url", (r) => (r.url === full ? 5 : 6));
    renderApp(transport, { recent: [urlRecent(full)], host: { ...fakeHost, stat } });
    const row = screen.getByTestId("recent-row");
    expect(row).toHaveTextContent("master.m3u8");
    expect(within(row).getByTestId("recent-dir")).toHaveTextContent("cdn.lab");
    expect(row).toHaveAttribute("data-state", "unknown");
    fireEvent.click(row);
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    // Identifiants et jetons mémorisés : l'URL rouverte est l'URL entière.
    expect(transport.calls[0]).toEqual({ method: "open_url", request: { url: full } });
    expect(stat).not.toHaveBeenCalled();
  });

  test("picked in the URL dialog, the recent fills the field with the whole URL", () => {
    covers("UI.URL.01");
    renderApp(new FakeTransport(), { recent: [urlRecent("https://u:p@cdn.lab/a/master.m3u8?token=t0k")] });
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.click(screen.getByTestId("open-url-recent"));
    expect(screen.getByTestId("open-url-field")).toHaveValue("https://u:p@cdn.lab/a/master.m3u8?token=t0k");
  });
});

// « Télécharger puis ouvrir » (M8c, NET.DL.01, Tâche 9d).
describe("download, then open", () => {
  const WS_PATH = "/home/demo/.cache/media-analyzer/ws/downloads/x.ts";

  function running(id: number, received: number, over: Partial<DownloadInfo> = {}): DownloadInfo {
    return {
      id,
      url: "https://cdn.lab/x.ts",
      state: "running",
      received,
      total: 4_000_000,
      files_done: 0,
      files_total: 1,
      rate_bps: 1_000_000,
      path: null,
      missing: [],
      missing_detail: null,
      missing_more: null,
      error: null,
      ...over,
    };
  }

  test("download checkbox unchecked by default, workspace default, last dest remembered", () => {
    covers("NET.DL.01");
    const { store } = renderApp(new FakeTransport());
    fireEvent.keyDown(document.body, CTRL_U);
    const box = screen.getByRole("checkbox", { name: "Télécharger puis ouvrir" });
    expect(box).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "Espace de travail" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Espace de travail" })).toBeDisabled();
    fireEvent.click(box);
    expect(screen.getByTestId("open-url-open")).toHaveTextContent("Ouvrir");
    fireEvent.click(screen.getByRole("radio", { name: "Dossier Téléchargements" }));
    expect(store.getState().prefs.downloadDest).toBe("downloads");
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Escape" });
    fireEvent.keyDown(document.body, CTRL_U);
    expect(screen.getByRole("checkbox", { name: "Télécharger puis ouvrir" })).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "Dossier Téléchargements" })).toBeChecked();
    expect(screen.getByTestId("open-url-open")).toHaveTextContent("Ouvrir");
  });

  test("download flow calls download_start then opens path", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("download_start", () => 7).on("open", () => 3);
    renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://cdn.lab/x.ts" } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    fireEvent.click(screen.getByTestId("open-url-open"));
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    expect(transport.calls[0]).toEqual({ method: "download_start", request: { request: { url: "https://cdn.lab/x.ts", dest: "workspace" } } });
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    expect(screen.getByTestId("download-panel")).toBeInTheDocument();
    act(() => transport.emit({ type: "download", info: running(7, 1000) }));
    act(() => transport.emit({ type: "download", info: running(7, 4_000_000, { state: "done", path: WS_PATH, files_done: 1 }) }));
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "open")).toHaveLength(1));
    expect(transport.calls.at(-1)).toEqual({ method: "open", request: { path: WS_PATH } });
    // Un événement redit (relecture) n'ouvre pas une 2e fois.
    act(() => transport.emit({ type: "download", info: running(7, 4_000_000, { state: "done", path: WS_PATH, files_done: 1 }) }));
    expect(transport.calls.filter((c) => c.method === "open")).toHaveLength(1);
    expect(screen.queryByTestId("download-panel")).toBeNull();
  });

  test("recent keeps local file with origin tooltip", async () => {
    covers("NET.DL.01");
    const url = "https://bob:s3cret@cdn.lab/x.ts";
    const transport = new FakeTransport().on("download_start", () => 7).on("open", () => 3);
    const host: Host = { ...fakeHost, stat: () => Promise.resolve({ isFile: true, size: 4_000_000, modifiedMs: OPENED }) };
    const { store, unmount } = renderApp(transport, { host });
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: url } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    fireEvent.click(screen.getByTestId("open-url-open"));
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    act(() => transport.emit({ type: "download", info: running(7, 4_000_000, { url, state: "done", path: WS_PATH, files_done: 1 }) }));
    await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
    const ready = syntheticReadySession(3);
    const file = ready.file;
    if (file === null) throw new Error("fichier synthétique");
    act(() => store.setState({ connection: "up", sessionId: 3, session: { ...ready, file: { ...file, path: WS_PATH, name: "x.ts" } } }));
    await waitFor(() => expect(store.getState().prefs.recent).toHaveLength(1));
    // Le récent est le fichier local, l'URL d'origine (entière) le suit.
    expect(store.getState().prefs.recent[0]).toEqual({ path: WS_PATH, size: 4_000_000, modifiedMs: OPENED, openedAt: expect.any(Number) as number, origin: url });
    // Accueil suivant : la ligne du récent porte l'URL d'origine dans son infobulle.
    const kept = store.getState().prefs.recent;
    unmount();
    renderApp(new FakeTransport(), { host, recent: kept });
    const row = await screen.findByTestId("recent-row");
    expect(row.getAttribute("data-tip")).toContain(`Téléchargé depuis ${url}`);
  });

  test("failure shows engine message and reopens dialog with url", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("download_start", () => 9);
    renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://cdn.lab/big.ts" } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("download-panel")).toBeInTheDocument());
    const error = {
      type: "download" as const,
      message: { id: "download-no-space", params: [["needed", { type: "uint", value: 4_000_000 }], ["free", { type: "uint", value: 1_000 }]] },
    } satisfies ApiError;
    act(() => transport.emit({ type: "download", info: running(9, 0, { url: "https://cdn.lab/big.ts", state: "failed", error }) }));
    const dialog = await screen.findByTestId("open-url-dialog");
    expect(screen.queryByTestId("download-panel")).toBeNull();
    expect(within(dialog).getByTestId("open-url-field")).toHaveValue("https://cdn.lab/big.ts");
    expect(within(dialog).getByTestId("open-url-download")).toBeChecked();
    const failure = within(dialog).getByTestId("open-url-failure");
    expect(failure).toHaveTextContent("Échec du téléchargement");
    expect(failure).toHaveTextContent("Place insuffisante pour le téléchargement");
    // Le message vaut pour cette URL : retiré dès qu'elle change.
    fireEvent.change(within(dialog).getByTestId("open-url-field"), { target: { value: "https://cdn.lab/small.ts" } });
    expect(within(dialog).queryByTestId("open-url-failure")).toBeNull();
  });

  /** Refus `download-is-playlist` d'un genre lu par le moteur. */
  const isPlaylist = (kind: string | null) =>
    ({
      type: "download" as const,
      message: { id: "download-is-playlist", params: kind === null ? [] : [["kind", { type: "text", value: kind }]] },
    }) satisfies ApiError;

  /** Demande « Télécharger puis ouvrir » de `url`, que le moteur refuse comme playlist. */
  const downloadPlaylist = (url: string): void => {
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: url } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    fireEvent.click(screen.getByTestId("open-url-open"));
  };

  // Ruling 35 (décision du porteur) : la case et un seul bouton « Ouvrir » ; la case décide.
  test("one Open button whatever the box; no other action in the dialog", () => {
    covers("NET.DL.01");
    renderApp(new FakeTransport());
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://cdn.lab/live/index.m3u8" } });
    const dialog = screen.getByTestId("open-url-dialog");
    const actions = (): string[] =>
      within(dialog)
        .getAllByRole("button")
        .filter((b) => b.closest(".open-url-recent") === null && !b.classList.contains("open-url-close"))
        .map((b) => b.textContent ?? "");
    expect(actions()).toEqual(["Annuler", "Ouvrir"]);
    fireEvent.click(screen.getByTestId("open-url-download"));
    expect(actions()).toEqual(["Annuler", "Ouvrir"]);
    expect(screen.getByTestId("open-url-open")).toHaveClass("button-primary");
  });

  test("box unchecked: a playlist URL (by its extension) warns discreetly that it opens from the server", () => {
    covers("NET.DL.01");
    renderApp(new FakeTransport());
    fireEvent.keyDown(document.body, CTRL_U);
    const field = screen.getByTestId("open-url-field");
    for (const url of ["https://cdn.lab/live/index.M3U8?token=a.ts", "https://cdn.lab/vod/manifest.mpd"]) {
      fireEvent.change(field, { target: { value: url } });
      const warn = screen.getByTestId("open-url-direct-warn");
      expect(warn).toHaveTextContent("Ouverte directement depuis le serveur. Cochez « Télécharger puis ouvrir » pour une copie locale (analyse hors ligne, état figé d’un direct).");
      expect(within(warn).getByRole("img", { name: "Avertissement" })).toBeInTheDocument();
      expect(warn).not.toHaveAttribute("role", "alert");
    }
    // Sans extension de playlist : rien (jamais deviné).
    for (const url of ["https://cdn.lab/live/index", "https://cdn.lab/x.ts", "https://cdn.lab/a.m3u8x"]) {
      fireEvent.change(field, { target: { value: url } });
      expect(screen.queryByTestId("open-url-direct-warn")).toBeNull();
    }
    // Case cochée : pas d'avertissement.
    fireEvent.change(field, { target: { value: "https://cdn.lab/live/index.m3u8" } });
    fireEvent.click(screen.getByTestId("open-url-download"));
    expect(screen.queryByTestId("open-url-direct-warn")).toBeNull();
  });

  test("Enter with the box unchecked opens a playlist URL directly, never downloads", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("open_url", () => 4);
    renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://cdn.lab/live/index.m3u8" } });
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    expect(transport.calls[0]).toEqual({ method: "open_url", request: { url: "https://cdn.lab/live/index.m3u8" } });
  });

  test("box checked, HLS read by the engine: straight to the HLS copy window, no warning", async () => {
    covers("NET.DL.01", "NET.DL.02");
    const transport = new FakeTransport()
      .on("download_start", () => isPlaylist("hls"))
      .on("download_plan", () => new Promise(() => undefined));
    renderApp(transport);
    downloadPlaylist("https://cdn.lab/live/index");
    expect(await screen.findByTestId("hls-copy-dialog")).toBeInTheDocument();
    expect(screen.getByTestId("hls-copy-pending")).toBeInTheDocument();
    expect(screen.queryByTestId("open-url-dialog")).toBeNull();
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "download_plan")).toHaveLength(1));
    expect(transport.calls.find((c) => c.method === "download_plan")?.request).toMatchObject({ url: "https://cdn.lab/live/index" });
  });

  test("box checked, HLS URL by its extension: the HLS copy window, without asking the engine first", () => {
    covers("NET.DL.02");
    const transport = new FakeTransport().on("download_plan", () => new Promise(() => undefined));
    renderApp(transport);
    downloadPlaylist("https://cdn.lab/live/index.m3u8");
    expect(screen.getByTestId("hls-copy-dialog")).toBeInTheDocument();
    expect(transport.calls.some((c) => c.method === "download_start")).toBe(false);
  });

  test("box checked, DASH URL by its extension: a plain message, nothing else, nothing sent", () => {
    covers("NET.DL.01");
    const transport = new FakeTransport();
    renderApp(transport);
    downloadPlaylist("https://cdn.lab/vod/manifest.mpd");
    const note = screen.getByTestId("open-url-dash-later");
    expect(note).toHaveTextContent("La copie locale DASH n’est pas encore disponible.");
    expect(within(note).queryByRole("img")).toBeNull();
    expect(within(note).queryByRole("button")).toBeNull();
    expect(screen.queryByTestId("open-url-direct-warn")).toBeNull();
    expect(screen.getByTestId("open-url-open")).toHaveAttribute("aria-disabled", "true");
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    expect(transport.calls).toHaveLength(0);
    expect(screen.getByTestId("open-url-dialog")).toBeInTheDocument();
  });

  test("DASH read by the engine: back to the dialog, box unchecked, plain message; Enter opens directly", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("download_start", () => isPlaylist("dash")).on("open_url", () => 4);
    renderApp(transport);
    downloadPlaylist("https://cdn.lab/vod/manifest");
    const note = await screen.findByTestId("open-url-dash-later");
    expect(note).toHaveTextContent("La copie locale DASH n’est pas encore disponible.");
    expect(screen.getByTestId("open-url-download")).not.toBeChecked();
    expect(screen.queryByTestId("open-url-failure")).toBeNull();
    expect(screen.queryByTestId("hls-copy-dialog")).toBeNull();
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    await waitFor(() => expect(transport.calls.filter((c) => c.method === "open_url")).toHaveLength(1));
    expect(transport.calls.filter((c) => c.method === "download_start")).toHaveLength(1);
  });

  test("a playlist refusal whose kind the engine does not say is a plain failure, box kept checked", async () => {
    covers("NET.DL.01");
    // Le genre n'est jamais deviné (une URL en .m3u8 va d'emblée à la copie HLS, jamais ici).
    const transport = new FakeTransport().on("download_start", () => isPlaylist(null));
    renderApp(transport);
    downloadPlaylist("https://cdn.lab/live/index");
    const failure = await screen.findByTestId("open-url-failure");
    expect(failure).toHaveTextContent("Échec du téléchargement");
    expect(screen.getByTestId("open-url-download")).toBeChecked();
    expect(screen.queryByTestId("open-url-dash-later")).toBeNull();
    expect(screen.queryByTestId("hls-copy-dialog")).toBeNull();
  });
});
