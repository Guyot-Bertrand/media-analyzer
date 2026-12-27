import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import { Tooltip } from "./Tooltip";

function renderTip(shortcut?: string) {
  return render(
    <I18nProvider locale="fr">
      <Tooltip content="Afficher ou masquer le rapport" {...(shortcut === undefined ? {} : { shortcut })}>
        <button type="button">Rapport</button>
      </Tooltip>
    </I18nProvider>,
  );
}

test("tooltip shows its text and shortcut on focus and hover", () => {
  renderTip("Ctrl+2");
  const button = screen.getByRole("button", { name: "Rapport" });
  expect(screen.queryByRole("tooltip")).toBeNull();
  // Le texte de l'infobulle est porté par l'élément, même fermée (tests, technologies d'assistance).
  expect(button).toHaveAttribute("data-tip", "Afficher ou masquer le rapport");
  act(() => button.focus());
  const tip = screen.getByRole("tooltip");
  expect(tip).toHaveTextContent("Afficher ou masquer le rapport");
  expect(tip).toHaveTextContent("Ctrl+2");
  expect(button).toHaveAttribute("aria-describedby", tip.id);
  act(() => button.blur());
  expect(screen.queryByRole("tooltip")).toBeNull();
  fireEvent.mouseEnter(button);
  expect(screen.getByRole("tooltip")).toBeInTheDocument();
  fireEvent.mouseLeave(button);
  expect(screen.queryByRole("tooltip")).toBeNull();
});

test("tooltip closes on escape and localizes the shift key", () => {
  renderTip("Ctrl+Shift+O");
  const button = screen.getByRole("button", { name: "Rapport" });
  act(() => button.focus());
  expect(screen.getByRole("tooltip")).toHaveTextContent("Ctrl+Maj+O");
  fireEvent.keyDown(button, { key: "Escape" });
  expect(screen.queryByRole("tooltip")).toBeNull();
});

test("tooltip keeps the handlers of its child", () => {
  let focused = 0;
  render(
    <I18nProvider locale="fr">
      <Tooltip content="Texte">
        <button type="button" onFocus={() => (focused += 1)}>
          B
        </button>
      </Tooltip>
    </I18nProvider>,
  );
  act(() => screen.getByRole("button").focus());
  expect(focused).toBe(1);
  expect(screen.getByRole("tooltip")).toHaveTextContent("Texte");
});

test("only one tooltip shows at a time", () => {
  render(
    <I18nProvider locale="fr">
      <Tooltip content="Premier">
        <button type="button">A</button>
      </Tooltip>
      <Tooltip content="Second">
        <button type="button">B</button>
      </Tooltip>
    </I18nProvider>,
  );
  act(() => screen.getByRole("button", { name: "A" }).focus());
  fireEvent.mouseEnter(screen.getByRole("button", { name: "B" }));
  expect(screen.getAllByRole("tooltip")).toHaveLength(1);
  expect(screen.getByRole("tooltip")).toHaveTextContent("Second");
});

test("a keyboard focus tooltip stays open after the pointer leaves", () => {
  renderTip();
  const button = screen.getByRole("button", { name: "Rapport" });
  act(() => button.focus());
  expect(screen.getByRole("tooltip")).toBeInTheDocument();
  fireEvent.mouseEnter(button);
  fireEvent.mouseLeave(button);
  // Toujours focalisé (clavier) : l'infobulle de focus reste.
  expect(screen.getByRole("tooltip")).toBeInTheDocument();
  act(() => button.blur());
  expect(screen.queryByRole("tooltip")).toBeNull();
});

test("a focus given by a click closes with the pointer", () => {
  renderTip();
  const button = screen.getByRole("button", { name: "Rapport" });
  fireEvent.mouseEnter(button);
  fireEvent.mouseDown(button);
  act(() => button.focus());
  fireEvent.mouseLeave(button);
  expect(screen.queryByRole("tooltip")).toBeNull();
});

test("an end side tooltip opens beside its element, not over the next one", () => {
  render(
    <I18nProvider locale="fr">
      <Tooltip content="Flèches haut et bas : changer de section" side="end">
        <button type="button">Affichage</button>
      </Tooltip>
    </I18nProvider>,
  );
  const button = screen.getByRole("button", { name: "Affichage" });
  // Onglet d'une liste verticale (réglages) : 180 × 32 px à (20, 100).
  button.getBoundingClientRect = () => new DOMRect(20, 100, 180, 32);
  act(() => button.focus());
  const tip = screen.getByRole("tooltip");
  // À droite de l'élément (écart de 6 px), à sa hauteur : l'onglet suivant (sous lui) reste visible.
  expect(tip.style.left).toBe("206px");
  expect(tip.style.top).toBe("100px");
});

function endTip(rect: DOMRect): HTMLElement {
  render(
    <I18nProvider locale="fr">
      <Tooltip content="Flèches haut et bas : changer de section" side="end">
        <button type="button">Vidéo</button>
      </Tooltip>
    </I18nProvider>,
  );
  const button = screen.getByRole("button", { name: "Vidéo" });
  button.getBoundingClientRect = () => rect;
  act(() => button.focus());
  return screen.getByRole("tooltip");
}

test("an end side tooltip near the bottom of the window opens upward from its element", () => {
  // Fenêtre de jsdom : 1024 × 768. Élément de 32 px dont le haut est à 40 px du bas.
  const tip = endTip(new DOMRect(20, 728, 180, 32));
  expect(tip.style.left).toBe("206px");
  expect(tip.style.top).toBe("");
  expect(tip.style.bottom).toBe("8px");
});

test("an end side tooltip without room on the right falls back below its element", () => {
  // Bord droit à 900 px : 900 + 6 + 300 + 6 > 1024.
  const tip = endTip(new DOMRect(700, 100, 200, 32));
  expect(tip.style.top).toBe("138px");
  // Bord gauche borné comme une infobulle `below` (1024 − 300 − 6 = 718) : 700 reste.
  expect(tip.style.left).toBe("700px");
});

describe("a tall tooltip is never cut", () => {
  afterEach(() => vi.restoreAllMocks());

  function tall(rect: DOMRect, height: number, side: "below" | "end" = "below"): { top: number; bottom: number } {
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(height);
    render(
      <I18nProvider locale="fr">
        <Tooltip content="Ligne" side={side}>
          <button type="button">Taille</button>
        </Tooltip>
      </I18nProvider>,
    );
    const button = screen.getByRole("button", { name: "Taille" });
    button.getBoundingClientRect = () => rect;
    act(() => button.focus());
    const { style } = screen.getByRole("tooltip");
    // Fenêtre de jsdom : 768 px de haut.
    const top = style.top === "" ? 768 - parseFloat(style.bottom) - height : parseFloat(style.top);
    return { top, bottom: top + height };
  }

  test("it opens above when it does not fit below", () => {
    // Bas de ligne à 640 px : 72 px y tiennent, pas 145.
    expect(tall(new DOMRect(20, 616, 600, 24), 145)).toEqual({ top: 465, bottom: 610 });
  });

  test("it stays in the window when it fits on neither side", () => {
    const box = tall(new DOMRect(20, 300, 600, 24), 500);
    expect(box.top).toBeGreaterThanOrEqual(0);
    expect(box.bottom).toBeLessThanOrEqual(768);
  });

  test("beside its element too", () => {
    const box = tall(new DOMRect(20, 640, 180, 32), 200, "end");
    expect(box).toEqual({ top: 472, bottom: 672 });
  });
});
