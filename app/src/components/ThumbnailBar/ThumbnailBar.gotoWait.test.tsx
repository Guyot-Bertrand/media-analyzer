// « Aller à » au-delà de la partie indexée (PERF.OPEN.01, 2e critère) : le saut attend l'indexation
// avec son indicateur (`goto-pending`), au lieu d'être refusé.
import type { NavTarget } from "@contract";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";
import { attachVideoView, notePainted } from "../../store/painted";
import { covers } from "../../test/covers";
import { SYNTHETIC_NAV_FRAMES, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { SYNTHETIC_VIDEO, syntheticJob, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { currentPres, plain, renderBar } from "../../test/fixtures/thumbnailBar";

/** Moteur dont l'index avance à la main : `known` images indexées, `complete` à la fin. */
function growingIndex(total: number, gotoGate?: () => Promise<void>) {
  const idx = { known: SYNTHETIC_NAV_FRAMES, complete: false };
  const nav = syntheticNavEngine({
    ...(gotoGate === undefined ? {} : { gotoGate }),
    gotoAnswer: (p): NavTarget =>
      p < idx.known ? { type: "frame", pres_idx: p } : idx.complete ? { type: "none" } : { type: "unknown" },
  });
  const r = renderBar(nav, 5);
  act(() =>
    r.store.setState({ index: { bytes_done: 100, bytes_total: 1000, complete: false, cancelled: false } }),
  );
  /** L'index publie `known` images (toutes, et fini, avec `complete`). */
  const progress = (known: number, complete = false): void => {
    idx.known = Math.min(known, total);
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

function goto(value: string): void {
  const input = screen.getByTestId("goto-input");
  fireEvent.change(input, { target: { value } });
  fireEvent.keyDown(input, { key: "Enter" });
}

describe("goto beyond the indexed part", () => {
  test("waits for indexing with an indicator, then jumps and keeps it until painted", async () => {
    covers("PERF.OPEN.01", "NAV.GOTO.01");
    const { store, nav, progress } = growingIndex(100);
    const detach = attachVideoView(store);
    goto("40");
    await waitFor(() => expect(pending()).not.toBeNull());
    expect(pending()).toHaveAttribute("data-target", "40");
    expect(plain(pending()?.textContent)).toBe("Attente de l’indexation : image 40");
    expect(screen.queryByTestId("nav-notice")).toBeNull();
    expect(currentPres(store)).toBe(5);
    // Index publié en deçà de l'image : rien ne change.
    progress(30);
    expect(currentPres(store)).toBe(5);
    expect(pending()).not.toBeNull();
    // Image indexée : saut ; l'indicateur reste jusqu'à l'image peinte.
    progress(41);
    await waitFor(() => expect(currentPres(store)).toBe(40));
    expect(nav.gotos.at(-1)).toBe(40);
    expect(pending()).not.toBeNull();
    expect(screen.queryByTestId("nav-notice")).toBeNull();
    act(() => notePainted(store, { session: 1, video: SYNTHETIC_VIDEO, presIdx: 40 }));
    expect(pending()).toBeNull();
    expect(screen.getByTestId("goto-input")).toHaveValue("40");
    detach();
  });

  test("shows the beyond end notice when indexing ends without the frame", async () => {
    covers("PERF.OPEN.01");
    const { store, progress } = growingIndex(60);
    goto("80");
    await waitFor(() => expect(pending()).not.toBeNull());
    progress(60, true);
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("L’image 80 est au-delà de la dernière image du fichier."),
    );
    expect(pending()).toBeNull();
    expect(currentPres(store)).toBe(5);
  });

  test("stops waiting with a notice when indexing fails", async () => {
    covers("PERF.OPEN.01");
    const { store, nav } = growingIndex(100);
    goto("80");
    await waitFor(() => expect(pending()).not.toBeNull());
    act(() => nav.transport.emit({ type: "job", job: { ...syntheticJob(9, "failed"), kind: "index" } }));
    await waitFor(() =>
      expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("L’indexation s’est arrêtée avant l’image 80."),
    );
    expect(pending()).toBeNull();
    expect(currentPres(store)).toBe(5);
  });

  test("another navigation cancels the wait and the last gesture wins", async () => {
    covers("PERF.OPEN.01");
    const { store, progress } = growingIndex(100);
    goto("80");
    await waitFor(() => expect(pending()).not.toBeNull());
    act(() => store.getState().setCurrent(7));
    expect(pending()).toBeNull();
    progress(100);
    await new Promise((r) => setTimeout(r, 20));
    expect(currentPres(store)).toBe(7);
    expect(screen.queryByTestId("nav-notice")).toBeNull();
    // Nouvel « Aller à » pendant une attente : il la remplace.
    goto("90");
    await waitFor(() => expect(currentPres(store)).toBe(90));
    goto("70");
    await waitFor(() => expect(currentPres(store)).toBe(70));
    expect(pending()).toBeNull();
  });

  test("a newer goto replaces a pending one", async () => {
    covers("PERF.OPEN.01");
    const { store, progress } = growingIndex(100);
    goto("80");
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", "80"));
    goto("60");
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", "60"));
    progress(100);
    await waitFor(() => expect(currentPres(store)).toBe(60));
    await waitFor(() => expect(pending()).toBeNull());
  });

  // Tâche 17c, C1 : Entrée répétée pendant l'attente, réponses lentes. La 2e demande remplace la
  // 1re ; si l'index avance avant la réponse de la 2e, la 1re finit (`cancelled`) sans effacer la
  // saisie : l'image courante n'a pas changé, et une Entrée de plus renverrait sinon à l'image
  // courante.
  test("a repeated enter with slow answers keeps the typed value", async () => {
    covers("PERF.OPEN.01");
    const held: (() => void)[] = [];
    let hold = false;
    const { store, progress } = growingIndex(100, () => (hold ? new Promise<void>((r) => held.push(r)) : Promise.resolve()));
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "80" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", "80"));
    hold = true;
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(held).toHaveLength(1));
    // L'index avance (en deçà de l'image) pendant que la 2e réponse se fait attendre.
    progress(30);
    expect(input).toHaveValue("80");
    hold = false;
    await act(() => Promise.resolve(held[0]?.()));
    await waitFor(() => expect(pending()).toHaveAttribute("data-target", "80"));
    expect(input).toHaveValue("80");
    progress(100);
    await waitFor(() => expect(currentPres(store)).toBe(80));
  });

  // Même règle après une attente (bien plus longue qu'une réponse) : l'image enfin indexée devient
  // courante sans effacer la valeur suivante en cours de saisie ni quitter le champ.
  test("landing after the wait keeps the next value being typed and its focus", async () => {
    covers("PERF.OPEN.01", "NAV.GOTO.01");
    const { store, progress } = growingIndex(100);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    goto("40");
    await waitFor(() => expect(pending()).not.toBeNull());
    fireEvent.change(input, { target: { value: "7" } });
    progress(100);
    await waitFor(() => expect(currentPres(store)).toBe(40));
    expect(input).toHaveValue("7");
    expect(input).toHaveFocus();
  });

  // Tâche 0b de M8c : la fermeture du fichier n'est pas un autre geste de navigation, l'attente
  // finit avec sa cause (« L'indexation s'est arrêtée… ») au lieu de disparaître sans message.
  test("closing the file removes the indicator without jumping, with a notice", async () => {
    covers("PERF.OPEN.01");
    const { store, nav, progress } = growingIndex(100);
    goto("80");
    await waitFor(() => expect(pending()).not.toBeNull());
    nav.transport.on("session", () => ({ ...syntheticReadySession(1), state: "closed" }));
    act(() => nav.transport.emit({ type: "session", session: 1, state: "closed", error: null }));
    expect(pending()).toBeNull();
    progress(100);
    await new Promise((r) => setTimeout(r, 20));
    expect(currentPres(store)).toBe(5);
    expect(plain(screen.getByTestId("nav-notice").textContent)).toBe("L’indexation s’est arrêtée avant l’image 80.");
  });

  // Retour du porteur : Échap dans le champ annule aussi l'attente (indicateur retiré, saisie
  // vidée), l'image qui arrive ensuite ne provoque aucun saut.
  test("escape cancels the pending goto", async () => {
    covers("PERF.OPEN.01", "NAV.GOTO.01");
    const { store, progress } = growingIndex(100);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    goto("80");
    await waitFor(() => expect(pending()).not.toBeNull());
    fireEvent.change(input, { target: { value: "8" } });
    fireEvent.keyDown(input, { key: "Escape" });
    expect(pending()).toBeNull();
    expect(input).toHaveValue("5");
    progress(100);
    await new Promise((r) => setTimeout(r, 30));
    expect(currentPres(store)).toBe(5);
    expect(pending()).toBeNull();
    expect(screen.queryByTestId("nav-notice")).toBeNull();
  });

  test("escape cancels the wait even while landing", async () => {
    covers("PERF.OPEN.01", "NAV.GOTO.01");
    const { store, progress } = growingIndex(100);
    const detach = attachVideoView(store);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    goto("40");
    await waitFor(() => expect(pending()).not.toBeNull());
    progress(41);
    await waitFor(() => expect(currentPres(store)).toBe(40));
    expect(pending()).not.toBeNull();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(pending()).toBeNull();
    // L'image peinte ensuite ne ramène ni indicateur ni autre saut.
    act(() => notePainted(store, { session: 1, video: SYNTHETIC_VIDEO, presIdx: 40 }));
    await new Promise((r) => setTimeout(r, 30));
    expect(pending()).toBeNull();
    expect(currentPres(store)).toBe(40);
    detach();
  });
});
