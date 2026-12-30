// Fenêtre de choix d'une copie locale DASH (M8d, NET.DL.03) : Representations groupées par Period
// et AdaptationSet, audio, sous-titres et vignettes en option, estimation contre la place libre,
// et ce que la copie ne sera pas (partielle, lue en ligne, instantané, xlink) ; dossier annoncé et
// risques de son chemin (M8g, COPY.PATH.01).
import type { ApiError, CopyFolder, DashCopyChoiceView, DashCopyPlanView, DashRepChoice, DownloadDashPlanRequest } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { renderWithApp } from "../../test/render";
import { DashCopyDialog } from "./DashCopyDialog";

const URL = "https://bob:pw@cdn.lab/vod/manifest.mpd";

function rep(period: number, aset: number, r: number, over: Partial<DashRepChoice>): DashRepChoice {
  return {
    key: { period, aset, rep: r },
    id: `v${r}`,
    kind: "video",
    bandwidth: 1_000_000,
    resolution: null,
    lang: null,
    chosen: false,
    ...over,
  };
}

const REPS: DashRepChoice[] = [
  rep(0, 0, 0, { id: "1080p", bandwidth: 6_000_000, resolution: [1920, 1080] }),
  rep(0, 0, 1, { id: "720p", bandwidth: 2_000_000, resolution: [1280, 720] }),
  rep(0, 1, 0, { id: "a", kind: "audio", bandwidth: 128_000, lang: "fr" }),
  rep(0, 2, 0, { id: "t", kind: "text", bandwidth: 1_000, lang: "fr" }),
  rep(1, 0, 0, { id: "1080p", bandwidth: 6_000_000, resolution: [1920, 1080] }),
];

const FOLDER: CopyFolder = {
  path: "/home/demo/.cache/media-analyzer/ws/cdn.lab-2026-12-30",
  name: "cdn.lab-2026-12-30",
  resumed: false,
  risks: [],
};

/** Date envoyée au plan. */
const DATE: unknown = expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/);

function chosen(r: DashRepChoice, c: DashCopyChoiceView): boolean {
  const same = (k: DashRepChoice["key"]): boolean => k.period === r.key.period && k.aset === r.key.aset && k.rep === r.key.rep;
  if (c.reps?.some(same) === true) return true;
  if (r.kind === "video") return c.reps === null;
  return (r.kind === "audio" && c.audio) || (r.kind === "text" && c.text) || (r.kind === "image" && c.images);
}

/** Moteur simulé : 100 s par Representation, Σ débit × durée / 8 des choisies. */
function engine(free: number, over: Partial<DashCopyPlanView> = {}, reps = REPS) {
  return new FakeTransport().on("download_plan_dash", (r: DownloadDashPlanRequest): DashCopyPlanView => {
    const list = reps.map((x) => ({ ...x, chosen: chosen(x, r.choice) }));
    return {
      reps: list,
      estimate_bytes: list.filter((x) => x.chosen).reduce((a, x) => a + ((x.bandwidth ?? 0) * 100) / 8, 0),
      free_bytes: free,
      live: false,
      mpd_rewritten: true,
      xlinks: 0,
      online: 0,
      folder: FOLDER,
      ...over,
    };
  });
}

function renderDialog(transport: FakeTransport, onStart = vi.fn()) {
  renderWithApp(<DashCopyDialog url={URL} dest="workspace" onStart={onStart} onClose={() => undefined} />, { transport });
  return { onStart, dialog: screen.getByTestId("dash-copy-dialog") };
}

const last = (t: FakeTransport): unknown => t.calls.at(-1)?.request;

describe("DASH copy dialog", () => {
  test("dash_copy_dialog_options", async () => {
    covers("NET.DL.03");
    // 75 + 25 + 1,6 + 75 Mo ; 120 Mo libres : tout copier est refusé.
    const transport = engine(120_000_000);
    const { onStart, dialog } = renderDialog(transport);
    expect(within(dialog).getByTestId("dash-copy-pending")).toBeInTheDocument();
    expect(within(dialog).getByTestId("dash-copy-url")).toHaveTextContent(URL);
    await waitFor(() => expect(within(dialog).getAllByTestId("dash-copy-rep")).toHaveLength(3));
    // 1er appel : choix vide (liste rendue même au-delà du budget du manifeste).
    expect(transport.calls[0]).toEqual({
      method: "download_plan_dash",
      request: { url: URL, choice: { reps: [], audio: false, text: false, images: false }, dest: "workspace", date: DATE },
    });
    const groups = within(dialog).getAllByTestId("dash-copy-set");
    expect(groups).toHaveLength(2);
    expect(groups[0]).toHaveTextContent("Period 0 · AdaptationSet 0 · vidéo");
    expect(groups[1]).toHaveTextContent("Period 1 · AdaptationSet 0 · vidéo");
    // La case de tête vaut pour toute la liste, vidéos ou non.
    expect(within(dialog).getByRole("checkbox", { name: "Toutes les Representations de la liste" })).toBeChecked();
    const rows = within(dialog).getAllByTestId("dash-copy-rep");
    expect(rows[0]).toHaveTextContent("1080p");
    expect(rows[0]).toHaveTextContent("1920×1080");
    expect(rows[0]).toHaveTextContent("6,0 Mbit/s");
    // Options : celles que le MPD porte, avec leur nombre ; pas de vignettes ici.
    expect(within(dialog).getByTestId("dash-copy-audio")).toBeChecked();
    expect(within(dialog).getByTestId("dash-copy-text")).toBeChecked();
    expect(within(dialog).getByTestId("dash-copy-images")).toBeDisabled();
    await waitFor(() => expect(within(dialog).getByTestId("dash-copy-reason")).toHaveTextContent("Place insuffisante"));
    expect(last(transport)).toEqual({ url: URL, choice: { reps: null, audio: true, text: true, images: false }, dest: "workspace", date: DATE });
    const start = within(dialog).getByTestId("dash-copy-start");
    expect(start).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(start);
    expect(onStart).not.toHaveBeenCalled();
    expect(within(dialog).queryByTestId("dash-copy-partial")).toBeNull();
    // Les 1080p écartées, sans audio : tient, et le dit partiel (4 non copiées).
    fireEvent.click(within(rows[0] as HTMLElement).getByRole("checkbox"));
    fireEvent.click(within(rows[2] as HTMLElement).getByRole("checkbox"));
    fireEvent.click(within(dialog).getByTestId("dash-copy-audio"));
    fireEvent.click(within(dialog).getByTestId("dash-copy-text"));
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    const choice = { reps: [{ period: 0, aset: 0, rep: 1 }], audio: false, text: false, images: false };
    expect(last(transport)).toEqual({ url: URL, choice, dest: "workspace", date: DATE });
    expect(within(dialog).getByTestId("dash-copy-estimate")).toHaveTextContent("Estimation : 23,8 Mo");
    expect(within(dialog).getByTestId("dash-copy-partial")).toHaveTextContent("4 Representations non choisies ne seront pas copiées");
    fireEvent.click(start);
    expect(onStart).toHaveBeenCalledWith(choice, false, FOLDER.name);
  });

  test("audio alone can be copied; nothing chosen is refused", async () => {
    covers("NET.DL.03");
    const transport = engine(1e12);
    const { dialog, onStart } = renderDialog(transport);
    fireEvent.click(await within(dialog).findByTestId("dash-copy-all"));
    fireEvent.click(within(dialog).getByTestId("dash-copy-text"));
    const start = within(dialog).getByTestId("dash-copy-start");
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(start);
    expect(onStart).toHaveBeenCalledWith({ reps: [], audio: true, text: false, images: false }, false, FOLDER.name);
    fireEvent.click(within(dialog).getByTestId("dash-copy-audio"));
    expect(within(dialog).getByTestId("dash-copy-reason")).toHaveTextContent("Cochez au moins une Representation");
    expect(start).toHaveAttribute("aria-disabled", "true");
  });

  test("says before the copy what it will not be", async () => {
    covers("NET.DL.03");
    const transport = engine(1e12, { live: true, xlinks: 2, online: 1 });
    const { dialog } = renderDialog(transport);
    expect(await within(dialog).findByTestId("dash-copy-online")).toHaveTextContent("1 Representation choisie sera lue en ligne");
    expect(within(dialog).getByTestId("dash-copy-online")).toHaveTextContent("hors ligne");
    expect(within(dialog).getByTestId("dash-copy-live")).toHaveTextContent("instantané");
    // Réécrit toujours, et l'application montre l'original : rien à en dire.
    expect(dialog).not.toHaveTextContent(".orig");
    expect(within(dialog).getByTestId("dash-copy-xlinks")).toHaveTextContent("2 éléments xlink");
  });

  test("a base added by the engine is said", async () => {
    covers("NET.DL.03");
    const transport = engine(1e12);
    const { dialog } = renderDialog(transport);
    await waitFor(() => expect(within(dialog).getByTestId("dash-copy-start")).not.toHaveAttribute("aria-disabled"));
    expect(within(dialog).queryByTestId("dash-copy-added")).toBeNull();
    const all = REPS.map((r) => ({ ...r, chosen: true }));
    transport.on("download_plan_dash", (): DashCopyPlanView => ({
      reps: all,
      estimate_bytes: 1000,
      free_bytes: 1e12,
      live: false,
      mpd_rewritten: true,
      xlinks: 0,
      online: 0,
      folder: FOLDER,
    }));
    fireEvent.click(within(dialog).getByRole("checkbox", { name: /720p/ }));
    expect(await within(dialog).findByTestId("dash-copy-added")).toHaveTextContent("1 Representation ajoutée");
  });

  test("the ampersand warning shows and does not block", async () => {
    covers("COPY.PATH.01");
    const folder: CopyFolder = { ...FOLDER, path: "/home/demo/A & B/cdn.lab-2026-12-30", risks: ["ampersand"] };
    const { dialog, onStart } = renderDialog(engine(1e12, { folder }));
    const risk = await within(dialog).findByTestId("copy-risk-ampersand");
    expect(risk).toHaveTextContent("Le chemin contient « & » : FFmpeg, et les lecteurs qui l’emploient, peuvent lire un dossier voisin");
    expect(risk).toHaveTextContent("La copie reste possible.");
    expect(within(dialog).queryByTestId("copy-risk-dollars")).toBeNull();
    expect(within(dialog).getByTestId("copy-path").textContent).toBe(folder.path);
    const start = within(dialog).getByTestId("dash-copy-start");
    await waitFor(() => expect(start).not.toHaveAttribute("aria-disabled"));
    expect(within(dialog).queryByTestId("dash-copy-reason")).toBeNull();
    fireEvent.click(start);
    expect(onStart).toHaveBeenCalledWith({ reps: null, audio: true, text: true, images: false }, false, FOLDER.name);
  });

  test("a failed estimate hides the folder", async () => {
    covers("COPY.PATH.01");
    const refusal: ApiError = { type: "download", message: { id: "download-location-refused", params: [] } };
    const view: DashCopyPlanView = { reps: REPS, estimate_bytes: 1, free_bytes: 1e12, live: false, mpd_rewritten: true, xlinks: 0, online: 0, folder: { ...FOLDER, resumed: true } };
    const { dialog } = renderDialog(new FakeTransport().on("download_plan_dash", (r: DownloadDashPlanRequest) => (r.choice.audio ? (refusal as never) : view)));
    expect(await within(dialog).findByTestId("copy-folder")).toHaveTextContent("elle sera complétée");
    expect(await within(dialog).findByTestId("dash-copy-reason")).toHaveTextContent("Copie impossible");
    expect(within(dialog).queryByTestId("copy-folder")).toBeNull();
  });

  test("a resumed copy is completed even if the whole choice would not fit", async () => {
    covers("COPY.PATH.01", "COPY.RESUME.01");
    const { dialog } = renderDialog(engine(120_000_000, { folder: { ...FOLDER, resumed: true } }));
    expect(await within(dialog).findByTestId("copy-resumed-space")).toHaveTextContent("La place est vérifiée au lancement");
    expect(within(dialog).getByTestId("copy-folder")).toHaveTextContent("elle sera complétée dans son dossier");
    expect(within(dialog).queryByTestId("dash-copy-reason")).toBeNull();
    expect(within(dialog).getByTestId("dash-copy-start")).not.toHaveAttribute("aria-disabled");
  });

  test("a refused location is said in the dialog, before anything is started", async () => {
    covers("NET.DL.03");
    const text = (value: string) => ({ type: "text" as const, value });
    const refused: ApiError = {
      type: "download",
      message: {
        id: "download-location-refused",
        params: [
          ["cause", text("cut")],
          ["character", text("#")],
        ],
      },
    };
    const { dialog } = renderDialog(new FakeTransport().on("download_plan_dash", () => refused));
    const failed = await within(dialog).findByTestId("dash-copy-failed");
    // Rien n'a été lancé : pas d'« Échec du téléchargement ».
    expect(failed).toHaveTextContent(/^\S*Copie impossible/);
    expect(failed).not.toHaveTextContent("Échec du téléchargement");
    expect(failed).toHaveTextContent("le chemin du dossier choisi contient « # »");
    expect(failed).toHaveTextContent("FFmpeg coupe le chemin à ce caractère");
    expect(failed).toHaveTextContent("Choisissez une autre destination.");
    expect(within(dialog).getByTestId("dash-copy-start")).toHaveAttribute("aria-disabled", "true");
  });
});
