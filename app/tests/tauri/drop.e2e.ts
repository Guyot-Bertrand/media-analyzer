// Dépôt de fichiers sur la fenêtre, injecté par la commande `test_drop` (feature `test-hooks` :
// WebDriver ne sait pas glisser un fichier du bureau) : un dossier est refusé avec un message ;
// un fichier déposé sur l'écran d'accueil s'ouvre ; plusieurs fichiers déposés sur l'écran
// principal : le premier s'ouvre, les autres sont signalés.
import { join } from "node:path";
import { $, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, invoke, session, testLog, until, waitFilesReady, waitFrame, waitOpened } from "./harness";

/** Texte du message de dépôt, `null` s'il n'est pas affiché. */
async function notice(): Promise<string | null> {
  const el = $('[data-testid="drop-notice"]');
  return (await el.isExisting()) ? (await el.getText()).replace(/[\u00a0\u202f]/g, " ") : null;
}

describe("drop", () => {
  guardConsole();

  before(async () => {
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
    await waitFilesReady();
  });

  it("dropped directory is refused with a message", async () => {
    await invoke("test_drop", { paths: [session().corpus] });
    await until(
      "message du dossier refusé",
      async () => (await notice()) === "Un dossier ne peut pas être ouvert : déposez un fichier.",
    );
    expect(await $('[data-testid="welcome"]').isDisplayed()).toBe(true);
  });

  it("file dropped on the welcome screen opens", async () => {
    covers("UI.WELCOME.01");
    const file = join(session().corpus, "ts_cbr25.ts");
    await invoke("test_drop", { paths: [file] });
    await waitOpened(file);
    await waitFrame(0);
    expect(testLog().filter((l) => l["event"] === "drop")).toContainEqual({ event: "drop", paths: [file] });
  });

  it("several dropped files open the first and report the others", async () => {
    const first = join(session().corpus, "h264_720p_closed.ts");
    const other = join(session().corpus, "ts_ref.ts");
    await invoke("test_drop", { paths: [first, other] });
    await waitOpened(first);
    await waitFrame(0);
    await until("message des fichiers ignorés", async () => (await notice()) === "1 autre fichier ignoré");
  });
});
