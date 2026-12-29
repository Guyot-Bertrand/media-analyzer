// Frappes de navigation gardées (cibles pas encore connues), F8 enchaînés et focus après « Aller à ».
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { goToFrame } from "../../store/goto";
import { registerVideoFocus } from "../../store/videoFocus";
import { SYNTHETIC_VIDEO } from "../../test/fixtures/syntheticEngine";
import { syntheticIssueRow, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { card, cards, currentPres, mockBarWidth, renderBar } from "../../test/fixtures/thumbnailBar";

/** Porte : les demandes qui s'y présentent attendent `open()` ; ensuite elles passent. */
function gate(): { wait: () => Promise<void>; open: () => void } {
  let held = true;
  const waiting: (() => void)[] = [];
  return {
    wait: () => (held ? new Promise<void>((r) => waiting.push(r)) : Promise.resolve()),
    open: () => {
      held = false;
      for (const r of waiting.splice(0)) r();
    },
  };
}

const press = (key: string, extra: Partial<KeyboardEventInit> = {}): void => {
  fireEvent.keyDown(document.body, { key, ...extra });
};
/** Laisse aux réponses et rendus en cours le temps d'arriver. */
const settle = (): Promise<void> => act(async () => void (await new Promise((r) => setTimeout(r, 30))));

describe("held keystrokes", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

  test("an arrow before the targets is played when they arrive", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    expect(currentPres(store)).toBe(5);
    g.open();
    await waitFor(() => expect(currentPres(store)).toBe(6));
  });

  test("three distinct arrows in a row make three steps", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    press("ArrowRight");
    press("ArrowRight");
    g.open();
    await waitFor(() => expect(currentPres(store)).toBe(8));
    await settle();
    expect(currentPres(store)).toBe(8);
  });

  test("held keys are played in order, each from the frame reached by the previous", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    press("ArrowRight", { ctrlKey: true });
    press("ArrowLeft");
    g.open();
    // 5 -> 6 -> image I suivante (12) -> 11.
    await waitFor(() => expect(currentPres(store)).toBe(11));
    await settle();
    expect(currentPres(store)).toBe(11);
  });

  test("auto repeat before the targets is ignored", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight", { repeat: true });
    press("ArrowRight", { repeat: true });
    g.open();
    await settle();
    expect(currentPres(store)).toBe(5);
  });

  test("a distinct keystroke followed by auto repeats makes one step", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    press("ArrowRight", { repeat: true });
    press("ArrowRight", { repeat: true });
    g.open();
    await waitFor(() => expect(currentPres(store)).toBe(6));
    await settle();
    expect(currentPres(store)).toBe(6);
  });

  test("a thumbnail click clears the held keys", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    await waitFor(() => expect(cards().length).toBeGreaterThan(0));
    press("ArrowRight");
    press("ArrowRight");
    fireEvent.click(card(9));
    expect(currentPres(store)).toBe(9);
    g.open();
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await settle();
    expect(currentPres(store)).toBe(9);
  });

  test("a mode change clears the held keys", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    fireEvent.click(screen.getByRole("radio", { name: "RAP" }));
    g.open();
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await settle();
    expect(currentPres(store)).toBe(5);
  });

  test("a goto answer clears the held keys", async () => {
    const g = gate();
    const { store } = renderBar(syntheticNavEngine({ targetsGate: g.wait }), 5);
    press("ArrowRight");
    const input = screen.getByTestId("goto-input");
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(currentPres(store)).toBe(20));
    g.open();
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await settle();
    expect(currentPres(store)).toBe(20);
  });

  test("two distinct f8 reach two messages and an auto repeat during the move is ignored", async () => {
    const rows = [syntheticIssueRow(10, 15), syntheticIssueRow(4, 4), syntheticIssueRow(7, 9, "warning")];
    const { store } = renderBar(syntheticNavEngine({ rows }), 0);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(3));
    press("F8");
    press("F8");
    await waitFor(() => expect(currentPres(store)).toBe(9));
    await settle();
    expect(currentPres(store)).toBe(9);
    // Maj+F8 : de même, vers l'arrière.
    press("F8", { shiftKey: true });
    press("F8", { shiftKey: true });
    await waitFor(() => expect(currentPres(store)).toBe(4));
    // Répétition automatique pendant une navigation F8 en cours : ignorée.
    press("F8");
    press("F8", { repeat: true });
    press("F8", { repeat: true });
    await waitFor(() => expect(currentPres(store)).toBe(9));
    await settle();
    expect(currentPres(store)).toBe(9);
  });
});

describe("keystrokes and failures", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

  const progress = (nav: { transport: { emit(e: never): void } }): void =>
    act(() =>
      nav.transport.emit({
        type: "index_progress",
        session: 1,
        index: { bytes_done: 1_880_000, bytes_total: 1_880_000, complete: true, cancelled: false },
        frames: [],
      } as never),
    );

  test("home on the first frame then an arrow is one step", async () => {
    const { store } = renderBar(syntheticNavEngine(), 0);
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    press("Home");
    expect(currentPres(store)).toBe(0);
    press("ArrowRight");
    await waitFor(() => expect(currentPres(store)).toBe(1));
    // Une touche maintenue après un pas vers l'image déjà courante : la répétition n'est pas perdue.
    await waitFor(() => expect(screen.getByTestId("nav-first")).not.toHaveAttribute("aria-disabled"));
    press("Home");
    await waitFor(() => expect(currentPres(store)).toBe(0));
  });

  test("end on the last frame then an arrow is one step", async () => {
    const { store } = renderBar(syntheticNavEngine(), 24);
    await waitFor(() => expect(screen.getByTestId("nav-prev")).not.toHaveAttribute("aria-disabled"));
    press("End");
    expect(currentPres(store)).toBe(24);
    press("ArrowLeft");
    await waitFor(() => expect(currentPres(store)).toBe(23));
  });

  test("a held key is dropped when the targets cannot be read, not replayed later", async () => {
    let calls = 0;
    const nav = syntheticNavEngine({ targetsError: () => (calls++ === 0 ? { type: "io", kind: "truncated" } : null) });
    const { store } = renderBar(nav, 5);
    press("ArrowRight");
    await settle();
    expect(calls).toBe(1);
    // Lecture réussie plus tard (progression de l'index) : la frappe n'est pas rejouée.
    progress(nav);
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await settle();
    expect(currentPres(store)).toBe(5);
  });

  test("a keystroke after the targets failed is not held", async () => {
    let calls = 0;
    const nav = syntheticNavEngine({ targetsError: () => (calls++ === 0 ? { type: "io", kind: "truncated" } : null) });
    const { store } = renderBar(nav, 5);
    await settle();
    press("ArrowRight");
    progress(nav);
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await settle();
    expect(currentPres(store)).toBe(5);
  });

  test("f8 repeat is not ignored once the message had no frame", async () => {
    const rows = [syntheticIssueRow(10, 15), syntheticIssueRow(4, 4)];
    const nav = syntheticNavEngine({ rows, reportTargetNone: true });
    renderBar(nav, 0);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(2));
    const asked = (): number => nav.transport.calls.filter((c) => c.method === "report_target").length;
    press("F8");
    await waitFor(() => expect(screen.getByTestId("nav-notice")).toBeInTheDocument());
    expect(asked()).toBe(1);
    press("F8", { repeat: true });
    await waitFor(() => expect(asked()).toBe(2));
  });
});

describe("goto focus", () => {
  beforeEach(mockBarWidth);
  const added: (() => void)[] = [];
  afterEach(() => {
    vi.restoreAllMocks();
    added.splice(0).forEach((undo) => undo());
  });

  /** Vue vidéo inscrite auprès du store (Tâche 17c : plus de recherche dans le document). */
  const withVideo = (store: Parameters<typeof registerVideoFocus>[0]): HTMLElement => {
    const el = document.createElement("div");
    el.tabIndex = -1;
    document.body.append(el);
    const unregister = registerVideoFocus(store, el);
    added.push(() => {
      unregister();
      el.remove();
    });
    return el;
  };

  test("focus leaves the field for the video after a successful jump, arrows step at once", async () => {
    const { store } = renderBar(syntheticNavEngine(), 5);
    const video = withVideo(store);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(currentPres(store)).toBe(20));
    expect(video).toHaveFocus();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "ArrowRight" });
    await waitFor(() => expect(currentPres(store)).toBe(21));
  });

  test("focus leaves the field even without a video view", async () => {
    const { store } = renderBar(syntheticNavEngine(), 5);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(currentPres(store)).toBe(20));
    expect(input).not.toHaveFocus();
  });

  test("focus stays in the field after a refusal", async () => {
    const { store } = renderBar(syntheticNavEngine(), 5);
    const video = withVideo(store);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "abc" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(input).toHaveFocus();
    fireEvent.change(input, { target: { value: "500" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("nav-notice")).toHaveTextContent("au-delà"));
    expect(input).toHaveFocus();
    expect(video).not.toHaveFocus();
  });

  test("a stale answer keeps the typed value when the frame did not change", async () => {
    const waiting: (() => void)[] = [];
    const nav = syntheticNavEngine({ gotoGate: () => new Promise<void>((r) => waiting.push(r)) });
    renderBar(nav, 5);
    const input = screen.getByTestId("goto-input");
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(waiting).toHaveLength(2));
    // Première réponse (dépassée) : la saisie reste, la seconde est encore attendue.
    await act(() => Promise.resolve(waiting[0]?.()));
    await settle();
    expect(input).toHaveValue("20");
  });
});

describe("a stream other than the video chosen in the tree", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

  test("arrows and thumbnails move the picture, never the selection", async () => {
    const { store } = renderBar(syntheticNavEngine(), 5);
    const audio = { video: null, pid: 0x0101 };
    act(() => store.setState({ selection: audio }));
    await waitFor(() => expect(cards().length).toBeGreaterThan(0));
    press("ArrowRight");
    await waitFor(() => expect(currentPres(store)).toBe(6));
    expect(store.getState().selection).toEqual(audio);
    fireEvent.click(card(8));
    await waitFor(() => expect(currentPres(store)).toBe(8));
    expect(store.getState().selection).toEqual(audio);
    // Vue Transport, débit, segments : le même chemin.
    act(() => goToFrame(store.getState(), 9, SYNTHETIC_VIDEO));
    expect(currentPres(store)).toBe(9);
    expect(store.getState().selection).toEqual(audio);
  });
});
