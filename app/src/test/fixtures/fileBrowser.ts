// Outils des tests de la fenêtre « Ouvrir un fichier » (`FileBrowser`) : entrées, arborescence en
// mémoire servie par un hôte factice, lecture de la liste rendue.
import { act, screen } from "@testing-library/react";
import { TransportFailure } from "../../api/errors";
import type { DirEntry, Host, ListResult } from "../../api/types";
import type { RecentFile } from "../../store/prefs";
import { fakeHost } from "../render";

export const T0 = new Date(2026, 11, 1, 10, 0).getTime();

export function dir(name: string, modifiedMs: number | null = T0): DirEntry {
  return { name, isDir: true, size: null, modifiedMs };
}
export function file(name: string, size: number | null = 1000, modifiedMs: number | null = T0): DirEntry {
  return { name, isDir: false, size, modifiedMs };
}
export function recent(path: string, size: number | null = 4096): RecentFile {
  return { path, size, modifiedMs: T0, openedAt: T0 };
}

/** Arborescence en mémoire : un dossier absent est `missing`, « denied » refusé, « broken » en panne. */
export type Tree = Record<string, readonly DirEntry[] | "denied" | "broken">;

export function treeHost(tree: Tree, home: string | null = null): Host & { listed: string[] } {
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
export async function flush(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

export function names(): string[] {
  return screen.queryAllByTestId("open-entry").map((r) => r.getAttribute("data-name") ?? "");
}

export function activeName(): string | null {
  return screen
    .queryAllByTestId("open-entry")
    .find((r) => r.getAttribute("aria-selected") === "true")
    ?.getAttribute("data-name") ?? null;
}
