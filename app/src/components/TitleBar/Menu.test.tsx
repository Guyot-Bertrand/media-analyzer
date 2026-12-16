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

  test("menu_closes_when_focus_leaves_without_related_target", () => {
    const run = vi.fn();
    renderMenu([item("Ouvrir"), item("Fermer", run)]);
    const button = screen.getByRole("button", { name: "Fichier" });
    act(() => button.focus());
    fireEvent.keyDown(button, { key: "ArrowDown" });
    const [open, close] = screen.getAllByRole("menuitem");
    // WebKit : un clic ne donne pas le focus au bouton cliqué ; l'entrée focalisée le perd sans
    // `relatedTarget`. Le menu reste ouvert jusqu'au clic, qui lance l'entrée.
    fireEvent.mouseDown(close as HTMLElement);
    fireEvent.blur(open as HTMLElement, { relatedTarget: null });
    expect(screen.queryByRole("menu")).not.toBeNull();
    fireEvent.mouseUp(close as HTMLElement);
    fireEvent.click(close as HTMLElement);
    expect(run).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("menu")).toBeNull();

    // Même chose sur le bouton du menu : le clic le referme, il ne le rouvre pas.
    fireEvent.keyDown(button, { key: "ArrowDown" });
    const first = screen.getAllByRole("menuitem")[0] as HTMLElement;
    fireEvent.mouseDown(button);
    fireEvent.blur(first, { relatedTarget: null });
    fireEvent.mouseUp(button);
    fireEvent.click(button);
    expect(screen.queryByRole("menu")).toBeNull();

    // Focus parti sans `relatedTarget` hors de tout clic dans le menu (fenêtre quittée, élément
    // retiré) : le menu se ferme.
    fireEvent.keyDown(button, { key: "ArrowDown" });
    const again = screen.getAllByRole("menuitem")[0] as HTMLElement;
    fireEvent.blur(again, { relatedTarget: null });
    expect(screen.queryByRole("menu")).toBeNull();
  });

  // Revue de la Tâche 10 de M6b : un appui dont le `mouseup` n'atteint pas le document (relâché
  // hors de la fenêtre, appui annulé) ne laisse pas l'indicateur d'appui vrai : la perte de focus
  // suivante, sans `relatedTarget`, ferme le menu.
  test("menu_press_ends_on_window_blur_and_pointercancel", () => {
    renderMenu([item("Ouvrir"), item("Fermer")]);
    const button = screen.getByRole("button", { name: "Fichier" });
    const ends: (() => void)[] = [
      () => {
        fireEvent.blur(window);
      },
      () => {
        fireEvent(document, new Event("pointercancel"));
      },
    ];
    for (const end of ends) {
      act(() => button.focus());
      fireEvent.keyDown(button, { key: "ArrowDown" });
      const [open, close] = screen.getAllByRole("menuitem");
      fireEvent.mouseDown(close as HTMLElement);
      // Aucun `mouseup` : l'appui se termine hors du document.
      act(end);
      fireEvent.blur(open as HTMLElement, { relatedTarget: null });
      expect(screen.queryByRole("menu")).toBeNull();
    }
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
