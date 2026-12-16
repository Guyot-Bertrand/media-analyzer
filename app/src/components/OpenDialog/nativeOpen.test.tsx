// Ouverture dans l'application à fenêtre (M6b) : dialogue natif, fichier de la commande, 2e
// commande, dépôt de fichiers et surlignage de la zone (UI.WELCOME.01).
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import type { Host } from "../../api/types";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";

vi.mock("../../video/gl", () => import("../../test/fakeGl"));

afterEach(() => {
  // Démontage avant la fin de la simulation : les désabonnements en ont besoin.
  cleanup();
  clearMocks();
  Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
});

/** Hôte de l'application à fenêtre ; `files` : chemins qui existent (`true` : fichier, `false` : dossier). */
function tauriHost(files: Record<string, boolean> = {}): Host {
  return {
    ...fakeHost,
    kind: "tauri",
    canDropFiles: true,
    stat: (path) => {
      const isFile = files[path];
      return Promise.resolve(isFile === undefined ? null : { isFile, size: 10, modifiedMs: 1 });
    },
  };
}

/** Commandes de l'application simulées ; `calls` garde ce qu'elles ont reçu. */
function ipc(replies: { open_dialog?: string | null; take_initial_path?: (string | null)[] } = {}): [string, unknown][] {
  const calls: [string, unknown][] = [];
  const initial = [...(replies.take_initial_path ?? [])];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "open_dialog") return replies.open_dialog ?? null;
      if (cmd === "take_initial_path") return initial.shift() ?? null;
      return null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

function renderTauri(host: Host, transport = new FakeTransport().on("open", () => 1)) {
  const out = renderWithApp(<App />, { transport, host, state: { settings: syntheticSettings() } });
  return { ...out, transport };
}

const opened = (t: FakeTransport) => t.calls.filter((c) => c.method === "open").map((c) => c.request);

/** Attend que l'interface ait pris ses abonnements (`take_initial_path` lu après eux). */
async function subscribed(calls: [string, unknown][]): Promise<void> {
  await waitFor(() => expect(calls.some(([c]) => c === "take_initial_path")).toBe(true));
}

describe("native open", () => {
  test("open_uses_native_dialog_in_tauri", async () => {
    const calls = ipc({ open_dialog: "/data/é a.ts" });
    const { transport } = renderTauri(tauriHost());
    fireEvent.click(screen.getByTestId("welcome-open"));
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/data/é a.ts" }]));
    expect(calls.find(([c]) => c === "open_dialog")?.[1]).toEqual({
      known: "Flux vidéo",
      all: "Tous les fichiers",
    });
    expect(screen.queryByTestId("open-dialog")).toBeNull();
  });

  test("native dialog cancelled opens nothing", async () => {
    const calls = ipc({ open_dialog: null });
    const { transport } = renderTauri(tauriHost());
    fireEvent.click(screen.getByTestId("welcome-open"));
    await waitFor(() => expect(calls.some(([c]) => c === "open_dialog")).toBe(true));
    await act(async () => {
      await Promise.resolve();
    });
    expect(opened(transport)).toEqual([]);
    expect(screen.queryByTestId("open-dialog")).toBeNull();
  });

  test("open_uses_file_browser_in_browser_mode", () => {
    const calls = ipc();
    const { transport } = renderWithApp(<App />, {
      transport: new FakeTransport(),
      host: fakeHost,
      state: { settings: syntheticSettings() },
    });
    fireEvent.click(screen.getByTestId("welcome-open"));
    expect(screen.getByTestId("open-dialog")).toBeInTheDocument();
    expect(calls).toEqual([]);
    expect(opened(transport)).toEqual([]);
  });

  test("initial_path_is_opened_once", async () => {
    const calls = ipc({ take_initial_path: ["/cli/l'essai.ts", "/cli/l'essai.ts"] });
    const { transport, rerender } = renderTauri(tauriHost());
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/cli/l'essai.ts" }]));
    rerender(<App />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(calls.filter(([c]) => c === "take_initial_path")).toHaveLength(1);
    expect(opened(transport)).toHaveLength(1);
  });

  test("path_forwarded_by_a_second_instance_is_opened", async () => {
    const calls = ipc();
    const { transport } = renderTauri(tauriHost());
    await subscribed(calls);
    await act(() => emit("ma-open-path", { path: "/b/2.ts" }));
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/b/2.ts" }]));
  });
});

describe("file drop", () => {
  test("drop_of_several_files_opens_the_first", async () => {
    const calls = ipc();
    const { transport } = renderTauri(tauriHost({ "/d/1.ts": true, "/d/2.ts": true, "/d/3.ts": true }));
    await subscribed(calls);
    await act(() => emit("ma-drop", { paths: ["/d/1.ts", "/d/2.ts", "/d/3.ts"] }));
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/d/1.ts" }]));
    expect(await screen.findByTestId("drop-notice")).toHaveTextContent("2 autres fichiers ignorés");
  });

  test("drop_of_directory_is_refused", async () => {
    const calls = ipc();
    const { transport } = renderTauri(tauriHost({ "/d/dossier": false }));
    await subscribed(calls);
    await act(() => emit("ma-drop", { paths: ["/d/dossier"] }));
    const notice = await screen.findByTestId("drop-notice");
    expect(notice).toHaveTextContent("dossier");
    // Infobulle du message (UI.TOOLTIP.01) : il se ferme d'un clic.
    expect(notice.getAttribute("data-tip")).toContain("cliquer dessus le ferme");
    expect(opened(transport)).toEqual([]);
  });

  test("drop_on_main_screen_replaces_current_file", async () => {
    const calls = ipc();
    const { transport, store } = renderTauri(tauriHost({ "/d/new.ts": true }));
    act(() => store.setState({ sessionId: 1, session: syntheticReadySession() }));
    expect(screen.getByTestId("shell")).toBeInTheDocument();
    await subscribed(calls);
    await act(() => emit("ma-drop", { paths: ["/d/new.ts"] }));
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/d/new.ts" }]));
  });

  test("drop_whose_stat_is_rejected_still_opens_and_logs", async () => {
    const calls = ipc();
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const host: Host = { ...tauriHost(), stat: () => Promise.reject(new Error("stat refusé")) };
    const { transport } = renderTauri(host);
    await subscribed(calls);
    await act(() => emit("ma-drop", { paths: ["/d/inconnu.ts"] }));
    // État inconnu : le chemin va au moteur, qui dira s'il s'ouvre ; l'échec est journalisé.
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/d/inconnu.ts" }]));
    expect(error).toHaveBeenCalledWith("dropped file stat failed", expect.any(Error));
    expect(screen.queryByTestId("drop-notice")).toBeNull();
  });

  test("two_quick_drops_the_last_wins", async () => {
    const calls = ipc();
    // État de chaque chemin réglé par le test, dans l'ordre voulu.
    const pending = new Map<string, () => void>();
    const host: Host = {
      ...tauriHost(),
      stat: (path) =>
        new Promise((resolve) => pending.set(path, () => resolve({ isFile: true, size: 10, modifiedMs: 1 }))),
    };
    const { transport } = renderTauri(host);
    await subscribed(calls);
    await act(() => emit("ma-drop", { paths: ["/d/1.ts"] }));
    await act(() => emit("ma-drop", { paths: ["/d/2.ts"] }));
    await waitFor(() => expect([...pending.keys()]).toEqual(["/d/1.ts", "/d/2.ts"]));
    // Réponses croisées : la 2e arrive d'abord, la 1re ensuite.
    await act(async () => {
      pending.get("/d/2.ts")?.();
      await Promise.resolve();
    });
    await act(async () => {
      pending.get("/d/1.ts")?.();
      await Promise.resolve();
    });
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/d/2.ts" }]));
    await act(async () => {
      await Promise.resolve();
    });
    expect(opened(transport)).toEqual([{ path: "/d/2.ts" }]);

    // Dépôt en attente puis fichier d'une 2e commande : ce dernier gagne, le dépôt n'ouvre rien.
    await act(() => emit("ma-drop", { paths: ["/d/3.ts"] }));
    await waitFor(() => expect(pending.has("/d/3.ts")).toBe(true));
    await act(() => emit("ma-open-path", { path: "/b/4.ts" }));
    await act(async () => {
      pending.get("/d/3.ts")?.();
      await Promise.resolve();
    });
    await waitFor(() => expect(opened(transport)).toEqual([{ path: "/d/2.ts" }, { path: "/b/4.ts" }]));
    await act(async () => {
      await Promise.resolve();
    });
    expect(opened(transport)).toEqual([{ path: "/d/2.ts" }, { path: "/b/4.ts" }]);
  });

  test("hover_highlights_the_drop_zone_until_the_files_leave", async () => {
    const calls = ipc();
    renderTauri(tauriHost());
    await subscribed(calls);
    const zone = screen.getByTestId("welcome-drop");
    expect(zone).not.toHaveAttribute("data-dragging");
    await act(() => emit("ma-drag", { over: true }));
    expect(zone).toHaveAttribute("data-dragging", "true");
    await act(() => emit("ma-drag", { over: false }));
    expect(zone).not.toHaveAttribute("data-dragging");
  });

  test("hover_highlights_the_main_screen", async () => {
    const calls = ipc();
    const { store } = renderTauri(tauriHost());
    act(() => store.setState({ sessionId: 1, session: syntheticReadySession() }));
    await subscribed(calls);
    await act(() => emit("ma-drag", { over: true }));
    expect(screen.getByTestId("shell")).toHaveAttribute("data-dragging", "true");
  });

  test("no drop hint without host support", () => {
    renderWithApp(<App />, { host: fakeHost, state: { settings: syntheticSettings() } });
    expect(screen.queryByTestId("welcome-drop-hint")).toBeNull();
  });
});
