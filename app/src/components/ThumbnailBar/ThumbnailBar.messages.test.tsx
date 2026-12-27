
import { FluentBundle } from "@fluent/bundle";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticIssueRow, syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { card, currentPres, mockBarWidth, plain, renderBar } from "../../test/fixtures/thumbnailBar";
import { ThumbnailBar } from "./ThumbnailBar";

// Rendus des repères : l'infobulle de chaque repère est rendue avec lui.
const markerRenders = vi.hoisted(() => ({ labels: [] as string[] }));
vi.mock("../Tooltip/Tooltip", async (orig) => {
  const actual = await orig<typeof import("../Tooltip/Tooltip")>();
  return {
    ...actual,
    Tooltip: (props: Parameters<typeof actual.Tooltip>[0]) => {
      const child = props.children as { props: { "data-testid"?: string } };
      if (child.props["data-testid"] === "posbar-marker") markerRenders.labels.push(props.content);
      return actual.Tooltip(props);
    },
  };
});

describe("thumbnail bar messages", () => {
  beforeEach(mockBarWidth);
  afterEach(() => vi.restoreAllMocks());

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

  /** Réponses de `goto_frame` retenues, rendues une à une dans l'ordre choisi par le test. */
  function heldGotos(nav: ReturnType<typeof syntheticNavEngine>): Map<number, () => Promise<void>> {
    const replies = new Map<number, () => Promise<void>>();
    nav.transport.on("goto_frame", async (r) => {
      await new Promise<void>((resolve) =>
        replies.set(r.pres_idx, () =>
          act(async () => {
            resolve();
            await new Promise((done) => setTimeout(done, 0));
          }),
        ),
      );
      const target = r.pres_idx < 25 ? { type: "frame" as const, pres_idx: r.pres_idx } : { type: "none" as const };
      return { session: r.session, value: { video: r.video, pres_idx: r.pres_idx, target } };
    });
    return replies;
  }
  const goTo = (text: string): void => {
    const input = screen.getByTestId("goto-input");
    fireEvent.change(input, { target: { value: text } });
    fireEvent.keyDown(input, { key: "Enter" });
  };

  test.each([
    ["the next button", () => fireEvent.click(screen.getByTestId("nav-next")), 6],
    ["an arrow key", () => fireEvent.keyDown(document.body, { key: "ArrowLeft" }), 4],
    ["a thumbnail", () => fireEvent.click(card(8)), 8],
  ])("a late goto reply never undoes %s", async (_name, act2, expected) => {
    const nav = syntheticNavEngine();
    const replies = heldGotos(nav);
    const { store } = renderBar(nav, 5);
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    await waitFor(() => expect(card(8)).toBeInTheDocument());
    goTo("20");
    await waitFor(() => expect(replies.has(20)).toBe(true));
    act2();
    expect(currentPres(store)).toBe(expected);
    await replies.get(20)?.();
    expect(currentPres(store)).toBe(expected);
    // Le saut abandonné ne reste pas affiché comme une saisie en cours.
    expect(screen.getByTestId("goto-input")).toHaveValue(String(expected));
  });

  // Instabilité de `settings.spec.ts` (« Aller à » 0 puis 137) : la réponse du premier saut effaçait
  // la saisie du suivant et quittait le champ ; l'Entrée suivante renvoyait à l'image courante.
  test("a goto reply keeps the next value being typed and its focus", async () => {
    covers("NAV.GOTO.01");
    const nav = syntheticNavEngine();
    const replies = heldGotos(nav);
    const { store } = renderBar(nav, 5);
    const input = screen.getByTestId("goto-input");
    await waitFor(() => expect(input).toHaveValue("5"));
    act(() => input.focus());
    goTo("20");
    await waitFor(() => expect(replies.has(20)).toBe(true));
    // Valeur suivante en cours de saisie à l'arrivée de la réponse : le saut validé se fait.
    fireEvent.change(input, { target: { value: "13" } });
    await replies.get(20)?.();
    expect(currentPres(store)).toBe(20);
    expect(input).toHaveValue("13");
    expect(input).toHaveFocus();
    // Entrée : saut à la valeur saisie ; sans autre saisie, le champ est quitté.
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(replies.has(13)).toBe(true));
    await replies.get(13)?.();
    expect(currentPres(store)).toBe(13);
    expect(input).toHaveValue("13");
    expect(input).not.toHaveFocus();
  });

  test("a late refused goto says nothing after a newer navigation", async () => {
    const nav = syntheticNavEngine();
    const replies = heldGotos(nav);
    renderBar(nav, 5);
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    goTo("500");
    await waitFor(() => expect(replies.has(500)).toBe(true));
    fireEvent.click(screen.getByTestId("nav-next"));
    await replies.get(500)?.();
    expect(screen.queryByTestId("nav-notice")).toBeNull();
  });

  test("the last of two gotos wins whatever the order of the replies", async () => {
    const nav = syntheticNavEngine();
    const replies = heldGotos(nav);
    const { store } = renderBar(nav, 5);
    await waitFor(() => expect(screen.getByTestId("goto-input")).toHaveValue("5"));
    goTo("20");
    await waitFor(() => expect(replies.has(20)).toBe(true));
    goTo("10");
    await waitFor(() => expect(replies.has(10)).toBe(true));
    await replies.get(20)?.();
    expect(currentPres(store)).toBe(5);
    expect(screen.getByTestId("goto-input")).toHaveValue("10");
    await replies.get(10)?.();
    expect(currentPres(store)).toBe(10);
    goTo("20");
    goTo("12");
    await waitFor(() => expect(replies.has(12)).toBe(true));
    await replies.get(12)?.();
    await replies.get(20)?.();
    expect(currentPres(store)).toBe(12);
  });

  test("an entry that is not a number leaves a pending goto alone", async () => {
    const nav = syntheticNavEngine();
    const replies = heldGotos(nav);
    const { store } = renderBar(nav, 5);
    await waitFor(() => expect(screen.getByTestId("goto-input")).toHaveValue("5"));
    goTo("20");
    await waitFor(() => expect(replies.has(20)).toBe(true));
    goTo("abc");
    await replies.get(20)?.();
    expect(currentPres(store)).toBe(20);
  });

  test("a late issue target never undoes a newer navigation", async () => {
    const nav = syntheticNavEngine({ rows: [syntheticIssueRow(4, 15)] });
    let release: () => void = () => undefined;
    const held = new Promise<void>((r) => (release = r));
    nav.transport.on("report_target", async (r) => {
      await held;
      return { type: "ready", session: r.session, value: { video: SYNTHETIC_VIDEO, decode_idx: 15, pres_idx: 15 } };
    });
    const { store } = renderBar(nav, 5);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(1));
    await waitFor(() => expect(screen.getByTestId("nav-next")).not.toHaveAttribute("aria-disabled"));
    fireEvent.keyDown(document.body, { key: "F8" });
    await waitFor(() => expect(nav.transport.calls.some((c) => c.method === "report_target")).toBe(true));
    fireEvent.click(screen.getByTestId("nav-next"));
    await act(async () => {
      release();
      await new Promise((done) => setTimeout(done, 0));
    });
    expect(currentPres(store)).toBe(6);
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

  test("stepping does not translate marker texts again", async () => {
    // Trois repères, dont un de deux messages au même endroit (texte « et N de plus »).
    const rows = [syntheticIssueRow(1, 2), syntheticIssueRow(2, 2), syntheticIssueRow(3, 10), syntheticIssueRow(4, 20)];
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(3));
    const spy = vi.spyOn(FluentBundle.prototype, "getMessage");
    act(() => store.getState().setCurrent(13));
    act(() => store.getState().setCurrent(14));
    await waitFor(() => expect(screen.getByTestId("posbar-cursor").dataset["pres"]).toBe("14"));
    const ids = spy.mock.calls.map((c) => c[0]);
    expect(ids).not.toContain("tr-cc-duplicate");
    expect(ids).not.toContain("bar-marker-more");
  });

  test("stepping renders again only the markers whose tab stop changes", async () => {
    const rows = [syntheticIssueRow(1, 2), syntheticIssueRow(3, 10), syntheticIssueRow(4, 20)];
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(3));
    const stops = (): string[] => screen.getAllByTestId("posbar-marker").map((m) => m.getAttribute("tabindex") ?? "");
    const before = stops();
    markerRenders.labels.length = 0;
    act(() => store.getState().setCurrent(13));
    await waitFor(() => expect(screen.getByTestId("posbar-cursor").dataset["pres"]).toBe("13"));
    expect(stops()).toEqual(before);
    expect(markerRenders.labels).toEqual([]);
    // Le curseur change de repère le plus proche : seuls l'ancien et le nouvel arrêt sont rendus.
    act(() => store.getState().setCurrent(24));
    await waitFor(() => expect(screen.getByTestId("posbar-cursor").dataset["pres"]).toBe("24"));
    expect(stops()).not.toEqual(before);
    expect(markerRenders.labels).toHaveLength(2);
  });

  test("marker texts follow the language", async () => {
    const rows = [syntheticIssueRow(1, 2), syntheticIssueRow(2, 2)];
    const nav = syntheticNavEngine({ rows });
    const { create, rerender } = renderBar(nav, 12);
    const marker = async (): Promise<HTMLElement> => {
      await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(1));
      return screen.getByTestId("posbar-marker");
    };
    const fr = await marker();
    expect(plain(fr.getAttribute("aria-label"))).toContain("Erreur de continuité");
    expect(plain(fr.getAttribute("aria-label"))).toContain("au même endroit");
    rerender(<ThumbnailBar createRenderer={create} />, "en");
    const en = await marker();
    for (const text of [en.getAttribute("aria-label"), en.getAttribute("data-tip")]) {
      expect(plain(text)).toContain("Continuity count error");
      expect(plain(text)).toContain("at the same place");
    }
  });

  test("markers follow new messages", async () => {
    const rows = [syntheticIssueRow(1, 2)];
    const nav = syntheticNavEngine({ rows });
    const { store } = renderBar(nav, 12);
    await waitFor(() => expect(screen.getAllByTestId("posbar-marker")).toHaveLength(1));
    const marker = (): HTMLElement => screen.getByTestId("posbar-marker");
    expect(marker().getAttribute("data-count")).toBe("1");
    expect(plain(marker().getAttribute("aria-label"))).not.toContain("au même endroit");
    // Un message de plus au même endroit : compteur et texte « et N de plus » mis à jour.
    rows.push(syntheticIssueRow(2, 2));
    act(() => store.setState({ reportCounts: { errors: 2, warnings: 0, infos: 0, muted: 0, runs: [0, 1] } }));
    await waitFor(() => expect(marker().getAttribute("data-count")).toBe("2"));
    expect(plain(marker().getAttribute("aria-label"))).toContain("+1 au même endroit");
    expect(plain(marker().getAttribute("data-tip"))).toContain("+1 au même endroit");
  });
});
