// Fenêtre de choix d'une copie locale HLS (M8c, NET.DL.02, Tâche 9d) : variantes du plan du
// moteur (1er appel au choix vide), estimation contre la place libre, refus au-delà, estimation
// inconnue (0) jamais dite « tient », direct signalé, erreur du plan dite ; dossier de la copie annoncé,
// à la date locale (M8g, COPY.PATH.01).
import type { CopyFolder, DownloadPlanRequest, HlsCopyChoice, HlsCopyPlanView } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { renderWithApp } from "../../test/render";
import { formatClock, HlsCopyDialog } from "./HlsCopyDialog";
import { ESTIMATE_DEBOUNCE_MS } from "./useCopyEstimate";

const URL = "https://bob:pw@cdn.lab/live/master.m3u8";

const VARIANTS: HlsCopyPlanView["variants"] = [
  { rank: 0, bandwidth: 6_000_000, resolution: [1920, 1080], duration_s: 600 },
  { rank: 1, bandwidth: 2_000_000, resolution: [1280, 720], duration_s: 600 },
];

/** Dossier annoncé. */
const FOLDER: CopyFolder = {
  path: "/home/demo/.cache/media-analyzer/ws/cdn.lab-2026-12-30",
  name: "cdn.lab-2026-12-30",
  resumed: false,
  risks: [],
};

/** Date envoyée au plan. */
const DATE: unknown = expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/);

/** Estimation simulée : Σ débit × durée / 8 des variantes choisies. */
function estimateOf(choice: HlsCopyChoice): number {
  const ranks = choice.variants ?? VARIANTS.map((v) => v.rank);
  return VARIANTS.filter((v) => ranks.includes(v.rank)).reduce((a, v) => a + (v.bandwidth * v.duration_s) / 8, 0);
}

/** Moteur simulé : copie neuve, `free` octets libres. */
function engine(free: number, over: Partial<HlsCopyPlanView> = {}) {
  return new FakeTransport().on("download_plan", (r: DownloadPlanRequest) => ({
    variants: VARIANTS,
    estimate_bytes: estimateOf(r.choice),
    free_bytes: free,
    live: false,
    master_rewritten: true,
    folder: FOLDER,
    ...over,
  }));
}

function renderDialog(transport: FakeTransport, onStart = vi.fn()) {
  renderWithApp(<HlsCopyDialog url={URL} dest="workspace" onStart={onStart} onClose={() => undefined} />, { transport });
  return onStart;
}

describe("HLS copy dialog", () => {
  test("hls copy dialog lists variants, estimate vs free space, refuses over space", async () => {
    covers("NET.DL.02");
    // 450 Mo + 150 Mo = 600 Mo pour toutes ; 500 Mo libres.
    const transport = engine(500_000_000);
    const onStart = renderDialog(transport);
    const dialog = screen.getByTestId("hls-copy-dialog");
    expect(within(dialog).getByTestId("hls-copy-pending")).toBeInTheDocument();
    expect(within(dialog).getByTestId("hls-copy-url")).toHaveTextContent(URL);
    await waitFor(() => expect(within(dialog).getAllByTestId("hls-copy-variant")).toHaveLength(2));
    // 1er appel : choix vide (liste rendue même au-delà du budget du manifeste).
    expect(transport.calls[0]).toEqual({
      method: "download_plan",
      request: { url: URL, choice: { variants: [], audio: false, iframe: false }, dest: "workspace", date: DATE },
    });
    const rows = within(dialog).getAllByTestId("hls-copy-variant");
    expect(rows[0]).toHaveTextContent("1920×1080");
    expect(rows[0]).toHaveTextContent("6,0 Mbit/s");
    expect(rows[0]).toHaveTextContent("10:00");
    for (const r of rows) expect(within(r).getByRole("checkbox")).toBeChecked();
    // Toutes cochées : `variants: null` ; au-delà de la place libre, refusé avec la raison.
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-reason")).toHaveTextContent("Place insuffisante"));
    expect(transport.calls.at(-1)?.request).toEqual({ url: URL, choice: { variants: null, audio: true, iframe: false }, dest: "workspace", date: DATE });
    expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("Estimation : 572 Mo");
    expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("place libre : 477 Mo");
    const start = within(dialog).getByTestId("hls-copy-start");
    expect(start).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(start);
    expect(onStart).not.toHaveBeenCalled();
    // Variante 720p seule : 150 Mo, tient.
    fireEvent.click(within(rows[0] as HTMLElement).getByRole("checkbox"));
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    expect(transport.calls.at(-1)?.request).toEqual({ url: URL, choice: { variants: [1], audio: true, iframe: false }, dest: "workspace", date: DATE });
    expect(within(dialog).queryByTestId("hls-copy-reason")).toBeNull();
    fireEvent.click(within(dialog).getByTestId("hls-copy-iframe"));
    await waitFor(() => expect(transport.calls.at(-1)?.request).toEqual({ url: URL, choice: { variants: [1], audio: true, iframe: true }, dest: "workspace", date: DATE }));
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(start);
    expect(onStart).toHaveBeenCalledWith({ variants: [1], audio: true, iframe: true }, false, FOLDER.name);
  });

  test("an unknown estimate is never shown as fitting; live and no variant are said", async () => {
    covers("NET.DL.02");
    const transport = new FakeTransport().on("download_plan", () => ({
      variants: [{ rank: 0, bandwidth: 0, resolution: null, duration_s: 0 }],
      estimate_bytes: 0,
      free_bytes: 1_000_000,
      live: true,
    }));
    renderDialog(transport);
    const dialog = screen.getByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("Estimation inconnue"));
    expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("la place est vérifiée pendant la copie");
    expect(within(dialog).getByTestId("hls-copy-variant")).toHaveTextContent("débit non déclaré");
    expect(within(dialog).getByTestId("hls-copy-variant")).toHaveTextContent("taille inconnue");
    expect(within(dialog).getByTestId("hls-copy-live")).toHaveTextContent("instantané");
    // Aucune variante cochée : rien à télécharger.
    fireEvent.click(within(dialog).getByTestId("hls-copy-all"));
    expect(within(dialog).getByTestId("hls-copy-reason")).toHaveTextContent("Cochez au moins une variante");
    expect(within(dialog).getByTestId("hls-copy-start")).toHaveAttribute("aria-disabled", "true");
  });

  test("a refused plan says the engine message", async () => {
    covers("NET.DL.02");
    const budget = {
      type: "download" as const,
      message: { id: "download-manifest-budget", params: [["playlists", { type: "uint", value: 64 }], ["text", { type: "uint", value: 1 }], ["segments", { type: "uint", value: 2 }], ["cause", { type: "text", value: "playlists" }], ["fewer", { type: "text", value: "yes" }]] },
    };
    let n = 0;
    const transport = new FakeTransport().on("download_plan", () => (n++ === 0 ? { variants: VARIANTS, estimate_bytes: 0, free_bytes: 1e12, live: false } : (budget as never)));
    renderDialog(transport);
    const dialog = screen.getByTestId("hls-copy-dialog");
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-reason")).toHaveTextContent("Choisissez moins de variantes"));
    // Rien n'a été lancé : pas d'« Échec du téléchargement ».
    expect(within(dialog).getByTestId("hls-copy-reason")).not.toHaveTextContent("Échec du téléchargement");
    expect(within(dialog).getAllByTestId("hls-copy-variant")).toHaveLength(2);
    expect(within(dialog).getByTestId("hls-copy-start")).toHaveAttribute("aria-disabled", "true");
  });

  test("the full path is shown before the start", async () => {
    covers("COPY.PATH.01");
    const onStart = renderDialog(engine(1e12));
    const dialog = screen.getByTestId("hls-copy-dialog");
    const start = within(dialog).getByTestId("hls-copy-start");
    expect(within(dialog).queryByTestId("copy-folder")).toBeNull();
    expect(start).toHaveAttribute("aria-disabled", "true");
    const note = await within(dialog).findByTestId("copy-folder");
    expect(note).toHaveTextContent("Un dossier sera créé pour cette copie dans la destination choisie");
    // Entier dans le texte (sélection, lecteur d'écran) et dans l'infobulle, coupé ou non à l'écran.
    const path = within(note).getByTestId("copy-path");
    expect(path.textContent).toBe(FOLDER.path);
    expect(path).toHaveAttribute("data-tip", FOLDER.path);
    // Coupé, il garde le nom du dossier.
    expect(path.lastElementChild?.textContent).toBe(`/${FOLDER.name}`);
    fireEvent.click(start);
    expect(onStart).not.toHaveBeenCalled();
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    expect(within(dialog).getByTestId("copy-path")).toBeInTheDocument();
    // Rien sur la réécriture : le maître l'est toujours, et l'application montre l'original.
    expect(dialog).not.toHaveTextContent(".orig");
  });

  test("the plan request carries the local date", async () => {
    covers("COPY.PATH.01");
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      // Minuit et demi à Paris : encore la veille en UTC. 21 h la veille à New York : déjà le jour en UTC.
      for (const [zone, now, day] of [
        ["Europe/Paris", "2026-12-31T23:30:00Z", "2027-01-01"],
        ["America/New_York", "2027-01-01T02:00:00Z", "2026-12-31"],
      ] as const) {
        vi.stubEnv("TZ", zone);
        vi.setSystemTime(new Date(now));
        expect(new Date().toISOString().slice(0, 10)).not.toBe(day);
        const transport = engine(1e12);
        const { unmount } = renderWithApp(<HlsCopyDialog url={URL} dest="workspace" onStart={vi.fn()} onClose={() => undefined} />, { transport });
        await waitFor(() => expect(transport.calls).toHaveLength(2));
        expect(transport.calls.map((c) => (c.request as DownloadPlanRequest).date)).toEqual([day, day]);
        unmount();
      }
    } finally {
      vi.unstubAllEnvs();
      vi.useRealTimers();
    }
  });

  test("a resumed copy says so, and the engine judges its room", async () => {
    covers("COPY.PATH.01", "COPY.RESUME.01");
    // 600 Mo pour tout le choix, 500 Mo libres : ce qui est déjà copié n'est pas dans l'estimation.
    const folder = { ...FOLDER, resumed: true };
    const onStart = renderDialog(engine(500_000_000, { folder }));
    const dialog = screen.getByTestId("hls-copy-dialog");
    const note = await within(dialog).findByTestId("copy-folder");
    expect(note).toHaveTextContent("Une copie de cette adresse existe déjà");
    expect(note).not.toHaveTextContent("Un dossier sera créé");
    const start = within(dialog).getByTestId("hls-copy-start");
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    expect(within(dialog).queryByTestId("hls-copy-reason")).toBeNull();
    expect(within(dialog).getByTestId("copy-resumed-space")).toHaveTextContent("ce qui est déjà copié n’est pas recopié");
    fireEvent.click(start);
    expect(onStart).toHaveBeenCalledWith({ variants: null, audio: true, iframe: false }, false, FOLDER.name);
  });

  test("a failed estimate hides the folder, and an estimate in flight keeps the last one", async () => {
    covers("COPY.PATH.01");
    // Liste : copie neuve ; toutes les variantes : la copie existante, complétée ; la 2e seule : refus.
    const resumed: CopyFolder = { ...FOLDER, path: `${FOLDER.path}-2`, name: `${FOLDER.name}-2`, resumed: true };
    const refusal = { type: "download" as const, message: { id: "download-location-refused", params: [] } };
    const waiting: ((v: HlsCopyPlanView) => void)[] = [];
    const view = (folder: CopyFolder): HlsCopyPlanView => ({ variants: VARIANTS, estimate_bytes: 1, free_bytes: 1e12, live: false, master_rewritten: true, folder });
    const transport = new FakeTransport().on("download_plan", (r: DownloadPlanRequest) => {
      if (r.choice.variants === null) return view(resumed);
      if (r.choice.variants.length === 0) return view(FOLDER);
      if (r.choice.variants[0] === 1) return refusal as never;
      return new Promise<HlsCopyPlanView>((resolve) => waiting.push(resolve));
    });
    renderDialog(transport);
    const dialog = screen.getByTestId("hls-copy-dialog");
    const box = async (n: number): Promise<HTMLElement> => within((await within(dialog).findAllByTestId("hls-copy-variant"))[n] as HTMLElement).getByRole("checkbox");
    await waitFor(() => expect(within(dialog).getByTestId("copy-folder")).toHaveTextContent("existe déjà"));
    // 1re seule : en vol, le dossier du dernier plan reste.
    fireEvent.click(await box(1));
    await waitFor(() => expect(waiting).toHaveLength(1));
    expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("Estimation de la taille");
    expect(within(dialog).getByTestId("copy-path").textContent).toBe(resumed.path);
    await act(() => {
      waiting[0]?.(view(resumed));
      return Promise.resolve();
    });
    // 2e seule : refusée, aucun dossier n'est annoncé.
    fireEvent.click(await box(1));
    fireEvent.click(await box(0));
    await waitFor(() => expect(within(dialog).getByTestId("hls-copy-reason")).toBeInTheDocument());
    expect(within(dialog).queryByTestId("copy-folder")).toBeNull();
  });

  test("estimates are debounced, one call in flight, stale answers dropped", async () => {
    covers("NET.DL.02");
    vi.useFakeTimers();
    try {
      const answers: ((v: HlsCopyPlanView) => void)[] = [];
      const plans: DownloadPlanRequest[] = [];
      const transport = new FakeTransport().on("download_plan", (r: DownloadPlanRequest) => {
        plans.push(r);
        if (plans.length === 1) return { variants: VARIANTS, estimate_bytes: 0, free_bytes: 1e12, live: false };
        return new Promise<HlsCopyPlanView>((resolve) => answers.push(resolve));
      });
      renderDialog(transport);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });
      const dialog = screen.getByTestId("hls-copy-dialog");
      expect(within(dialog).getAllByTestId("hls-copy-variant")).toHaveLength(2);
      // Avant le délai : rien de demandé ; changements rapprochés : un seul appel, du dernier choix.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ESTIMATE_DEBOUNCE_MS - 50);
      });
      fireEvent.click(within(dialog).getByTestId("hls-copy-audio"));
      fireEvent.click(within(dialog).getByTestId("hls-copy-audio"));
      fireEvent.click(within(dialog).getByTestId("hls-copy-iframe"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ESTIMATE_DEBOUNCE_MS - 50);
      });
      expect(plans).toHaveLength(1);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(plans).toHaveLength(2);
      expect(plans[1]?.choice).toEqual({ variants: null, audio: true, iframe: true });
      // Un appel en vol : un nouveau choix n'en lance pas un 2e.
      fireEvent.click(within(dialog).getByTestId("hls-copy-iframe"));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ESTIMATE_DEBOUNCE_MS * 3);
      });
      expect(plans).toHaveLength(2);
      // La réponse périmée n'est pas montrée ; le choix courant est alors demandé.
      await act(async () => {
        answers[0]?.({ variants: VARIANTS, estimate_bytes: 111_111_111, free_bytes: 1e12, live: false });
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("Estimation de la taille");
      expect(plans).toHaveLength(3);
      expect(plans[2]?.choice).toEqual({ variants: null, audio: true, iframe: false });
      await act(async () => {
        answers[1]?.({ variants: VARIANTS, estimate_bytes: 2048, free_bytes: 1e12, live: false });
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(within(dialog).getByTestId("hls-copy-estimate")).toHaveTextContent("Estimation : 2,00 Ko");
    } finally {
      vi.useRealTimers();
    }
  });

  test("durations as clock", () => {
    expect(formatClock(600)).toBe("10:00");
    expect(formatClock(3725.4)).toBe("1:02:05");
    expect(formatClock(9)).toBe("0:09");
  });
});
