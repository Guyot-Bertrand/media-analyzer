// Fragment fMP4 ouvert seul (UI.MP4.FRAG.01, `FragmentInit.dc.html`) : carte à la place de la vue
// Vidéo, init suggéré (ou mémorisé pour le dossier), choix d'un fichier ou d'une URL (Ctrl+I), refus
// dit dans la carte, mémorisation par dossier sous le réglage « Ne pas mémoriser les identifiants
// dans les récents » (F18).
import type { ApiError, Session, SetInitSegmentRequest, Structure, StructureNode } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { TransportFailure } from "../../api/errors";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticReadySession, syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { syntheticMp4Tree } from "../../test/fixtures/syntheticTree";
import { installPanelGeometry } from "../../test/panelGeometry";
import { renderWithApp } from "../../test/render";
import { DEFAULT_PREFS, localPrefs, type UiPrefs } from "../../store/prefs";
import { AppShell } from "../AppShell/AppShell";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { folderOf, rememberedInit } from "./FragmentInitPrompt";

// Écran principal sans WebGL (jsdom) : rendu simulé, ciblé (voir `test/fakeGl.ts`).
vi.mock("../../video/gl", () => import("../../test/fakeGl"));

function Shell(): JSX.Element {
  return (
    <OpenFlowProvider>
      <SettingsFlowProvider>
        <AppShell />
      </SettingsFlowProvider>
    </OpenFlowProvider>
  );
}

const SHOWN = { structure: false, data: false, report: false };
const FRAGMENT = "/home/demo/live/seg_0415.m4s";
const SUGGESTED = "/home/demo/live/init.mp4";

/** Transport dont les méthodes sans gestionnaire restent en attente (vues annexes sans bruit). */
class QuietTransport extends FakeTransport {
  override async call<M extends Parameters<FakeTransport["call"]>[0]>(
    method: M,
    request: Parameters<FakeTransport["call"]>[1],
  ): ReturnType<FakeTransport["call"]> {
    try {
      return await super.call(method, request as never);
    } catch (e) {
      if (e instanceof TransportFailure && e.kind === "unknown_method") return new Promise(() => undefined);
      throw e;
    }
  }
}

/** Session d'un fragment seul : racine `bmff` (fragment), aucune piste vidéo. */
function fragmentSession(id: number, complete = true, path = FRAGMENT): Session {
  const base = syntheticReadySession(id);
  if (base.file === null) throw new Error("session sans fichier");
  return {
    ...base,
    file: {
      ...base.file,
      path,
      name: path.slice(path.lastIndexOf("/") + 1),
      root: { type: "bmff", kind: "fragment" },
      index: { ...base.file.index, complete },
      videos: [],
      video: null,
    },
  };
}

/** Arbre d'un fragment seul : init manquant, init suggéré `suggested`, une piste (track 1). */
function fragmentTree(suggested: string | null): Structure {
  const track: StructureNode = {
    id: "track:1",
    kind: {
      type: "track",
      track_id: 1,
      handler: "vide",
      codec: null,
      language: null,
      kind: { type: "video" },
      video: null,
      encrypted: false,
      samples: 150,
      duration_s: null,
    },
    state: "ok",
    errors: 0,
    warnings: 0,
    children: [],
  };
  return {
    generation: 1,
    root: {
      id: "bmff",
      kind: {
        type: "bmff",
        kind: "fragment",
        major_brand: "msdh",
        compatible: ["msdh", "msix"],
        cmaf: false,
        fragments: 1,
        init_missing: true,
        suggested_init: suggested,
      },
      state: "ok",
      errors: 0,
      warnings: 0,
      children: [track],
    },
  };
}

/** Session rouverte avec son init : une piste vidéo (1). */
function reopenedSession(id: number): Session {
  const base = syntheticReadySession(id);
  if (base.file === null) throw new Error("session sans fichier");
  return {
    ...base,
    file: {
      ...base.file,
      path: FRAGMENT,
      name: "seg_0415.m4s",
      root: { type: "bmff", kind: "fragmented" },
      videos: [{ video: 1, codec: "h264", program: null, published: 50 }],
      video: 1,
    },
  };
}

/**
 * Moteur simulé : session 1 = fragment seul ; `set_init_segment` rend la session 2 (annoncée
 * `opening` avant la réponse, comme le moteur), ou le refus `refuse`.
 */
function engine(o: { suggested?: string | null; complete?: boolean; refuse?: ApiError; path?: string } = {}) {
  const sessions = new Map<number, Session>([[1, fragmentSession(1, o.complete ?? true, o.path)]]);
  const holder = { current: 1, tree: fragmentTree(o.suggested === undefined ? SUGGESTED : o.suggested) };
  const transport = new QuietTransport();
  transport
    .on("session", () => sessions.get(holder.current) ?? fragmentSession(1))
    .on("lifecycle", () => ({ messages: [] }))
    .on("jobs", (r) => ({ session: r.session, value: { jobs: [] } }))
    .on("settings", () => syntheticSettings())
    .on("select_video", (r) => ({ session: r.session, value: null }))
    .on("structure", (r) => ({
      type: "ready",
      session: r.session,
      value: r.session === 1 ? holder.tree : syntheticMp4Tree({ kind: "fragmented", fragments: 1 }),
    }))
    .on("mp4_summary", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        kind: "fragment",
        tracks: [
          { track_id: 1, kind: { type: "video" }, handler: "vide", codec: null, duration_s: null, samples: 150, mean_bps: null, encrypted: false },
        ],
        fragments: { count: 1, min_s: null, max_s: null, sidx: false, cmaf: false, events: 2 },
        untracked: null,
      },
    }))
    .on("set_init_segment", () => {
      if (o.refuse !== undefined) return o.refuse;
      sessions.set(2, reopenedSession(2));
      holder.current = 2;
      transport.emit({ type: "session", session: 2, state: "opening", error: null });
      return 2;
    });
  const setCalls = (): SetInitSegmentRequest[] =>
    transport.calls.filter((c) => c.method === "set_init_segment").map((c) => c.request as SetInitSegmentRequest);
  return { transport, holder, setCalls };
}

function setup(o: Parameters<typeof engine>[0] & { prefs?: Partial<UiPrefs> } = {}) {
  const e = engine(o);
  const r = renderWithApp(<Shell />, {
    transport: e.transport,
    prefs: { hidden: SHOWN, ...o.prefs },
    state: (() => {
      const session = fragmentSession(1, o.complete ?? true, o.path);
      return { sessionId: 1, session, index: session.file?.index ?? null, selection: { video: null, pid: null } };
    })(),
  });
  return { ...r, ...e };
}

/** Titre de la carte (espace insécable avant « : »). */
const TITLE = /^Pas d’image\s: segment d’initialisation manquant$/;
const card = () => screen.getByRole("region", { name: TITLE });
const ctrlI = { key: "i", code: "KeyI", ctrlKey: true };
/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

describe("fragment init prompt", () => {
  let restoreGeometry: () => void = () => undefined;
  beforeEach(() => {
    restoreGeometry = installPanelGeometry();
  });
  afterEach(() => restoreGeometry());

  test("a lone fragment shows the card and the suggestion; Use reopens it with pictures", async () => {
    covers("UI.MP4.FRAG.01");
    const { transport, setCalls, store } = setup();
    // Vidéo (1er onglet du fragment seul) : la carte à la place de l'image.
    await waitFor(() => expect(card()).toBeInTheDocument());
    expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "video");
    expect(screen.queryByTestId("video-view")).toBeNull();
    expect(plain(card().textContent)).toContain("seg_0415.m4s est un fragment fMP4 sans moov");
    // Déjà disponible : boîtes, événements et échantillons (résumé MP4).
    await waitFor(() => expect(plain(card().textContent)).toContain("2 événements emsg"));
    expect(plain(card().textContent)).toContain("150 échantillons");
    expect(plain(card().textContent)).toContain("Segment d’initialisation trouvé dans le même dossier");
    expect(within(card()).getByText(SUGGESTED)).toBeInTheDocument();
    // Barre des vignettes : l'état « fragment sans init ».
    expect(within(screen.getByTestId("thumbbar")).getByText("Pas d’image : segment d’initialisation manquant")).toBeInTheDocument();
    // Entrée (focus hors d'un bouton) : « Utiliser init.mp4 ».
    fireEvent.keyDown(document.body, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(setCalls()).toEqual([{ session: 1, init: SUGGESTED }]));
    // Nouvelle session prête : la vue Vidéo revient, avec l'image.
    act(() => transport.emit({ type: "session", session: 2, state: "ready", error: null }));
    await waitFor(() => expect(store.getState().sessionId).toBe(2));
    await waitFor(() => expect(screen.getByTestId("video-view")).toBeInTheDocument());
    expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "video");
    expect(screen.queryByRole("region", { name: TITLE })).toBeNull();
  });

  test("browse opens our file browser in pick mode: own title, hint and Choose button", async () => {
    covers("UI.MP4.FRAG.01", "UI.OPEN.01");
    setup();
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.keyDown(document.body, ctrlI);
    await screen.findByRole("textbox", { name: "Chemin ou URL du segment d’initialisation" });
    const browse = within(card()).getByRole("button", { name: "Parcourir…" });
    browse.focus();
    fireEvent.click(browse);
    const dialog = await screen.findByTestId("open-dialog");
    expect(within(dialog).getByText("Choisir le segment d’initialisation")).toBeInTheDocument();
    expect(plain(dialog.textContent)).toContain("Segment d’initialisation du fragment ouvert");
    expect(within(dialog).getByTestId("open-dlg-action")).toHaveTextContent("Choisir");
    expect(within(dialog).queryByText("Ouvrir un fichier")).toBeNull();
    // Échap : fermé, le focus revient à « Parcourir… ».
    fireEvent.keyDown(dialog, { key: "Escape", code: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("open-dialog")).toBeNull());
    expect(browse).toHaveFocus();
  });

  test("ctrl+i opens the choice; an invalid url is refused before anything is sent", async () => {
    covers("UI.MP4.FRAG.01");
    const { setCalls } = setup();
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.keyDown(document.body, ctrlI);
    const field = await screen.findByRole("textbox", { name: "Chemin ou URL du segment d’initialisation" });
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "ftp://cdn.example/live/init.mp4" } });
    expect(screen.getByTestId("frag-init-reason")).toHaveTextContent("Seuls http:// et https:// sont acceptés");
    const use = within(card()).getByRole("button", { name: "Utiliser ce segment" });
    expect(use).toBeDisabled();
    fireEvent.keyDown(field, { key: "Enter", code: "Enter" });
    expect(setCalls()).toEqual([]);
    // URL valide, identifiants compris : envoyée telle quelle.
    fireEvent.change(field, { target: { value: "https://demo:secret@cdn.example/live/init.mp4" } });
    expect(use).toBeEnabled();
    fireEvent.keyDown(field, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(setCalls()).toEqual([{ session: 1, init: "https://demo:secret@cdn.example/live/init.mp4" }]));
  });

  test("ctrl+i from the boxes tab and the thumbnail bar button open the choice on the video tab, once", async () => {
    setup();
    await waitFor(() => expect(card()).toBeInTheDocument());
    const alt = (d: number) => ({ key: String(d), code: `Digit${d}`, altKey: true });
    const fieldName = "Chemin ou URL du segment d’initialisation";
    fireEvent.keyDown(document.body, alt(3));
    await waitFor(() => expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "boxes"));
    fireEvent.keyDown(document.body, ctrlI);
    await waitFor(() => expect(screen.getByRole("textbox", { name: fieldName })).toHaveFocus());
    expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "video");
    // La demande est prise : revenir sur Vidéo ne rouvre pas le choix.
    fireEvent.keyDown(document.body, alt(3));
    await waitFor(() => expect(screen.getByTestId("view")).toHaveAttribute("data-tab", "boxes"));
    fireEvent.keyDown(document.body, alt(1));
    await waitFor(() => expect(card()).toBeInTheDocument());
    expect(screen.queryByRole("textbox", { name: fieldName })).toBeNull();
    // Bouton de la barre des vignettes (état « fragment sans init »).
    fireEvent.keyDown(document.body, alt(3));
    fireEvent.click(within(screen.getByTestId("thumbs-noinit")).getByRole("button", { name: "Désigner le segment d’initialisation…" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: fieldName })).toHaveFocus());
  });

  test("a refused init is said in the card; the fragment's tree and boxes stay", async () => {
    covers("UI.MP4.FRAG.01");
    const refuse: ApiError = {
      type: "init_incompatible",
      message: { id: "mp4-init-incompatible", params: [["reason", { type: "text", value: "unknown-track" }], ["track", { type: "uint", value: 1 }]] },
    };
    const { setCalls, store } = setup({ refuse });
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.click(within(card()).getByRole("button", { name: "Utiliser init.mp4" }));
    await waitFor(() => expect(setCalls()).toHaveLength(1));
    const alert = await within(card()).findByRole("alert");
    expect(plain(alert.textContent)).toContain("la piste 1 du fragment n'y est pas déclarée");
    // Toujours le fragment : même session, arbre, onglets Vidéo, Syntaxe et Boîtes.
    expect(store.getState().sessionId).toBe(1);
    expect(card()).toBeInTheDocument();
    expect(within(screen.getByTestId("panel-structure")).getAllByRole("treeitem").length).toBeGreaterThan(0);
    const tabs = within(screen.getByRole("tablist", { name: "Vues d’analyse" }));
    expect(tabs.getAllByRole("tab").map((t) => t.textContent)).toEqual(["Vidéo", "Syntaxe", "Boîtes"]);
    // Rien de mémorisé pour le dossier après un refus.
    expect(store.getState().prefs.fragmentInits).toEqual([]);
  });

  test("a remote fragment with a local init is refused in the card, not as a crash", async () => {
    const url = "https://cdn.example/live/seg_0415.m4s";
    const refuse: ApiError = { type: "io", kind: "other", net: { kind: "refused", status: null, url: "/home/demo/init.mp4" } };
    const { setCalls } = setup({ refuse, path: url, suggested: null });
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.keyDown(document.body, ctrlI);
    const field = await screen.findByRole("textbox", { name: "Chemin ou URL du segment d’initialisation" });
    fireEvent.change(field, { target: { value: "/home/demo/init.mp4" } });
    fireEvent.keyDown(field, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(setCalls()).toEqual([{ session: 1, init: "/home/demo/init.mp4" }]));
    const alert = await within(card()).findByRole("alert");
    expect(plain(alert.textContent)).toContain("Un fragment lu sur le réseau ne peut désigner qu’un segment d’initialisation HTTP ou HTTPS");
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  test("without a suggestion, the init remembered for the folder is the one proposed", async () => {
    const remembered = [{ folder: "/home/demo/live/", init: "/home/demo/live/master_init.mp4" }];
    const { setCalls } = setup({ suggested: null, prefs: { fragmentInits: remembered } });
    await waitFor(() => expect(plain(card().textContent)).toContain("Mémorisé pour les fragments de ce dossier"));
    expect(plain(card().textContent)).not.toContain("Aucun segment");
    fireEvent.click(within(card()).getByRole("button", { name: "Utiliser master_init.mp4" }));
    await waitFor(() => expect(setCalls()).toEqual([{ session: 1, init: "/home/demo/live/master_init.mp4" }]));
  });

  test("a remote fragment announces no folder search; a remembered url is still proposed", async () => {
    const url = "https://cdn.example/live/seg_0415.m4s";
    setup({ path: url, suggested: null, complete: false });
    await waitFor(() => expect(card()).toBeInTheDocument());
    const text = plain(card().textContent);
    expect(text).toContain("Fragment lu sur le réseau : désignez l’URL de son segment d’initialisation");
    expect(text).not.toContain("Recherche");
    expect(text).not.toContain("Aucun segment");
  });

  test("a remote fragment proposes the url remembered for its folder", async () => {
    const remembered = [{ folder: "https://cdn.example/live/", init: "https://demo:secret@cdn.example/live/init.mp4" }];
    const { setCalls } = setup({ path: "https://cdn.example/live/seg_0415.m4s", suggested: null, prefs: { fragmentInits: remembered } });
    await waitFor(() => expect(plain(card().textContent)).toContain("Mémorisé pour les fragments de ce dossier"));
    fireEvent.click(within(card()).getByRole("button", { name: "Utiliser init.mp4" }));
    await waitFor(() => expect(setCalls()).toEqual([{ session: 1, init: "https://demo:secret@cdn.example/live/init.mp4" }]));
  });

  test("the suggestion not yet known is said as a search, never as none found", async () => {
    const { store, holder, transport } = setup({ complete: false, suggested: null });
    await waitFor(() => expect(card()).toBeInTheDocument());
    expect(plain(card().textContent)).toContain("Recherche d’un segment d’initialisation dans le dossier");
    expect(plain(card().textContent)).not.toContain("Aucun segment d’initialisation");
    expect(within(card()).queryByRole("button", { name: /^Utiliser init/ })).toBeNull();
    // Fin de l'indexation : la structure relue porte la suggestion.
    holder.tree = fragmentTree(SUGGESTED);
    // « Aucun » jamais affiché, même un instant, entre la fin de l'indexation et la relecture.
    let flashed = false;
    const watch = new MutationObserver(() => {
      if (plain(document.body.textContent).includes("Aucun segment d’initialisation")) flashed = true;
    });
    watch.observe(document.body, { subtree: true, childList: true, characterData: true });
    const done = { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false };
    act(() => transport.emit({ type: "index_progress", session: 1, index: done, frames: [] }));
    await waitFor(() => expect(store.getState().index?.complete).toBe(true));
    await waitFor(() => expect(within(card()).getByRole("button", { name: "Utiliser init.mp4" })).toBeInTheDocument());
    watch.disconnect();
    expect(flashed).toBe(false);
  });

  test("no suggestion after the indexing says none was found; Choose stays", async () => {
    setup({ suggested: null });
    await waitFor(() => expect(plain(card().textContent)).toContain("Aucun segment d’initialisation trouvé dans le dossier"));
    expect(within(card()).getByRole("button", { name: "Choisir un fichier ou une URL…" })).toBeInTheDocument();
  });

  test("the choice is remembered for the folder and proposed first; url credentials follow the setting", async () => {
    covers("UI.MP4.FRAG.01");
    const url = "https://demo:secret@cdn.example/live/init.mp4";
    const { store, transport } = setup();
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.click(within(card()).getByRole("button", { name: "Choisir un fichier ou une URL…" }));
    const field = await screen.findByRole("textbox", { name: "Chemin ou URL du segment d’initialisation" });
    fireEvent.change(field, { target: { value: url } });
    fireEvent.click(within(card()).getByRole("button", { name: "Utiliser ce segment" }));
    // Mémorisé entier (réglage décoché), pour le dossier du fragment.
    await waitFor(() => expect(store.getState().prefs.fragmentInits).toEqual([{ folder: "/home/demo/live/", init: url }]));
    act(() => transport.emit({ type: "session", session: 2, state: "ready", error: null }));
    await waitFor(() => expect(screen.getByTestId("video-view")).toBeInTheDocument());

    // Un autre fragment du même dossier : la suggestion du moteur en premier, l'init mémorisé ensuite.
    const prefs = store.getState().prefs;
    const other = setup({ prefs, path: "/home/demo/live/seg_0416.m4s" });
    await waitFor(() => expect(screen.getAllByRole("region", { name: TITLE }).at(-1)).toBeInTheDocument());
    const second = screen.getAllByRole("region", { name: TITLE }).at(-1) as HTMLElement;
    expect(plain(second.textContent)).toContain("Segment d’initialisation trouvé dans le même dossier");
    expect(plain(second.textContent)).toContain("Mémorisé pour les fragments de ce dossier");
    expect(within(second).getByText(SUGGESTED)).toBeInTheDocument();
    expect(within(second).getByText(url)).toBeInTheDocument();
    const buttons = within(second).getAllByRole("button", { name: /^Utiliser init\.mp4/ });
    expect(buttons.map((b) => b.textContent)).toEqual(["Utiliser init.mp4", "Utiliser init.mp4 (mémorisé)"]);
    fireEvent.click(within(second).getByRole("button", { name: "Utiliser init.mp4 (mémorisé)" }));
    await waitFor(() => expect(other.setCalls()).toEqual([{ session: 1, init: url }]));
  });

  test("with « do not remember credentials », the remembered url loses its user:pass@", async () => {
    const url = "https://demo:secret@cdn.example/live/init.mp4";
    const { store } = setup({ prefs: { forgetUrlCredentials: true } });
    await waitFor(() => expect(card()).toBeInTheDocument());
    fireEvent.keyDown(document.body, ctrlI);
    const field = await screen.findByRole("textbox", { name: "Chemin ou URL du segment d’initialisation" });
    fireEvent.change(field, { target: { value: url } });
    fireEvent.keyDown(field, { key: "Enter", code: "Enter" });
    await waitFor(() => expect(store.getState().prefs.fragmentInits).toEqual([{ folder: "/home/demo/live/", init: "https://cdn.example/live/init.mp4" }]));
  });
});

describe("remembered inits", () => {
  test("folders of a path and of a url, without credentials, query or name", () => {
    expect(folderOf("/home/demo/live/seg_0415.m4s")).toBe("/home/demo/live/");
    expect(folderOf("https://demo:secret@cdn.example/live/seg.m4s?token=1")).toBe("https://cdn.example/live/");
    expect(rememberedInit([{ folder: "/home/demo/live/", init: "/home/demo/live/init.mp4" }], "/home/demo/live/seg_2.m4s")).toBe(
      "/home/demo/live/init.mp4",
    );
    expect(rememberedInit([{ folder: "/home/demo/other/", init: "x" }], "/home/demo/live/seg_2.m4s")).toBeNull();
  });

  test("stored inits are read back, capped, and stripped of credentials when the setting is on", () => {
    covers("UI.MP4.FRAG.01");
    const data = new Map<string, string>();
    const storage = {
      getItem: (k: string) => data.get(k) ?? null,
      setItem: (k: string, v: string) => void data.set(k, v),
    } as unknown as Storage;
    const p = localPrefs(storage);
    const url = "https://demo:secret@cdn.example/live/init.mp4";
    const many = Array.from({ length: 40 }, (_, i) => ({ folder: `/home/demo/f${i}/`, init: `/home/demo/f${i}/init.mp4` }));
    p.save({ ...DEFAULT_PREFS, fragmentInits: [{ folder: "https://cdn.example/live/", init: url }, ...many] });
    const back = p.load();
    expect(back.fragmentInits[0]).toEqual({ folder: "https://cdn.example/live/", init: url });
    expect(back.fragmentInits.length).toBeLessThanOrEqual(20);
    p.save({ ...back, forgetUrlCredentials: true });
    expect(p.load().fragmentInits[0]).toEqual({ folder: "https://cdn.example/live/", init: "https://cdn.example/live/init.mp4" });
    expect(data.get("ma.prefs.v1")).not.toContain("secret");
  });
});
