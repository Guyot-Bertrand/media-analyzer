// Barre d'état sur le pont (vrai moteur, corpus généré) : mode de décodage avec le décodage matériel
// désactivé par les réglages (PERF.HW.01 ; le repli faute de VA-API ou sur erreur GPU, que le pont ne
// sait pas produire, est couvert par Vitest), indexation en cours puis annulée (UI.STATUS.01).
// L'indexation de h264_720p_closed est retenue à mi-parcours, premier GOP publié
// (fichier prêt), par le crochet du pont (`holdIndexOfSize`, feature `test-hooks`) jusqu'à son
// annulation : le pourcentage et « Annuler » s'observent sans dépendre du minutage. Pas ts_ref : ses
// images ne sont décidées qu'à la fin du fichier, il n'est prêt qu'indexé en entier.
import { statSync } from "node:fs";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

// Retenue armée sur la taille réelle du fichier du corpus (le pont confirme `HOLD: <taille>` ;
// sinon le lancement échoue en le disant).
bridgePerFile({
  settings: '[video]\nhw_decode = "off"\n',
  holdIndexOfSize: statSync(corpusFile("h264_720p_closed.ts")).size,
});

test("software decode is shown when hardware decoding is off", async ({ app }) => {
  covers("PERF.HW.01");
  await app.openFile("ts_ref.ts");
  const { page } = app;
  const bar = page.getByTestId("statusbar");
  await expect(bar.getByTestId("status-file")).toHaveText("ts_ref.ts");
  // Image décodée et affichée en logiciel, mode dit par la barre d'état.
  await expect(page.getByTestId("video-canvas")).toBeVisible();
  await expect(page.getByTestId("video-mode")).toHaveAttribute("data-mode", "software");
  const decode = bar.getByTestId("status-decode");
  await expect(decode).toHaveAttribute("data-mode", "software");
  await expect(decode).toHaveText("Décodage\u00a0: logiciel");
  // Indexation finie : la progression a disparu, la fin est dite.
  await expect(bar.getByTestId("status-index")).toHaveAttribute("data-state", "complete");
  await expect(bar.getByRole("progressbar")).toHaveCount(0);
  await expect(bar.getByTestId("status-index-text")).toHaveText("Indexation terminée");
  // Lancement automatique retenu par le décodage logiciel : la raison est dite, avec le réglage en cause.
  covers("PERF.LAUNCH.01");
  await expect(page.getByTestId("analysis-banner")).toContainText("Décodage matériel désactivé (réglages)");
});

test("indexing progress and cancel on h264_720p_closed", async ({ app }) => {
  covers("UI.STATUS.01");
  await app.openFile("h264_720p_closed.ts");
  const bar = app.page.getByTestId("statusbar");
  await expect(bar.getByTestId("status-file")).toHaveText("h264_720p_closed.ts");
  await expect(bar.getByTestId("status-size")).toHaveText("5,01\u00a0Mo");
  // Passe retenue après 8 192 paquets (1 540 096 octets sur 5 257 044, premier GOP publié) : 29 %.
  const index = bar.getByTestId("status-index");
  await expect(index).toHaveAttribute("data-state", "running");
  await expect(bar.getByTestId("status-index-text")).toHaveText("Indexation 29\u00a0%");
  await expect(bar.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "29");
  const cancel = bar.getByRole("button", { name: "Annuler" });
  await expect(cancel).toBeEnabled();
  await cancel.click();
  // Annulée : la progression et « Annuler » disparaissent, l'annulation est dite.
  await expect(index).toHaveAttribute("data-state", "cancelled");
  await expect(bar.getByTestId("status-index-text")).toHaveText("Indexation annulée");
  await expect(bar.getByRole("progressbar")).toHaveCount(0);
  await expect(cancel).toHaveCount(0);
});
