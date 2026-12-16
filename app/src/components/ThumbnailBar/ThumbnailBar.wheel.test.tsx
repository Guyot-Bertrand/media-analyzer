import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO } from "../../test/fixtures/syntheticEngine";
import { syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { card, cards, currentPres, mockBarWidth, range, renderBar, shown, wheel } from "../../test/fixtures/thumbnailBar";

describe("thumbnail bar wheel", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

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

  test("wheel never scrolls the page", async () => {
    covers("NAV.THUMB.04");
    renderBar(syntheticNavEngine(), 12);
    await waitFor(() => expect(cards()).toHaveLength(11));
    // `fireEvent` rend `false` quand le défaut a été empêché.
    expect(wheel(100)).toBe(false);
    expect(wheel(-3, 1)).toBe(false);
    expect(fireEvent.wheel(card(12), { deltaY: 100 })).toBe(false);
  });

});
