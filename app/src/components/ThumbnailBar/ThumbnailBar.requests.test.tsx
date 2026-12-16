import type { FrameItem } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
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
