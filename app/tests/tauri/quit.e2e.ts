// « Quitter l'application » (menu Fichier) dans la fenêtre : la fenêtre se ferme, le processus se
// termine avec le code 0 (écrit par l'enveloppe du lancement, `wdio.conf.ts`) et son dossier de
// travail est vidé (bases de la session retirées).
import { existsSync, readFileSync } from "node:fs";
import { $, browser, expect } from "@wdio/globals";
import { instancePids, session, waitFrame, waitOpened } from "./harness";

/** Attente bornée de la fin du processus (garde, pas un minutage). */
const EXIT_TIMEOUT_MS = 20_000;

describe("quit", () => {
  it("quit closes the window and the process exits with code 0", async () => {
    const { file, exitFile } = session();
    if (file === null) throw new Error("quit.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await waitFrame(0);
    expect(instancePids()).toHaveLength(1);
    await $('//button[@aria-haspopup="menu"][normalize-space()="Fichier"]').click();
    const quit = $('//*[@role="menuitem"][contains(normalize-space(), "Quitter l’application")]');
    // La fenêtre disparaît pendant le clic : la réponse de WebDriver peut manquer.
    await quit.click().catch(() => undefined);
    const deadline = Date.now() + EXIT_TIMEOUT_MS;
    while (!existsSync(exitFile) && Date.now() < deadline) await browser.pause(50);
    expect(existsSync(exitFile)).toBe(true);
    expect(readFileSync(exitFile, "utf8").trim()).toBe("0");
    expect(instancePids()).toEqual([]);
  });
});
