import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { TransportFailure } from "../../api/errors";
import type { DirEntry, Host, ListResult, PathEntry } from "../../api/types";
import { covers } from "../../test/covers";
import { syntheticSettings } from "../../test/fixtures/syntheticEngine";
import { fakeHost, renderWithApp } from "../../test/render";
import type { RecentFile } from "../../store/prefs";
import { FileBrowser } from "./FileBrowser";

const T0 = new Date(2026, 11, 1, 10, 0).getTime();

function dir(name: string, modifiedMs: number | null = T0): DirEntry {
  return { name, isDir: true, size: null, modifiedMs };
}
function file(name: string, size: number | null = 1000, modifiedMs: number | null = T0): DirEntry {
  return { name, isDir: false, size, modifiedMs };
}
function recent(path: string, size: number | null = 4096): RecentFile {
  return { path, size, modifiedMs: T0, openedAt: T0 };
}

/** Arborescence en mémoire : un dossier absent est `missing`, « denied » refusé, « broken » en panne. */
type Tree = Record<string, readonly DirEntry[] | "denied" | "broken">;

function treeHost(tree: Tree, home: string | null = null): Host & { listed: string[] } {
  const listed: string[] = [];
  return {
    ...fakeHost,
    listed,
    stat: (path) => {
      const entries = tree[path];
      return Promise.resolve(Array.isArray(entries) ? { isFile: false, size: 0, modifiedMs: T0 } : null);
    },
    list: (d) => {
      listed.push(d);
      const entries = tree[d];
      if (entries === "broken") return Promise.reject(new TransportFailure("disconnected", "down"));
      const r: ListResult =
        entries === undefined
          ? { ok: false, reason: "missing" }
          : entries === "denied"
            ? { ok: false, reason: "denied" }
            : { ok: true, listing: { entries: entries.map((e) => ({ ...e })), truncated: false } };
      return Promise.resolve(r);
    },
    home: () => Promise.resolve(home),
  };
}

/** Laisse les réponses de l'hôte déjà réglées s'appliquer, sous `act`. */
async function flush(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

function names(): string[] {
  return screen.queryAllByTestId("open-entry").map((r) => r.getAttribute("data-name") ?? "");
}

function activeName(): string | null {
  return screen
    .queryAllByTestId("open-entry")
    .find((r) => r.getAttribute("aria-selected") === "true")
    ?.getAttribute("data-name") ?? null;
}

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

  test("an unknown home folder is said in every view", async () => {
    const host = treeHost({ "/d": [file("a.ts")] }, null);
    renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/d/a.ts")] },
    });
    await flush();
    for (const from of ["open-recent", null]) {
      if (from !== null) fireEvent.click(screen.getByTestId(from));
      fireEvent.click(screen.getByTestId("open-home"));
      await flush();
      expect(screen.getByTestId("open-list-error")).toHaveTextContent("Dossier introuvable");
      expect(screen.queryByRole("navigation", { name: "Dossier courant" })).toBeNull();
      expect(names()).toEqual([]);
      // La navigation reste possible.
      fireEvent.click(screen.getByTestId("open-recent"));
      expect(names()).toEqual(["/d/a.ts"]);
    }
  });

  test("double-click opens", async () => {
    const onOpen = vi.fn();
    const host = treeHost({ "/d": [dir("sub"), file("a.ts")], "/d/sub": [] });
    renderWithApp(<FileBrowser initialPath="/d/a.ts" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    // Chemin d'un échec : gardé dans le champ, la liste montre son dossier.
    expect(screen.getByTestId("open-path")).toHaveValue("/d/a.ts");
    const row = (name: string) => screen.getAllByTestId("open-entry").find((r) => r.getAttribute("data-name") === name)!;
    fireEvent.click(row("a.ts"));
    expect(activeName()).toBe("a.ts");
    expect(onOpen).not.toHaveBeenCalled();
    fireEvent.doubleClick(row("a.ts"));
    expect(onOpen).toHaveBeenCalledWith("/d/a.ts");
    fireEvent.doubleClick(row("sub"));
    await flush();
    expect(host.listed).toEqual(["/d", "/d/sub"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/d/sub/");
  });

  test("missing, denied and transport errors are shown in the list", async () => {
    covers("UI.OPEN.01");
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const host = treeHost({ "/": [dir("ok")], "/ok": [file("a.ts")], "/locked": "denied", "/down": "broken" });
    renderWithApp(<FileBrowser initialPath="/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    const go = async (path: string) => {
      fireEvent.change(field, { target: { value: path } });
      fireEvent.keyDown(field, { key: "Enter" });
      await flush();
    };
    await go("/nowhere/");
    expect(screen.getByTestId("open-list-error")).toHaveTextContent("Dossier introuvable");
    expect(names()).toEqual([]);
    await go("/locked/");
    expect(screen.getByTestId("open-list-error")).toHaveTextContent("Accès refusé à ce dossier");
    await go("/down/");
    expect(screen.getByTestId("open-list-error")).toHaveTextContent("Liste du dossier indisponible");
    expect(error).toHaveBeenCalledWith("folder listing failed", expect.any(TransportFailure));
    // La navigation reste possible : fil d'Ariane, raccourcis.
    const crumbs = screen.getByRole("navigation", { name: "Dossier courant" });
    fireEvent.click(within(crumbs).getByRole("button", { name: "/" }));
    await flush();
    expect(screen.queryByTestId("open-list-error")).toBeNull();
    expect(names()).toEqual(["ok"]);
    error.mockRestore();
  });

  test("truncated folders show a warning", async () => {
    const host: Host = {
      ...fakeHost,
      list: () => Promise.resolve({ ok: true, listing: { entries: [file("a.ts")], truncated: true } }),
    };
    renderWithApp(<FileBrowser initialPath="/big/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
    expect(screen.getByTestId("open-truncated")).toHaveTextContent("Dossier tronqué aux 10 000 premières entrées");
    expect(names()).toEqual(["a.ts"]);
  });

  test("recent shortcut lists recent files", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    const host = treeHost({ "/home/u": [file("h.ts")] }, "/home/u");
    renderWithApp(<FileBrowser initialPath="/home/u/" onOpen={onOpen} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/d/one.ts", 4096), recent("/e/two.ts", null)] },
    });
    await flush();
    fireEvent.click(screen.getByTestId("open-recent"));
    expect(screen.queryByRole("navigation", { name: "Dossier courant" })).toBeNull();
    expect(names()).toEqual(["/d/one.ts", "/e/two.ts"]);
    const [one, two] = screen.getAllByTestId("open-entry");
    expect(one).toHaveTextContent("4,00 Ko");
    expect(two).toHaveTextContent("—");
    const grid = screen.getByTestId("open-list");
    fireEvent.keyDown(grid, { key: "ArrowDown" });
    fireEvent.keyDown(grid, { key: "Enter" });
    expect(onOpen).toHaveBeenCalledWith("/e/two.ts");
    // Dossier personnel : la liste du dossier revient, avec le fil d'Ariane.
    fireEvent.click(screen.getByTestId("open-home"));
    await flush();
    expect(names()).toEqual(["h.ts"]);
    expect(screen.getByRole("navigation", { name: "Dossier courant" })).toBeInTheDocument();
  });

  test("typing a folder path and Enter navigates there", async () => {
    covers("UI.OPEN.01");
    const onOpen = vi.fn();
    const host = treeHost({ "/": [], "/data/clips": [file("c.ts")] });
    renderWithApp(<FileBrowser initialPath="/" onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    // Sans « / » final : l'hôte dit que c'est un dossier.
    fireEvent.change(field, { target: { value: "/data/clips" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(names()).toEqual(["c.ts"]);
    expect(field).toHaveValue("/data/clips/");
    expect(onOpen).not.toHaveBeenCalled();
    // Un fichier saisi s'ouvre.
    fireEvent.change(field, { target: { value: "/data/clips/c.ts" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(onOpen).toHaveBeenCalledWith("/data/clips/c.ts");
  });

  test("typed folder paths resolve . and .. never above the root", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/": [dir("data")], "/data/clips": [file("c.ts")] });
    renderWithApp(<FileBrowser initialPath="/" onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/data/x/../clips/./" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(names()).toEqual(["c.ts"]);
    expect(field).toHaveValue("/data/clips/");
    const crumbs = screen.getByRole("navigation", { name: "Dossier courant" });
    expect(within(crumbs).getAllByRole("button").map((b) => b.textContent)).toEqual(["/", "data", "clips"]);
    fireEvent.change(field, { target: { value: "/../../../" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(field).toHaveValue("/");
    expect(names()).toEqual(["data"]);
    expect(host.listed).toEqual(["/", "/data/clips", "/"]);
  });

  test("a relative home folder is skipped for the root", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/": [dir("home")] }, "home/u");
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/gone/x.ts")] },
    });
    await flush();
    expect(host.listed).toEqual(["/gone", "/"]);
    expect(screen.getByTestId("open-path")).toHaveValue("/");
    expect(names()).toEqual(["home"]);
    expect(screen.queryByTestId("open-list-error")).toBeNull();
    expect(screen.getByTestId("open-home")).not.toHaveAttribute("aria-current");
  });

  test("the home shortcut is current when the home folder is reached by typing", async () => {
    covers("UI.OPEN.01");
    const host = treeHost({ "/d": [file("a.ts")], "/home/u": [file("h.ts")] }, "/home/u/");
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/d/a.ts")] },
    });
    await flush();
    expect(names()).toEqual(["a.ts"]);
    expect(screen.getByTestId("open-home")).not.toHaveAttribute("aria-current");
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/home/u/" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await flush();
    expect(names()).toEqual(["h.ts"]);
    expect(screen.getByTestId("open-home")).toHaveAttribute("aria-current", "true");
  });

  test("a stale home answer never replaces the one asked last", async () => {
    covers("UI.OPEN.01");
    const answers: ((home: string | null) => void)[] = [];
    const tree = treeHost({ "/d": [file("a.ts")], "/home/new": [file("n.ts")], "/home/old": [file("o.ts")] });
    const host: Host = { ...tree, home: () => new Promise((resolve) => answers.push(resolve)) };
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, {
      host,
      prefs: { recent: [recent("/d/a.ts")] },
    });
    await flush();
    // Lecture d'ouverture en vol ; le clic en demande une autre, servie d'abord.
    fireEvent.click(screen.getByTestId("open-home"));
    expect(answers).toHaveLength(2);
    act(() => answers[1]?.("/home/new"));
    await flush();
    expect(names()).toEqual(["n.ts"]);
    expect(screen.getByTestId("open-home")).toHaveAttribute("aria-current", "true");
    // La réponse d'ouverture, plus ancienne, arrive après : ignorée.
    act(() => answers[0]?.("/home/old"));
    await flush();
    expect(screen.getByTestId("open-home")).toHaveAttribute("aria-current", "true");
    expect(names()).toEqual(["n.ts"]);
  });

  test("focus is trapped and restored on close", async () => {
    const before = document.createElement("button");
    document.body.append(before);
    before.focus();
    const onClose = vi.fn();
    const host = treeHost({ "/d": [file("a.ts")] });
    const { unmount } = renderWithApp(<FileBrowser initialPath="/d/" onOpen={() => undefined} onClose={onClose} />, {
      host,
    });
    await flush();
    const field = screen.getByTestId("open-path");
    expect(field).toHaveFocus();
    const open = screen.getByRole("button", { name: "Ouvrir" });
    fireEvent.keyDown(field, { key: "Tab", shiftKey: true });
    expect(open).toHaveFocus();
    fireEvent.keyDown(open, { key: "Tab" });
    expect(field).toHaveFocus();
    // Échap dans la liste ferme la fenêtre.
    fireEvent.keyDown(screen.getByTestId("open-list"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    // Infobulle sur chaque bouton et chaque case.
    const dialog = screen.getByRole("dialog");
    for (const b of within(dialog).getAllByRole("button")) {
      expect(b.closest("[data-tip]")?.getAttribute("data-tip") ?? "", b.textContent ?? "").not.toBe("");
    }
    for (const c of within(dialog).getAllByRole("checkbox")) {
      expect(c.closest("[data-tip]")?.getAttribute("data-tip") ?? "").not.toBe("");
    }
    unmount();
    expect(before).toHaveFocus();
    before.remove();
  });
});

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

describe("path field", () => {
  test("path field is a combobox whose folder entries complete or open", async () => {
    covers("UI.OPEN.01");
    const { host, asked, answer } = deferredHost();
    const onOpen = vi.fn();
    renderWithApp(<FileBrowser onOpen={onOpen} onClose={() => undefined} />, { host });
    await flush();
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
    const [d, clip] = within(list).getAllByRole("option");
    expect(field).toHaveAttribute("aria-activedescendant", d?.id);
    expect(d).toHaveAttribute("aria-selected", "true");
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
    await waitFor(() => expect(onOpen).toHaveBeenLastCalledWith("/data/other.ts"));
  });

  test("stale completions are ignored and a failed completion is said", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const { host, answer } = deferredHost();
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={() => undefined} />, { host });
    await flush();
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

  test("escape folds the suggestions then closes", async () => {
    const { host, answer } = deferredHost();
    const onClose = vi.fn();
    renderWithApp(<FileBrowser onOpen={() => undefined} onClose={onClose} />, { host });
    await flush();
    const field = screen.getByTestId("open-path");
    fireEvent.change(field, { target: { value: "/d" } });
    await answer(0, [{ name: "data", isDir: true }]);
    fireEvent.keyDown(field, { key: "Escape" });
    expect(field).toHaveAttribute("aria-expanded", "false");
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
