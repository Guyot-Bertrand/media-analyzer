// Fichiers récents de l'écran d'accueil dans la fenêtre Tauri (UI.WELCOME.01, ajout de la question 14
// du 2026-12-20) : une copie d'un fichier du corpus, dans un dossier temporaire retiré à la fin, est
// ouverte (dépôt injecté par `test_drop`, feature `test-hooks`) puis fermée ; modifiée sur le disque,
// elle est dite « Modifié » ; supprimée, « Introuvable ». L'accueil relit l'état des récents
// (`Host.stat`) à chaque affichage : un autre fichier est ouvert puis fermé pour y revenir. Le vrai
// glisser-déposer depuis le bureau, que WebDriver ne sait pas faire, est vérifié à la main (recette).
import { appendFileSync, copyFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, invoke, session, until, waitFilesReady, waitOpened } from "./harness";

/** Ferme le fichier ouvert (menu Fichier › Fermer) et attend l'écran d'accueil. */
async function closeFile(): Promise<void> {
  await $(".titlebar-menus .menu:first-child .menu-button").click();
  await $(".titlebar-menus .menu:first-child .menu-list > :nth-child(3)").click();
  await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed());
}

/** Ouvre `path` par un dépôt sur la fenêtre et attend qu'il soit ouvert. */
async function open(path: string): Promise<void> {
  await invoke("test_drop", { paths: [path] });
  await waitOpened(path);
}

/**
 * État du récent dont le nom est `name` : attribut `data-state` et texte affiché (« Disponible »,
 * « Modifié »…), lus par `textContent` (même hors de la vue) ; `null` sans lui.
 */
async function stateOf(name: string): Promise<string | null> {
  return browser.execute((wanted: string) => {
    for (const row of document.querySelectorAll('[data-testid="recent-row"]')) {
      if (row.querySelector(".recent-name")?.textContent?.trim() === wanted) {
        const shown = row.querySelector('[data-testid="recent-state"]')?.textContent?.trim() ?? "";
        return `${row.getAttribute("data-state")}:${shown}`;
      }
    }
    return null;
  }, name);
}

describe("recent files", () => {
  guardConsole();
  const dir = mkdtempSync(join(tmpdir(), "ma-recent-e2e-"));
  const copy = join(dir, "copie.ts");
  const other = (): string => join(session().corpus, "ts_ref.ts");

  before(async () => {
    copyFileSync(join(session().corpus, "h264_720p_closed.ts"), copy);
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
    await waitFilesReady();
  });

  after(() => rmSync(dir, { recursive: true, force: true }));

  it("a recent file modified then removed is said so on the welcome screen", async () => {
    covers("UI.WELCOME.01");
    await open(copy);
    await closeFile();
    await until("copie disponible", async () => (await stateOf("copie.ts")) === "ok:Disponible");
    // Taille changée sur le disque : « Modifié » au prochain affichage de l'accueil.
    appendFileSync(copy, Buffer.alloc(188 * 10));
    await open(other());
    await closeFile();
    await until("copie modifiée", async () => (await stateOf("copie.ts")) === "changed:Modifié");
    // Supprimée : « Introuvable ».
    rmSync(copy);
    await open(other());
    await closeFile();
    await until("copie introuvable", async () => (await stateOf("copie.ts")) === "missing:Introuvable");
    expect(await stateOf("ts_ref.ts")).toBe("ok:Disponible");
  });
});
