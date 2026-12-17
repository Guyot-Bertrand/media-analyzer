import { fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { PositionBar } from "./PositionBar";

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

function renderBar(o: { indexedFraction: number; indexing: boolean; note?: string; cursorFraction?: number }) {
  const onFrame = vi.fn();
  const onMarker = vi.fn();
  renderWithApp(
    <PositionBar
      indexedFraction={o.indexedFraction}
      indexing={o.indexing}
      total={65}
      presIdx={32}
      markers={[
        { fraction: 0.25, severity: "error", count: 2, errors: 1, seq: 11 },
        { fraction: 0.3, severity: "warning", count: 1, errors: 0, seq: 12 },
      ]}
      markerLabels={new Map([[11, "message 11 (2)"], [12, "message 12 (1)"]])}
      markersNote={o.note ?? null}
      {...(o.cursorFraction === undefined ? {} : { cursorFraction: o.cursorFraction })}
      onFrame={onFrame}
      onMarker={onMarker}
    />,
  );
  return { onFrame, onMarker, bar: screen.getByTestId("posbar") };
}

describe("position bar", () => {
  beforeEach(() => {
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
      DOMRect.fromRect({ x: 0, y: 0, width: 1000, height: 14 }),
    );
  });
  afterEach(() => vi.restoreAllMocks());

  test("unindexed part of the position bar is hatched and not clickable", () => {
    covers("NAV.BAR.02");
    // bytes_done / bytes_total = 0,64 : 36 % de la barre hachurés.
    const { onFrame, bar } = renderBar({ indexedFraction: 0.64, indexing: true });
    const hatched = screen.getByTestId("posbar-unindexed");
    expect(hatched.style.left).toBe("64%");
    expect(hatched.style.right).toBe("0px");
    expect(bar.getAttribute("data-tip")).toContain("Partie hachurée");
    // Clic dans la partie hachurée : aucune image demandée.
    fireEvent.click(hatched, { clientX: 800 });
    fireEvent.click(bar, { clientX: 999 });
    expect(onFrame).not.toHaveBeenCalled();
    // Clic dans la partie indexée : image la plus proche du point (65 images sur 640 px).
    fireEvent.click(bar, { clientX: 320 });
    expect(onFrame).toHaveBeenCalledWith(32);
    // Curseur de l'image courante dans la partie indexée.
    expect(screen.getByTestId("posbar-cursor").style.left).toBe("32%");
  });

  test("a complete index leaves no hatching and markers keep their own click", () => {
    const { onFrame, onMarker } = renderBar({ indexedFraction: 1, indexing: false });
    expect(screen.queryByTestId("posbar-unindexed")).toBeNull();
    const marker = screen.getAllByTestId("posbar-marker")[0] as HTMLElement;
    expect(marker.style.marginLeft).toBe("calc(25% - 3px)");
    expect(marker).toHaveAttribute("aria-label", "message 11 (2)");
    fireEvent.click(marker, { clientX: 250 });
    expect(onMarker).toHaveBeenCalledWith(11);
    expect(onFrame).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("posbar"), { clientX: 1000 });
    expect(onFrame).toHaveBeenCalledWith(64);
  });
});

test("cursor follows the frame offset and only the nearest marker is a tab stop", () => {
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    DOMRect.fromRect({ x: 0, y: 0, width: 1000, height: 14 }),
  );
  renderBar({ indexedFraction: 1, indexing: false, cursorFraction: 0.29, note: "Repères des 20 000 premiers messages" });
  // Octet de l'image courante (échelle des repères), pas son rang.
  expect(screen.getByTestId("posbar-cursor").style.left).toBe("29%");
  const [first, second] = screen.getAllByTestId("posbar-marker");
  expect(first).toHaveAttribute("tabindex", "-1");
  expect(second).toHaveAttribute("tabindex", "0");
  expect(screen.getByTestId("posbar").getAttribute("data-tip")).toContain("Repères des 20 000 premiers messages");
  vi.restoreAllMocks();
});

describe("position bar markers", () => {
  const markers = [
    { fraction: 0.25, severity: "error" as const, count: 2, errors: 1, seq: 11 },
    { fraction: 0.5, severity: "warning" as const, count: 1, errors: 0, seq: 12 },
    { fraction: 0.8, severity: "warning" as const, count: 1, errors: 0, seq: 13 },
  ];
  const labels = new Map([[11, "message 11"], [12, "message 12"], [13, "message 13"]]);

  test("a step renders again only the markers whose tab stop changes", () => {
    const onFrame = vi.fn();
    const onMarker = vi.fn();
    const bar = (cursor: number, mark = onMarker): React.ReactElement => (
      <PositionBar indexedFraction={1} indexing={false} total={65} presIdx={32} markers={markers} markerLabels={labels} markersNote={null} cursorFraction={cursor} onFrame={onFrame} onMarker={mark} />
    );
    const { rerender } = renderWithApp(bar(0.26));
    markerRenders.labels.length = 0;
    // Le curseur avance, même repère le plus proche : aucun repère rendu à nouveau.
    rerender(bar(0.27));
    expect(markerRenders.labels).toEqual([]);
    expect(screen.getByTestId("posbar-cursor").style.left).toBe("27%");
    // L'arrêt de tabulation passe du premier au dernier repère : eux seuls.
    rerender(bar(0.79));
    expect([...markerRenders.labels].sort()).toEqual(["message 11", "message 13"]);
    expect(screen.getAllByTestId("posbar-marker").map((m) => m.getAttribute("tabindex"))).toEqual(["-1", "-1", "0"]);
    // Une nouvelle fonction `onMarker` n'en rend aucun à nouveau et la dernière est appelée.
    markerRenders.labels.length = 0;
    const latest = vi.fn();
    rerender(bar(0.79, latest));
    expect(markerRenders.labels).toEqual([]);
    fireEvent.click(screen.getAllByTestId("posbar-marker")[1] as HTMLElement);
    expect(latest).toHaveBeenCalledWith(12);
    expect(onMarker).not.toHaveBeenCalled();
  });

  test("a step leaves the marker list alone while the tab stop stays", () => {
    // La liste rendue relit le texte de chaque repère : aucune lecture, liste pas rendue à nouveau.
    const read = vi.fn<(seq: number) => void>();
    class ReadLabels extends Map<number, string> {
      override get(seq: number): string | undefined {
        read(seq);
        return super.get(seq);
      }
    }
    const texts = new ReadLabels(labels);
    const bar = (presIdx: number, cursor: number): React.ReactElement => (
      <PositionBar indexedFraction={1} indexing={false} total={65} presIdx={presIdx} markers={markers} markerLabels={texts} markersNote={null} cursorFraction={cursor} onFrame={vi.fn()} onMarker={vi.fn()} />
    );
    const { rerender } = renderWithApp(bar(16, 0.26));
    expect(read).toHaveBeenCalledTimes(3);
    read.mockClear();
    rerender(bar(17, 0.27));
    expect(read).not.toHaveBeenCalled();
    expect(screen.getByTestId("posbar-cursor").style.left).toBe("27%");
    // Repère le plus proche changé : la liste est rendue une fois.
    rerender(bar(51, 0.79));
    expect(read).toHaveBeenCalledTimes(3);
  });

  test("markers are in their own layer, apart from the cursor", () => {
    // Couche isolée (`contain`) : un déplacement du curseur ne remet pas en page ni ne repeint les repères.
    renderWithApp(
      <PositionBar indexedFraction={1} indexing={false} total={65} presIdx={16} markers={markers} markerLabels={labels} markersNote={null} onFrame={vi.fn()} onMarker={vi.fn()} />,
    );
    const layer = screen.getByTestId("posbar-markers");
    expect(screen.getAllByTestId("posbar-marker").map((m) => m.parentElement)).toEqual([layer, layer, layer]);
    expect(layer).not.toContainElement(screen.getByTestId("posbar-cursor"));
  });
});
