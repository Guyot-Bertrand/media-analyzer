import { fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { covers } from "../../test/covers";
import { renderWithApp } from "../../test/render";
import { PositionBar } from "./PositionBar";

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
      markerTip={(seq, count) => `message ${seq} (${count})`}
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
    expect(marker.style.left).toBe("25%");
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
