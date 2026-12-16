import { act, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { TransportFailure } from "../../api/errors";
import type { Host, ListResult } from "../../api/types";
import { covers } from "../../test/covers";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { T0, activeName, dir, file, flush, names, recent, treeHost } from "../../test/fixtures/fileBrowser";
import { fakeHost, renderWithApp } from "../../test/render";
import { FileBrowser } from "./FileBrowser";

afterEach(() => {
  vi.useRealTimers();
});

describe("file browser", () => {
  test("opens in the folder of the last recent file", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/d/sub": [file("a.ts"), file("b.ts")] }, "/home/u");
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/d/sub/a.ts"), recent("/e/x.ts")] },
    });
    expect(screen.getByRole("dialog", { name: "Ouvrir un fichier" })).toBeInTheDocument();
    await flush();
    expect(host.listed).toEqual(["/d/sub"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/d/sub/");
    expect(names()).toEqual(["a.ts", "b.ts"]);
    const crumbs = screen.getByRole("navigation", { name: "Dossier courant" });
    expect(within(crumbs).getAllByRole("button").map((b) => b.textContent)).toEqual(["/", "d", "sub"]);
  });

  test("falls back to home then root when the start folder is missing", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/home/u": [file("h.ts")], "/": [dir("home")] }, "/home/u");
    const { unmount } = renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/gone/x.ts")] },
    });
    await flush();
    expect(host.listed).toEqual(["/gone", "/home/u"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/home/u/");
    expect(names()).toEqual(["h.ts"]);
    expect(screen.queryByTestId("open-list-error")).toBeNull();
    // Dans le dossier personnel : son raccourci est le courant.
    expect(screen.getByTestId("open-home")).toHaveAttribute("aria-current", "true");
    expect(screen.getByTestId("open-root")).not.toHaveAttribute("aria-current");
    unmount();

    // Dossier personnel inconnu, puis disparu : la racine.
    for (const home of [null, "/home/gone"]) {
      const h = treeHost({ "/": [dir("home")] }, home);
      const r = renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
        host: h,
        prefs: { recent: [recent("/gone/x.ts")] },
      });
      await flush();
      expect(h.listed).toEqual(home === null ? ["/gone", "/"] : ["/gone", home, "/"]);
      expect(screen.getByTestId("open-path")).toHaveValue("/");
      expect(names()).toEqual(["home"]);
      r.unmount();
    }
  });

  test("a stale listing never replaces the folder asked last", async () => {
    covers("UI.OPEN.01");
    const settle: Record<string, (r: ListResult) => void> = {};
    const host: Host = {
      ...fakeHost,
      list: (d) => new Promise<ListResult>((resolve) => (settle[d] = resolve)),
    };
    renderWithApp(<FileBrowser initialPath="/a/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    expect(Object.keys(settle)).toEqual(["/a"]);
    // Racine demandée avant la réponse sur « /a » ; les réponses arrivent dans l'ordre inverse.
    fireEvent.click(screen.getByTestId("open-root"));
    expect(Object.keys(settle)).toEqual(["/a", "/"]);
    const ok = (name: string): ListResult => ({ ok: true, listing: { entries: [file(name)], truncated: false } });
    await act(async () => {
      settle["/"]?.(ok("root.ts"));
      await Promise.resolve();
    });
    expect(names()).toEqual(["root.ts"]);
    await act(async () => {
      settle["/a"]?.(ok("a.ts"));
      await Promise.resolve();
    });
    expect(names()).toEqual(["root.ts"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/");
  });

  test("shows only openable files and folders by default", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({
      "/d": [dir("sub"), file("a.ts"), file("b.txt"), file(".hidden.ts"), dir(".cfg"), file("c.xyz")],
    });
    const settings = { ...syntheticSettings(), formats: { extensions: { xyz: "ts" as const } } };
    const { store } = renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      state: { settings },
    });
    await flush();
    // Extension mémorisée dans les réglages (`xyz`) : ouvrable.
    expect(names()).toEqual(["sub", "a.ts", "c.xyz"]);
    const all = screen.getByRole("checkbox", { name: "Tous les fichiers" });
    const hidden = screen.getByRole("checkbox", { name: "Fichiers cachés" });
    expect(all).not.toBeChecked();
    fireEvent.click(all);
    expect(names()).toEqual(["sub", "a.ts", "b.txt", "c.xyz"]);
    expect(store.getState().prefs.openShowAll).toBe(true);
    fireEvent.click(hidden);
    expect(names()).toEqual([".cfg", "sub", ".hidden.ts", "a.ts", "b.txt", "c.xyz"]);
    expect(store.getState().prefs.openShowHidden).toBe(true);
    // Effet immédiat, sans relire le dossier.
    expect(host.listed).toEqual(["/d"]);
    fireEvent.click(all);
    expect(names()).toEqual([".cfg", "sub", ".hidden.ts", "a.ts", "c.xyz"]);
    expect(store.getState().prefs.openShowAll).toBe(false);
  });

  test("filter choices come from the preferences", async () => {
    const host = treeHost({ "/d": [file("a.ts"), file("b.txt"), file(".h.ts")] });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { openShowAll: true, openShowHidden: true },
    });
    await flush();
    expect(screen.getByRole("checkbox", { name: "Tous les fichiers" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Fichiers cachés" })).toBeChecked();
    expect(names()).toEqual([".h.ts", "a.ts", "b.txt"]);
  });

  test("sorts by clicking headers, folders first", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({
      "/d": [
        file("b.ts", 300, T0 + 1000),
        dir("zeta", T0),
        file("a10.ts", 100, T0 + 3000),
        dir("alpha", T0 + 5000),
        file("a9.ts", 200, T0 + 2000),
      ],
    });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
    const header = (name: string) => screen.getByRole("columnheader", { name });
    // Par défaut : nom croissant, comparaison naturelle.
    expect(header("Nom")).toHaveAttribute("aria-sort", "ascending");
    expect(header("Taille")).toHaveAttribute("aria-sort", "none");
    expect(names()).toEqual(["alpha", "zeta", "a9.ts", "a10.ts", "b.ts"]);
    fireEvent.click(within(header("Nom")).getByRole("button"));
    expect(header("Nom")).toHaveAttribute("aria-sort", "descending");
    expect(names()).toEqual(["zeta", "alpha", "b.ts", "a10.ts", "a9.ts"]);
    fireEvent.click(within(header("Taille")).getByRole("button"));
    expect(header("Taille")).toHaveAttribute("aria-sort", "ascending");
    expect(header("Nom")).toHaveAttribute("aria-sort", "none");
    expect(names()).toEqual(["alpha", "zeta", "a10.ts", "a9.ts", "b.ts"]);
    fireEvent.click(within(header("Taille")).getByRole("button"));
    expect(names()).toEqual(["alpha", "zeta", "b.ts", "a9.ts", "a10.ts"]);
    fireEvent.click(within(header("Date")).getByRole("button"));
    expect(header("Date")).toHaveAttribute("aria-sort", "ascending");
    expect(names()).toEqual(["zeta", "alpha", "b.ts", "a9.ts", "a10.ts"]);
    // Entrée et Espace sur un bouton d'en-tête restent au bouton (le navigateur le clique) : ni
    // ouverture, ni navigation, ni saut de la saisie au clavier.
    const size = within(header("Taille")).getByRole("button");
    act(() => size.focus());
    const before = activeName();
    for (const key of ["Enter", " ", "Backspace", "ArrowDown", "a"]) {
      expect(fireEvent.keyDown(size, { key }), key).toBe(true);
    }
    expect(activeName()).toBe(before);
    expect(host.listed).toEqual(["/d"]);
    fireEvent.click(size);
    expect(header("Taille")).toHaveAttribute("aria-sort", "ascending");
    // Taille avec l'unité, date au format de la langue ; un dossier n'a pas de taille.
    const row = screen.getAllByTestId("open-entry").find((r) => r.getAttribute("data-name") === "b.ts")!;
    expect(row).toHaveTextContent("300 o");
    expect(row).toHaveTextContent("01/12/2026 10:00");
  });

  test("keyboard: arrows, Enter enters a folder, Backspace goes up, Enter opens a file", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    const many = Array.from({ length: 30 }, (_, i) => file(`f${String(i).padStart(2, "0")}.ts`));
    const host = treeHost({ "/d": [dir("sub"), file("a.ts"), ...many], "/d/sub": [file("x.ts")] });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const grid = screen.getByTestId("open-list");
    expect(grid).toHaveAttribute("role", "grid");
    expect(activeName()).toBe("sub");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeName()).toBe("a.ts");
    expect(grid).toHaveAttribute("aria-activedescendant", screen.getAllByTestId("open-entry")[1]?.id);
    fireEvent.keyDown(grid, { key: "End" });
    expect(activeName()).toBe("f29.ts");
    fireEvent.keyDown(grid, { key: "PageUp" });
    expect(activeName()).toBe("f19.ts");
    fireEvent.keyDown(grid, { key: "PageDown" });
    expect(activeName()).toBe("f29.ts");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    expect(activeName()).toBe("f29.ts");
    fireEvent.keyDown(grid, { key: "Home" });
    expect(activeName()).toBe("sub");
    fireEvent.keyDown(grid, { key: "ArrowUp" });
    expect(activeName()).toBe("sub");
    // Entrée sur un dossier : on y entre.
    fireEvent.keyDown(grid, { key: "Enter" });
    await flush();
    expect(host.listed).toEqual(["/d", "/d/sub"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/d/sub/");
    expect(names()).toEqual(["x.ts"]);
    // Retour arrière : le parent, le dossier quitté choisi.
    fireEvent.keyDown(grid, { key: "Backspace" });
    await flush();
    expect(screen.getByTestId("open-path")).toHaveValue("/d/");
    expect(activeName()).toBe("sub");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(onOpen).toHaveBeenCalledWith("/d/a.ts");
  });

  test("type-ahead jumps to the first matching name and resets after 1 s", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/d": [file("alpha.ts"), file("beta.ts"), file("bravo.ts"), file("charlie.ts")] });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
    vi.useFakeTimers();
    const grid = screen.getByTestId("open-list");
    fireEvent.keyDown(grid, { key: "b" });
    expect(activeName()).toBe("beta.ts");
    act(() => {
      vi.advanceTimersByTime(999);
    });
    fireEvent.keyDown(grid, { key: "R" });
    expect(activeName()).toBe("bravo.ts");
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    // Tampon remis à zéro : « b » cherche de nouveau, après l'entrée active.
    fireEvent.keyDown(grid, { key: "b" });
    expect(activeName()).toBe("beta.ts");
    fireEvent.keyDown(grid, { key: "x" });
    expect(activeName()).toBe("beta.ts");
  });

  test("header keys sort and never open or navigate", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    const host = treeHost({ "/d": [dir("sub"), file("a.ts", 200), file("b.ts", 100)] });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const name = within(screen.getByRole("columnheader", { name: "Nom" })).getByRole("button");
    act(() => name.focus());
    // Entrée puis Espace : le navigateur clique le bouton focalisé (simulé), la liste ne réagit pas.
    for (const key of ["Enter", " "]) {
      expect(fireEvent.keyDown(name, { key })).toBe(true);
      fireEvent.click(name);
    }
    expect(onOpen).not.toHaveBeenCalled();
    expect(host.listed).toEqual(["/d"]);
    expect(activeName()).toBe("sub");
    // Deux clics : retour au tri croissant.
    expect(screen.getByRole("columnheader", { name: "Nom" })).toHaveAttribute("aria-sort", "ascending");
    fireEvent.keyDown(name, { key: "Enter" });
    fireEvent.click(name);
    expect(names()).toEqual(["sub", "b.ts", "a.ts"]);
  });

  test("the open button follows the list once a row is clicked", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    const host = treeHost({ "/d": [file("a.ts"), file("b.ts")] });
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    const open = screen.getByRole("button", { name: "Ouvrir" });
    // Saisie, puis clic sur une ligne : « Ouvrir » ouvre la ligne, pas la saisie.
    fireEvent.change(field, { target: { value: "/d/typed.ts" } });
    const b = screen.getAllByTestId("open-entry").find((r) => r.getAttribute("data-name") === "b.ts")!;
    fireEvent.click(b);
    fireEvent.click(open);
    await flush();
    expect(onOpen).toHaveBeenCalledTimes(1);
    expect(onOpen).toHaveBeenLastCalledWith("/d/b.ts");
    // Nouvelle saisie : « Ouvrir » vaut pour elle.
    fireEvent.change(field, { target: { value: "/d/typed2.ts" } });
    fireEvent.click(open);
    await flush();
    expect(onOpen).toHaveBeenLastCalledWith("/d/typed2.ts");
    // Focus rendu à la liste (tabulation) : de nouveau la ligne active.
    act(() => field.focus());
    fireEvent.change(field, { target: { value: "/d/other.ts" } });
    act(() => screen.getByTestId("open-list").focus());
    fireEvent.click(open);
    await flush();
    expect(onOpen).toHaveBeenLastCalledWith("/d/b.ts");
  });

  test("a typed path checked after another navigation is not opened", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    let settleStat: (isFile: boolean) => void = () => undefined;
    const tree = treeHost({ "/": [dir("d")], "/d": [file("a.ts")] });
    const host: Host = {
      ...tree,
      stat: () =>
        new Promise((resolve) => {
          settleStat = (isFile) => resolve({ isFile, size: 1, modifiedMs: T0 });
        }),
    };
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/d/a.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    fireEvent.click(screen.getByTestId("open-root"));
    await act(async () => {
      settleStat(true);
      await Promise.resolve();
    });
    await flush();
    expect(onOpen).not.toHaveBeenCalled();
    expect(names()).toEqual(["d"]);
  });

  test("a failed check of a typed path is logged and the path still opens", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const onOpen = vi.fn();
    const host: Host = { ...treeHost({ "/d": [] }), stat: () => Promise.reject(new TransportFailure("disconnected", "down")) };
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/d/x.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(error).toHaveBeenCalledWith("typed path stat failed", expect.any(TransportFailure));
    expect(onOpen).toHaveBeenCalledWith("/d/x.ts");
    error.mockRestore();
  });
});
