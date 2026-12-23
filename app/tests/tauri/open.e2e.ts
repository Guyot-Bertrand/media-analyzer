// Ouverture dans la fenêtre : fichier passé à la commande sous un chemin à espaces, accents et
// apostrophe (copie de `ts_cbr25` dans « « dossier é »/l'essai 1.ts »), première image affichée
// (numéro incrusté lu sur les pixels du canvas) ; puis « Ouvrir un fichier » (Ctrl+O), notre fenêtre
// d'ouverture (plus de dialogue natif, revue finale de M8b) qui ouvre `h264_720p_closed` ; enfin le
// menu Fichier : « Ouvrir… » affiche la même fenêtre, « Ouvrir une URL… » (Ctrl+U) sa boîte.
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, openByDialog, session, testLog, until, waitFrame, waitOpened } from "./harness";

/** Bouton du menu Fichier de la barre de titre. */
const FILE_MENU = '//button[@aria-haspopup="menu"][normalize-space()="Fichier"]';

/** Entrée du menu ouvert dont le libellé contient `label`. */
const menuItem = (label: string) => $(`//*[@role="menuitem"][.//*[contains(@class, "menu-item-label")][normalize-space()="${label}"]]`);

describe("open", () => {
  guardConsole();

  it("file passed on the command line opens on its first frame", async () => {
    const { file } = session();
    if (file === null) throw new Error("open.e2e : fichier de la commande attendu (wdio.conf.ts)");
    expect(file).toContain("« dossier é »/l'essai 1.ts");
    await waitOpened(file);
    await waitFrame(0);
    // La fenêtre a reçu le chemin tel quel.
    expect(testLog().filter((l) => l["event"] === "initial_path")).toEqual([{ event: "initial_path", path: file }]);
  });

  it("our open dialog (Ctrl+O) opens the chosen file", async () => {
    covers("UI.OPEN.01");
    const { dialog } = session();
    if (dialog === null) throw new Error("open.e2e : fichier à ouvrir par la fenêtre attendu (wdio.conf.ts)");
    await openByDialog(dialog);
    await waitFrame(0);
  });

  it("file menu: Open shows our dialog, Open URL (Ctrl+U) shows its box", async () => {
    covers("UI.URL.01", "UI.OPEN.01");
    await $(FILE_MENU).click();
    const openItem = menuItem("Ouvrir…");
    await openItem.waitForDisplayed({ timeout: 10_000 });
    const urlItem = menuItem("Ouvrir une URL…");
    expect(await urlItem.isDisplayed()).toBe(true);
    expect(await urlItem.$(".menu-item-keys").getText()).toBe("Ctrl+U");
    expect(await openItem.$(".menu-item-keys").getText()).toBe("Ctrl+O");
    // « Ouvrir… » : notre fenêtre d'ouverture, jamais un dialogue du système.
    await openItem.click();
    await $('[data-testid="open-dialog"]').waitForDisplayed({ timeout: 10_000 });
    await browser.keys("Escape");
    await until("fenêtre d'ouverture fermée", async () => !(await $('[data-testid="open-dialog"]').isExisting()));
    // « Ouvrir une URL… » : la boîte de saisie de l'URL.
    await $(FILE_MENU).click();
    await menuItem("Ouvrir une URL…").waitForDisplayed({ timeout: 10_000 });
    await menuItem("Ouvrir une URL…").click();
    await $('[data-testid="open-url-field"]').waitForDisplayed({ timeout: 10_000 });
    await browser.keys("Escape");
    await until("boîte d'URL fermée", async () => !(await $('[data-testid="open-url-field"]').isExisting()));
  });
});
