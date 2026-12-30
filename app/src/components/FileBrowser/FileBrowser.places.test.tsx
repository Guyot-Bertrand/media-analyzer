// Fenêtre « Ouvrir un fichier », suite : dossier personnel, erreurs, récents, saisie, focus et
// champ de chemin.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { TransportFailure } from "../../api/errors";
import type { Host, PathEntry } from "../../api/types";
import { covers } from "../../test/covers";
import { activeName, dir, file, flush, names, recent, treeHost } from "../../test/fixtures/fileBrowser";
import { fakeHost, renderWithApp } from "../../test/render";
import { FileBrowser } from "./FileBrowser";

afterEach(() => {
  vi.useRealTimers();
});

describe("file browser, places and typing", () => {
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
    expect(screen.getByTestId("open-truncated")).toHaveTextContent("Liste incomplète : dossier de plus de 10 000 entrées, ou lu en partie seulement");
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
