import type { ApiError } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host } from "../../api/types";
import { localPrefs, readPrefs, type RecentFile } from "../../store/prefs";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { hideUserinfo, stripUserinfo, urlParts, validateUrl } from "./url";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

const CTRL_U = { key: "u", code: "KeyU", ctrlKey: true };
const OPENED = new Date(2026, 11, 13, 14, 5).getTime();

function urlRecent(path: string): RecentFile {
  return { path, size: null, modifiedMs: null, openedAt: OPENED, kind: "url" };
}

function renderApp(transport: FakeTransport, o: { recent?: RecentFile[]; host?: Host } = {}) {
  return renderWithApp(<App />, {
    transport,
    host: o.host ?? fakeHost,
    state: { settings: syntheticSettings() },
    prefs: { recent: o.recent ?? [] },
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

describe("credentials never kept", () => {
  test("hideUserinfo removes the credentials of every URL quoted in a text", () => {
    covers("UI.URL.01");
    expect(hideUserinfo("HTTP 404 sur https://bob:p@ss@cdn.lab/a.m3u8 puis http://x:y@h.lab/b")).toBe(
      "HTTP 404 sur https://cdn.lab/a.m3u8 puis http://h.lab/b",
    );
    expect(hideUserinfo("mail a@b.c, rien à retirer")).toBe("mail a@b.c, rien à retirer");
  });

  test("stripUserinfo removes user and password, only in the authority", () => {
    covers("UI.URL.01");
    expect(stripUserinfo("https://bob:s3cret@host:8443/a/b.m3u8?x=y@z")).toBe("https://host:8443/a/b.m3u8?x=y@z");
    expect(stripUserinfo("http://bob@host/a")).toBe("http://host/a");
    expect(stripUserinfo("http://host/a@b")).toBe("http://host/a@b");
    expect(stripUserinfo("https://bob:p%40ss%2Fw@CDN.lab/a.m3u8")).toBe("https://cdn.lab/a.m3u8");
    expect(stripUserinfo("https://bob@cdn.lab")).toBe("https://cdn.lab/");
    expect(urlParts("https://bob:pw@h.lab:8443/v/index.m3u8?t=1")).toEqual({ name: "index.m3u8", host: "h.lab:8443" });
  });

  test("a stored URL with credentials is cleaned when read and when written", () => {
    covers("UI.URL.01");
    const dirty = { recent: [{ path: "http://u:p@h/a.m3u8", size: 5, modifiedMs: 1, openedAt: 1, kind: "url" }] };
    expect(readPrefs(dirty).recent).toEqual([
      { path: "http://h/a.m3u8", size: null, modifiedMs: null, openedAt: 1, kind: "url" },
    ]);
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
    } as unknown as Storage;
    localPrefs(storage).save({ ...readPrefs({}), recent: [urlRecent("https://u:p@h/a.m3u8")] });
    expect([...store.values()].join("")).not.toContain("p@");
    expect([...store.values()].join("")).toContain("https://h/a.m3u8");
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

  test("an invalid URL is not sent; a valid one calls open_url and enters the recents without credentials", async () => {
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

    fireEvent.change(field, { target: { value: " https://bob:s3cret@cdn.lab/live/master.m3u8 " } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    // Le moteur reçoit l'URL saisie ; l'interface ne montre pas les identifiants.
    expect(transport.calls[0]).toEqual({
      method: "open_url",
      request: { url: "https://bob:s3cret@cdn.lab/live/master.m3u8" },
    });
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("https://cdn.lab/live/master.m3u8");
    expect(screen.getByTestId("welcome-opening")).not.toHaveTextContent("s3cret");
    act(() => store.setState({ connection: "up", sessionId: 4, session: syntheticReadySession(4) }));
    await waitFor(() => expect(store.getState().prefs.recent).toHaveLength(1));
    expect(store.getState().prefs.recent[0]).toEqual({
      path: "https://cdn.lab/live/master.m3u8",
      size: null,
      modifiedMs: null,
      openedAt: expect.any(Number) as number,
      kind: "url",
    });
    expect(JSON.stringify(store.getState().prefs)).not.toContain("s3cret");
    expect(stat).not.toHaveBeenCalled();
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
  test("no credential is shown anywhere; the dialog action edits the typed URL", async () => {
    covers("UI.URL.01");
    const error: ApiError = { type: "io", kind: "other", net: { kind: "status", status: 404, url: "https://cdn.lab/x.m3u8" } };
    const transport = new FakeTransport().on("open_url", () => error);
    const { store } = renderApp(transport);
    fireEvent.keyDown(document.body, CTRL_U);
    fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: "https://bob:p%40ss@CDN.lab/x.m3u8" } });
    fireEvent.keyDown(screen.getByTestId("open-url-field"), { key: "Enter" });
    expect(screen.getByTestId("welcome-opening")).toHaveTextContent("https://cdn.lab/x.m3u8");
    const alert = await screen.findByRole("alertdialog");
    expect(document.body.textContent).not.toContain("p%40ss");
    expect(alert).toHaveTextContent("https://cdn.lab/x.m3u8");
    expect(JSON.stringify(store.getState().prefs)).not.toContain("bob");
    // « Modifier l'URL… » : la boîte revient avec la saisie, identifiants compris (champ seulement).
    fireEvent.click(within(alert).getByRole("button", { name: "Modifier l’URL…" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByTestId("open-url-field")).toHaveValue("https://bob:p%40ss@cdn.lab/x.m3u8");
    expect(screen.queryByTestId("open-dialog")).toBeNull();
  });
});

describe("URL in the recents", () => {
  test("shown by its name and host, never read by stat, reopened by open_url", async () => {
    covers("UI.URL.01");
    const stat = vi.fn(() => Promise.resolve(null));
    const transport = new FakeTransport().on("open_url", (r) => (r.url === "https://cdn.lab/a/master.m3u8" ? (5) : 6));
    renderApp(transport, { recent: [urlRecent("https://u:p@cdn.lab/a/master.m3u8")], host: { ...fakeHost, stat } });
    const row = screen.getByTestId("recent-row");
    expect(row).toHaveTextContent("master.m3u8");
    expect(within(row).getByTestId("recent-dir")).toHaveTextContent("cdn.lab");
    expect(row).not.toHaveTextContent("u:p");
    expect(row).toHaveAttribute("data-state", "unknown");
    fireEvent.click(row);
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    // Les identifiants n'étant pas mémorisés, l'URL rouverte n'en porte pas.
    expect(transport.calls[0]).toEqual({ method: "open_url", request: { url: "https://cdn.lab/a/master.m3u8" } });
    expect(stat).not.toHaveBeenCalled();
  });
});
