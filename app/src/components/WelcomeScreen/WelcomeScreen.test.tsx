import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";
import type { FileStat, Host } from "../../api/types";
import { covers } from "../../test/covers";
import { FakeTransport } from "../../test/fakeTransport";
import { fakeHost, renderWithApp } from "../../test/render";
import type { RecentFile } from "../../store/prefs";
import { OpenFlowProvider } from "../OpenDialog/openFlow";
import { SettingsFlowProvider } from "../SettingsDialog/settingsFlow";
import { WelcomeScreen } from "./WelcomeScreen";

/** Règle une promesse du test et laisse ses suites s'exécuter, sous `act`. */
async function settle(resolve: () => void): Promise<void> {
  await act(async () => {
    resolve();
    await Promise.resolve();
  });
}

/** 13/12/2026 14:05, heure locale. */
const OPENED = new Date(2026, 11, 13, 14, 5).getTime();
/** 12/12/2026 09:30, heure locale : date de modification notée à l'ouverture. */
const MODIFIED = new Date(2026, 11, 12, 9, 30).getTime();
/** 14/12/2026 08:00, heure locale : date de modification relue depuis. */
const TOUCHED = new Date(2026, 11, 14, 8, 0).getTime();

function recent(path: string, over: Partial<RecentFile> = {}): RecentFile {
  return { path, size: 1_880_000, modifiedMs: MODIFIED, openedAt: OPENED, ...over };
}

function file(size: number, modifiedMs: number): FileStat {
  return { isFile: true, size, modifiedMs };
}

function hostWith(stat: (path: string) => Promise<FileStat | null>): Host {
  return { ...fakeHost, stat };
}

function renderWelcome(o: { recent: RecentFile[]; host?: Host; transport?: FakeTransport }) {
  return renderWithApp(
    <OpenFlowProvider>
      <SettingsFlowProvider>
        <WelcomeScreen />
      </SettingsFlowProvider>
    </OpenFlowProvider>,
    { prefs: { recent: o.recent }, ...(o.host === undefined ? {} : { host: o.host }), ...(o.transport === undefined ? {} : { transport: o.transport }) },
  );
}

const row = (name: string): HTMLElement => {
  const found = screen.getAllByTestId("recent-row").find((r) => r.textContent?.includes(name) === true);
  if (found === undefined) throw new Error(`ligne ${name} absente`);
  return found;
};

describe("welcome screen", () => {
  test("recent files show size path date and flag missing or changed files", async () => {
    covers("UI.WELCOME.01");
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const stats: Record<string, FileStat | null> = {
      "/data/same.ts": file(1_880_000, MODIFIED),
      "/data/gone.ts": null,
      "/data/grown.ts": file(2048, MODIFIED),
      "/data/touched.ts": file(1_880_000, TOUCHED),
      "/data/folder.ts": { isFile: false, size: 4096, modifiedMs: MODIFIED },
      "/data/undated.ts": file(1_880_000, TOUCHED),
    };
    const host = hostWith((path) =>
      path === "/nas/lost.ts" ? Promise.reject(new Error("host down")) : Promise.resolve(stats[path] ?? null),
    );
    renderWelcome({
      host,
      recent: [
        recent("/data/same.ts"),
        recent("/data/gone.ts"),
        recent("/data/grown.ts"),
        recent("/data/touched.ts"),
        recent("/data/folder.ts"),
        recent("/data/undated.ts", { modifiedMs: null }),
        recent("/nas/lost.ts"),
      ],
    });
    await waitFor(() =>
      expect(screen.getAllByTestId("recent-row").map((r) => r.dataset["state"])).toEqual([
        "ok",
        "missing",
        "changed",
        "changed",
        "missing",
        "ok",
        "unknown",
      ]),
    );
    // Taille, emplacement et date d'ouverture notés.
    const same = within(row("same.ts"));
    expect(same.getByTestId("recent-size")).toHaveTextContent("1,79 Mo");
    expect(same.getByTestId("recent-dir")).toHaveTextContent("/data/");
    expect(same.getByTestId("recent-opened")).toHaveTextContent("13/12/2026 14:05");
    expect(same.getByTestId("recent-state")).toHaveTextContent("Disponible");
    expect(same.queryByTestId("recent-info")).toBeNull();
    // Disparu, ou remplacé par un dossier : introuvable.
    expect(within(row("gone.ts")).getByTestId("recent-state")).toHaveTextContent("Introuvable");
    expect(within(row("gone.ts")).getByTestId("recent-info")).toHaveTextContent(
      "Fichier introuvable : déplacé, supprimé ou support déconnecté",
    );
    expect(within(row("folder.ts")).getByTestId("recent-state")).toHaveTextContent("Introuvable");
    // Taille ou date changées depuis l'ouverture : modifié, avec ce qu'en dit l'hôte.
    expect(within(row("grown.ts")).getByTestId("recent-state")).toHaveTextContent("Modifié");
    expect(within(row("grown.ts")).getByTestId("recent-info")).toHaveTextContent(
      "Modifié depuis sa dernière ouverture : 2,00 Ko, le 12/12/2026 09:30",
    );
    expect(within(row("touched.ts")).getByTestId("recent-info")).toHaveTextContent(
      "Modifié depuis sa dernière ouverture : 1,79 Mo, le 14/12/2026 08:00",
    );
    // Date non notée : seule la taille se compare.
    expect(within(row("undated.ts")).getByTestId("recent-state")).toHaveTextContent("Disponible");
    // `Host.stat` en échec : dit, jamais « disponible ».
    expect(within(row("lost.ts")).getByTestId("recent-state")).toHaveTextContent("État inconnu");
    expect(within(row("lost.ts")).getByTestId("recent-info")).toHaveTextContent(
      "État du fichier non vérifié : l’hôte n’a pas répondu",
    );
    expect(error).toHaveBeenCalledWith("recent file stat failed", expect.any(Error));
    error.mockRestore();
    // Pas de zone de dépôt tant que l'hôte ne sait pas déposer un fichier (M6b).
    expect(screen.queryByText(/Glissez/)).toBeNull();
  });

  test("recent list is a single tab stop and opens the active file", async () => {
    const transport = new FakeTransport().on("open", () => 7);
    renderWelcome({
      transport,
      recent: [recent("/data/a.ts"), recent("/data/b.ts"), recent("/data/c.ts")],
    });
    const list = screen.getByRole("listbox", { name: "Fichiers récents" });
    const options = within(list).getAllByRole("option");
    // Un seul arrêt de tabulation : la liste ; les lignes n'en sont pas.
    expect(list).toHaveAttribute("tabindex", "0");
    for (const o of options) expect(o).not.toHaveAttribute("tabindex");
    act(() => list.focus());
    expect(list).toHaveAttribute("aria-activedescendant", options[0]?.id);
    fireEvent.keyDown(list, { key: "ArrowDown" });
    expect(list).toHaveAttribute("aria-activedescendant", options[1]?.id);
    expect(options[1]).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(list, { key: "End" });
    expect(list).toHaveAttribute("aria-activedescendant", options[2]?.id);
    fireEvent.keyDown(list, { key: "ArrowDown" });
    expect(list).toHaveAttribute("aria-activedescendant", options[2]?.id);
    fireEvent.keyDown(list, { key: "Home" });
    fireEvent.keyDown(list, { key: "Enter" });
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "open", request: { path: "/data/a.ts" } }));
    fireEvent.click(options[1] as HTMLElement);
    await waitFor(() => expect(transport.calls).toContainEqual({ method: "open", request: { path: "/data/b.ts" } }));
  });

  test("host answers for a previous recent list are ignored", async () => {
    const pending: ((s: FileStat | null) => void)[] = [];
    const host = hostWith(
      () =>
        new Promise<FileStat | null>((resolve) => {
          pending.push(resolve);
        }),
    );
    const { store } = renderWelcome({ host, recent: [recent("/data/a.ts", { size: 10 })] });
    await waitFor(() => expect(pending).toHaveLength(1));
    // Fichier rouvert entre-temps : nouvelle taille notée, nouvelle lecture.
    act(() => store.getState().updatePrefs({ recent: [recent("/data/a.ts", { size: 20 })] }));
    await waitFor(() => expect(pending).toHaveLength(2));
    // Réponse de la liste précédente (taille 20 ≠ 10 notés alors) : ignorée.
    await settle(() => pending[0]?.(file(20, MODIFIED)));
    expect(row("a.ts")).toHaveAttribute("data-state", "checking");
    await settle(() => pending[1]?.(file(20, MODIFIED)));
    expect(row("a.ts")).toHaveAttribute("data-state", "ok");
  });

  test("clearing the recent list leaves the open button", () => {
    const { store } = renderWelcome({ recent: [recent("/data/a.ts")] });
    fireEvent.click(screen.getByRole("button", { name: "Effacer la liste" }));
    expect(store.getState().prefs.recent).toEqual([]);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.getByText("Aucun fichier ouvert récemment.")).toBeInTheDocument();
    fireEvent.click(screen.getByTestId("welcome-open"));
    expect(screen.getByRole("dialog", { name: "Ouvrir un fichier" })).toBeInTheDocument();
  });
});
