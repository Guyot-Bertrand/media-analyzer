// Ouverture d'un enregistrement du mock comme le ferait l'utilisateur : accueil (aucune session à
// la première relecture de l'état, appel `session` enregistré avant l'ouverture), dialogue
// d'ouverture, chemin enregistré (`open {path: "<fichier>"}`), Entrée, puis session prête.
import { expect, type Page } from "@playwright/test";

/** Ouvre le fichier de l'enregistrement `name` (`ts_ref` ⇒ `ts_ref.ts`) depuis l'accueil. */
export async function openRecorded(page: Page, name: string, file: string): Promise<void> {
  await page.goto(`./?mock=${name}`);
  await expect(page.getByTestId("welcome")).toBeVisible();
  await page.getByTestId("welcome-open").click();
  await page.getByTestId("open-path").fill(file);
  await page.getByTestId("open-path").press("Enter");
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
}
