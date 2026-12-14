// Fenêtre des réglages sur le mock d'enregistrements (`tr_cc`, ouvert depuis l'accueil) : ouverte
// depuis l'onglet Transport, elle s'ouvre sur la section TS / TR 101 290 (SET.PANEL.01). Seules
// des requêtes enregistrées sont en jeu (P26) : `settings` (relu à l'ouverture des réglages) et
// celles de l'écran principal ; la vue Transport n'est pas affirmée ici (tableau de bord du pont :
// `tests/bridge/transport.spec.ts`), aucune écriture des réglages n'est faite.
import { expect, test } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { openRecorded } from "./open";

test("settings open on the tr 101 290 section from the transport tab", async ({ page }) => {
  covers("SET.PANEL.01");
  await openRecorded(page, "tr_cc", "tr_cc.ts");
  await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Transport" }).click();
  await expect(page.getByTestId("view")).toHaveAttribute("data-tab", "transport");
  await page.getByTestId("toolbar-settings").click();
  const dialog = page.getByRole("dialog", { name: "Réglages" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("tab", { name: "TS / TR 101 290" })).toHaveAttribute("aria-selected", "true");
  await expect(dialog.getByRole("tab", { name: "TS / TR 101 290" })).toBeFocused();
  // Réglages enregistrés relus : les 13 indicateurs actifs, « Tout cocher » coché.
  const panel = dialog.getByRole("tabpanel", { name: "TS / TR 101 290" });
  await expect(panel.getByTestId(/^set-ind-/)).toHaveCount(13);
  await expect(panel.getByTestId("settings-check-all")).toBeChecked();
  await expect(panel.getByTestId("set-ind-1.4")).toBeChecked();
  // L'écran derrière est inerte ; Échap ferme sans rien écrire et rend le focus.
  await expect(page.getByTestId("shell")).toHaveAttribute("inert", "");
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(page.getByTestId("toolbar-settings")).toBeFocused();
});
