// Onglet Segments (UI.SEG.TAB.01) : table des segments lue par pages au défilement, segment absent,
// détail (paquets marquants, événements marqués « manifeste »), 1re image ; sous-onglets
// Événements (pagination, origine, image) et « Alignement des segments » (HLS.CHECK.07).
import type { FragmentBlock } from "@contract";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession } from "../../test/fixtures/syntheticEngine";
import { syntheticEvent as event, syntheticSegment as seg, syntheticAlignmentPage as alignment, syntheticVariantsSummary as summary } from "../../test/fixtures/syntheticOtt";
import { moofChildren, segmentTop, trafChildren } from "../../test/fixtures/syntheticBoxes";
import { syntheticCmafTree, syntheticMp4Tree } from "../../test/fixtures/syntheticTree";
import { renderWithApp } from "../../test/render";
import { EventSource } from "./SegmentDetail";
import { EVENT_KIND_NAME } from "./format";
import { segmentLed } from "./SegmentTable";
import { SegmentsView } from "./SegmentsView";

/** Hauteur visible simulée des listes (jsdom ne calcule aucune mise en page) : 10 lignes. */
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
  connection: "up" as const,
  sessionId: 1,
  session: syntheticReadySession(1),
  current: { video: SYNTHETIC_VIDEO, presIdx: 0 },
  selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
};

function engine(
  o: {
    segments?: number;
    missing?: number;
    gap?: number;
    notCopied?: number;
    altered?: number;
    reconstructed?: number[];
    events?: number;
    /** Rang (à partir de 1) d'une balise `EXT-X-CUE-IN` non placée (après le dernier segment). */
    unplaced?: number;
    alignmentTotal?: number;
    frameError?: boolean;
  } = {},
) {
  const total = o.segments ?? 450;
  const transport = new FakeTransport()
    .on("segments", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        total,
        rows: Array.from({ length: Math.max(0, Math.min(r.count, total - r.from)) }, (_, k) => {
          const i = r.from + k;
          if (i === o.missing) return seg(i, { state: "missing", error: "404", size: null, led: "error", first_frame: null });
          if (i === o.gap) return seg(i, { state: "missing", error: "gap", size: null, first_frame: null });
          if (i === o.notCopied) return seg(i, { state: "missing", error: "not_copied_pending", size: null, led: "partial", first_frame: null });
          if (i === o.altered) return seg(i, { state: "missing", error: "copy_altered", size: null, led: "error", first_frame: null });
          // Segment reconstitué indexé : durée mesurée, début inconnu.
          if (o.reconstructed?.includes(i) === true) return seg(i, { reconstructed: true, measured: true, duration_s: 5.96, start_s: null });
          return seg(i);
        }),
      },
    }))
    .on("segment_detail", (r) => ({
      type: "ready",
      session: r.session,
      value: {
        index: r.segment,
        psi: [
          { offset: 0, packet: 0, pid: 0, table: "PAT", version: 3 },
          { offset: 188, packet: 1, pid: 0x1000, table: "PMT", version: 3 },
          { offset: 2632, packet: 14, pid: 0x01f4, table: "SCTE-35", version: null },
        ],
        events: [event(1, true), event(2)],
      },
    }))
    .on("events", (r) => {
      const n = o.events ?? 300;
      return {
        type: "ready",
        session: r.session,
        value: {
          total: n,
          // Contrat réel : `from` est le rang (à partir de 1) du premier événement rendu (`seq ≥ from`).
          rows: Array.from({ length: Math.max(0, Math.min(r.count, n - Math.max(1, r.from) + 1)) }, (_, k) => {
            const seq = Math.max(1, r.from) + k;
            if (seq === o.unplaced) {
              return {
                ...event(seq, true),
                kind: "hls_cue" as const,
                source: { type: "manifest" as const, line: 21 },
                segment: null,
                time_s: null,
                duration_s: null,
                scheme: null,
                value: "CUE-IN",
                id: null,
                payload_hex: "",
                placed: false,
              };
            }
            return event(seq, seq === 1);
          }),
        },
      };
    })
    .on("frame_data", (r) => {
      if (o.frameError === true) {
        return { type: "io", kind: "other", net: { kind: "status", status: 403, url: "https://user:secret@cdn.example/live/1080p/seg_402.ts" } } as never;
      }
      const fd = syntheticFrameData(r.decode_idx, r.video);
      return { type: "ready", session: r.session, value: { ...fd, entry: { ...fd.entry, pres_idx: r.decode_idx + 2 } } };
    })
    .on("variants", (r) => ({ type: "ready", session: r.session, value: summary() }))
    .on("segment_alignment", (r) => {
      // Alignement de `alignmentTotal` séquences (pages de `count`) : la page lue, sans décalage.
      if (o.alignmentTotal === undefined) return { type: "ready", session: r.session, value: alignment() };
      const n = o.alignmentTotal;
      const rows = Array.from({ length: Math.max(0, Math.min(r.count, n - r.from)) }, (_, k) => ({
        seq: r.from + k,
        reconstructed: false,
        starts_s: [k * 6, k * 6, k * 6],
        offsets_ms: [0, 0, 0],
        out_of_tolerance: [false, false, false],
      }));
      return { type: "ready", session: r.session, value: { ...alignment(), total: n, rows } };
    });
  return transport;
}

const segmentCalls = (t: FakeTransport): { session: number; from: number; count: number }[] =>
  t.calls.filter((c) => c.method === "segments").map((c) => c.request as { session: number; from: number; count: number });

function scrollTo(testid: string, top: number): void {
  const scroller = screen.getByTestId(testid);
  scroller.scrollTop = top;
  fireEvent.scroll(scroller);
}

const segRow = (i: number): HTMLElement => {
  const r = screen.getAllByTestId("seg-table-row").find((x) => x.dataset["index"] === String(i));
  if (r === undefined) throw new Error(`ligne ${i} absente`);
  return r;
};

describe("LED d'un segment absent", () => {
  const led = (error: string, state: "error" | "warning" | "partial" | "ok") => segmentLed(seg(0, { state: "missing", error, led: state }));
  test("pas copié : jamais vert, et une faute que dit le moteur se voit", () => {
    covers("COPY.OPEN.01");
    for (const error of ["not_copied", "not_copied_pending", "not_copied_not_media", "not_copied_unreadable", "not_copied_place", "not_copied_uncopiable"]) {
      expect(led(error, "partial")).toBe("info");
      expect(led(error, "ok")).toBe("info");
      expect(led(error, "error")).toBe("err");
      expect(led(error, "warning")).toBe("warn");
    }
    expect(led("404", "ok")).toBe("err");
    expect(led("copy_altered", "ok")).toBe("err");
    expect(led("gap", "ok")).toBe("info");
    // Reçu, mais dans une variante incomplète : son état est le sien.
    expect(segmentLed(seg(0, { led: "partial" }))).toBe("info");
  });
});

describe("segments table", () => {
  test("the origin column tells listed from reconstructed segments, with their style, a measured duration after ≈ and a legend", async () => {
    covers("HLS.RECON.07", "UI.SEG.TAB.01");
    renderWithApp(<SegmentsView />, { transport: engine({ reconstructed: [0, 1] }), state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    const heads = within(screen.getByTestId("seg-table")).getAllByRole("columnheader").map((h) => h.textContent);
    expect(heads[2]).toBe("Origine");
    const cells = (i: number): (string | null)[] => within(segRow(i)).getAllByRole("gridcell").map((c) => c.textContent);
    expect(segRow(0)).toHaveAttribute("data-origin", "reconstructed");
    expect(segRow(0)).toHaveClass("sg-reconstructed");
    expect(cells(0)[2]).toBe("Rreconstitué");
    expect(cells(0)[5]).toBe("≈\u00a05,960\u00a0s");
    expect(segRow(2)).toHaveAttribute("data-origin", "listed");
    expect(segRow(2)).not.toHaveClass("sg-reconstructed");
    expect(cells(2)[2]).toBe("Llisté");
    expect(cells(2)[5]).toBe("6,000\u00a0s");
    expect(screen.getByTestId("seg-segments")).toHaveTextContent("reconstitué");
    expect(screen.getByTestId("seg-segments").querySelector(".sg-reconstructed-sample")).not.toBeNull();
  });

  test("pages of 200 rows: the next page is read when the table scrolls to it", async () => {
    covers("UI.SEG.TAB.01", "SEG.TABLE.01");
    const transport = engine();
    renderWithApp(<SegmentsView />, { transport, state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    expect(segmentCalls(transport)).toEqual([{ session: 1, from: 0, count: 200 }]);
    expect(screen.getByTestId("seg-table")).toHaveAttribute("aria-rowcount", "451");
    scrollTo("seg-table-scroller", 250 * 22);
    await waitFor(() => expect(segRow(250)).not.toHaveAttribute("aria-busy"));
    expect(segmentCalls(transport)).toEqual([
      { session: 1, from: 0, count: 200 },
      { session: 1, from: 200, count: 200 },
    ]);
    // Colonnes : n°, séquence, origine, URI raccourcie (entière en infobulle), début, durée, taille, état, événements.
    const cells = within(segRow(250)).getAllByRole("gridcell").map((c) => c.textContent);
    expect(cells[0]).toBe("250");
    expect(cells[1]).toBe("650");
    expect(cells[3]).toBe("seg_650.ts");
    expect(cells[4]).toBe("00:25:00.000");
    expect(cells[5]).toBe("6,000\u00a0s");
    expect(screen.getByTestId("seg-sub-segments")).toHaveTextContent("450");
  });

  test("a missing segment has a red LED and says « absent (404) »; the URI is shown whole, credentials included", async () => {
    covers("UI.SEG.TAB.01", "SEG.TABLE.01");
    const { container } = renderWithApp(<SegmentsView />, { transport: engine({ missing: 3 }), state: READY });
    await waitFor(() => expect(segRow(3)).toBeInTheDocument());
    expect(segRow(3)).toHaveAttribute("data-led", "err");
    expect(segRow(3)).toHaveAttribute("data-state", "missing");
    expect(within(segRow(3)).getByTestId("seg-uri")).toHaveTextContent("seg_403.ts · absent (404)");
    expect(segRow(2)).toHaveAttribute("data-led", "ok");
    expect(segRow(2)).toHaveAttribute("data-tip", expect.stringContaining("https://user:secret@cdn.example/live/1080p/seg_402.ts") as string);
    fireEvent.click(segRow(2));
    await screen.findByTestId("seg-packets");
    expect(container.innerHTML).toContain("https://user:secret@cdn.example/live/1080p/seg_402.ts");
  });

  test("a click shows the segment detail below: notable packets, events, the manifest one marked", async () => {
    covers("UI.SEG.TAB.01");
    const transport = engine();
    renderWithApp(<SegmentsView />, { transport, state: READY });
    await waitFor(() => expect(segRow(2)).toBeInTheDocument());
    fireEvent.click(segRow(2));
    expect(segRow(2)).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("seg-table")).toHaveFocus();
    await screen.findByTestId("seg-packets");
    expect(transport.calls.filter((c) => c.method === "segment_detail").map((c) => c.request)).toEqual([{ session: 1, segment: 2 }]);
    const packets = screen.getAllByTestId("seg-packet").map((r) => r.textContent);
    expect(packets[0]).toContain("PAT");
    expect(packets[1]).toContain("PMT");
    const events = screen.getAllByTestId("seg-detail-event");
    expect(within(events[0] as HTMLElement).getByTestId("seg-event-manifest")).toHaveTextContent("manifeste");
    expect(events[0]).toHaveTextContent("EXT-X-DATERANGE");
    expect(events[0]).toHaveTextContent("ligne 16");
    expect(within(events[1] as HTMLElement).queryByTestId("seg-event-manifest")).toBeNull();
    expect(events[1]).toHaveTextContent("segment · PID 0x0102");
    expect(screen.getByTestId("seg-detail-uri")).toHaveTextContent("https://user:secret@cdn.example/live/1080p/seg_402.ts");
  });

  test("double-click or Enter goes to the segment's first picture (frame_data, then the current picture)", async () => {
    covers("UI.SEG.TAB.01", "SEG.TABLE.03");
    const transport = engine();
    const { store } = renderWithApp(<SegmentsView />, { transport, state: READY });
    await waitFor(() => expect(segRow(2)).toBeInTheDocument());
    fireEvent.doubleClick(segRow(2));
    await waitFor(() => expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 302 }));
    expect(transport.calls.filter((c) => c.method === "frame_data").map((c) => c.request)).toEqual([
      { session: 1, video: SYNTHETIC_VIDEO, decode_idx: 300 },
    ]);
    // Clavier : la grille garde le focus, ↓ choisit la ligne suivante, Entrée va à sa 1re image.
    const grid = screen.getByTestId("seg-table");
    act(() => grid.focus());
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(segRow(3)).toHaveAttribute("aria-selected", "true");
    expect(grid).toHaveAttribute("aria-activedescendant", segRow(3).id);
    fireEvent.keyDown(grid, { key: "Enter" });
    await waitFor(() => expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 452 }));
    expect(grid).toHaveFocus();
  });

  test("the chosen row stays in view when the detail takes the place, a row scrolled away does not come back", async () => {
    covers("UI.SEG.TAB.01");
    let viewport = VIEWPORT;
    const observers: (() => void)[] = [];
    const saved = globalThis.ResizeObserver;
    globalThis.ResizeObserver = class {
      constructor(private readonly cb: () => void) {}
      observe(): void {
        observers.push(this.cb);
      }
      unobserve(): void {}
      disconnect(): void {}
    } as unknown as typeof ResizeObserver;
    Object.defineProperty(HTMLElement.prototype, "clientHeight", {
      configurable: true,
      get(this: HTMLElement) {
        return (this.dataset["testid"] ?? "").endsWith("-scroller") ? viewport : 0;
      },
    });
    const resize = (h: number): void => {
      viewport = h;
      act(() => observers.forEach((cb) => cb()));
    };
    try {
      renderWithApp(<SegmentsView />, { transport: engine(), state: READY });
      const grid = await screen.findByTestId("seg-table");
      const scroller = screen.getByTestId("seg-table-scroller");
      await waitFor(() => expect(within(grid).getAllByTestId("seg-table-row").length).toBeGreaterThan(8));
      fireEvent.click(within(grid).getAllByTestId("seg-table-row")[7] as HTMLElement);
      expect(scroller.scrollTop).toBe(0);
      resize(66);
      expect(scroller.scrollTop).toBe(8 * 22 - 66);
      // Ligne coupée par le bas de la zone (10 px visibles sur 22) : choisie, elle revient en entier.
      resize(230);
      scroller.scrollTop = 0;
      fireEvent.scroll(scroller);
      fireEvent.click(document.querySelector('[data-testid="seg-table-row"][data-index="10"]') as HTMLElement);
      expect(scroller.scrollTop).toBe(0);
      resize(66);
      expect(scroller.scrollTop).toBe(11 * 22 - 66);
      // Coupée par le haut : de même.
      resize(230);
      scroller.scrollTop = 10 * 22 + 12;
      fireEvent.scroll(scroller);
      resize(66);
      expect(scroller.scrollTop).toBe(10 * 22);
      // Dernière ligne, puis zone encore réduite.
      fireEvent.keyDown(grid, { key: "End" });
      resize(44);
      expect(scroller.scrollTop).toBe(450 * 22 - 44);
      // Ligne choisie quittée au défilement : le redimensionnement n'y ramène pas.
      scroller.scrollTop = 0;
      fireEvent.scroll(scroller);
      resize(22);
      expect(scroller.scrollTop).toBe(0);
    } finally {
      globalThis.ResizeObserver = saved;
    }
  });

  test("no segment to choose: nothing asks to choose one", async () => {
    covers("UI.SEG.TAB.01");
    renderWithApp(<SegmentsView />, { transport: engine({ segments: 0 }), state: READY });
    await waitFor(() => expect(screen.getByTestId("seg-segments")).toHaveTextContent("Aucun segment"));
    expect(screen.queryByText(/Choisissez un segment/)).toBeNull();
  });

  test("a segment declared absent (EXT-X-GAP) is an information, not an error", async () => {
    covers("HLS.PARSE.02");
    renderWithApp(<SegmentsView />, { transport: engine({ gap: 3 }), state: READY });
    await waitFor(() => expect(segRow(3)).toHaveAttribute("data-led", "info"));
    expect(segRow(3)).toHaveTextContent("absent (déclaré par EXT-X-GAP)");
  });

  test("a segment the local copy lacks is an information; a copied file altered since is an error", async () => {
    covers("COPY.OPEN.01");
    renderWithApp(<SegmentsView />, { transport: engine({ notCopied: 2, altered: 3 }), state: READY });
    await waitFor(() => expect(segRow(2)).toHaveAttribute("data-led", "info"));
    expect(segRow(2)).toHaveTextContent("absent (pas encore reçu, copie interrompue)");
    expect(segRow(3)).toHaveAttribute("data-led", "err");
    expect(segRow(3)).toHaveTextContent("absent (fichier de la copie manquant, illisible ou changé)");
  });

  test("a missing segment has no first picture: Enter says so", async () => {
    covers("UI.SEG.TAB.01");
    const transport = engine({ missing: 0 });
    renderWithApp(<SegmentsView />, { transport, state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    const grid = screen.getByTestId("seg-table");
    fireEvent.keyDown(grid, { key: "Home" });
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(await screen.findByTestId("seg-notice")).toHaveTextContent("Aucune image indexée");
    expect(transport.calls.filter((c) => c.method === "frame_data")).toEqual([]);
  });
});

test("a failure to reach the picture is told with the whole URL, credentials included", async () => {
  covers("UI.SEG.TAB.01");
  renderWithApp(<SegmentsView />, { transport: engine({ frameError: true }), state: READY });
  await waitFor(() => expect(segRow(2)).toBeInTheDocument());
  fireEvent.doubleClick(segRow(2));
  const notice = await screen.findByTestId("seg-notice");
  expect(notice).toHaveTextContent("https://user:secret@cdn.example/live/1080p/seg_402.ts");
});

describe("events sub-tab", () => {
  const evRow = (i: number): HTMLElement => {
    const r = screen.getAllByTestId("ev-table-row").find((x) => x.dataset["index"] === String(i));
    if (r === undefined) throw new Error(`ligne ${i} absente`);
    return r;
  };

  test("the full list is paged, shows the origin (manifest or segment) and double-click goes to the picture", async () => {
    covers("UI.SEG.TAB.01");
    const transport = engine();
    const { store } = renderWithApp(<SegmentsView />, { transport, state: READY });
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    await waitFor(() => expect(evRow(0)).toBeInTheDocument());
    expect(screen.getByTestId("seg-sub-events")).toHaveAttribute("aria-selected", "true");
    // Origine : marqueur « manifeste » pour une balise de la playlist, PID pour une donnée du segment.
    expect(within(evRow(0)).getByTestId("seg-event-manifest")).toHaveTextContent("manifeste");
    expect(evRow(1)).toHaveTextContent("segment · PID 0x0102");
    scrollTo("ev-table-scroller", 220 * 22);
    await waitFor(() => expect(evRow(220)).not.toHaveAttribute("aria-busy"));
    expect(transport.calls.filter((c) => c.method === "events").map((c) => c.request)).toEqual([
      { session: 1, from: 1, count: 200, order: "time" },
      { session: 1, from: 201, count: 200, order: "time" },
    ]);
    // Événement d'octets : son image.
    fireEvent.doubleClick(evRow(220));
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(221 * 15 + 2));
    // Données entières de l'événement actif, dessous.
    expect(screen.getByTestId("ev-data")).toHaveTextContent("49 44 33 04");
  });

  test("manifest tags: source line, segment and time when placed; an unplaced one stays listed, marked « non placé », without segment", async () => {
    covers("SEG.EVENT.02", "UI.SEG.TAB.01");
    renderWithApp(<SegmentsView />, { transport: engine({ events: 3, unplaced: 2 }), state: READY });
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    await waitFor(() => expect(evRow(1)).toBeInTheDocument());
    const cells = (r: HTMLElement): string[] => within(r).getAllByRole("gridcell").map((c) => c.textContent ?? "");
    // Placée : source « manifeste » et sa ligne, instant, segment où elle tombe.
    expect(evRow(0)).toHaveAttribute("data-source", "manifest");
    expect(within(evRow(0)).getByTestId("seg-event-manifest")).toHaveTextContent("manifeste");
    expect(evRow(0)).toHaveTextContent("ligne 16");
    expect(cells(evRow(0))[2]).toMatch(/00:00:18/);
    expect(cells(evRow(0))[3]).toBe("3");
    // Non placée : gardée dans la liste, marquée « non placé », sans segment ; Entrée le dit.
    expect(evRow(1)).toHaveAttribute("data-source", "manifest");
    expect(evRow(1)).toHaveAttribute("data-kind", "hls_cue");
    expect(evRow(1)).toHaveTextContent("ligne 21");
    expect(cells(evRow(1))[2]).toBe("non placé");
    expect(cells(evRow(1))[3]).toBe("—");
    const grid = screen.getByTestId("ev-table");
    fireEvent.keyDown(grid, { key: "Home" });
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(await screen.findByTestId("ev-notice")).toHaveTextContent("Aucune image indexée");
  });

  test("6 000 events scrolled to the end and back: a bounded number of reads, never a loop", async () => {
    covers("UI.SEG.TAB.01");
    const transport = engine({ events: 6000 });
    renderWithApp(<SegmentsView />, { transport, state: READY });
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    await waitFor(() => expect(evRow(0)).toBeInTheDocument());
    const reads = (): number => transport.calls.filter((c) => c.method === "events").length;
    const visit = async (row: number): Promise<void> => {
      scrollTo("ev-table-scroller", row * 22);
      await waitFor(() => expect(evRow(row)).not.toHaveAttribute("aria-busy"));
    };
    for (let row = 200; row < 6000; row += 200) await visit(row);
    await visit(5990);
    for (let row = 5800; row >= 0; row -= 200) await visit(row);
    const settled = reads();
    // Aller : 30 pages ; retour : les pages évincées (24 gardées au plus) relues une fois chacune.
    expect(settled).toBeLessThanOrEqual(30 + 30);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(reads()).toBe(settled);
    expect(evRow(0)).not.toHaveAttribute("aria-busy");
    // 60 visites de page : 1,2 s seul, plus de 5 s dans la passe complète sur la machine chargée.
    // Le critère est le nombre de lectures, pas la durée ; un dépassement laissait le test tourner
    // sous les suivants, qui échouaient à leur tour.
  }, 20_000);

  test("an event from the manifest goes to the first picture of its segment", async () => {
    covers("UI.SEG.TAB.01");
    const transport = engine();
    const { store } = renderWithApp(<SegmentsView />, { transport, state: READY });
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    await waitFor(() => expect(evRow(0)).toBeInTheDocument());
    const grid = screen.getByTestId("ev-table");
    fireEvent.keyDown(grid, { key: "Home" });
    fireEvent.keyDown(grid, { key: "Enter" });
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(3 * 150 + 2));
    expect(segmentCalls(transport)).toContainEqual({ session: 1, from: 3, count: 1 });
  });
});

describe("alignment sub-tab", () => {
  test("« Alignement des segments »: one strip per variant, the base marked, the out-of-tolerance cell red with its offset", async () => {
    covers("UI.SEG.TAB.01", "HLS.CHECK.07");
    renderWithApp(<SegmentsView />, { transport: engine(), state: READY });
    const sub = screen.getByTestId("seg-sub-alignment");
    expect(sub).toHaveTextContent("Alignement des segments");
    // Clavier : Fin depuis Segments mène à Alignement, focus compris.
    act(() => screen.getByTestId("seg-sub-segments").focus());
    fireEvent.keyDown(screen.getByTestId("seg-sub-segments"), { key: "End" });
    expect(sub).toHaveAttribute("aria-selected", "true");
    expect(sub).toHaveFocus();
    const tracks = await screen.findAllByTestId("al-track");
    expect(tracks.map((t) => t.dataset["variant"])).toEqual(["0", "1", "2"]);
    expect(within(tracks[0] as HTMLElement).getByTestId("al-base-mark")).toHaveTextContent("base");
    expect(within(tracks[1] as HTMLElement).queryByTestId("al-base-mark")).toBeNull();
    expect(screen.getByTestId("al-base")).toHaveTextContent("1080p");
    const out = screen.getAllByTestId("al-cell").filter((c) => c.dataset["out"] === "true");
    expect(out).toHaveLength(1);
    expect(out[0]).toHaveAttribute("data-variant", "1");
    expect(out[0]).toHaveAttribute("data-seq", "418");
    expect(out[0]).toHaveClass("al-out");
    expect(out[0]).toHaveAttribute("data-tip", expect.stringContaining("+40\u00a0ms par rapport à la variante de base (1080p)") as string);
    expect(screen.getByTestId("al-summary")).toHaveTextContent("1 décalage hors tolérance");
    // Variante injoignable : sans frise, dite.
    expect(screen.getByTestId("al-other")).toHaveTextContent("360p — playlist injoignable");
  });

  test("the count and LEDs come from the engine's totals, and the pager keeps the focus at its ends", async () => {
    covers("UI.SEG.TAB.01", "HLS.CHECK.07");
    // 450 séquences sans décalage sur les pages lues ; le moteur compte 1 segment hors tolérance (720p).
    renderWithApp(<SegmentsView />, { transport: engine({ alignmentTotal: 450 }), state: READY });
    fireEvent.click(screen.getByTestId("seg-sub-alignment"));
    await screen.findAllByTestId("al-track");
    await waitFor(() => expect(screen.getByTestId("al-summary")).toHaveTextContent("1 décalage hors tolérance"));
    const max = screen.getAllByTestId("al-max");
    expect(max[1]).toHaveTextContent("1 hors tolérance, sur une autre page");
    expect(max[1]).toHaveClass("al-max-out");
    expect(max[2]).toHaveTextContent("aligné");
    const next = screen.getByTestId("al-next");
    const prev = screen.getByTestId("al-prev");
    expect(prev).toHaveAttribute("aria-disabled", "true");
    act(() => next.focus());
    fireEvent.click(next);
    fireEvent.click(next);
    await waitFor(() => expect(screen.getByTestId("al-next")).toHaveAttribute("aria-disabled", "true"));
    expect(screen.getByTestId("al-next")).toHaveFocus();
    fireEvent.click(screen.getByTestId("al-next"));
    expect(screen.getByTestId("al-next")).toHaveFocus();
  });
});

describe("MP4 event source", () => {
  test("an emsg says emsg and an emib its track, never a PID; their kinds keep their box names", () => {
    covers("MP4.EVENT.01", "MP4.EVENT.02");
    const emsg = { ...event(1), kind: "emsg" as const, source: { type: "bytes" as const, offset: 900, track: 0 }, timescale: 1000 };
    const emib = { ...event(2), kind: "emib" as const, source: { type: "bytes" as const, offset: 1200, track: 2 }, timescale: 90000 };
    // fMP4 hors variante : aucun segment, « fragment ».
    const loose = { ...emib, segment: null };
    renderWithApp(
      <>
        <span data-testid="s-emsg">
          <EventSource e={emsg} upper />
        </span>
        <span data-testid="s-emib">
          <EventSource e={emib} upper />
        </span>
        <span data-testid="s-id3">
          <EventSource e={event(3)} upper />
        </span>
        <span data-testid="s-loose">
          <EventSource e={loose} upper />
        </span>
        <span data-testid="s-loose-emsg">
          <EventSource e={{ ...emsg, segment: null }} upper />
        </span>
      </>,
    );
    expect(screen.getByTestId("s-emsg")).toHaveTextContent("segment · emsg");
    expect(screen.getByTestId("s-emib")).toHaveTextContent("segment · piste 2");
    expect(screen.getByTestId("s-id3")).toHaveTextContent("PID");
    expect(screen.getByTestId("s-loose")).toHaveTextContent("fragment · piste 2");
    expect(screen.getByTestId("s-loose-emsg")).toHaveTextContent("fragment · emsg");
    expect([EVENT_KIND_NAME.emsg, EVENT_KIND_NAME.emib]).toEqual(["emsg", "emib"]);
  });

  test("an fMP4 segment's detail is its box tree, without toolbar: selecting segment 3 shows styp › emsg › moof › mfhd, traf › tfhd, tfdt, trun › mdat", async () => {
    covers("UI.BOX.01");
    const transport = engine()
      .on("segment_detail", (r) => ({ type: "ready", session: r.session, value: { index: r.segment, psi: [], events: [], boxes: segmentTop() } }))
      .on("boxes", (r) => ({ type: "ready", session: r.session, value: r.path.join("/") === "2" ? moofChildren() : trafChildren() }));
    renderWithApp(<SegmentsView />, { transport, state: READY });
    await waitFor(() => expect(segRow(3)).toBeInTheDocument());
    fireEvent.click(segRow(3));
    const detail = screen.getByTestId("seg-detail");
    await waitFor(() => expect(within(detail).getAllByTestId("box-row").map((r) => r.dataset["kind"])).toEqual(["styp", "emsg", "moof", "mdat"]));
    expect(within(detail).queryByRole("toolbar")).toBeNull();
    expect(within(detail).queryByTestId("seg-packets")).toBeNull();
    const rowOf = (kind: string): HTMLElement => within(detail).getAllByTestId("box-row").find((r) => r.dataset["kind"] === kind) as HTMLElement;
    expect(within(rowOf("mdat")).getByTestId("box-offset")).toHaveTextContent("0x0005BD");
    fireEvent.click(within(rowOf("moof")).getByTestId("box-caret"));
    await waitFor(() => expect(rowOf("traf")).toBeDefined());
    fireEvent.click(within(rowOf("traf")).getByTestId("box-caret"));
    await waitFor(() =>
      expect(within(detail).getAllByTestId("box-row").map((r) => r.dataset["kind"])).toEqual(["styp", "emsg", "moof", "mfhd", "traf", "tfhd", "tfdt", "trun", "mdat"]),
    );
    const asked = transport.calls.filter((c) => c.method === "boxes").map((c) => c.request as { scope: unknown; path: number[] });
    expect(asked).toEqual([
      expect.objectContaining({ scope: { type: "segment", index: 3 }, path: [2] }),
      expect.objectContaining({ scope: { type: "segment", index: 3 }, path: [2, 1] }),
    ]);
  });
});

describe("fragment timeline band", () => {
  const blocks = (): FragmentBlock[] =>
    Array.from({ length: 8 }, (_, i) => ({
      segment: i,
      fragment: i,
      track: 1,
      tfdt_s: i * 6 + (i >= 4 ? 0.04 : 0),
      duration_s: 6,
      rap: true,
      emsg: 0,
      sidx: false,
      gap_s: i === 0 ? null : i === 4 ? 0.04 : 0,
      reconstructed: false,
    }));
  const withTimeline = (): FakeTransport =>
    engine({ segments: 8 }).on("fragment_timeline", (r) => ({ type: "ready", session: r.session, value: { blocks: blocks(), aggregates: [] } }));

  test("an fMP4 variant shows the fragment timeline above the table; a click selects the segment's row", async () => {
    const transport = withTimeline();
    renderWithApp(<SegmentsView root={syntheticCmafTree().root} />, { transport, state: READY });
    await waitFor(() => expect(screen.getAllByTestId("ft-frag")).toHaveLength(8));
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    const band = screen.getByTestId("frag-timeline");
    // Au-dessus de la table.
    expect(band.compareDocumentPosition(screen.getByTestId("seg-table")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(screen.getAllByTestId("ft-frag")[5] as HTMLElement);
    await waitFor(() => expect(segRow(5)).toHaveAttribute("aria-selected", "true"));
    const lit = (): (string | undefined)[] => screen.getAllByTestId("ft-frag").filter((f) => f.classList.contains("ft-frag--sel")).map((f) => f.dataset["segment"]);
    expect(lit()).toEqual(["5"]);
    // Une autre ligne choisie dans la table : la frise la suit.
    fireEvent.click(segRow(2));
    await waitFor(() => expect(lit()).toEqual(["2"]));
    // Sous-onglet Événements : pas de frise.
    fireEvent.click(screen.getByTestId("seg-sub-events"));
    expect(screen.queryByTestId("frag-timeline")).toBeNull();
  });

  test("double-click on a segment of a CMAF variant goes to its first picture too", async () => {
    covers("SEG.TABLE.03");
    const transport = withTimeline();
    const { store } = renderWithApp(<SegmentsView root={syntheticCmafTree().root} />, { transport, state: READY });
    await waitFor(() => expect(segRow(2)).toBeInTheDocument());
    fireEvent.doubleClick(segRow(2));
    await waitFor(() => expect(store.getState().current).toEqual({ video: SYNTHETIC_VIDEO, presIdx: 302 }));
  });

  test("a local fMP4 has no Alignment subtab, no origin legend, and an empty detail about its boxes", async () => {
    covers("UI.SEG.TAB.01");
    const transport = withTimeline();
    const { unmount } = renderWithApp(<SegmentsView root={syntheticMp4Tree({ kind: "fragmented", fragments: 8 }).root} />, { transport, state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    expect(screen.queryByTestId("seg-sub-alignment")).toBeNull();
    expect(screen.getByTestId("seg-sub-segments")).toBeInTheDocument();
    expect(screen.getByTestId("seg-sub-events")).toBeInTheDocument();
    expect(screen.queryByTestId("seg-legend")).toBeNull();
    expect(screen.getByTestId("seg-detail")).toHaveTextContent("Choisissez un fragment pour voir ses boîtes et ses événements");
    unmount();
    // Variante : les trois sous-onglets et la légende.
    renderWithApp(<SegmentsView root={syntheticCmafTree().root} />, { transport: withTimeline(), state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    expect(screen.getByTestId("seg-sub-alignment")).toBeInTheDocument();
    expect(screen.getByTestId("seg-legend")).toBeInTheDocument();
  });

  test("the timeline folds and stays folded; no timeline for a TS variant", async () => {
    const transport = withTimeline();
    const { store, unmount } = renderWithApp(<SegmentsView root={syntheticMp4Tree({ kind: "fragmented", fragments: 8 }).root} />, { transport, state: READY });
    await waitFor(() => expect(screen.getAllByTestId("ft-frag")).toHaveLength(8));
    fireEvent.click(screen.getByRole("button", { name: "Replier la frise" }));
    await waitFor(() => expect(screen.queryAllByTestId("ft-frag")).toHaveLength(0));
    expect(store.getState().prefs.timelineFolded).toBe(true);
    unmount();
    const ts = withTimeline();
    renderWithApp(<SegmentsView />, { transport: ts, state: READY });
    await waitFor(() => expect(segRow(0)).toBeInTheDocument());
    expect(screen.queryByTestId("frag-timeline")).toBeNull();
    expect(ts.calls.filter((c) => c.method === "fragment_timeline")).toHaveLength(0);
  });
});
