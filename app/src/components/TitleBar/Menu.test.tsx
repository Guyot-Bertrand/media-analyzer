import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import { I18nProvider } from "../../i18n/I18nProvider";
import { Menu, type MenuItem } from "./Menu";

function renderMenu(items: MenuItem[]) {
  return render(
    <I18nProvider locale="fr">
      <Menu label="Fichier" tip="Ouvrir, fichiers récents, export" items={items} />
      <button type="button">après</button>
    </I18nProvider>,
  );
}

const item = (id: string, run = vi.fn()): MenuItem => ({ id, label: id, tip: `${id} (infobulle)`, run });

describe("menu keyboard", () => {
  test("arrow down opens on the first entry, arrows move with wrap, escape closes back on the button", () => {
    renderMenu([item("Ouvrir"), item("Fermer")]);
    const button = screen.getByRole("button", { name: "Fichier" });
    act(() => button.focus());
    fireEvent.keyDown(button, { key: "ArrowDown" });
    expect(button).toHaveAttribute("aria-expanded", "true");
    const [open, close] = screen.getAllByRole("menuitem");
    expect(document.activeElement).toBe(open);
    fireEvent.keyDown(open as HTMLElement, { key: "ArrowDown" });
    expect(document.activeElement).toBe(close);
    fireEvent.keyDown(close as HTMLElement, { key: "ArrowDown" });
    expect(document.activeElement).toBe(open);
    fireEvent.keyDown(open as HTMLElement, { key: "ArrowUp" });
    expect(document.activeElement).toBe(close);
    fireEvent.keyDown(close as HTMLElement, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(button);
  });

  test("tab out of the open menu closes it", () => {
    renderMenu([item("Ouvrir")]);
    const button = screen.getByRole("button", { name: "Fichier" });
    act(() => button.focus());
    fireEvent.keyDown(button, { key: "ArrowDown" });
    const entry = screen.getByRole("menuitem");
    // Tab : le focus quitte le menu pour l'élément suivant.
    const after = screen.getByRole("button", { name: "après" });
    act(() => after.focus());
    expect(entry.isConnected).toBe(false);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  test("an empty menu never opens", () => {
    renderMenu([]);
    const button = screen.getByRole("button", { name: "Fichier" });
    expect(button).toHaveAttribute("aria-disabled", "true");
    act(() => button.focus());
    fireEvent.keyDown(button, { key: "ArrowDown" });
    fireEvent.click(button);
    expect(screen.queryByRole("menu")).toBeNull();
  });
});
