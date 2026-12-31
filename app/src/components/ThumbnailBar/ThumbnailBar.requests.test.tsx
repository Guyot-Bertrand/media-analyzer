import type { FrameItem } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { attachVideoView, notePainted } from "../../store/painted";
import { covers } from "../../test/covers";
import { SYNTHETIC_VIDEO } from "../../test/fixtures/syntheticEngine";
import { syntheticFrameItem, syntheticIssueRow, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { card, cards, emitThumbs, flushTimers, mockBarWidth, plain, range, renderBar, shown, wheel } from "../../test/fixtures/thumbnailBar";

describe("thumbnail requests", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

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

  test("thumbnails_wait_for_navigation_idle", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      act(() => store.getState().setCurrent(13));
      // La fenêtre suit aussitôt, les vignettes attendent 150 ms sans navigation.
      await flushTimers(0);
      expect(shown()).toEqual(range(8, 18));
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(1);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(2);
      expect(nav.thumbnailRequests[1]).toEqual(range(8, 18).map(Number));
      // Un saut (« Aller à ») attend de même.
      act(() => store.getState().setCurrent(3));
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(2);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(3);
    } finally {
      vi.useRealTimers();
    }
  });

  test("stepping_postpones_thumbnail_request", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      act(() => store.getState().setCurrent(13));
      await flushTimers(100);
      // Pas suivant pendant l'attente : elle repart de lui.
      act(() => store.getState().setCurrent(14));
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(1);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(2);
      expect(nav.thumbnailRequests[1]).toEqual(range(9, 19).map(Number));
      // Un cran de molette pendant l'attente la relance aussi.
      act(() => store.getState().setCurrent(15));
      await flushTimers(100);
      wheel(100);
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(2);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(3);
    } finally {
      vi.useRealTimers();
    }
  });

  // En décodage logiciel, un lot demandé avant l'image du pas lui prend les processeurs : le pas suivant
  // dépasse à son tour 150 ms, un autre lot part, et la navigation reste lente (PERF.JOB.01).
  test("thumbnails wait for the current image to be painted", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    const detach = attachVideoView(store);
    const paint = (presIdx: number): void => act(() => notePainted(store, { session: 1, video: SYNTHETIC_VIDEO, presIdx }));
    try {
      act(() => store.getState().setCurrent(13));
      await flushTimers(1_000);
      expect(nav.thumbnailRequests).toHaveLength(1);
      // L'image d'avant, peinte en retard, ne compte pas ; celle du pas fait courir les 150 ms.
      paint(12);
      await flushTimers(300);
      expect(nav.thumbnailRequests).toHaveLength(1);
      paint(13);
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(1);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(2);
      // Molette : l'image courante est déjà peinte, l'attente reste de 150 ms.
      wheel(100);
      await flushTimers(150);
      expect(nav.thumbnailRequests).toHaveLength(3);
      // Image jamais peinte ni refusée : les vignettes ne l'attendent pas sans fin.
      act(() => store.getState().setCurrent(20));
      await flushTimers(2_149);
      expect(nav.thumbnailRequests).toHaveLength(3);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(4);
    } finally {
      detach();
      vi.useRealTimers();
    }
  });

  test("thumbnails kept from one set to the next are not drawn again", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store, drawInto } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
    await waitFor(() => expect(drawInto).toHaveBeenCalledTimes(11));
    vi.useFakeTimers();
    try {
      act(() => store.getState().setCurrent(13));
      await flushTimers(150);
      expect(nav.thumbnailRequests).toHaveLength(2);
      await flushTimers(0);
      // Les 10 images restées dans la fenêtre gardent leur dessin (M7, Tâche 5b) : ni effacées
      // pendant la demande du nouvel ensemble, ni redessinées à sa réponse.
      expect(drawInto).toHaveBeenCalledTimes(11);
      for (const p of range(8, 17)) expect(card(Number(p)).querySelector("canvas")).toHaveAttribute("data-state", "ready");
    } finally {
      vi.useRealTimers();
    }
  });

  test("no thumbnail is read or drawn while stepping", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store, drawInto } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
    await waitFor(() => expect(drawInto).toHaveBeenCalledTimes(11));
    vi.useFakeTimers();
    try {
      act(() => store.getState().setCurrent(13));
      await flushTimers(150);
      expect(nav.thumbnailRequests).toHaveLength(2);
      const before = drawInto.mock.calls.length;
      // Pas suivant, puis l'issue de la vignette entrée (image 18) arrive pendant le pas : ses
      // octets ne sont lus, et elle n'est dessinée, qu'au repos de la navigation (M7, Tâche 5b).
      act(() => store.getState().setCurrent(14));
      emitThumbs(nav, [18]);
      const reads = vi.spyOn(nav.transport, "bytes");
      await flushTimers(149);
      expect(reads).not.toHaveBeenCalled();
      expect(drawInto).toHaveBeenCalledTimes(before);
      expect(card(18).querySelector("canvas")).toHaveAttribute("data-state", "loading");
      await flushTimers(1);
      expect(reads.mock.calls.map((c) => c[1])).toEqual([{ session: 1, ticket: 1018 }]);
      expect(card(18).querySelector("canvas")).toHaveAttribute("data-state", "ready");
      expect(drawInto.mock.calls.slice(before)).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });

  test("a thumbnail that left the window during navigation is never read", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    const { store, drawInto } = renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
    await waitFor(() => expect(drawInto).toHaveBeenCalledTimes(11));
    vi.useFakeTimers();
    try {
      act(() => store.getState().setCurrent(13));
      await flushTimers(150);
      expect(nav.thumbnailRequests).toHaveLength(2);
      // L'issue de l'image 18 arrive pendant une navigation qui l'emmène hors de la fenêtre :
      // sa lecture, en attente du repos, est abandonnée, jamais faite avant celles du nouvel ensemble.
      act(() => store.getState().setCurrent(14));
      emitThumbs(nav, [18]);
      const reads = vi.spyOn(nav.transport, "bytes");
      act(() => store.getState().setCurrent(3));
      await flushTimers(150);
      await flushTimers(0);
      expect(nav.thumbnailRequests).toHaveLength(3);
      expect(shown()).toEqual(range(0, 10));
      await flushTimers(200);
      expect(reads.mock.calls.map((c) => (c[1] as { ticket: number }).ticket)).not.toContain(1018);
    } finally {
      vi.useRealTimers();
    }
  });

  test("a resized bar never shows thumbnails of the former size as drawn", async () => {
    covers("NAV.THUMB.04");
    let resized: (() => void) | null = null;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          resized = cb;
        }
        observe(): void {}
        unobserve(): void {}
        disconnect(): void {}
      },
    );
    try {
      const nav = syntheticNavEngine();
      const { drawInto } = renderBar(nav, 12);
      await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
      emitThumbs(nav, nav.thumbnailRequests[0] ?? []);
      await waitFor(() => expect(drawInto).toHaveBeenCalledTimes(11));
      // Nouvelle taille (écran étroit) : la réponse du moteur se fait attendre.
      const pending: (() => void)[] = [];
      nav.transport.on(
        "request_thumbnails",
        (r) =>
          new Promise((resolve) =>
            pending.push(() => resolve({ session: r.session, value: { tickets: (r.pres_idx ?? []).map((p) => 2000 + p) } })),
          ),
      );
      vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 1500, height: 132 }));
      act(() => resized?.());
      await waitFor(() => expect(pending).toHaveLength(1));
      // Images de l'ancienne taille : pas montrées comme dessinées à la nouvelle.
      for (const c of cards()) expect(c.querySelector("canvas")).toHaveAttribute("data-state", "loading");
      act(() => pending[0]?.());
    } finally {
      vi.unstubAllGlobals();
    }
  });

  test("first_request_at_opening_waits_150_ms", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    vi.useFakeTimers();
    try {
      renderBar(nav, 12);
      // L'ouverture est une navigation : fenêtre montrée tout de suite, vignettes après 150 ms.
      await flushTimers(0);
      expect(shown()).toEqual(range(7, 17));
      await flushTimers(149);
      expect(nav.thumbnailRequests).toHaveLength(0);
      await flushTimers(1);
      expect(nav.thumbnailRequests).toHaveLength(1);
      expect(nav.thumbnailRequests[0]).toEqual(range(7, 17).map(Number));
    } finally {
      vi.useRealTimers();
    }
  });

  test("mode_change_requests_at_once_with_or_without_a_notch", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    renderBar(nav, 13);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      // Sans cran : changer de mode n'est pas une navigation, l'ensemble du mode est demandé aussitôt.
      fireEvent.click(screen.getByRole("radio", { name: "RAP" }));
      await flushTimers(0);
      expect(shown()).toEqual(["0", "12", "24"]);
      expect(nav.thumbnailRequests).toHaveLength(2);
      // Retour au mode « toutes », puis un cran de molette : il attend 150 ms.
      fireEvent.click(screen.getByRole("radio", { name: "Toutes" }));
      await flushTimers(0);
      expect(nav.thumbnailRequests).toHaveLength(3);
      wheel(100);
      await flushTimers(150);
      expect(nav.thumbnailRequests).toHaveLength(4);
      // Après un cran : même règle, le changement de mode est demandé aussitôt.
      fireEvent.click(screen.getByRole("radio", { name: "RAP" }));
      await flushTimers(0);
      expect(shown()).toEqual(["0", "12", "24"]);
      expect(nav.thumbnailRequests).toHaveLength(5);
    } finally {
      vi.useRealTimers();
    }
  });

  test("recenter_alone_does_not_restart_the_wait", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    renderBar(nav, 12);
    await waitFor(() => expect(nav.thumbnailRequests).toHaveLength(1));
    vi.useFakeTimers();
    try {
      wheel(700);
      await flushTimers(150);
      expect(shown()).not.toContain("12");
      expect(nav.thumbnailRequests).toHaveLength(2);
      // « Recentrer » ramène la fenêtre sur l'image courante sans navigation ni cran : aussitôt.
      fireEvent.click(screen.getByTestId("thumb-recenter"));
      await flushTimers(0);
      expect(shown()).toEqual(range(7, 17));
      expect(nav.thumbnailRequests).toHaveLength(3);
      expect(nav.thumbnailRequests[2]).toEqual(range(7, 17).map(Number));
    } finally {
      vi.useRealTimers();
    }
  });

  test("focus_flag_resets_when_nothing_is_focusable", async () => {
    covers("NAV.THUMB.04");
    const nav = syntheticNavEngine();
    renderBar(nav, 12);
    await waitFor(() => expect(shown()).toEqual(range(7, 17)));
    card(12).focus();
    // Fenêtre vide : la vignette focalisée disparaît, rien n'est focalisable.
    let empty = true;
    nav.transport.on("frames_window", (r) => ({
      type: "ready",
      session: r.session,
      value: { video: r.video, mode: r.mode, published: 25, items: empty ? [] : range(r.pres_idx, r.pres_idx + 10).map((p) => syntheticFrameItem(Number(p))) },
    }));
    wheel(700);
    await waitFor(() => expect(cards()).toHaveLength(0));
    // Le focus est quitté pour de bon : il ne revient pas de lui-même avec les vignettes.
    empty = false;
    wheel(-700);
    await waitFor(() => expect(cards().length).toBeGreaterThan(0));
    expect(document.body).toHaveFocus();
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

});
