// Panneau d'un téléchargement (M8c, NET.DL.01, NET.DL.02, Tâche 9d) : progression (octets, total,
// débit ; fichiers d'une copie HLS), « Annuler » (`download_cancel`, focus rendu), liste des
// ressources absentes d'une copie finie (raisons, URI refusées, « et N autres »).
import type { DownloadInfo } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { App } from "../../App";
import { TransportFailure } from "../../api/errors";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import { refusedUri } from "./DownloadPanel";

vi.mock("../../video/gl", () => import("../../test/fakeGl"));

/** Fichier déposé sur la fenêtre de l'application (`null` : pas encore abonnée). */
const native = vi.hoisted(() => ({ openPath: null as ((path: string) => void) | null }));
vi.mock("../../api/tauri", () => ({
  listenFiles: (h: { openPath: (path: string) => void }) => {
    native.openPath = h.openPath;
    return Promise.resolve(() => undefined);
  },
  takeInitialPath: () => Promise.resolve(null),
}));

const CTRL_U = { key: "u", code: "KeyU", ctrlKey: true };

function info(id: number, over: Partial<DownloadInfo> = {}): DownloadInfo {
  return {
    id,
    url: "https://cdn.lab/x.ts",
    state: "running",
    received: 0,
    total: null,
    files_done: 0,
    files_total: null,
    rate_bps: 0,
    path: null,
    missing: [],
    missing_detail: null,
    missing_more: null,
    error: null,
    ...over,
  };
}

function renderApp(transport: FakeTransport) {
  return renderWithApp(<App />, { transport, host: fakeHost, state: { settings: syntheticSettings() } });
}

/** Réponses de l'instantané que le client lit après une reconnexion. */
function snapshot(transport: FakeTransport): FakeTransport {
  return transport
    .on("session", () => ({ session: null, state: "idle", file: null, error: null, suggested: null }))
    .on("lifecycle", () => ({ messages: [], purged: null }) as never)
    .on("settings", () => syntheticSettings());
}

/** « Ouvrir une URL », case cochée, `url` lancée. */
function startDownload(url: string): void {
  fireEvent.keyDown(document.body, CTRL_U);
  fireEvent.change(screen.getByTestId("open-url-field"), { target: { value: url } });
  fireEvent.click(screen.getByTestId("open-url-download"));
  fireEvent.click(screen.getByTestId("open-url-open"));
}

describe("download panel", () => {
  test("progress shows bytes, total, rate; cancel calls download_cancel", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport()
      .on("download_start", () => 4)
      .on("download_cancel", () => null)
      .on("download_info", () => info(4));
    renderApp(transport);
    const origin = screen.getByTestId("welcome-open-url");
    origin.focus();
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    // « Annuler » prend le focus.
    expect(within(panel).getByTestId("download-cancel")).toHaveFocus();
    expect(within(panel).getByTestId("download-url")).toHaveTextContent("https://cdn.lab/x.ts");
    await waitFor(() => expect(transport.calls).toHaveLength(1));
    act(() => transport.emit({ type: "download", info: info(4, { received: 1_048_576, total: 4_194_304, rate_bps: 524_288 }) }));
    expect(within(panel).getByTestId("download-bytes")).toHaveTextContent("1,00 Mo reçus sur 4,00 Mo");
    expect(within(panel).getByTestId("download-rate")).toHaveTextContent("Débit : 512 Ko/s");
    expect(within(panel).getByRole("progressbar")).toHaveAttribute("aria-valuenow", "25");
    // Sans total : taille inconnue, pas de pourcentage.
    act(() => transport.emit({ type: "download", info: info(4, { received: 2_097_152, total: null, rate_bps: 524_288 }) }));
    expect(within(panel).getByTestId("download-bytes")).toHaveTextContent("2,00 Mo reçus (taille inconnue)");
    expect(within(panel).getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");
    fireEvent.click(within(panel).getByTestId("download-cancel"));
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "download_cancel", request: { download: 4 } }));
    act(() => transport.emit({ type: "download", info: info(4, { state: "cancelled" }) }));
    await waitFor(() => expect(screen.queryByTestId("download-panel")).toBeNull());
    // Rien n'est ouvert ; le focus revient à l'élément d'origine.
    expect(transport.calls.some((c) => c.method === "open")).toBe(false);
    await waitFor(() => expect(origin).toHaveFocus());
  });

  test("cancel before the id is known is sent once it arrives", async () => {
    covers("NET.DL.01");
    let answer: (id: number) => void = () => undefined;
    const transport = new FakeTransport()
      .on("download_start", () => new Promise<number>((r) => (answer = r)))
      .on("download_cancel", () => null)
      .on("download_info", () => info(5));
    renderApp(transport);
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    expect(within(panel).getByTestId("download-bytes")).toHaveTextContent("Démarrage du téléchargement");
    fireEvent.keyDown(panel, { key: "Escape" });
    expect(transport.calls.some((c) => c.method === "download_cancel")).toBe(false);
    await act(async () => {
      answer(5);
      await Promise.resolve();
    });
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "download_cancel", request: { download: 5 } }));
  });

  test("an end lost with the link is read again on reconnection and on resync, and the file opens", async () => {
    covers("NET.DL.01");
    for (const back of ["connection", "resync"] as const) {
      const transport = snapshot(new FakeTransport())
        .on("download_start", () => 4)
        .on("open", () => new Promise<number>(() => undefined))
        .on("download_info", () => info(4, { state: "done", received: 10, total: 10, path: "/home/demo/x.ts" }));
      const view = renderApp(transport);
      startDownload("https://cdn.lab/x.ts");
      await screen.findByTestId("download-panel");
      await act(async () => Promise.resolve());
      // L'événement de fin est perdu : la coupure, ou la file du moteur a débordé.
      await act(async () => {
        if (back === "resync") transport.emit({ type: "resync" });
        else {
          transport.connect(false);
          transport.connect(true);
        }
        await Promise.resolve();
      });
      await waitFor(() => expect(transport.calls.filter((c) => c.method === "open").map((c) => c.request)).toEqual([{ path: "/home/demo/x.ts" }]));
      expect(screen.queryByTestId("download-panel")).toBeNull();
      view.unmount();
    }
  });

  test("a download the engine no longer knows closes the panel and says why", async () => {
    covers("NET.DL.01");
    const unknown = (): never => ({ type: "invalid_request", field: "download" }) as never;
    for (const how of ["reconnect", "cancel"] as const) {
      const transport = snapshot(new FakeTransport()).on("download_start", () => 4).on("download_info", unknown).on("download_cancel", unknown);
      const view = renderApp(transport);
      startDownload("https://cdn.lab/x.ts");
      const panel = await screen.findByTestId("download-panel");
      await act(async () => Promise.resolve());
      await act(async () => {
        if (how === "cancel") fireEvent.click(within(panel).getByTestId("download-cancel"));
        else {
          transport.connect(false);
          transport.connect(true);
        }
        await Promise.resolve();
      });
      await waitFor(() => expect(screen.queryByTestId("download-panel")).toBeNull());
      expect(screen.getByTestId("open-url-field")).toHaveValue("https://cdn.lab/x.ts");
      expect(screen.getByTestId("open-url-dialog")).toHaveTextContent("Le moteur ne suit plus ce téléchargement");
      view.unmount();
    }
  });

  test("Cancel on a download already over, its end lost: the end is read", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport()
      .on("download_start", () => 4)
      .on("download_cancel", () => null)
      .on("download_info", () => info(4, { state: "cancelled" }));
    renderApp(transport);
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    await act(async () => Promise.resolve());
    fireEvent.click(within(panel).getByTestId("download-cancel"));
    await waitFor(() => expect(screen.queryByTestId("download-panel")).toBeNull());
  });

  test.each([
    ["taken-over", "Application ouverte dans un autre onglet", "Reprendre ici"],
    [undefined, "Connexion au moteur perdue", "Reconnecter"],
  ] as const)("Cancel that cannot reach the engine (%s) closes the panel, says the real reason and that the download may go on", async (reason, said, button) => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("download_start", () => 4).on("download_cancel", () => {
      throw new TransportFailure("disconnected", "pont non connecté");
    });
    renderApp(transport);
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    await act(async () => Promise.resolve());
    act(() => transport.connect(false, reason));
    fireEvent.click(within(panel).getByTestId("download-cancel"));
    await waitFor(() => expect(screen.queryByTestId("download-panel")).toBeNull());
    expect(screen.getByTestId("open-url-field")).toHaveValue("https://cdn.lab/x.ts");
    const failure = screen.getByTestId("open-url-failure");
    expect(failure).toHaveTextContent(said);
    expect(failure).toHaveTextContent("L’annulation n’a pas été confirmée");
    expect(failure).toHaveTextContent("peut continuer");
    expect(failure).toHaveTextContent(button);
  });

  test("Cancel refused while the link is up never points to a “Reconnect” button that is not shown", async () => {
    covers("NET.DL.01");
    const transport = snapshot(new FakeTransport()).on("download_start", () => 4).on("download_info", () => info(4)).on("download_cancel", () => {
      throw new TransportFailure("bad_request", "réponse du pont illisible");
    });
    renderApp(transport);
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    await act(async () => Promise.resolve());
    act(() => transport.connect(true));
    fireEvent.click(within(panel).getByTestId("download-cancel"));
    const failure = await screen.findByTestId("open-url-failure");
    expect(failure).toHaveTextContent("L’annulation n’a pas été confirmée");
    expect(failure).toHaveTextContent("peut continuer dans le moteur");
    expect(screen.queryByTestId("status-reconnect")).toBeNull();
    expect(failure).not.toHaveTextContent("Reconnecter");
  });

  test("a file opened while the copy window is shown closes that window", async () => {
    covers("NET.DL.02");
    const transport = new FakeTransport()
      .on("download_plan", () => new Promise(() => undefined))
      .on("open", () => new Promise<number>(() => undefined));
    renderWithApp(<App />, { transport, host: { ...fakeHost, kind: "tauri" }, state: { settings: syntheticSettings() } });
    await waitFor(() => expect(native.openPath).not.toBeNull());
    startDownload("https://cdn.lab/v/index.m3u8");
    await screen.findByTestId("hls-copy-dialog");
    act(() => native.openPath?.("/home/demo/a.ts"));
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "open", request: { path: "/home/demo/a.ts" } }));
    expect(screen.queryByTestId("hls-copy-dialog")).toBeNull();
  });

  test("the bar never says 100 % before the end", async () => {
    covers("NET.DL.01");
    const transport = new FakeTransport().on("download_start", () => 4);
    renderApp(transport);
    startDownload("https://cdn.lab/x.ts");
    const panel = await screen.findByTestId("download-panel");
    await act(async () => Promise.resolve());
    act(() => transport.emit({ type: "download", info: info(4, { received: 9_996, total: 10_000 }) }));
    expect(within(panel).getByRole("progressbar")).toHaveAttribute("aria-valuenow", "99");
  });

  test("a DASH copy still read online says so at the end, and stays open", async () => {
    covers("NET.DL.03");
    const url = "https://cdn.lab/v/manifest.mpd";
    const transport = new FakeTransport()
      .on("download_plan_dash", () => ({
        reps: [{ key: { period: 0, aset: 0, rep: 0 }, id: "v", kind: "video", bandwidth: null, resolution: null, lang: null, chosen: true }],
        estimate_bytes: 0,
        free_bytes: 1e9,
        live: true,
        mpd_rewritten: false,
        xlinks: 0,
        online: 2,
      }))
      .on("download_start", () => 6)
      .on("open", () => 2);
    renderApp(transport);
    startDownload(url);
    const dialog = await screen.findByTestId("dash-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("dash-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(dialog).getByTestId("dash-copy-start"));
    const panel = await screen.findByTestId("download-panel");
    expect(panel).toHaveTextContent("Copie locale DASH");
    expect(within(panel).getByTestId("download-live")).toHaveTextContent("MPD en direct");
    act(() =>
      transport.emit({
        type: "download",
        info: info(6, { url, state: "done", received: 10, files_done: 3, files_total: 3, path: "/home/demo/ws/manifest.mpd", online: 2 }),
      }),
    );
    const online = await within(panel).findByTestId("download-online");
    expect(online).toHaveTextContent("2 Representations de la copie sont lues en ligne");
    expect(online).toHaveTextContent("pas entièrement hors ligne");
    expect(within(panel).queryByTestId("download-missing")).toBeNull();
    await waitFor(() => expect(transport.calls.at(-1)).toEqual({ method: "open", request: { path: "/home/demo/ws/manifest.mpd" } }));
    fireEvent.click(within(panel).getByTestId("download-close"));
    expect(screen.queryByTestId("download-panel")).toBeNull();
  });

  test("missing segments listed at the end", async () => {
    covers("NET.DL.02");
    const url = "https://cdn.lab/v/index.m3u8";
    const seg = "https://cdn.lab/v/seg2.ts";
    const refused = "media-analyzer-refused:..%2F..%2Fx.ts";
    const transport = new FakeTransport()
      .on("download_plan", () => ({ variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 12 }], estimate_bytes: 0, free_bytes: 1e9, live: true }))
      .on("download_start", () => 6)
      .on("open", () => 2);
    renderApp(transport);
    startDownload(url);
    const dialog = await screen.findByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(dialog).getByTestId("hls-copy-start"));
    const panel = await screen.findByTestId("download-panel");
    // Direct : la copie est un instantané.
    expect(within(panel).getByTestId("download-live")).toHaveTextContent("Playlist en direct : la copie est un instantané");
    act(() =>
      transport.emit({ type: "download", info: info(6, { url, received: 10_240, total: 20_480, files_done: 2, files_total: 5, rate_bps: 1024 }) }),
    );
    // L'état est gardé par le store même s'il précède la réponse de `download_start`.
    expect(await within(panel).findByTestId("download-files")).toHaveTextContent("Fichiers : 2 sur 5");
    expect(within(panel).getByTestId("download-bytes")).toHaveTextContent("10,0 Ko reçus sur 20,0 Ko estimés");
    act(() =>
      transport.emit({
        type: "download",
        info: info(6, {
          url,
          state: "done",
          received: 30_720,
          total: 30_720,
          files_done: 5,
          files_total: 5,
          path: "/home/demo/.cache/media-analyzer/ws/downloads/cdn.lab/v/index.m3u8",
          missing: [seg, refused],
          missing_detail: [
            { url: seg, cause: { type: "unreachable", net: { kind: "status", status: 404, url: seg } } },
            { url: refused, cause: { type: "refused" } },
            { url: "https://cdn.lab/v0/a.ts", cause: { type: "link", path: "/home/demo/ws/v0", outside: true } },
            { url: "https://cdn.lab/v1/a.ts", cause: { type: "link", path: "/home/demo/ws/v1", outside: false } },
            { url: "https://cdn.lab/b.ts", cause: { type: "occupied", path: "/home/demo/ws/b.ts" } },
            { url: "https://cdn.lab/c.mp4", cause: { type: "uncopiable" } },
            { url: "https://cdn.lab/v2/a.ts", cause: { type: "mount", path: "/home/demo/ws/v2" } },
          ],
          missing_more: 3,
        }),
      }),
    );
    await waitFor(() => expect(transport.calls.some((c) => c.method === "open")).toBe(true));
    const rows = within(panel).getAllByTestId("download-missing-row");
    expect(rows).toHaveLength(7);
    expect(rows[0]).toHaveTextContent(seg);
    expect(rows[0]).toHaveTextContent("statut HTTP 404");
    expect(rows[1]).toHaveTextContent("URI refusée ou non résoluble : ../../x.ts");
    expect(rows[1]).not.toHaveTextContent("media-analyzer-refused");
    // La vraie raison, avec le chemin en cause (demande du porteur) : ni droits, ni disque plein.
    expect(rows[2]?.textContent).toContain("non écrit\u00a0: «\u00a0/home/demo/ws/v0\u00a0» est un lien symbolique qui mène hors du dossier de destination");
    expect(rows[3]).toHaveTextContent("est un lien symbolique que la copie ne suit pas");
    expect(rows[4]).toHaveTextContent("« /home/demo/ws/b.ts » existe déjà et n’a pas été remplacé");
    expect(rows[5]).toHaveTextContent("Representation impossible à copier : ses adresses ne se calculent pas");
    expect(rows[6]).toHaveTextContent("« /home/demo/ws/v2 » est un autre disque, monté dans la copie");
    expect(within(panel).getByTestId("download-missing-more")).toHaveTextContent("et 3 autres");
    expect(panel).toHaveTextContent("10 ressources absentes");
    expect(within(panel).getByTestId("download-close")).toHaveFocus();
    fireEvent.click(within(panel).getByTestId("download-close"));
    expect(screen.queryByTestId("download-panel")).toBeNull();
  });

  test("a relaunched copy says what it replaced and what it could not check, and stays open", async () => {
    covers("NET.DL.02");
    const url = "https://cdn.lab/v/index.m3u8";
    const transport = new FakeTransport()
      .on("download_plan", () => ({ variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 12 }], estimate_bytes: 0, free_bytes: 1e9, live: false }))
      .on("download_start", () => 6)
      .on("open", () => 2);
    renderApp(transport);
    startDownload(url);
    const dialog = await screen.findByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(dialog).getByTestId("hls-copy-start"));
    const panel = await screen.findByTestId("download-panel");
    act(() =>
      transport.emit({
        type: "download",
        info: info(6, { url, state: "done", received: 10, files_done: 4, files_total: 4, path: "/home/demo/ws/index.m3u8", replaced: 1, unverified: 2, repaired: 3 }),
      }),
    );
    expect(await within(panel).findByTestId("download-replaced")).toHaveTextContent("1 fichier d’une copie précédente remplacé");
    expect(within(panel).getByTestId("download-repaired")).toHaveTextContent("3 fichiers abîmés de la copie remplacés");
    expect(within(panel).getByTestId("download-unverified")).toHaveTextContent("2 fichiers d’une copie précédente gardés sans vérification");
    expect(within(panel).queryByTestId("download-missing")).toBeNull();
    await waitFor(() => expect(transport.calls.at(-1)).toEqual({ method: "open", request: { path: "/home/demo/ws/index.m3u8" } }));
    fireEvent.click(within(panel).getByTestId("download-close"));
    expect(screen.queryByTestId("download-panel")).toBeNull();
  });

  test("a damaged file that could not be received again is said kept, not absent", async () => {
    covers("COPY.RESUME.01");
    const url = "https://cdn.lab/v/index.m3u8";
    const transport = new FakeTransport()
      .on("download_plan", () => ({ variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 12 }], estimate_bytes: 0, free_bytes: 1e9, live: false }))
      .on("download_start", () => 6)
      .on("open", () => 2);
    renderApp(transport);
    startDownload(url);
    const dialog = await screen.findByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(dialog).getByTestId("hls-copy-start"));
    const panel = await screen.findByTestId("download-panel");
    const [kept, gone] = ["https://cdn.lab/v/seg1.ts", "https://cdn.lab/v/seg2.ts"];
    act(() =>
      transport.emit({
        type: "download",
        info: info(6, {
          url,
          state: "done",
          received: 10,
          files_done: 4,
          files_total: 4,
          path: "/home/demo/ws/index.m3u8",
          missing: [kept, gone],
          missing_detail: [
            { url: kept, cause: { type: "not_media" }, kept: true },
            { url: gone, cause: { type: "unreachable", net: { kind: "status", status: 404, url: gone } } },
          ],
        }),
      }),
    );
    const rows = await within(panel).findAllByTestId("download-missing-row");
    expect(rows[0]).toHaveTextContent("pas un média (playlist, MPD ou page d’erreur) ; le fichier déjà dans la copie est gardé");
    expect(rows[1]).not.toHaveTextContent("gardé");
    expect(panel).toHaveTextContent("2 ressources absentes ou abîmées, non reçues");
    expect(panel).not.toHaveTextContent("que la copie garde absentes");
  });

  test("start sends back the announced folder; the panel tells the folder really used, and foreign files", async () => {
    covers("COPY.PATH.01", "COPY.SAFE.01");
    const url = "https://demo-host/v/index.m3u8";
    const dir = "/home/demo/Téléchargements";
    const transport = new FakeTransport()
      .on("download_plan", () => ({
        variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 12 }],
        estimate_bytes: 0,
        free_bytes: 1e9,
        live: false,
        folder: { path: `${dir}/demo-host-2026-12-30`, name: "demo-host-2026-12-30", resumed: false, risks: [] },
      }))
      .on("download_start", () => 6)
      .on("open", () => 2);
    renderApp(transport);
    startDownload(url);
    const dialog = await screen.findByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-start")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(within(dialog).getByTestId("hls-copy-start"));
    expect(transport.calls.at(-1)).toEqual({
      method: "download_start",
      request: { request: { url, dest: "workspace", hls: { variants: null, audio: true, iframe: false }, folder: "demo-host-2026-12-30" } },
    });
    const panel = await screen.findByTestId("download-panel");
    expect(within(panel).queryByTestId("download-folder")).toBeNull();
    // Le nom annoncé a été pris entre-temps : le vrai dossier est dit dès qu'il existe.
    const folder = `${dir}/demo-host-2026-12-30-2`;
    act(() => transport.emit({ type: "download", info: info(6, { url, received: 10, folder }) }));
    expect(await within(panel).findByTestId("download-folder")).toHaveTextContent(`Dossier de la copie :${folder}`);
    expect(within(panel).queryByTestId("download-foreign")).toBeNull();
    act(() =>
      transport.emit({
        type: "download",
        info: info(6, { url, state: "done", received: 10, files_done: 4, files_total: 4, path: `${folder}/index.m3u8`, folder, foreign: ["notes.txt", "v1/x.ts"], foreign_more: 5 }),
      }),
    );
    // Rien d'autre à dire : le panneau reste pour ces fichiers.
    const foreign = await within(panel).findByTestId("download-foreign");
    expect(foreign).toHaveTextContent("ils n’ont pas été touchés");
    expect(within(foreign).getAllByRole("listitem").map((e) => e.textContent)).toEqual(["notes.txt", "v1/x.ts"]);
    expect(foreign).toHaveTextContent("et 5 autres");
    expect(within(panel).getByTestId("copy-path").textContent).toBe(folder);
    fireEvent.click(within(panel).getByTestId("download-close"));
    expect(screen.queryByTestId("download-panel")).toBeNull();
  });

  test("refused URIs are decoded, other URLs are not", () => {
    covers("NET.DL.02");
    expect(refusedUri("media-analyzer-refused:file%3A%2F%2F%2Fetc%2Fpasswd")).toBe("file:///etc/passwd");
    expect(refusedUri("media-analyzer-refused:%E0")).toBe("%E0");
    expect(refusedUri("https://cdn.lab/a.ts")).toBeNull();
  });
});
