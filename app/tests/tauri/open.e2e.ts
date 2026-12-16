// Ouverture dans la fenêtre : fichier passé à la commande sous un chemin à espaces, accents et
// apostrophe (copie de `ts_cbr25` dans « « dossier é »/l'essai 1.ts »), première image affichée
// (numéro incrusté lu sur les pixels du canvas) ; puis « Ouvrir un fichier » (Ctrl+O), dont le
// dialogue natif rend le fichier injecté par `MA_TEST_DIALOG` (`h264_720p_closed`).
import { browser, expect } from "@wdio/globals";
import { guardConsole, session, testLog, waitFrame, waitOpened } from "./harness";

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

  it("native open dialog opens the chosen file", async () => {
    const { dialog } = session();
    if (dialog === null) throw new Error("open.e2e : dialogue injecté attendu (wdio.conf.ts)");
    await browser.keys(["Control", "o"]);
    await waitOpened(dialog);
    await waitFrame(0);
  });
});
