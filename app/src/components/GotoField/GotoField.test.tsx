// Un saut « Aller à » n'est jamais perdu sans trace (Tâche 0b de M8c, PERF.OPEN.01 : saut au-delà
// de l'index perdu une fois pendant la campagne de M8b, ni refus, ni indicateur, ni image). Chaque
// chemin silencieux relevé est essayé ici : Entrée avant que la vidéo soit choisie, image courante
// changée automatiquement pendant la demande, état de session passager pendant l'attente. Une
// autre action de l'utilisateur, elle, remplace l'attente sans message (« dernier geste gagne »).
import type { NavTarget } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { ThumbnailBar } from "../ThumbnailBar/ThumbnailBar";
import { markAutomaticCurrent } from "../../store/goto";
import { attachVideoView, notePainted } from "../../store/painted";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { SYNTHETIC_NAV_FRAMES, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { GOTO_ASK_INDICATOR_MS, GOTO_ASK_TIMEOUT_MS } from "../../store/gotoWait";
import { currentPres, flushTimers, plain, renderBar } from "../../test/fixtures/thumbnailBar";

/** Image demandée par la sonde du banc (`uhd_big`, 62 000 images, la 1 000e avant la fin). */
const TARGET = 61_000;
const TOTAL = 62_000;

/** Moteur dont l'index avance à la main ; `gotoGate` retient les réponses de `goto_frame`. */
function growingIndex(gotoGate?: () => Promise<void>) {
  const idx = { known: SYNTHETIC_NAV_FRAMES, complete: false };
  const nav = syntheticNavEngine({
    ...(gotoGate === undefined ? {} : { gotoGate }),
    gotoAnswer: (p): NavTarget =>
      p < idx.known ? { type: "frame", pres_idx: p } : idx.complete ? { type: "none" } : { type: "unknown" },
  });
  const r = renderBar(nav, 5);
  act(() => r.store.setState({ index: { bytes_done: 100, bytes_total: 1000, complete: false, cancelled: false } }));
  const progress = (known: number, complete = false): void => {
    idx.known = Math.min(known, TOTAL);
    idx.complete = complete;
    act(() =>
      nav.transport.emit({
        type: "index_progress",
        session: 1,
        index: { bytes_done: complete ? 1000 : 500, bytes_total: 1000, complete, cancelled: false },
        frames: [{ video: SYNTHETIC_VIDEO, published: idx.known }],
      }),
    );
  };
  return { ...r, nav, progress };
}

const pending = (): HTMLElement | null => screen.queryByTestId("goto-pending");
const notice = (): string | null => {
  const n = screen.queryByTestId("nav-notice");
  return n === null ? null : plain(n.textContent);
};

function goto(value: string): void {
  const input = screen.getByTestId("goto-input");
  fireEvent.change(input, { target: { value } });
  fireEvent.keyDown(input, { key: "Enter" });
}

/** Image courante posée par la sélection automatique de la vidéo (pas un geste de l'utilisateur). */
function automaticCurrent(store: ReturnType<typeof renderBar>["store"], presIdx: number): void {
  act(() => {
    const next = { video: SYNTHETIC_VIDEO, presIdx };
    markAutomaticCurrent(next, store.getState().current);
    store.setState({ current: next });
  });
}

/** Porte : les réponses retenues attendent `open()`. */
function gate(): { wait: () => Promise<void>; open: () => void; held: () => number } {
  let closed = true;
  const waiting: (() => void)[] = [];
  return {
    wait: () => (closed ? new Promise<void>((r) => waiting.push(r)) : Promise.resolve()),
    open: () => {
      closed = false;
      for (const r of waiting.splice(0)) r();
    },
    held: () => waiting.length,
  };
}

describe("a goto is never lost without a trace", () => {
  test("enter_before_video_selected_is_not_silent", async () => {
    covers("PERF.OPEN.01", "NAV.GOTO.01");
    const nav = syntheticNavEngine();
    const { store } = renderWithApp(<ThumbnailBar createRenderer={() => ({ drawInto: () => true, dispose: () => undefined })} />, {
      transport: nav.transport,
      state: {
        sessionId: 1,
        session: syntheticReadySession(1),
        selection: { video: null, pid: null },
        current: null,
      },
    });
    goto(String(TARGET));
    await waitFor(() => expect(notice()).toBe("Le fichier n’est pas encore prêt : refaire « Aller à » dans un instant."));
    expect(nav.gotos).toEqual([]);
    expect(store.getState().current).toBeNull();
  });

  test("automatic_current_change_does_not_drop_jump", async () => {
    covers("PERF.OPEN.01");
    const g = gate();
    const { store, nav, progress } = growingIndex(g.wait);
    const detach = attachVideoView(store);
    goto(String(TARGET));
    await waitFor(() => expect(g.held()).toBe(1));
    // Deux images courantes automatiques pendant la demande (aucune n'est un geste).
    automaticCurrent(store, 0);
    automaticCurrent(store, 0);
    await act(() => Promise.resolve(g.open()));
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", String(TARGET)));
    expect(notice()).toBeNull();
    progress(TOTAL);
    await waitFor(() => expect(currentPres(store)).toBe(TARGET));
    expect(nav.gotos.at(-1)).toBe(TARGET);
    act(() => notePainted(store, { session: 1, video: SYNTHETIC_VIDEO, presIdx: TARGET }));
    expect(pending()).toBeNull();
    detach();
  });

  test("session_state_flicker_does_not_cancel_wait", async () => {
    covers("PERF.OPEN.01");
    const { store, nav, progress } = growingIndex();
    goto(String(TARGET));
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", String(TARGET)));
    // État passager (relecture, autre état publié) puis de nouveau prêt : l'attente reste.
    nav.transport.on("session", () => syntheticReadySession(1));
    nav.transport.on("structure", (r) => ({ type: "ready", session: r.session, value: syntheticStructure() }));
    act(() => nav.transport.emit({ type: "session", session: 1, state: "opening", error: null }));
    expect(store.getState().gotoPending?.presIdx).toBe(TARGET);
    act(() => nav.transport.emit({ type: "session", session: 1, state: "ready", error: null }));
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", String(TARGET)));
    progress(TOTAL);
    await waitFor(() => expect(currentPres(store)).toBe(TARGET));
    expect(notice()).toBeNull();
  });

  test("session_closed_stops_wait_with_notice", async () => {
    covers("PERF.OPEN.01");
    const { store, nav, progress } = growingIndex();
    goto(String(TARGET));
    await waitFor(() => expect(pending()).not.toBeNull());
    nav.transport.on("session", () => ({ ...syntheticReadySession(1), state: "closed" }));
    act(() => nav.transport.emit({ type: "session", session: 1, state: "closed", error: null }));
    expect(pending()).toBeNull();
    expect(store.getState().gotoPending).toBeNull();
    await waitFor(() => expect(notice()).toBe("L’indexation s’est arrêtée avant l’image 61 000."));
    progress(TOTAL);
    await act(async () => void (await new Promise((r) => setTimeout(r, 20))));
    expect(currentPres(store)).toBe(5);
  });

  test("user_navigation_replaces_wait_silently", async () => {
    covers("PERF.OPEN.01");
    const { store, progress } = growingIndex();
    goto(String(TARGET));
    await waitFor(() => expect(pending()).not.toBeNull());
    // Pas d'image au clavier (flèche droite) : geste de l'utilisateur, il remplace l'attente.
    fireEvent.keyDown(document.body, { key: "ArrowRight" });
    await waitFor(() => expect(currentPres(store)).toBe(6));
    expect(pending()).toBeNull();
    expect(store.getState().gotoPending).toBeNull();
    progress(TOTAL);
    await act(async () => void (await new Promise((r) => setTimeout(r, 20))));
    expect(currentPres(store)).toBe(6);
    expect(notice()).toBeNull();
  });
  // Ruling 10 de M8c (revue, I1) : la première réponse de `goto_frame` n'est plus attendue sans
  // rien montrer ni sans borne.
  describe("first goto_frame answer", () => {
    afterEach(() => vi.useRealTimers());

    test("indicator_shows_before_first_answer", async () => {
      covers("PERF.OPEN.01");
      const g = gate();
      const { progress } = growingIndex(g.wait);
      goto(String(TARGET));
      await waitFor(() => expect(g.held()).toBe(1));
      // Pas d'éclair pour une réponse rapide : rien avant le délai de l'indicateur.
      expect(pending()).toBeNull();
      await waitFor(() => expect(pending()).toHaveAttribute("data-target", String(TARGET)));
      expect(notice()).toBeNull();
      // Réponse « pas encore indexée » : l'indicateur reste (attente de l'indexation).
      await act(() => Promise.resolve(g.open()));
      await waitFor(() => expect(pending()).toHaveAttribute("data-target", String(TARGET)));
      progress(TOTAL);
      await waitFor(() => expect(pending()).toBeNull());
    });

    test("fast_first_answer_shows_no_indicator", async () => {
      covers("PERF.OPEN.01");
      vi.useFakeTimers();
      const { store } = growingIndex();
      goto("3");
      await flushTimers(0);
      expect(currentPres(store)).toBe(3);
      await flushTimers(GOTO_ASK_INDICATOR_MS * 2);
      expect(pending()).toBeNull();
    });

    test("first_answer_timeout_gives_notice", async () => {
      covers("PERF.OPEN.01");
      vi.useFakeTimers();
      const g = gate();
      const { store } = growingIndex(g.wait);
      goto("40");
      await flushTimers(GOTO_ASK_INDICATOR_MS);
      expect(pending()).toHaveAttribute("data-target", "40");
      await flushTimers(GOTO_ASK_TIMEOUT_MS);
      expect(pending()).toBeNull();
      expect(notice()).toBe("Pas de réponse du moteur pour l’image 40 : refaire « Aller à ».");
      // Réponse tardive : ignorée (ni image, ni message changé).
      await act(() => Promise.resolve(g.open()));
      await flushTimers(10);
      expect(currentPres(store)).toBe(5);
      expect(notice()).toBe("Pas de réponse du moteur pour l’image 40 : refaire « Aller à ».");
    });

    test("user_navigation_during_first_answer_is_silent", async () => {
      covers("PERF.OPEN.01");
      vi.useFakeTimers();
      const g = gate();
      const { store } = growingIndex(g.wait);
      goto("40");
      await flushTimers(GOTO_ASK_INDICATOR_MS);
      expect(pending()).not.toBeNull();
      act(() => store.getState().setCurrent(7));
      expect(pending()).toBeNull();
      await flushTimers(GOTO_ASK_TIMEOUT_MS);
      expect(notice()).toBeNull();
      expect(currentPres(store)).toBe(7);
    });
  });
});
