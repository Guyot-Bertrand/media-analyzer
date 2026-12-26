// Bandeau segment de la vue Transport (UI.SEG.TRANSPORT.01) : champs du segment de l'image courante,
// segment précédent et suivant (boutons, Page préc. / Page suiv.), URI copiée entière ;
// absent pour un fichier qui n'est pas une variante.
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { FrameData } from "@contract";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { syntheticFrameData } from "../../test/fixtures/syntheticData";
import { SYNTHETIC_VIDEO, syntheticReadySession, syntheticStructure } from "../../test/fixtures/syntheticEngine";
import { syntheticNavEngine } from "../../test/fixtures/syntheticNav";
import { syntheticSegment } from "../../test/fixtures/syntheticOtt";
import { syntheticDashboard, syntheticHistogram, syntheticPcr } from "../../test/fixtures/syntheticTransport";
import { renderWithApp } from "../../test/render";
import { TransportView } from "./TransportView";

/** Texte rendu, espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null | undefined): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** 5 segments de 5 images (25 images de la piste synthétique) ; le segment 2 est absent (404). */
const SEGMENTS = Array.from({ length: 5 }, (_, i) =>
  i === 2 ? syntheticSegment(i, { state: "missing", error: "404", first_frame: null }) : syntheticSegment(i, { first_frame: i * 5 }),
);

function engine(ott = true) {
  const nav = syntheticNavEngine();
  nav.transport
    .on("tr_dashboard", (r) => ({ type: "ready", session: r.session, value: syntheticDashboard("complete") }))
    .on("tr_histogram", (r) => ({ type: "ready", session: r.session, value: syntheticHistogram(r.indicator, r.points) }))
    .on("pcr_info", (r) => ({ type: "ready", session: r.session, value: syntheticPcr(r.pid) }))
    .on("frame_data", (r) => {
      const fd: FrameData = syntheticFrameData(r.decode_idx, r.video);
      const seg = SEGMENTS[Math.floor(r.decode_idx / 5)];
      const segment = ott && seg !== undefined ? { segment: { index: seg.index, seq: seg.seq, uri: seg.uri } } : {};
      return { type: "ready", session: r.session, value: { ...fd, ...segment } };
    })
    // Contrat réel : `from` est le rang (à partir de 0) de la première ligne rendue.
    .on("segments", (r) => ({ type: "ready", session: r.session, value: { total: SEGMENTS.length, rows: SEGMENTS.slice(r.from, r.from + r.count) } }));
  return nav.transport;
}

function renderView(transport = engine(), presIdx = 7) {
  return renderWithApp(<TransportView root={syntheticStructure().root} />, {
    transport,
    state: {
      sessionId: 1,
      session: syntheticReadySession(1),
      selection: { video: SYNTHETIC_VIDEO, pid: SYNTHETIC_VIDEO },
      current: { video: SYNTHETIC_VIDEO, presIdx },
      published: [{ video: SYNTHETIC_VIDEO, published: 25 }],
      index: { bytes_done: 1, bytes_total: 1, complete: true, cancelled: false },
    },
  });
}

const field = (key: string): string => plain(screen.getByTestId(`tr-seg-${key}`).textContent);

describe("transport segment banner", () => {
  let writeText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  });
  afterEach(() => vi.restoreAllMocks());

  test("a variant shows index, first picture, start, duration, URI and origin of the current segment", async () => {
    covers("UI.SEG.TRANSPORT.01");
    renderView();
    await waitFor(() => expect(field("index")).toBe("Index1 / 5"));
    const banner = screen.getByRole("group", { name: "Segment" });
    expect(field("first")).toBe("1re image5");
    expect(field("start")).toBe("Début00:00:06.000");
    expect(field("duration")).toBe("Durée6,000 s");
    expect(screen.getByTestId("tr-seg-origin")).toHaveAttribute("data-origin", "listed");
    // URI : nom du fichier montré, URL entière copiée et en infobulle, identifiants compris.
    expect(within(banner).getByTestId("tr-seg-uri")).toHaveTextContent("seg_401.ts");
    fireEvent.click(screen.getByTestId("tr-seg-uri"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith("https://user:secret@cdn.example/live/1080p/seg_401.ts"));
    expect(screen.getByTestId("tr-seg-uri").getAttribute("data-tip")).toContain("https://user:secret@cdn.example/live/1080p/seg_401.ts");
    // Les indicateurs TR 101 290 restent ceux du TS.
    expect(await screen.findAllByTestId("tr-row")).not.toHaveLength(0);
  });

  test("a segment of a SegmentTemplate is « calculé »", async () => {
    covers("UI.SEG.TRANSPORT.01", "UI.DASH.SEG.01");
    const transport = engine().on("segments", (r) => ({
      type: "ready",
      session: r.session,
      value: { total: 5, rows: SEGMENTS.slice(r.from, r.from + r.count).map((s) => ({ ...s, origin: "computed" as const, period: 0, number: s.index + 1 })) },
    }));
    renderView(transport);
    await waitFor(() => expect(screen.getByTestId("tr-seg-origin")).toHaveAttribute("data-origin", "computed"));
    expect(field("origin")).toBe("Ccalculé");
    expect(screen.getByTestId("tr-seg-origin").getAttribute("data-tip")).toContain("SegmentTemplate");
  });

  test("Page Down and Page Up change segment, skipping a segment without picture; buttons too", async () => {
    covers("UI.SEG.TRANSPORT.01");
    const { store } = renderView();
    await waitFor(() => expect(field("index")).toBe("Index1 / 5"));
    // Segment 2 absent : Page suiv. mène à la 1re image du segment 3.
    fireEvent.keyDown(window, { key: "PageDown" });
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(15));
    await waitFor(() => expect(field("index")).toBe("Index3 / 5"));
    fireEvent.keyDown(window, { key: "PageUp" });
    await waitFor(() => expect(store.getState().current?.presIdx).toBe(5));
    await waitFor(() => expect(field("index")).toBe("Index1 / 5"));
    // Boutons : précédent mène au segment 0, puis il est inactif (jamais `disabled`, le focus reste).
    const prev = screen.getByTestId("tr-seg-prev");
    prev.focus();
    fireEvent.click(prev);
    await waitFor(() => expect(field("index")).toBe("Index0 / 5"));
    expect(prev).toHaveAttribute("aria-disabled", "true");
    expect(prev).not.toHaveAttribute("disabled");
    expect(prev).toHaveFocus();
    const calls = (): number => store.getState().current?.presIdx ?? -1;
    fireEvent.click(prev);
    expect(calls()).toBe(0);
    fireEvent.click(screen.getByTestId("tr-seg-next"));
    await waitFor(() => expect(field("index")).toBe("Index1 / 5"));
  });

  test("a file that is not a variant has no segment banner", async () => {
    covers("UI.SEG.TRANSPORT.01");
    const transport = engine(false);
    renderView(transport);
    await screen.findAllByTestId("tr-row");
    await waitFor(() => expect(transport.calls.some((c) => c.method === "frame_data")).toBe(true));
    expect(screen.queryByTestId("tr-seg")).toBeNull();
    expect(within(screen.getByTestId("transport-view")).queryByRole("group", { name: "Segment" })).toBeNull();
  });
});
