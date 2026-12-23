// Carte des octets (G1) et entrelacement des pistes (G2) d'après BoxMap.dc.html (UI.BOX.01) : bande
// des boîtes de 1er niveau dans l'ordre des offsets, `mdat` à largeur fixe avec cassure, largeur
// minimale des petites boîtes, étage le long du chemin sélectionné, LED et losanges au-dessus,
// couleur par famille (`--box-*`) et état (reconnue, inconnue, déborde), G2 en tranches de 30 s.
import type { BoxMap as BoxMapValue, BoxMapRequest, Interleave } from "@contract";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { contrast, themeTokens } from "../../test/contrast";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticMapBlock as block } from "../../test/fixtures/syntheticBoxes";
import { syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { renderWithApp } from "../../test/render";
import { BoxMap, layoutBlocks } from "./BoxMap";

const READY = { sessionId: 1, session: syntheticReadySession(1) };
const FILE = { type: "file" } as const;

/** MP4 non fragmenté : `ftyp`, `free` (8 octets), `mdat` de 1 Go, `moov` en fin (3 filles). */
const TOP = [
  block("ftyp", [0], 0, 32),
  block("free", [1], 32, 8, { known: "recognized" }),
  block("mdat", [2], 40, 1_000_000_000, { known: "recognized" }),
  block("moov", [3], 1_000_000_040, 9_000, { led: "error" }),
];
const MOOV = [
  block("mvhd", [3, 0], 1_000_000_048, 108),
  block("trak", [3, 1], 1_000_000_156, 4_000, { led: "error" }),
  block("lgcy", [3, 2], 1_000_004_156, 40, { known: "unknown" }),
  block("udta", [3, 3], 1_000_004_196, 4_844),
];
const TRAK = [block("tkhd", [3, 1, 0], 1_000_000_164, 92), block("mdia", [3, 1, 1], 1_000_000_256, 3_900, { led: "error" })];

function map(path: number[], truncated = false): BoxMapValue {
  const levels = [];
  if (path.length >= 1) levels.push(MOOV);
  if (path.length >= 2) levels.push(TRAK);
  return { total: 1_000_009_040, top: TOP, levels, truncated };
}

const SLICES: Interleave = {
  slice_s: 30,
  slices: [
    { start_s: 0, bytes: [[1, 900], [2, 100]], first_offset: 48, end_offset: 1_048 },
    { start_s: 30, bytes: [[1, 500], [2, 500]], first_offset: 1_048, end_offset: 2_048 },
    { start_s: 60, bytes: [], first_offset: 0, end_offset: 0 },
  ],
  truncated: false,
};

function engine(o: { truncated?: boolean } = {}): FakeTransport {
  return new FakeTransport()
    .on("box_map", (r) => ({ type: "ready", session: r.session, value: map(r.path, o.truncated ?? false) }))
    .on("interleave", (r) => ({ type: "ready", session: r.session, value: SLICES }));
}

const cells = (level?: number): HTMLElement[] =>
  screen.queryAllByTestId("boxmap-cell").filter((c) => level === undefined || c.dataset["level"] === String(level));
const cellOf = (path: string): HTMLElement => {
  const c = cells().find((x) => x.dataset["path"] === path);
  if (c === undefined) throw new Error(`bloc ${path} absent`);
  return c;
};
const left = (c: HTMLElement): number => Number.parseFloat(c.style.left);
const width = (c: HTMLElement): number => Number.parseFloat(c.style.width);
const mapCalls = (t: FakeTransport): BoxMapRequest[] => t.calls.filter((c) => c.method === "box_map").map((c) => c.request as BoxMapRequest);

describe("byte map", () => {
  test("top-level boxes are laid in offset order, the mdat on a fixed width with a break, small boxes kept visible", async () => {
    covers("UI.BOX.01");
    const transport = engine();
    renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" selected={null} onPick={() => undefined} />, { transport, state: READY });
    await waitFor(() => expect(cells(0)).toHaveLength(4));
    expect(cells(0).map((c) => c.dataset["kind"])).toEqual(["ftyp", "free", "mdat", "moov"]);
    const xs = cells(0).map(left);
    expect([...xs].sort((a, b) => a - b)).toEqual(xs);
    // Bande entière : 0 à 100 %, sans recouvrement.
    const last = cells(0).at(-1) as HTMLElement;
    expect(left(last) + width(last)).toBeCloseTo(100, 1);
    // `mdat` : largeur fixe (pas 99,99 % de la bande), cassure dessinée.
    const mdat = cellOf("2");
    expect(width(mdat)).toBeLessThan(50);
    expect(within(mdat).getByTestId("boxmap-break")).toBeInTheDocument();
    expect(within(cellOf("3")).queryByTestId("boxmap-break")).toBeNull();
    // `free` de 8 octets : largeur minimale.
    expect(width(cellOf("1"))).toBeGreaterThanOrEqual(2.4);
    // Aucun étage sans sélection ; requête sur la seule bande.
    expect(cells(1)).toHaveLength(0);
    expect(mapCalls(transport)).toEqual([{ session: 1, scope: FILE, path: [] }]);
    // Fichier et total dans l'en-tête, offsets aux repères.
    expect(screen.getByTestId("boxmap")).toHaveTextContent("film.mp4");
    expect(screen.getByTestId("boxmap-ticks")).toHaveTextContent("0x00000000");
  });

  test("the selected box shows its stage inside its ancestor's span; a click picks the box's path", async () => {
    covers("UI.BOX.01");
    const transport = engine();
    const pick = vi.fn();
    const { rerender } = renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" selected={{ path: [3, 1, 0], hasChildren: false }} onPick={pick} />, {
      transport,
      state: READY,
    });
    // Bandeau : un étage, celui de la boîte de 1er niveau du chemin.
    await waitFor(() => expect(cells(1)).toHaveLength(4));
    expect(mapCalls(transport).at(-1)).toEqual({ session: 1, scope: FILE, path: [3] });
    const moov = cellOf("3");
    for (const c of cells(1)) {
      expect(left(c)).toBeGreaterThanOrEqual(left(moov) - 1e-6);
      expect(left(c) + width(c)).toBeLessThanOrEqual(left(moov) + width(moov) + 1e-6);
    }
    // Ancêtre de la sélection marqué sur le chemin.
    expect(cellOf("3/1").dataset["onpath"]).toBe("true");
    fireEvent.click(cellOf("3/1"));
    expect(pick).toHaveBeenLastCalledWith([3, 1]);
    fireEvent.click(cellOf("2"));
    expect(pick).toHaveBeenLastCalledWith([2]);
    // Carte entière (« full ») : un étage par conteneur du chemin, sans la feuille sélectionnée.
    rerender(<BoxMap session={1} scope={FILE} name="film.mp4" mode="full" selected={{ path: [3, 1, 0], hasChildren: false }} onPick={pick} />);
    await waitFor(() => expect(cells(2)).toHaveLength(2));
    expect(mapCalls(transport).at(-1)).toEqual({ session: 1, scope: FILE, path: [3, 1] });
    expect(cellOf("3/1/0").getAttribute("aria-pressed")).toBe("true");
    // Sélection d'une boîte de 1er niveau sans fille : bande seule.
    rerender(<BoxMap session={1} scope={FILE} name="film.mp4" selected={{ path: [0], hasChildren: false }} onPick={pick} />);
    await waitFor(() => expect(cells(1)).toHaveLength(0));
    expect(cellOf("0").getAttribute("aria-pressed")).toBe("true");
  });

  test("leds and event diamonds sit above the deepest drawn box; a cut map says so", async () => {
    covers("UI.BOX.01");
    const transport = new FakeTransport().on("box_map", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        total: 2_000,
        top: [block("styp", [0], 0, 24), block("emsg", [1], 24, 72, { events: 1 }), block("moof", [2], 96, 400, { led: "warning" }), block("mdat", [3], 496, 1_504)],
        levels: r.path.length === 0 ? [] : [[block("mfhd", [2, 0], 104, 16), block("traf", [2, 1], 120, 376, { led: "warning" })]],
        truncated: true,
      },
    }));
    const { rerender } = renderWithApp(<BoxMap session={1} scope={{ type: "segment", index: 4 }} name="seg_4.m4s" selected={null} onPick={() => undefined} />, {
      transport,
      state: READY,
    });
    await waitFor(() => expect(cells(0)).toHaveLength(4));
    expect(screen.getAllByTestId("boxmap-led").map((p) => p.dataset["path"])).toEqual(["2"]);
    expect(screen.getAllByTestId("boxmap-evt").map((p) => p.dataset["path"])).toEqual(["1"]);
    expect(screen.getByTestId("boxmap-truncated")).toHaveTextContent("partielle");
    // Étage du `moof` dessiné : la LED passe à sa fille fautive.
    rerender(<BoxMap session={1} scope={{ type: "segment", index: 4 }} name="seg_4.m4s" selected={{ path: [2], hasChildren: true }} onPick={() => undefined} />);
    await waitFor(() => expect(cells(1)).toHaveLength(2));
    expect(screen.getAllByTestId("boxmap-led").map((p) => p.dataset["path"])).toEqual(["2/1"]);
    expect(mapCalls(transport).at(-1)).toEqual({ session: 1, scope: { type: "segment", index: 4 }, path: [2] });
  });

  test("each block takes its family's class, recognized, unknown and overflowing boxes their state's, in both themes", async () => {
    covers("UI.BOX.01");
    const transport = new FakeTransport().on("box_map", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        total: 1_000,
        top: [
          block("ftyp", [0], 0, 32),
          block("moov", [1], 32, 200),
          block("uuid", [2], 232, 40, { known: "recognized" }),
          block("zzzz", [3], 272, 40, { known: "unknown" }),
          block("mdat", [4], 312, 900),
        ],
        levels: [],
        truncated: false,
      },
    }));
    renderWithApp(<BoxMap session={1} scope={FILE} name="a.mp4" selected={null} onPick={() => undefined} />, { transport, state: READY });
    await waitFor(() => expect(cells(0)).toHaveLength(5));
    expect(cellOf("0")).toHaveClass("bm-cell--file");
    expect(cellOf("1")).toHaveClass("bm-cell--meta");
    expect(cellOf("2")).toHaveClass("box-cell--recognized");
    expect(cellOf("3")).toHaveClass("box-cell--unknown");
    // `mdat` déborde la portée (312 + 900 > 1 000) : contour d'erreur.
    expect(cellOf("4")).toHaveClass("bm-cell--media", "box-cell--truncated");
    // Jamais une couleur d'état pour une famille ; libellé lisible sur chaque remplissage.
    for (const theme of ["dark", "light"] as const) {
      const tk = themeTokens()[theme];
      for (const fam of ["file", "meta", "track", "frag", "event", "protect"]) {
        const fill = tk[`box-${fam}`] ?? "";
        expect(contrast(tk["box-on-fill"] ?? "", fill), `${theme} ${fam}`).toBeGreaterThanOrEqual(4.5);
        for (const state of ["ok", "warn", "err", "accent"]) expect(fill.toLowerCase()).not.toBe((tk[state] ?? "").toLowerCase());
      }
      expect(contrast(tk["box-media-text"] ?? "", tk["box-media"] ?? "")).toBeGreaterThanOrEqual(4.5);
      for (const n of [1, 2, 3]) expect(tk[`track-${n}`]).toMatch(/^#/);
    }
  });

  test("interleaving: one column per 30 s slice, each track's height its share of bytes; absent when not asked or on a laptop", async () => {
    covers("UI.BOX.01");
    const transport = engine();
    const { rerender } = renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" interleave selected={null} onPick={() => undefined} />, { transport, state: READY });
    const g2 = await screen.findByTestId("boxmap-g2");
    const cols = within(g2).getAllByTestId("boxmap-slice");
    expect(cols).toHaveLength(3);
    const parts = (c: HTMLElement): { track: string | undefined; h: number }[] =>
      [...c.querySelectorAll<HTMLElement>("[data-track]")].map((p) => ({ track: p.dataset["track"], h: Number.parseFloat(p.style.height) }));
    expect(parts(cols[0] as HTMLElement)).toEqual([{ track: "1", h: 90 }, { track: "2", h: 10 }]);
    expect(parts(cols[1] as HTMLElement)).toEqual([{ track: "1", h: 50 }, { track: "2", h: 50 }]);
    expect(parts(cols[2] as HTMLElement)).toEqual([]);
    expect(cols[1]?.getAttribute("title")).toContain("00:00:30");
    expect(within(g2).getAllByTestId("boxmap-track").map((x) => x.textContent)).toEqual(["Piste 1", "Piste 2"]);
    expect(g2.querySelector('[data-track="1"]')).toHaveClass("bm-track-1");
    expect(g2).toHaveTextContent("30 s");
    // Largeur de portable : pas de G2, pas de requête de plus.
    rerender(<BoxMap session={1} scope={FILE} name="film.mp4" interleave compact selected={null} onPick={() => undefined} />);
    await waitFor(() => expect(screen.queryByTestId("boxmap-g2")).toBeNull());
    expect(transport.calls.filter((c) => c.method === "interleave")).toHaveLength(1);
  });

  test("a folded band shows its header only and asks nothing", () => {
    const transport = engine();
    const fold = vi.fn();
    renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" interleave folded onFold={fold} selected={null} onPick={() => undefined} />, { transport, state: READY });
    const button = screen.getByRole("button", { name: "Déplier la carte" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(cells()).toHaveLength(0);
    expect(transport.calls).toHaveLength(0);
    fireEvent.click(button);
    expect(fold).toHaveBeenCalledOnce();
  });
});

describe("byte map keyboard and retries", () => {
  test("the band is one tab stop: arrows move along a row, Home and End to its ends, Enter picks", async () => {
    covers("UI.BOX.01");
    const pick = vi.fn();
    renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" selected={{ path: [3, 1], hasChildren: true }} onPick={pick} />, { transport: engine(), state: READY });
    await waitFor(() => expect(cells(1)).toHaveLength(4));
    // Un seul arrêt de tabulation : la boîte sélectionnée.
    expect(cells().filter((c) => c.tabIndex === 0).map((c) => c.dataset["path"])).toEqual(["3/1"]);
    const sel = cellOf("3/1");
    sel.focus();
    fireEvent.keyDown(sel, { key: "ArrowRight" });
    expect(cellOf("3/2")).toHaveFocus();
    expect(cellOf("3/2").tabIndex).toBe(0);
    expect(cells().filter((c) => c.tabIndex === 0)).toHaveLength(1);
    fireEvent.keyDown(cellOf("3/2"), { key: "End" });
    expect(cellOf("3/3")).toHaveFocus();
    fireEvent.keyDown(cellOf("3/3"), { key: "ArrowRight" });
    expect(cellOf("3/3")).toHaveFocus();
    fireEvent.keyDown(cellOf("3/3"), { key: "Home" });
    expect(cellOf("3/0")).toHaveFocus();
    // ↑ : rangée du dessus, sur l'ancêtre ; ↓ : rangée du dessous.
    fireEvent.keyDown(cellOf("3/0"), { key: "ArrowUp" });
    expect(cellOf("3")).toHaveFocus();
    fireEvent.keyDown(cellOf("3"), { key: "ArrowLeft" });
    expect(cellOf("2")).toHaveFocus();
    fireEvent.keyDown(cellOf("2"), { key: "Enter" });
    expect(pick).toHaveBeenLastCalledWith([2]);
  });

  test("an interleaving failure can be read again", async () => {
    let fail = true;
    const transport = engine().on("interleave", (r) => {
      if (fail) {
        fail = false;
        return { type: "internal", message: { id: "err-internal-x", params: [] } };
      }
      return { type: "ready", session: r.session, value: SLICES };
    });
    renderWithApp(<BoxMap session={1} scope={FILE} name="film.mp4" interleave selected={null} onPick={() => undefined} />, { transport, state: READY });
    const g2 = await screen.findByTestId("boxmap-g2");
    fireEvent.click(await within(g2).findByRole("button", { name: "Réessayer" }));
    await waitFor(() => expect(within(screen.getByTestId("boxmap-g2")).getAllByTestId("boxmap-slice")).toHaveLength(3));
    expect(transport.calls.filter((c) => c.method === "interleave")).toHaveLength(2);
  });
});

describe("byte map layout", () => {
  test("widths fill the span, each at least the minimum; many boxes share it evenly", () => {
    const l = layoutBlocks([10, 1, 1_000_000, 5], [false, false, true, false], { x: 0, w: 100, min: 2.4, big: 0.36, sqrt: true });
    expect(l.reduce((a, b) => a + b.w, 0)).toBeCloseTo(100, 6);
    expect(l[2]?.w).toBeCloseTo(36, 6);
    for (const b of l) expect(b.w).toBeGreaterThanOrEqual(2.4 - 1e-9);
    const many = layoutBlocks(Array.from({ length: 1_000 }, () => 10), Array.from({ length: 1_000 }, () => false), { x: 10, w: 20, min: 1.4, big: 0, sqrt: false });
    expect(many[0]?.x).toBe(10);
    expect(many.at(-1)?.x).toBeCloseTo(10 + 20 - 0.02, 6);
  });
});
