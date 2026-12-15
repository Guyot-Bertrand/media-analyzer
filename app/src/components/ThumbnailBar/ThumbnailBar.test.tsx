import type { FrameItem, ReportCounts } from "@contract";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticPlanes } from "../../test/fixtures/syntheticFrames";
import { syntheticFrameItem, syntheticIssueRow, syntheticNavEngine, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import type { SharedRenderer } from "../../video/gl";
import { ThumbnailBar } from "./ThumbnailBar";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function renderBar(nav: SyntheticNav, presIdx = 12, unavailable = false, reportCounts: ReportCounts | null = null) {
  const drawInto = vi.fn(() => true);
  const shared: SharedRenderer = { drawInto, dispose: vi.fn() };
  const create = vi.fn((): SharedRenderer => {
    if (unavailable) throw new Error("WebGL2 indisponible : contexte refusé");
    return shared;
  });
  const r = renderWithApp(<ThumbnailBar createRenderer={create} />, {
    transport: nav.transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
      reportCounts,
    },
  });
  return { ...r, create, drawInto };
}

/** Issues prêtes des vignettes de l'ensemble `pres` (tickets 1000 + image), octets compris. */
function emitThumbs(nav: SyntheticNav, pres: readonly number[]): void {
  const bytes = new Map<number, ArrayBuffer>();
  nav.transport.onBytes((_m, req) => bytes.get((req as { ticket: number }).ticket) ?? null);
  act(() => {
    for (const p of pres) {
      const ticket = 1000 + p;
      const planes = syntheticPlanes("planar8", 100, 56, { full: { width: 1280, height: 720 }, pres_idx: p, decode_idx: p });
      bytes.set(ticket, planes.bytes);
      nav.transport.emit({ type: "frame", session: 1, ticket, outcome: { type: "ready", descriptor: { ...planes.descriptor, ticket } } });
    }
  });
}

const cards = (): HTMLElement[] => screen.queryAllByTestId("thumb");
const card = (pres: number): HTMLElement => {
  const c = cards().find((el) => el.dataset["pres"] === String(pres));
  if (c === undefined) throw new Error(`vignette ${pres} absente`);
  return c;
};
const currentPres = (store: { getState(): { current: { presIdx: number } | null } }): number | undefined =>
  store.getState().current?.presIdx;

describe("thumbnail bar", () => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 0, width: 1920, height: 132 }),
    );
  });
  afterEach(() => vi.restoreAllMocks());

  test("thumbnail badge colors follow the picture type", async () => {
    covers("NAV.THUMB.01");
    renderBar(syntheticNavEngine(), 12);
    // 1920 px : 11 vignettes centrées sur l'image courante (7 à 17).
    await waitFor(() => expect(cards()).toHaveLength(11));
    expect(cards().map((c) => c.dataset["pres"])).toEqual(["7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17"]);
    expect(card(12)).toHaveAttribute("aria-selected", "true");
    const badge = (pres: number): HTMLElement => within(card(pres)).getByTestId("thumb-type");
    // I/IDR rouge, P vert, B bleu : classe du badge et couleur de la feuille de style.
    expect(badge(12)).toHaveTextContent("IDR");
    expect(badge(12)).toHaveClass("thumb-type-i");
    expect(badge(9)).toHaveTextContent("P");
    expect(badge(9)).toHaveClass("thumb-type-p");
    expect(badge(8)).toHaveTextContent("B");
    expect(badge(8)).toHaveClass("thumb-type-b");
    const css = readFileSync(resolve(process.cwd(), "src/components/ThumbnailBar/ThumbnailBar.css"), "utf8");
    const rule = (cls: string): string => css.slice(css.indexOf(`.${cls} {`)).split("}")[0] ?? "";
    expect(rule("thumb-type-i")).toContain("background: var(--type-i)");
    expect(rule("thumb-type-p")).toContain("background: var(--type-p)");
    expect(rule("thumb-type-b")).toContain("background: var(--type-b)");
    // Index de décodage et de présentation de l'index.
    expect(plain(within(card(13)).getByTestId("thumb-dec").textContent)).toBe("13");
    expect(plain(within(card(13)).getByTestId("thumb-pres").textContent)).toBe("p 13");
  });

  test("idr thumbnail lists its parameter sets", async () => {
    covers("NAV.THUMB.02");
    renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    const tags = (pres: number): string[] => within(card(pres)).queryAllByTestId("thumb-tag").map((t) => t.textContent ?? "");
    // param_sets AUD VPS SPS PPS SEI : quatre étiquettes (l'AUD n'est pas une unité de paramètres).
    expect(tags(12)).toEqual(["VPS", "SPS", "PPS", "SEI"]);
    expect(tags(13)).toEqual([]);
  });

  test("thumbnail tooltip shows stream pts never the index instant", async () => {
    // Image 0 : PTS du flux 129 600, instant de l'index 0.
    renderBar(syntheticNavEngine(), 0);
    await waitFor(() => expect(cards().length).toBeGreaterThan(0));
    const tip = plain(card(0).getAttribute("data-tip"));
    expect(tip).toContain("Position : 564 o");
    expect(tip).toContain("Paquet n° 3");
    expect(tip).toContain("PTS 129 600");
    expect(tip).not.toMatch(/PTS 0\b/);
    // PTS estimé : dit comme tel.
    const est = syntheticNavEngine({ items: (i: FrameItem) => ({ ...i, pts_estimated: true }) });
    renderBar(est, 0);
    await waitFor(() => expect(plain(cards().at(-1)?.getAttribute("data-tip"))).toContain("estimé"));
  });

  test("undecodable frames are marked in the thumbnails", async () => {
    covers("NAV.ORACLE.04");
    const nav = syntheticNavEngine({ items: (i: FrameItem) => (i.pres_idx < 3 ? { ...i, decodable: false } : i) });
    renderBar(nav, 0);
    await waitFor(() => expect(cards()).toHaveLength(11));
    for (const pres of [0, 1, 2]) {
      expect(card(pres)).toHaveAttribute("data-decodable", "false");
      expect(within(card(pres)).getByTestId("thumb-undecodable")).toHaveTextContent("non décodable");
      expect(plain(card(pres).getAttribute("data-tip"))).toContain("Image non décodable");
    }
    expect(card(3)).toHaveAttribute("data-decodable", "true");
    expect(within(card(3)).queryByTestId("thumb-undecodable")).toBeNull();
    // Aucune vignette demandée pour une image non décodable.
    await waitFor(() => expect(nav.thumbnailRequests.at(-1)).toEqual([3, 4, 5, 6, 7, 8, 9, 10]));
  });

  test("thumbnails are one set per window drawn by one shared renderer", async () => {
    const nav = syntheticNavEngine();
    const bytes = new Map<number, ArrayBuffer>();
    nav.transport.onBytes((_m, req) => bytes.get((req as { ticket: number }).ticket) ?? null);
    const { create, drawInto, store } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    expect(nav.thumbnailRequests[0]).toEqual([7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17]);
    // Issues des vignettes : image rendue par le moteur, recopiée dans chaque canevas.
    act(() => {
      for (const pres of nav.thumbnailRequests[0] ?? []) {
        const ticket = 1000 + pres;
        const p = syntheticPlanes("planar8", 100, 56, { full: { width: 1280, height: 720 }, pres_idx: pres, decode_idx: pres });
        bytes.set(ticket, p.bytes);
        nav.transport.emit({ type: "frame", session: 1, ticket, outcome: { type: "ready", descriptor: { ...p.descriptor, ticket } } });
      }
    });
    await waitFor(() => expect(drawInto).toHaveBeenCalledTimes(11));
    await waitFor(() => expect(document.querySelectorAll('canvas[data-state="ready"]')).toHaveLength(11));
    expect(create).toHaveBeenCalledTimes(1);
    // Image suivante : un nouvel ensemble remplace le précédent ; jamais de demande de la vue.
    act(() => store.getState().setCurrent(13));
    await waitFor(() => expect(nav.thumbnailRequests.at(-1)).toEqual([8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18]));
    expect(nav.transport.calls.some((c) => c.method === "request_frame")).toBe(false);
    // Tickets gardés : les images déjà lues ne sont pas redessinées par une nouvelle lecture.
    expect(create).toHaveBeenCalledTimes(1);
  });

  test("shortcuts do the same as buttons and are inactive in inputs", async () => {
    covers("NAV.KEY.01");
    const { store } = renderBar(syntheticNavEngine(), 5);
    const press = (key: string, extra: Partial<KeyboardEventInit> = {}): void => {
      fireEvent.keyDown(document.body, { key, ...extra });
    };
    const cases: { button: string; key: string; ctrl?: boolean; to: number }[] = [
      { button: "nav-first", key: "Home", to: 0 },
      { button: "nav-prev_intra", key: "ArrowLeft", ctrl: true, to: 0 },
      { button: "nav-prev", key: "ArrowLeft", to: 4 },
      { button: "nav-next", key: "ArrowRight", to: 6 },
      { button: "nav-next_intra", key: "ArrowRight", ctrl: true, to: 12 },
      { button: "nav-last", key: "End", to: 24 },
    ];
    const ready = async (id: string): Promise<void> => {
      await waitFor(() => expect(screen.getByTestId(id)).not.toHaveAttribute("aria-disabled"));
    };
    for (const c of cases) {
      act(() => store.getState().setCurrent(5));
      await ready(c.button);
      fireEvent.click(screen.getByTestId(c.button));
      expect(currentPres(store), c.button).toBe(c.to);
      act(() => store.getState().setCurrent(5));
      await ready(c.button);
      press(c.key, { ctrlKey: c.ctrl === true });
      expect(currentPres(store), c.key).toBe(c.to);
      // L'infobulle du bouton rappelle son raccourci.
      fireEvent.mouseEnter(screen.getByTestId(c.button));
      const keys = screen.getByRole("tooltip").querySelector(".tooltip-keys")?.textContent;
      expect(keys, c.button).toBe(c.ctrl === true ? (c.key === "ArrowLeft" ? "Ctrl+←" : "Ctrl+→") : { Home: "Début", End: "Fin", ArrowLeft: "←", ArrowRight: "→" }[c.key]);
      fireEvent.mouseLeave(screen.getByTestId(c.button));
    }
    // Ctrl+G : focus dans « Aller à » ; là, les raccourcis de navigation sont inactifs.
    act(() => store.getState().setCurrent(5));
    await ready("nav-next");
    press("g", { ctrlKey: true, code: "KeyG" });
    const input = screen.getByTestId("goto-input");
    expect(input).toHaveFocus();
    fireEvent.keyDown(input, { key: "ArrowRight" });
    fireEvent.keyDown(input, { key: "End" });
    fireEvent.keyDown(input, { key: "F8" });
    expect(currentPres(store)).toBe(5);
  });

  test("goto refuses out of range and non numeric input", async () => {
    covers("NAV.GOTO.01");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 5);
    const input = screen.getByTestId("goto-input");
    await waitFor(() => expect(input).toHaveValue("5"));
    // Non numérique : message, image inchangée, rien demandé au moteur.
    fireEvent.change(input, { target: { value: "abc" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(plain(screen.getByTestId("nav-notice").textContent)).toContain("« abc » n’est pas un index d’image");
    expect(currentPres(store)).toBe(5);
    expect(nav.gotos).toEqual([]);
    // Hors limites : le moteur répond « aucune image » ; message, image inchangée.
    fireEvent.change(input, { target: { value: "500" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("L’image 500 est au-delà de la dernière image du fichier."),
    );
    expect(nav.gotos).toEqual([500]);
    expect(currentPres(store)).toBe(5);
    // Valeur valide : image courante, message effacé, le champ suit l'image courante.
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(currentPres(store)).toBe(20));
    expect(screen.queryByTestId("nav-notice")).toBeNull();
    expect(input).toHaveValue("20");
  });

  test("rap mode lists only random access points and steps between them", async () => {
    covers("NAV.MODE.01");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 13);
    await waitFor(() => expect(cards()).toHaveLength(11));
    fireEvent.click(screen.getByRole("radio", { name: "RAP" }));
    expect(screen.getByRole("radio", { name: "RAP" })).toHaveAttribute("aria-checked", "true");
    // Les RAP de la piste (0, 12, 24), autour de l'image courante.
    await waitFor(() => expect(cards().map((c) => c.dataset["pres"])).toEqual(["0", "12", "24"]));
    for (const c of cards()) expect(c.dataset["rap"]).not.toBe("none");
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    fireEvent.keyDown(document.body, { key: "ArrowRight" });
    expect(currentPres(store)).toBe(24);
    await waitFor(() => expect(screen.getByTestId("nav-prev")).not.toHaveAttribute("aria-disabled"));
    fireEvent.click(screen.getByTestId("nav-prev"));
    expect(currentPres(store)).toBe(12);
    // Mode I : flèches du groupe radio, sans changer l'image.
    fireEvent.keyDown(screen.getByRole("radio", { name: "RAP" }), { key: "ArrowRight" });
    expect(screen.getByRole("radio", { name: "I seules" })).toHaveAttribute("aria-checked", "true");
    expect(currentPres(store)).toBe(12);
    await waitFor(() => expect(cards().every((c) => c.dataset["picture"] === "I")).toBe(true));
  });

  test("error markers and f8 lead to the frames of their messages", async () => {
    const rows = [syntheticIssueRow(10, 15), syntheticIssueRow(4, 4), syntheticIssueRow(7, 9, "warning")];
    const { store } = renderBar(syntheticNavEngine({ rows }), 0);
    // Repères à l'octet de chaque message ; LED sur les vignettes des images concernées.
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(3));
    const markers = screen.getAllByTestId("posbar-marker");
    expect(markers.map((m) => m.dataset["severity"])).toEqual(["error", "warning", "error"]);
    expect(within(card(4)).getByRole("img", { name: "Erreur" })).toBeInTheDocument();
    expect(within(card(9)).getByRole("img", { name: "Avertissement" })).toBeInTheDocument();
    // F8 : image suivante portant un message ; Maj+F8 : précédente.
    const f8 = (shift = false): void => void fireEvent.keyDown(document.body, { key: "F8", shiftKey: shift });
    f8();
    await waitFor(() => expect(currentPres(store)).toBe(4));
    f8();
    await waitFor(() => expect(currentPres(store)).toBe(9));
    f8();
    await waitFor(() => expect(currentPres(store)).toBe(15));
    f8();
    await waitFor(() => expect(screen.getByTestId("nav-notice")).toHaveTextContent("Aucune erreur ni avertissement après cette image."));
    expect(currentPres(store)).toBe(15);
    f8(true);
    await waitFor(() => expect(currentPres(store)).toBe(9));
    // Clic sur un repère : image de son message.
    fireEvent.click(screen.getAllByTestId("posbar-marker")[2] as HTMLElement);
    await waitFor(() => expect(currentPres(store)).toBe(15));
  });

  /** Cran de molette sur la barre ; `false` si la page n'a pas défilé (défaut empêché). */
  const wheel = (deltaY: number, deltaMode = 0): boolean => fireEvent.wheel(screen.getByTestId("thumbbar"), { deltaY, deltaMode });
  const shown = (): string[] => cards().map((c) => c.dataset["pres"] ?? "");
  const range = (from: number, to: number): string[] => Array.from({ length: to - from + 1 }, (_, i) => String(from + i));

  test("wheel scrolls the window without changing the current frame", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    wheel(100);
    await waitFor(() => expect(shown()).toEqual(range(8, 18)));
    // Ligne de défilement : un cran aussi ; vers le haut, images précédentes.
    wheel(3, 1);
    await waitFor(() => expect(shown()).toEqual(range(9, 19)));
    wheel(-200);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    expect(currentPres(store)).toBe(12);
    expect(card(12)).toHaveAttribute("aria-selected", "true");
    expect(nav.gotos).toEqual([]);
    expect(nav.transport.calls.some((c) => c.method === "request_frame")).toBe(false);
    // Bornée aux images publiées : au-delà de la fin, la fenêtre s'arrête et revient d'un cran.
    wheel(2000);
    await waitFor(() => expect(shown()).toEqual(range(14, 24)));
    wheel(-100);
    await waitFor(() => expect(shown()).toEqual(range(13, 23)));
  });

  test("wheel in I-frame mode steps by I frames and keeps the window full", async () => {
    covers("NAV.THUMB.04");
    const { store } = renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    fireEvent.click(screen.getByRole("radio", { name: "I seules" }));
    // Trois images I en tout, moins que la fenêtre : toutes montrées, la molette n'y change rien.
    await waitFor(() => expect(shown()).toEqual(["0", "12", "24"]));
    wheel(100);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(shown()).toEqual(["0", "12", "24"]);
    wheel(-100);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(shown()).toEqual(["0", "12", "24"]);
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    expect(currentPres(store)).toBe(12);
  });

  test("wheel in I-frame mode never leaves the window short", async () => {
    covers("NAV.THUMB.04");
    // 700 px : deux vignettes.
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 700, height: 132 }));
    const { store } = renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(shown()).toEqual(["11", "12"]));
    fireEvent.click(screen.getByRole("radio", { name: "I seules" }));
    await waitFor(() => expect(shown()).toEqual(["0", "12"]));
    wheel(100);
    await waitFor(() => expect(shown()).toEqual(["12", "24"]));
    // Un cran de plus laisserait une seule vignette : refusé, le décalage reste d'un pas.
    wheel(100);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(shown()).toEqual(["12", "24"]);
    wheel(-100);
    await waitFor(() => expect(shown()).toEqual(["0", "12"]));
    wheel(-100);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(shown()).toEqual(["0", "12"]);
    // Arrêt au début : un seul cran vers l'avant suffit à repartir.
    wheel(100);
    await waitFor(() => expect(shown()).toEqual(["12", "24"]));
    expect(currentPres(store)).toBe(12);
  });

  test("any current-frame change recenters", async () => {
    covers("NAV.THUMB.04");
    const { store } = renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    wheel(300);
    await waitFor(() => expect(shown()).toEqual(range(10, 20)));
    act(() => store.getState().setCurrent(13));
    await waitFor(() => expect(shown()).toEqual(range(8, 18)));
    // Clic sur une vignette après un défilement : recentrée sur elle.
    wheel(-500);
    await waitFor(() => expect(shown()).toEqual(range(3, 13)));
    fireEvent.click(card(4));
    await waitFor(() => expect(shown()).toEqual(range(0, 10)));
    expect(currentPres(store)).toBe(4);
  });

  test("going to the current frame again recenters", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    wheel(500);
    await waitFor(() => expect(shown()).toEqual(range(12, 22)));
    // « Aller à » l'image courante (ou un message du rapport sur elle) : même image, barre recentrée.
    const input = screen.getByTestId("goto-input");
    fireEvent.change(input, { target: { value: "12" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    expect(nav.gotos).toEqual([12]);
    expect(currentPres(store)).toBe(12);
  });

  test("a mode or track change after a scroll recenters", async () => {
    covers("NAV.THUMB.04");
    const { store } = renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    wheel(300);
    await waitFor(() => expect(shown()).toEqual(range(10, 20)));
    fireEvent.click(screen.getByRole("radio", { name: "RAP" }));
    await waitFor(() => expect(shown()).toEqual(["0", "12", "24"]));
    fireEvent.click(screen.getByRole("radio", { name: "Toutes" }));
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    // Autre piste, même index d'image : fenêtre centrée sur elle.
    wheel(300);
    await waitFor(() => expect(shown()).toEqual(range(10, 20)));
    act(() => {
      store.setState({ published: [{ video: SYNTHETIC_VIDEO, published: 25 }, { video: SYNTHETIC_VIDEO + 1, published: 25 }] });
      store.setState({ selection: { video: SYNTHETIC_VIDEO + 1, pid: SYNTHETIC_VIDEO + 1 } });
      store.getState().setCurrent(12, SYNTHETIC_VIDEO + 1);
    });
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO + 1, presIdx: 12 });
  });

  test("recenter button appears when the current frame is out of view and recenters", async () => {
    covers("NAV.THUMB.04");
    const { store } = renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    const cursorLeft = screen.getByTestId("posbar-cursor").style.left;
    // Image courante encore visible : pas de bouton.
    wheel(500);
    await waitFor(() => expect(shown()).toEqual(range(12, 22)));
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    wheel(200);
    await waitFor(() => expect(shown()).toEqual(range(14, 24)));
    // Curseur de la barre de position gardé à l'octet réel de l'image courante.
    expect(screen.getByTestId("posbar-cursor").style.left).toBe(cursorLeft);
    const button = screen.getByTestId("thumb-recenter");
    expect(button).toHaveAccessibleName("Recentrer");
    fireEvent.click(button);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    expect(currentPres(store)).toBe(12);
  });

  test("recenter points to the side of a current frame between two I thumbnails", async () => {
    covers("NAV.THUMB.04");
    // 700 px : deux vignettes ; images I en 0, 12 et 24.
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 700, height: 132 }));
    const { store } = renderBar(syntheticNavEngine(), 13);
    await waitFor(() => expect(shown()).toEqual(["12", "13"]));
    fireEvent.click(screen.getByRole("radio", { name: "I seules" }));
    await waitFor(() => expect(shown()).toEqual(["12", "24"]));
    // Image 13 (pas une image I) entre les deux vignettes : pas de bouton.
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    wheel(-100);
    await waitFor(() => expect(shown()).toEqual(["0", "12"]));
    // Fenêtre avant l'image courante : bouton du côté de la fin.
    await waitFor(() => expect(screen.getByTestId("thumb-recenter")).toHaveClass("thumb-recenter-end"));
    act(() => store.getState().setCurrent(5));
    await waitFor(() => expect(shown()).toEqual(["0", "12"]));
    expect(screen.queryByTestId("thumb-recenter")).toBeNull();
    wheel(100);
    await waitFor(() => expect(shown()).toEqual(["12", "24"]));
    // Fenêtre après l'image courante (5, entre 0 et 12) : bouton du côté du début.
    await waitFor(() => expect(screen.getByTestId("thumb-recenter")).toHaveClass("thumb-recenter-start"));
    fireEvent.click(screen.getByTestId("thumb-recenter"));
    await waitFor(() => expect(shown()).toEqual(["0", "12"]));
    expect(currentPres(store)).toBe(5);
  });

  test("focus stays in the list when the wheel scrolls the focused thumbnail away", async () => {
    covers("NAV.THUMB.04");
    renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    card(12).focus();
    expect(card(12)).toHaveFocus();
    wheel(700);
    await waitFor(() => expect(shown()).toEqual(range(14, 24)));
    // Vignette courante sortie : le focus passe à la première montrée, jamais au corps de la page.
    await waitFor(() => expect(card(14)).toHaveFocus());
    expect(card(14).tabIndex).toBe(0);
    // Retour : il revient sur la vignette courante.
    wheel(-700);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    await waitFor(() => expect(card(12)).toHaveFocus());
  });

  test("thumbnails are requested 150 ms after the last notch", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
    await waitFor(() => expect(document.querySelectorAll('canvas[data-state="ready"]')).toHaveLength(11));
    vi.useFakeTimers();
    try {
      const flush = async (ms: number): Promise<void> => {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(ms);
        });
      };
      wheel(100);
      await flush(0);
      expect(shown()).toEqual(range(8, 18));
      // Fenêtre suivie tout de suite ; l'image hors de l'ensemble précédent attend, les autres restent.
      expect(card(18).querySelector("canvas")).toHaveAttribute("data-state", "loading");
      expect(card(17).querySelector("canvas")).toHaveAttribute("data-state", "ready");
      await flush(100);
      // Nouveau cran pendant l'attente : l'attente repart de lui.
      wheel(100);
      await flush(0);
      await flush(149);
      expect(shown()).toEqual(range(9, 19));
      expect(nav.thumbnailRequests).toHaveLength(1);
      await flush(1);
      expect(nav.thumbnailRequests).toHaveLength(2);
      expect(nav.thumbnailRequests[1]).toEqual(range(9, 19).map(Number));
    } finally {
      vi.useRealTimers();
    }
  });

  test("thumbnails of a short window still being indexed are requested after the last notch", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    // Indexation en cours : le moteur ne connaît que 20 images (la fenêtre défilée est incomplète).
    nav.transport.on("frames_window", (r) => {
      const items: FrameItem[] = [];
      for (let p = r.pres_idx; p < 20 && items.length < r.count; p++) items.push(syntheticFrameItem(p));
      return { type: "ready", session: r.session, value: { video: r.video, mode: r.mode, published: 20, items } };
    });
    renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      const flush = async (ms: number): Promise<void> => {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(ms);
        });
      };
      const progress = (): void =>
        nav.transport.emit({
          type: "index_progress",
          session: 1,
          index: { bytes_done: 1_000_000, bytes_total: 1_880_000, complete: false, cancelled: false },
          frames: [{ video: SYNTHETIC_VIDEO, published: 25 }],
        });
      wheel(300);
      await flush(0);
      expect(shown()).toEqual(range(10, 19));
      // Progression toutes les 100 ms : la fenêtre incomplète est relue, l'attente n'est pas relancée.
      progress();
      await flush(100);
      expect(nav.thumbnailRequests).toHaveLength(1);
      progress();
      await flush(100);
      expect(nav.thumbnailRequests).toHaveLength(2);
      expect(nav.thumbnailRequests[1]).toEqual(range(10, 19).map(Number));
      for (let i = 0; i < 4; i++) {
        progress();
        await flush(100);
      }
      // Mêmes images relues : aucune nouvelle demande.
      expect(nav.thumbnailRequests).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

  test("thumbnails are requested immediately after a navigation", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      const flush = async (ms: number): Promise<void> => {
        await act(async () => {
          await vi.advanceTimersByTimeAsync(ms);
        });
      };
      act(() => store.getState().setCurrent(13));
      await flush(0);
      expect(nav.thumbnailRequests).toHaveLength(2);
      expect(nav.thumbnailRequests[1]).toEqual(range(8, 18).map(Number));
      // Même pendant l'attente d'un défilement : la navigation recentre et demande aussitôt.
      wheel(500);
      await flush(0);
      expect(nav.thumbnailRequests).toHaveLength(2);
      act(() => store.getState().setCurrent(14));
      await flush(0);
      expect(nav.thumbnailRequests).toHaveLength(3);
      expect(nav.thumbnailRequests[2]).toEqual(range(9, 19).map(Number));
    } finally {
      vi.useRealTimers();
    }
  });

  test("wheel never scrolls the page", async () => {
    covers("NAV.THUMB.04");
    renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    // `fireEvent` rend `false` quand le défaut a été empêché.
    expect(wheel(100)).toBe(false);
    expect(wheel(-3, 1)).toBe(false);
    expect(fireEvent.wheel(card(12), { deltaY: 100 })).toBe(false);
  });

  test("a failed window is shown in the bar", async () => {
    renderBar(syntheticNavEngine({ framesError: { type: "io", kind: "truncated" } }), 0);
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Le fichier a été tronqué pendant la lecture."));
  });

  test("refused thumbnails are explained on each thumbnail", async () => {
    renderBar(syntheticNavEngine({ thumbnailsError: { type: "io", kind: "truncated" } }), 12);
    await waitFor(() => expect(document.querySelectorAll('canvas[data-state="failed"]')).toHaveLength(11));
    expect(plain(card(12).getAttribute("data-tip"))).toContain("Le fichier a été tronqué pendant la lecture.");
  });

  test("an unavailable renderer marks the thumbnails instead of loading forever", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const nav = syntheticNavEngine();
    renderBar(nav, 12, true);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
    await waitFor(() => expect(document.querySelectorAll('canvas[data-state="failed"]')).toHaveLength(11));
    expect(plain(card(13).getAttribute("data-tip"))).toContain("WebGL2 indisponible");
    expect(error).toHaveBeenCalledWith("thumbnail renderer unavailable", expect.any(Error));
  });

  test("thumbnails and markers keep a single tab stop", async () => {
    const rows = [syntheticIssueRow(1, 2), syntheticIssueRow(2, 14), syntheticIssueRow(3, 22)];
    renderBar(syntheticNavEngine({ rows }), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    expect(cards().filter((c) => c.tabIndex === 0).map((c) => c.dataset["pres"])).toEqual(["12"]);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(3));
    // Repère le plus proche du curseur (image 12, à l'octet de l'image).
    expect(screen.getAllByTestId("posbar-marker").map((m) => m.tabIndex)).toEqual([-1, 0, -1]);
    // Focus dans la liste : il suit l'image courante.
    card(12).focus();
    fireEvent.keyDown(card(12), { key: "ArrowRight" });
    await waitFor(() => expect(card(13)).toHaveFocus());
  });

  test("messages are read after the last one and a cut list is never reported as empty", async () => {
    // 20 001 erreurs, toutes avant l'image 24 : la lecture s'arrête aux 20 000 premières.
    const rows = Array.from({ length: 20_001 }, (_, i) => syntheticIssueRow(i + 1, i % 20));
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 24);
    const pages = (): { from: unknown }[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => c.request as { from: unknown });
    await waitFor(() => expect(pages()).toHaveLength(40));
    await waitFor(() =>
      expect(plain(screen.getByTestId("posbar").getAttribute("data-tip"))).toContain("Repères des 20 000 premiers messages seulement"),
    );
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toContain("Rien d’autre parmi les 20 000 premiers messages lus"),
    );
    // Premiers compteurs : les analyses comptées changent (aucune ⇒ 0 et 1), relecture du début.
    act(() => store.setState({ reportCounts: { errors: 20_002, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(pages()).toHaveLength(80));
    // Mêmes analyses, liste coupée : de nouveaux compteurs n'entraînent aucune relecture.
    act(() => store.setState({ reportCounts: { errors: 20_003, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    expect(pages()).toHaveLength(80);
  });

  test("new report counts resume reading after the last message", async () => {
    const rows = [syntheticIssueRow(4, 4)];
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 0);
    const froms = (): unknown[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { from: unknown }).from);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(1));
    // Mêmes analyses, plus de messages : reprise après le dernier lu.
    act(() => store.setState({ reportCounts: { errors: 1, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(froms()).toHaveLength(2));
    rows.push(syntheticIssueRow(9, 15));
    act(() => store.setState({ reportCounts: { errors: 2, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(froms().at(-1)).toEqual({ type: "after", seq: 4 }));
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(2));
  });

  test("a goto reply arriving after a session change is ignored", async () => {
    const nav = syntheticNavEngine();
    let release: () => void = () => undefined;
    const held = new Promise<void>((r) => (release = r));
    nav.transport.on("goto_frame", async (r) => {
      await held;
      return { session: r.session, value: { video: r.video, pres_idx: r.pres_idx, target: { type: "none" } } };
    });
    const { store } = renderBar(nav, 5);
    const input = screen.getByTestId("goto-input");
    await waitFor(() => expect(input).toHaveValue("5"));
    fireEvent.change(input, { target: { value: "500" } });
    fireEvent.keyDown(input, { key: "Enter" });
    // Autre session avant la réponse : la réponse de l'ancienne ne dit rien.
    act(() => store.setState({ sessionId: 2, session: syntheticReadySession(2) }));
    await act(async () => {
      release();
      await held;
    });
    expect(screen.queryByTestId("nav-notice")).toBeNull();
  });

  test("a list filled exactly to the cap learns it is cut from the counts without a request", async () => {
    const rows = Array.from({ length: 20_000 }, (_, i) => syntheticIssueRow(i + 1, i % 20));
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 24, false, { errors: 20_000, warnings: 0, infos: 0, muted: 0, runs: [0, 1] });
    const limits = (): number[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { limit: number }).limit);
    await waitFor(() => expect(limits()).toHaveLength(40));
    // Pile 20 000 : rien ne dit encore qu'il y a une suite.
    await waitFor(() => expect(screen.getByTestId("posbar").getAttribute("data-tip")).not.toContain("premiers messages"));
    act(() => store.setState({ reportCounts: { errors: 20_001, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() =>
      expect(plain(screen.getByTestId("posbar").getAttribute("data-tip"))).toContain("Repères des 20 000 premiers messages seulement"),
    );
    expect(limits()).toHaveLength(40);
    expect(limits()).not.toContain(0);
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toContain("Rien d’autre parmi les 20 000 premiers messages lus"),
    );
  });

  test("f8 says the message list is unavailable or still being read, never that there is none", async () => {
    const failing = syntheticNavEngine();
    failing.transport.on("report_page", () => ({ type: "io", kind: "truncated" }));
    const first = renderBar(failing, 0);
    await waitFor(() => expect(screen.getByTestId("posbar").getAttribute("data-tip")).toContain("tronqué"));
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe(
        "Liste des messages indisponible : Le fichier a été tronqué pendant la lecture.",
      ),
    );
    first.unmount();
    // Lecture qui ne finit pas : « en cours ».
    const slow = syntheticNavEngine();
    slow.transport.on("report_page", () => new Promise(() => undefined));
    renderBar(slow, 0);
    await waitFor(() => expect(slow.transport.calls.some((c) => c.method === "report_page")).toBe(true));
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("Lecture des messages en cours ; réessayez dans un instant."),
    );
  });

  test("a read interrupted by new counts keeps the pages already read", async () => {
    const rows = Array.from({ length: 1_200 }, (_, i) => syntheticIssueRow(i + 1, i % 25));
    const nav = syntheticNavEngine({ rows });
    let held = true;
    const answered = new Map<number, () => void>();
    const page = (after: number, limit: number) => {
      const out = rows.filter((r) => r.seq > after).slice(0, limit);
      return { type: "ready" as const, session: 1, value: { rows: out, total: rows.length, first_row: null, runs: [0, 1] } };
    };
    nav.transport.on("report_page", (r) => {
      const after = r.from.type === "after" ? r.from.seq : -1;
      // Deuxième page retenue tant que les compteurs n'ont pas changé.
      if (after === 500 && held) return new Promise((resolve) => answered.set(after, () => resolve(page(after, r.limit))));
      return page(after, r.limit);
    });
    const { store } = renderBar(nav, 0, false, { errors: 1_100, warnings: 0, infos: 0, muted: 0, runs: [0, 1] });
    const froms = (): unknown[] =>
      nav.transport.calls.filter((c) => c.method === "report_page").map((c) => (c.request as { from: unknown }).from);
    await waitFor(() => expect(froms()).toEqual([{ type: "start" }, { type: "after", seq: 500 }]));
    // Première page déjà montrée.
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker").length).toBeGreaterThan(0));
    held = false;
    act(() => store.setState({ reportCounts: { errors: 1_200, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    // Reprise après la page déjà lue, pas du début.
    await waitFor(() => expect(froms()[2]).toEqual({ type: "after", seq: 500 }));
    await waitFor(() => expect(froms().at(-1)).toEqual({ type: "after", seq: 1_000 }));
    expect(answered.size).toBe(1);
  });
});
