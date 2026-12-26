// Barre de position d'une variante OTT (UI.SEG.MARKS.01, HLS.RECON.07) : zones reconstituées
// teintées, N − 1 limites de segment en un tracé borné, un losange par case d'événements, clics et
// clavier ; tenue à 1 800 segments et des milliers d'événements.
import { fireEvent, screen } from "@testing-library/react";
import type { OttEventBucket } from "@contract";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { PositionBar, type OttMarksView } from "./PositionBar";
import { MARK_BUCKETS } from "./position";

// Rendus des losanges : l'infobulle de chaque losange est rendue avec lui.
const eventRenders = vi.hoisted(() => ({ labels: [] as string[] }));
vi.mock("../Tooltip/Tooltip", async (orig) => {
  const actual = await orig<typeof import("../Tooltip/Tooltip")>();
  return {
    ...actual,
    Tooltip: (props: Parameters<typeof actual.Tooltip>[0]) => {
      const child = props.children as { props: { "data-testid"?: string } };
      if (child.props["data-testid"] === "posbar-event") eventRenders.labels.push(props.content);
      return actual.Tooltip(props);
    },
  };
});

/** Variante de `n` segments égaux, zones reconstituées données, événements donnés. */
function marks(n: number, events: OttEventBucket[], reconstructed: [number, number][] = []): OttMarksView {
  return { boundaries: Array.from({ length: n - 1 }, (_, i) => (i + 1) / n), events, reconstructed };
}

const bucket = (fraction: number, seq: number, count = 1, manifest = false): OttEventBucket => ({ fraction, seq, count, manifest });

function renderBar(m: OttMarksView, cursor = 0.5) {
  const onFrame = vi.fn();
  const onEvent = vi.fn();
  const onSegment = vi.fn();
  const view = (c: number, next: OttMarksView = m) => (
    <PositionBar
      indexedFraction={1}
      indexing={false}
      total={1000}
      presIdx={500}
      markers={[{ fraction: 0.5, severity: "error", count: 1, errors: 1, seq: 9 }]}
      markerLabels={new Map([[9, "message 9"]])}
      markersNote={null}
      cursorFraction={c}
      onFrame={onFrame}
      onMarker={vi.fn()}
      ottMarks={next}
      onEvent={onEvent}
      onSegment={onSegment}
    />
  );
  const r = renderWithApp(view(cursor));
  return { onFrame, onEvent, onSegment, rerender: (c: number, next?: OttMarksView) => r.rerender(view(c, next)) };
}

describe("OTT position bar", () => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(DOMRect.fromRect({ x: 0, y: 0, width: 1000, height: 14 }));
  });
  afterEach(() => vi.restoreAllMocks());

  test("each reconstructed zone is tinted, under the report markers", () => {
    covers("HLS.RECON.07", "UI.SEG.MARKS.01");
    renderBar(marks(10, [], [[0, 0.3], [0.9, 1]]));
    const zones = screen.getAllByTestId("posbar-recon");
    expect(zones.map((z) => [z.style.left, z.style.width])).toEqual([
      ["0%", "30%"],
      ["90%", "10%"],
    ]);
    // Teinte « reconstitué » (style d'origine), jamais une couleur d'état.
    expect(zones.every((z) => z.className === "posbar-recon")).toBe(true);
    // Sous les repères du rapport : la couche des segments les précède.
    const layer = zones[0]?.parentElement as HTMLElement;
    const markers = screen.getByTestId("posbar-markers");
    expect(layer.compareDocumentPosition(markers) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByTestId("posbar").getAttribute("data-tip")).toContain("segments reconstitués");
  });

  test("N−1 boundaries, one diamond per event case; clicks lead to the event and to the segment start", () => {
    covers("UI.SEG.MARKS.01");
    const { onEvent, onSegment, onFrame } = renderBar(marks(10, [bucket(0.15, 3), bucket(0.62, 7, 4, true)]));
    // 10 segments : 9 limites, chacune tracée.
    const bounds = screen.getByTestId("posbar-bounds");
    expect(bounds).toHaveAttribute("data-count", "9");
    expect(bounds.querySelector("path")?.getAttribute("d")?.match(/M/g)).toHaveLength(9);
    // Un losange par case, au-dessus de la barre, avec son texte.
    const diamonds = screen.getAllByTestId("posbar-event");
    expect(diamonds.map((d) => d.style.left)).toEqual(["15%", "62%"]);
    expect(diamonds[1]).toHaveAttribute("aria-label", expect.stringContaining("4 événements au même endroit, dont du manifeste"));
    expect(screen.getByRole("toolbar", { name: "Événements de la variante" })).toContainElement(diamonds[0] as HTMLElement);
    fireEvent.click(diamonds[1] as HTMLElement);
    expect(onEvent).toHaveBeenCalledWith(7);
    // Clic à 2 px de la 3e limite (30 %) : début du segment 3 ; plus loin, l'image la plus proche.
    fireEvent.click(screen.getByTestId("posbar"), { clientX: 302 });
    expect(onSegment).toHaveBeenCalledWith(3);
    expect(onFrame).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("posbar"), { clientX: 350 });
    expect(onSegment).toHaveBeenCalledTimes(1);
    expect(onFrame).toHaveBeenCalledWith(350);
  });

  test("period_boundary_mark: a Period starts at its own mark, apart from the segment boundaries", () => {
    covers("DASH.PERIOD.01", "UI.SEG.MARKS.01");
    const { onSegment, rerender } = renderBar({ ...marks(11, []), periods: [{ period: 1, fraction: 6 / 11 }] });
    const shown = screen.getAllByTestId("posbar-period");
    expect(shown.map((p) => [p.dataset["period"], p.style.left])).toEqual([["1", "54.545%"]]);
    expect(screen.getByTestId("posbar-bounds")).toHaveAttribute("data-count", "10");
    expect(screen.getByTestId("posbar").getAttribute("data-tip")).toContain("Period");
    // Un clic sur la limite mène au premier segment de la Period.
    fireEvent.click(screen.getByTestId("posbar"), { clientX: 545 });
    expect(onSegment).toHaveBeenCalledWith(6);
    // Une seule Period, ou HLS : ni trait ni phrase.
    rerender(0.5, marks(11, []));
    expect(screen.queryByTestId("posbar-period")).toBeNull();
    expect(screen.getByTestId("posbar").getAttribute("data-tip")).not.toContain("Period");
  });

  test("diamonds have one tab stop and ←, →, Home, End move between them without moving the picture", () => {
    covers("UI.SEG.MARKS.01");
    const { onEvent } = renderBar(marks(4, [bucket(0.1, 1), bucket(0.4, 2), bucket(0.7, 3)]), 0.42);
    const diamonds = (): HTMLElement[] => screen.getAllByTestId("posbar-event");
    // Arrêt : le losange le plus proche du curseur.
    expect(diamonds().map((d) => d.getAttribute("tabindex"))).toEqual(["-1", "0", "-1"]);
    const second = diamonds()[1] as HTMLElement;
    second.focus();
    const right = fireEvent.keyDown(second, { key: "ArrowRight" });
    // Touche gardée par la rangée (la barre de vignettes n'en fait pas un pas d'image).
    expect(right).toBe(false);
    expect(diamonds()[2]).toHaveFocus();
    expect(diamonds().map((d) => d.getAttribute("tabindex"))).toEqual(["-1", "-1", "0"]);
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "Home" });
    expect(diamonds()[0]).toHaveFocus();
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "End" });
    expect(diamonds()[2]).toHaveFocus();
    fireEvent.keyDown(document.activeElement as HTMLElement, { key: "ArrowLeft" });
    expect(diamonds()[1]).toHaveFocus();
    // Entrée : bouton natif ; le clic va au premier événement de la case.
    fireEvent.click(document.activeElement as HTMLElement);
    expect(onEvent).toHaveBeenCalledWith(2);
  });

  test("1 800 segments and thousands of events: bounded drawing, a cursor step renders no diamond again", () => {
    covers("UI.SEG.MARKS.01");
    // 1 800 segments ; 9 000 événements regroupés par le moteur dans au plus MARK_BUCKETS cases.
    const events = Array.from({ length: MARK_BUCKETS }, (_, k) => bucket(k / MARK_BUCKETS, k * 4 + 1, 4 + (k % 3)));
    const m = marks(1800, events, [[0, 0.5]]);
    const started = performance.now();
    const { rerender } = renderBar(m, 0.25);
    expect(performance.now() - started).toBeLessThan(5000);
    const bounds = screen.getByTestId("posbar-bounds");
    expect(bounds).toHaveAttribute("data-count", "1799");
    // Une case de tracé par 1/2000 de barre au plus : 1 799 limites distinctes, toutes tracées.
    expect(Number(bounds.getAttribute("data-drawn"))).toBeLessThanOrEqual(MARK_BUCKETS);
    expect(screen.getAllByTestId("posbar-event")).toHaveLength(MARK_BUCKETS);
    // Le curseur avance sans changer de losange le plus proche : aucun losange rendu à nouveau.
    eventRenders.labels.length = 0;
    rerender(0.25001);
    expect(eventRenders.labels).toEqual([]);
    // Arrêt déplacé : l'ancien et le nouveau seulement.
    rerender(0.5);
    expect(eventRenders.labels).toHaveLength(2);
    // Relecture d'`ott_marks` (nouveaux objets, mêmes cases) : aucun losange rendu à nouveau.
    eventRenders.labels.length = 0;
    rerender(0.5, { ...m, events: m.events.map((b) => ({ ...b })) });
    expect(eventRenders.labels).toEqual([]);
    // Une case changée : elle seule.
    rerender(0.5, { ...m, events: m.events.map((b, k) => (k === 10 ? { ...b, count: 99 } : { ...b })) });
    expect(eventRenders.labels).toHaveLength(1);
    expect(screen.getAllByTestId("posbar-recon")).toHaveLength(1);
  });

  test("a non-OTT bar has neither diamonds, boundaries nor tinted zones", () => {
    covers("UI.SEG.MARKS.01");
    renderWithApp(
      <PositionBar indexedFraction={1} indexing={false} total={10} presIdx={2} markers={[]} markerLabels={new Map()} markersNote={null} onFrame={vi.fn()} onMarker={vi.fn()} />,
    );
    expect(screen.queryByTestId("posbar-events")).toBeNull();
    expect(screen.queryByTestId("posbar-bounds")).toBeNull();
    expect(screen.queryByTestId("posbar-recon")).toBeNull();
  });
});
