import type { FrameItem } from "@contract";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticPlanes } from "../../test/fixtures/syntheticFrames";
import { syntheticIssueRow, syntheticNavEngine, type SyntheticNav } from "../../test/fixtures/syntheticNav";
import { renderWithApp } from "../../test/render";
import type { SharedRenderer } from "../../video/gl";
import { ThumbnailBar } from "./ThumbnailBar";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

function renderBar(nav: SyntheticNav, presIdx = 12) {
  const drawInto = vi.fn(() => true);
  const shared: SharedRenderer = { drawInto, dispose: vi.fn() };
  const create = vi.fn(() => shared);
  const r = renderWithApp(<ThumbnailBar createRenderer={create} />, {
    transport: nav.transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
    },
  });
  return { ...r, create, drawInto };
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

  test("a failed window is shown in the bar", async () => {
    renderBar(syntheticNavEngine({ framesError: { type: "io", kind: "truncated" } }), 0);
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Le fichier a été tronqué pendant la lecture."));
  });
});
