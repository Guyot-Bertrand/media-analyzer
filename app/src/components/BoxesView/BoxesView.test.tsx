// Onglet Boîtes (BoxesView.dc.html, UI.BOX.01) : arbre du fichier avec sa barre d'outils —
// recherche par type sur tout le fichier (compteur, F3 / Maj+F3), « Aller à » un offset ou un
// instant, filtre des boîtes à message —, raccourcis de la vue seulement quand le focus y est
// (F21), groupes d'un fMP4 local de plus de 1 000 fragments (Q4 · B), boîte demandée par le rapport.
import type { BoxGotoRequest, BoxGroupView, BoxSearchRequest, BoxesRequest, StructureNode } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useRef, type JSX } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { useShortcuts } from "../../hooks/useShortcuts";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { page, syntheticBox as box, syntheticDetail as detail } from "../../test/fixtures/syntheticBoxes";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticMp4Tree } from "../../test/fixtures/syntheticTree";
import { renderWithApp } from "../../test/render";
import { BoxesView } from "./BoxesView";

const VIEWPORT = 220;
let restore: (() => void) | null = null;
beforeEach(() => {
  const proto = HTMLElement.prototype;
  const saved = Object.getOwnPropertyDescriptor(proto, "clientHeight");
  Object.defineProperty(proto, "clientHeight", {
    configurable: true,
    get(this: HTMLElement) {
      return (this.dataset["testid"] ?? "").endsWith("-scroller") ? VIEWPORT : 0;
    },
  });
  restore = () => {
    if (saved === undefined) Reflect.deleteProperty(proto, "clientHeight");
    else Object.defineProperty(proto, "clientHeight", saved);
  };
});
afterEach(() => {
  restore?.();
  restore = null;
});

const READY = {
  sessionId: 1,
  session: syntheticReadySession(1),
  current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
};
const FILE = { type: "file" } as const;
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
const rows = (): HTMLElement[] => screen.queryAllByTestId("box-row");
const kinds = (): string[] => rows().map((r) => r.dataset["kind"] ?? "");
const selectedPath = (): string | undefined => rows().find((r) => r.getAttribute("aria-selected") === "true")?.dataset["path"];
const calls = <T,>(t: FakeTransport, m: string): T[] => t.calls.filter((c) => c.method === m).map((c) => c.request as T);

/** MP4 non fragmenté : `ftyp`, `moov` › 3 `trak` › `mdia` › … › `trun` factices, `mdat`. */
const LEVELS: Record<string, ReturnType<typeof page>> = {
  "": page([box("ftyp", [0], 0, 32), box("moov", [1], 32, 9_000), box("mdat", [2], 9_032, 1_000_000)]),
  "1": page([box("trak", [1, 0], 40, 3_000), box("trak", [1, 1], 3_040, 3_000), box("trak", [1, 2], 6_040, 2_992)]),
  "1/0": page([box("trun", [1, 0, 0], 48, 100)]),
  "1/1": page([box("trun", [1, 1, 0], 3_048, 100)]),
  "1/2": page([box("trun", [1, 2, 0], 6_048, 100)]),
};

function mp4Engine(): FakeTransport {
  return new FakeTransport()
    .on("boxes", (r) => ({ type: "ready", session: r.session, value: LEVELS[r.path.join("/")] ?? page([]) }))
    .on("box_detail", (r) => ({ type: "ready", session: r.session, value: detail("trun", 0, 100) }))
    .on("box_groups", (r) => ({ type: "ready", session: r.session, value: { groups: [] } }))
    .on("box_search", (r) => ({
      type: "ready",
      session: r.session,
      value:
        r.kind === "trun"
          ? { total: 3, hits: [[1, 0, 0], [1, 1, 0], [1, 2, 0]].slice(r.from), places: [48, 3_048, 6_048].slice(r.from).map((offset) => ({ offset, fragment: null })), capped: false }
          : { total: 0, hits: [], places: [], capped: false },
    }))
    .on("box_goto", (r) => ({
      type: "ready",
      session: r.session,
      value: r.target.type === "offset" && r.target.offset >= 3_040 && r.target.offset < 6_040 ? { path: [1, 1, 0], offset: 3_048, fragment: null } : null,
    }));
}

const mp4Root = (): StructureNode => syntheticMp4Tree().root;

describe("boxes view", () => {
  test("type search counts the matches of the whole file, F3 and Shift+F3 step through them, opening their parents", async () => {
    covers("UI.BOX.01");
    const transport = mp4Engine();
    renderWithApp(<BoxesView root={mp4Root()} />, { transport, state: READY });
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mdat"]));
    const search = screen.getByRole("searchbox", { name: "Rechercher un type de boîte" });
    fireEvent.change(search, { target: { value: "trun" } });
    fireEvent.keyDown(search, { key: "Enter" });
    await waitFor(() => expect(plain(screen.getByTestId("box-search-count").textContent)).toBe("1 / 3"));
    expect(calls<BoxSearchRequest>(transport, "box_search").at(-1)).toMatchObject({ scope: FILE, kind: "trun", with_message: false, from: 0 });
    // 1re occurrence montrée : ses parents ouverts, elle sélectionnée.
    await waitFor(() => expect(selectedPath()).toBe("1/0/0"));
    expect(calls<BoxesRequest>(transport, "boxes").map((r) => r.path.join("/"))).toEqual(expect.arrayContaining(["1", "1/0"]));
    // F3 dans la vue : occurrence suivante ; Maj+F3 : précédente.
    const view = screen.getByTestId("boxes-view");
    fireEvent.keyDown(screen.getByRole("tree", { name: "Boîtes" }), { key: "F3" });
    await waitFor(() => expect(selectedPath()).toBe("1/1/0"));
    expect(plain(screen.getByTestId("box-search-count").textContent)).toBe("2 / 3");
    fireEvent.keyDown(view, { key: "F3", shiftKey: true });
    await waitFor(() => expect(selectedPath()).toBe("1/0/0"));
    // Aucune occurrence : « 0 ».
    fireEvent.change(search, { target: { value: "emsg" } });
    fireEvent.keyDown(search, { key: "Enter" });
    await waitFor(() => expect(plain(screen.getByTestId("box-search-count").textContent)).toBe("0"));
  });

  test("go to an offset selects the deepest box there; a bad entry or an empty place is said", async () => {
    covers("UI.BOX.01");
    const transport = mp4Engine();
    renderWithApp(<BoxesView root={mp4Root()} />, { transport, state: READY });
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mdat"]));
    const go = screen.getByRole("textbox", { name: "Aller à" });
    fireEvent.change(go, { target: { value: "0xBF0" } });
    fireEvent.keyDown(go, { key: "Enter" });
    await waitFor(() => expect(selectedPath()).toBe("1/1/0"));
    expect(calls<BoxGotoRequest>(transport, "box_goto").at(-1)).toMatchObject({ scope: FILE, target: { type: "offset", offset: 0xbf0 } });
    fireEvent.change(go, { target: { value: "12" } });
    fireEvent.keyDown(go, { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("box-notice")).toHaveTextContent("Aucune boîte à cet endroit"));
    // Un instant ne vaut que pour un fichier fragmenté.
    fireEvent.change(go, { target: { value: "00:01:00" } });
    fireEvent.keyDown(go, { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("box-notice")).toHaveTextContent("fichier fragmenté"));
    fireEvent.change(go, { target: { value: "zz" } });
    fireEvent.keyDown(go, { key: "Enter" });
    await waitFor(() => expect(screen.getByTestId("box-notice")).toHaveTextContent("0x"));
    expect(calls(transport, "box_goto")).toHaveLength(2);
  });

  test("ctrl+g opens the view's go to only with the focus in the view, the picture's otherwise", async () => {
    covers("UI.BOX.01");
    const picture = vi.fn();
    function WithPictureGoto(): JSX.Element {
      // Ctrl+G de l'image (barre des vignettes), écouté sur la fenêtre et monté avant la vue.
      useShortcuts([{ keys: "Ctrl+G", run: picture }]);
      const outside = useRef<HTMLButtonElement | null>(null);
      return (
        <>
          <button type="button" ref={outside}>
            dehors
          </button>
          <BoxesView root={mp4Root()} />
        </>
      );
    }
    renderWithApp(<WithPictureGoto />, { transport: mp4Engine(), state: READY });
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mdat"]));
    const tree = screen.getByRole("tree", { name: "Boîtes" });
    tree.focus();
    fireEvent.keyDown(tree, { key: "g", code: "KeyG", ctrlKey: true });
    expect(screen.getByRole("textbox", { name: "Aller à" })).toHaveFocus();
    expect(picture).not.toHaveBeenCalled();
    fireEvent.keyDown(tree, { key: "f", code: "KeyF", ctrlKey: true });
    expect(screen.getByRole("searchbox", { name: "Rechercher un type de boîte" })).toHaveFocus();
    const outside = screen.getByRole("button", { name: "dehors" });
    outside.focus();
    fireEvent.keyDown(outside, { key: "g", code: "KeyG", ctrlKey: true });
    expect(picture).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("textbox", { name: "Aller à" })).not.toHaveFocus();
  });

  test("only boxes with a message stay under the filter, which also reaches the search", async () => {
    covers("UI.BOX.01");
    const transport = mp4Engine().on("boxes", (r) => ({
      type: "ready",
      session: r.session,
      value: r.path.length === 0 ? page([box("ftyp", [0], 0, 32), box("moov", [1], 32, 9_000, { led: "error" }), box("mdat", [2], 9_032, 10)]) : page([]),
    }));
    renderWithApp(<BoxesView root={mp4Root()} />, { transport, state: READY });
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mdat"]));
    fireEvent.click(screen.getByRole("checkbox", { name: "Seulement les boîtes avec un message" }));
    expect(kinds()).toEqual(["moov"]);
    const search = screen.getByRole("searchbox", { name: "Rechercher un type de boîte" });
    fireEvent.change(search, { target: { value: "trun" } });
    fireEvent.keyDown(search, { key: "Enter" });
    await waitFor(() => expect(calls<BoxSearchRequest>(transport, "box_search").at(-1)).toMatchObject({ with_message: true }));
  });

  test("a local fMP4 of more than 1000 fragments shows hour then ten-minute groups, read by rank on opening", async () => {
    covers("UI.BOX.01");
    const hour = (i: number, first: number, count: number, firstRank: number): BoxGroupView => ({
      index: i,
      kind: "hour",
      start_s: i * 3600,
      first,
      count,
      led: i === 1 ? "error" : null,
      first_rank: firstRank,
      end_rank: firstRank + 2 * count,
    });
    const groups = [hour(0, 0, 1800, 2), hour(1, 1800, 1800, 3602)];
    const tens: BoxGroupView[] = Array.from({ length: 6 }, (_, k) => ({
      index: k,
      kind: "ten_minutes",
      start_s: 3600 + k * 600,
      first: 1800 + k * 300,
      count: 300,
      led: k === 3 ? "error" : null,
      first_rank: 3602 + k * 600,
      end_rank: 3602 + (k + 1) * 600,
    }));
    const fragmentBoxes = (from: number): ReturnType<typeof page> => {
      const n = Math.min(2000, 7202 - from);
      return page(
        Array.from({ length: n }, (_, k) => {
          const rank = from + k;
          return box(rank % 2 === 0 ? "moof" : "mdat", [rank], 1_000 + rank * 1_000, 1_000);
        }),
        from + n < 7202,
      );
    };
    const transport = new FakeTransport()
      .on("box_groups", (r) => ({ type: "ready", session: r.session, value: { groups: r.group === 1 ? tens : r.group == null ? groups : [] } }))
      .on("boxes", (r) => {
        const from = r.from ?? 0;
        if (from === 0) return { type: "ready", session: r.session, value: page([box("ftyp", [0], 0, 28), box("moov", [1], 28, 900), ...fragmentBoxes(2).boxes.slice(0, 1998)], true) };
        if (from === 7202) return { type: "ready", session: r.session, value: page([box("mfra", [7202], 9_000_000, 100)]) };
        return { type: "ready", session: r.session, value: fragmentBoxes(from) };
      })
      .on("box_detail", (r) => ({ type: "ready", session: r.session, value: detail("moof", 0, 1_000) }));
    const root = syntheticMp4Tree({ kind: "fragmented", fragments: 3600 }).root;
    renderWithApp(<BoxesView root={root} />, { transport, state: READY });
    // Avant le 1er groupe, les groupes, après le dernier : jamais les 3 600 fragments à plat.
    await waitFor(() => expect(screen.getAllByTestId("box-group")).toHaveLength(2));
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mfra"]));
    const g1 = screen.getAllByTestId("box-group")[1] as HTMLElement;
    expect(plain(g1.textContent)).toContain("01:00 – 02:00 · fragments 1 801 – 3 600");
    expect(within(g1).getByRole("img", { name: "Erreur" })).toBeInTheDocument();
    fireEvent.click(within(g1).getByTestId("box-caret"));
    await waitFor(() => expect(screen.getAllByTestId("box-group")).toHaveLength(8));
    const sub = screen.getAllByTestId("box-group")[5] as HTMLElement;
    expect(plain(sub.textContent)).toContain("01:30 – 01:40 · fragments 2 701 – 3 000");
    fireEvent.click(within(sub).getByTestId("box-caret"));
    await waitFor(() => expect(kinds()).toContain("moof"));
    expect(calls<BoxesRequest>(transport, "boxes").at(-1)).toMatchObject({ scope: FILE, path: [], from: 3602 + 3 * 600 });
    // Seuls les rangs du groupe : 600 boîtes (300 fragments), pas la page entière de 2 000.
    const paths = rows().filter((r) => r.dataset["kind"] === "moof" || r.dataset["kind"] === "mdat");
    expect(paths.length).toBeLessThan(30);
    expect(paths[0]?.dataset["path"]).toBe(String(3602 + 3 * 600));
  });

  test("retry on a ten-minute group reads again from its first rank", async () => {
    covers("UI.BOX.01");
    const hour: BoxGroupView = { index: 0, kind: "hour", start_s: 0, first: 0, count: 1800, led: null, first_rank: 2, end_rank: 3602 };
    const tens: BoxGroupView[] = Array.from({ length: 6 }, (_, k) => ({
      index: k,
      kind: "ten_minutes",
      start_s: k * 600,
      first: k * 300,
      count: 300,
      led: null,
      first_rank: 2 + k * 600,
      end_rank: 2 + (k + 1) * 600,
    }));
    let fail = true;
    const transport = new FakeTransport()
      .on("box_groups", (r) => ({ type: "ready", session: r.session, value: { groups: r.group === 0 ? tens : r.group == null ? [hour] : [] } }))
      .on("boxes", (r) => {
        const from = r.from ?? 0;
        if (from === 0) return { type: "ready", session: r.session, value: page([box("ftyp", [0], 0, 28), box("moov", [1], 28, 900)], true) };
        if (from === 1202 && fail) {
          fail = false;
          return { type: "internal", message: { id: "err-internal-x", params: [] } };
        }
        if (from >= 3602) return { type: "ready", session: r.session, value: page([]) };
        return { type: "ready", session: r.session, value: page(Array.from({ length: 600 }, (_, k) => box(k % 2 === 0 ? "moof" : "mdat", [from + k], from * 1_000 + k, 1_000)), true) };
      })
      .on("box_detail", (r) => ({ type: "ready", session: r.session, value: detail("moof", 0, 1_000) }));
    const root = syntheticMp4Tree({ kind: "fragmented", fragments: 1800 }).root;
    renderWithApp(<BoxesView root={root} />, { transport, state: READY });
    await waitFor(() => expect(screen.getAllByTestId("box-group")).toHaveLength(1));
    fireEvent.click(within(screen.getAllByTestId("box-group")[0] as HTMLElement).getByTestId("box-caret"));
    await waitFor(() => expect(screen.getAllByTestId("box-group")).toHaveLength(7));
    fireEvent.click(within(screen.getAllByTestId("box-group")[3] as HTMLElement).getByTestId("box-caret"));
    fireEvent.click(await screen.findByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(kinds()).toContain("moof"));
    expect(calls<BoxesRequest>(transport, "boxes").map((r) => r.from ?? 0)).toEqual([0, 3602, 1202, 1202]);
    expect(rows().find((r) => r.dataset["kind"] === "moof")?.dataset["path"]).toBe("1202");
  });

  test("a target served before the groups arrive waits for them: never the flat list of fragments", async () => {
    covers("UI.BOX.01");
    const groups: BoxGroupView[] = [0, 1].map((i) => ({
      index: i,
      kind: "hour",
      start_s: i * 3600,
      first: i * 1800,
      count: 1800,
      led: null,
      first_rank: 2 + i * 3600,
      end_rank: 2 + (i + 1) * 3600,
    }));
    let release: () => void = () => undefined;
    const held = new Promise<void>((r) => {
      release = r;
    });
    const transport = new FakeTransport()
      .on("box_groups", async (r) => {
        await held;
        return { type: "ready", session: r.session, value: { groups: r.group == null ? groups : [] } };
      })
      .on("boxes", (r) => {
        const from = r.from ?? 0;
        if (from >= 7202) return { type: "ready", session: r.session, value: page([box("mfra", [7202], 9_000_000, 100)]) };
        const boxes = Array.from({ length: 2000 }, (_, k) => {
          const rank = from + k;
          return rank === 0 ? box("ftyp", [0], 0, 28) : rank === 1 ? box("moov", [1], 28, 900) : box(rank % 2 === 0 ? "moof" : "mdat", [rank], 1_000 + rank * 1_000, 1_000);
        });
        return { type: "ready", session: r.session, value: page(boxes, true) };
      })
      .on("box_detail", (r) => ({ type: "ready", session: r.session, value: detail("mfra", 9_000_000, 100) }))
      .on("box_goto", (r) => ({ type: "ready", session: r.session, value: { path: [7202], offset: 9_000_000, fragment: null } }));
    const root = syntheticMp4Tree({ kind: "fragmented", fragments: 3600 }).root;
    const { store } = renderWithApp(<BoxesView root={root} />, { transport, state: READY });
    act(() => store.getState().showBox(FILE, 9_000_000));
    await waitFor(() => expect(calls(transport, "box_goto")).toHaveLength(1));
    // Les groupes ne sont pas là : aucune page lue au-delà de la 1re.
    await new Promise((r) => setTimeout(r, 30));
    expect(calls<BoxesRequest>(transport, "boxes").map((r) => r.from ?? 0)).toEqual([0]);
    await act(async () => {
      release();
      await held;
    });
    await waitFor(() => expect(selectedPath()).toBe("7202"));
    expect(calls<BoxesRequest>(transport, "boxes").every((r) => (r.from ?? 0) === 0 || (r.from ?? 0) === 7202)).toBe(true);
    expect(screen.queryByTestId("box-notice")).toBeNull();
  });

  test("a box asked for by the report is found by its offset and selected", async () => {
    covers("MP4.CHECK.01");
    const transport = mp4Engine();
    const { store } = renderWithApp(<BoxesView root={mp4Root()} />, { transport, state: READY });
    await waitFor(() => expect(kinds()).toEqual(["ftyp", "moov", "mdat"]));
    act(() => store.getState().showBox(FILE, 3_048));
    await waitFor(() => expect(selectedPath()).toBe("1/1/0"));
    expect(calls<BoxGotoRequest>(transport, "box_goto").at(-1)).toMatchObject({ scope: FILE, target: { type: "offset", offset: 3_048 } });
    expect(store.getState().boxTarget).toBeNull();
  });
});
