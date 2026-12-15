import { act, fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { Host, PathEntry } from "../../api/types";
import { fakeHost, renderWithApp } from "../../test/render";
import { OpenDialog } from "./OpenDialog";

/** Hôte dont chaque complétion attend que le test la règle. */
function deferredHost(): { host: Host; asked: string[]; answer: (i: number, r: PathEntry[] | Error) => Promise<void> } {
  const asked: string[] = [];
  const settle: ((r: PathEntry[] | Error) => void)[] = [];
  const host: Host = {
    ...fakeHost,
    complete: (prefix) => {
      asked.push(prefix);
      return new Promise<PathEntry[]>((resolve, reject) => {
        settle.push((r) => (r instanceof Error ? reject(r) : resolve(r)));
      });
    },
  };
  return {
    host,
    asked,
    answer: (i, r) =>
      act(async () => {
        settle[i]?.(r);
        await Promise.resolve();
      }),
  };
}

describe("open dialog", () => {
  test("path field is a combobox whose folder entries complete or open", async () => {
    const { host, asked, answer } = deferredHost();
    const onOpen = vi.fn();
    renderWithApp(<OpenDialog onOpen={onOpen} onClose={() => undefined} />, { host });
    const field = screen.getByRole("combobox", { name: "Chemin du fichier à ouvrir" });
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute("aria-expanded", "false");
    fireEvent.change(field, { target: { value: "/data/c" } });
    expect(asked).toEqual(["/data/c"]);
    await answer(0, [
      { name: "captures", isDir: true },
      { name: "clip.ts", isDir: false },
    ]);
    const list = screen.getByRole("listbox", { name: "Entrées du dossier" });
    expect(field).toHaveAttribute("aria-expanded", "true");
    expect(field).toHaveAttribute("aria-controls", list.id);
    expect(within(list).getAllByRole("option").map((o) => o.textContent)).toEqual(["/data/captures/", "/data/clip.ts"]);
    expect(field).not.toHaveAttribute("aria-activedescendant");
    // Flèches : option active portée par le champ, qui garde le focus.
    fireEvent.keyDown(field, { key: "ArrowDown" });
    const [dir, clip] = within(list).getAllByRole("option");
    expect(field).toHaveAttribute("aria-activedescendant", dir?.id);
    expect(dir).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(field, { key: "ArrowUp" });
    expect(field).toHaveAttribute("aria-activedescendant", clip?.id);
    fireEvent.keyDown(field, { key: "ArrowDown" });
    // Entrée sur un dossier : la saisie le reprend et ses entrées sont demandées.
    fireEvent.keyDown(field, { key: "Enter" });
    expect(field).toHaveValue("/data/captures/");
    expect(asked).toEqual(["/data/c", "/data/captures/"]);
    expect(onOpen).not.toHaveBeenCalled();
    await answer(1, [{ name: "mux.ts", isDir: false }]);
    fireEvent.keyDown(field, { key: "ArrowDown" });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(onOpen).toHaveBeenCalledWith("/data/captures/mux.ts");
    // Sans option active, Entrée ouvre la saisie telle quelle.
    fireEvent.change(field, { target: { value: "/data/other.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(onOpen).toHaveBeenLastCalledWith("/data/other.ts");
  });

  test("stale completions are ignored and a failed completion is said", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const { host, answer } = deferredHost();
    renderWithApp(<OpenDialog onOpen={() => undefined} onClose={() => undefined} />, { host });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/a" } });
    fireEvent.change(field, { target: { value: "/ab" } });
    // Réponse à « /a » arrivée après la saisie de « /ab » : ignorée.
    await answer(0, [{ name: "a-old", isDir: false }]);
    expect(screen.getByTestId("open-suggestions")).not.toBeVisible();
    await answer(1, [{ name: "abc.ts", isDir: false }]);
    expect(within(screen.getByTestId("open-suggestions")).getAllByRole("option").map((o) => o.textContent)).toEqual([
      "/abc.ts",
    ]);
    // Échec : dit sous le champ, la saisie reste libre.
    fireEvent.change(field, { target: { value: "/abc" } });
    await answer(2, new Error("host down"));
    expect(screen.getByTestId("open-completion-failed")).toHaveTextContent(
      "Propositions indisponibles : saisir le chemin complet.",
    );
    expect(field).toHaveAttribute("aria-expanded", "false");
    expect(error).toHaveBeenCalledWith("path completion failed", expect.any(Error));
    // Champ vidé : l'échec, qui valait pour l'ancienne saisie, s'efface.
    fireEvent.change(field, { target: { value: "" } });
    expect(screen.queryByTestId("open-completion-failed")).toBeNull();
    error.mockRestore();
  });

  test("escape folds the suggestions then closes and focus returns", async () => {
    const { host, answer } = deferredHost();
    const onClose = vi.fn();
    const before = document.createElement("button");
    document.body.append(before);
    before.focus();
    const { unmount } = renderWithApp(<OpenDialog onOpen={() => undefined} onClose={onClose} />, { host });
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/d" } });
    await answer(0, [{ name: "data", isDir: true }]);
    fireEvent.keyDown(field, { key: "Escape" });
    expect(field).toHaveAttribute("aria-expanded", "false");
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    // Tabulation gardée dans le dialogue : du dernier bouton au champ.
    const open = screen.getByRole("button", { name: "Ouvrir" });
    act(() => open.focus());
    fireEvent.keyDown(open, { key: "Tab" });
    expect(field).toHaveFocus();
    unmount();
    expect(before).toHaveFocus();
    before.remove();
  });
});
