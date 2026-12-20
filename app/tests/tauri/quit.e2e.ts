// « Quitter l'application » (menu Fichier) dans la fenêtre : la fenêtre se ferme, le processus se
// termine avec le code 0 (écrit par l'enveloppe du lancement, `wdio.conf.ts`) et son dossier de
// travail est vidé (bases de la session retirées, SET.WORK.01).
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { assertNoConsoleErrors, instancePids, session, waitFrame, waitOpened } from "./harness";

/** Attente bornée de la fin du processus (garde, pas un minutage). */
const EXIT_TIMEOUT_MS = 20_000;

describe("quit", () => {
  it("quit closes the window and the process exits with code 0", async () => {
    covers("SET.WORK.01");
    const { file, exitFile, workDir } = session();
    if (file === null) throw new Error("quit.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
    await waitFrame(0);
    expect(instancePids()).toHaveLength(1);
    // La base du fichier ouvert existe avant de quitter.
    expect(readdirSync(workDir).some((n) => n.endsWith(".sqlite"))).toBe(true);
    // Garde de console.error avant que la fenêtre ne disparaisse.
    await assertNoConsoleErrors();
    await $('//button[@aria-haspopup="menu"][normalize-space()="Fichier"]').click();
    const quit = $('//*[@role="menuitem"][contains(normalize-space(), "Quitter l’application")]');
    // La fenêtre disparaît pendant le clic : la réponse de WebDriver peut manquer. Une erreur du
    // clic n'est admise que si l'application s'est bien terminée (fichier de sortie écrit), quel
    // que soit son texte ; sinon elle est rendue telle quelle.
    const clickErrors: unknown[] = [];
    await quit.click().catch((e: unknown) => clickErrors.push(e));
    const deadline = Date.now() + EXIT_TIMEOUT_MS;
    while (!existsSync(exitFile) && Date.now() < deadline) await browser.pause(50);
    const [clickError] = clickErrors;
    if (!existsSync(exitFile) && clickError !== undefined) {
      throw clickError instanceof Error ? clickError : new Error("clic sur « Quitter l’application » en échec", { cause: clickError });
    }
    expect(existsSync(exitFile)).toBe(true);
    expect(readFileSync(exitFile, "utf8").trim()).toBe("0");
    expect(instancePids()).toEqual([]);
    expect(readdirSync(workDir)).toEqual([]);
  });
});
