// Coque de l'écran principal sur le pont (vrai moteur, corpus généré) : ouverture par le dialogue
// d'ouverture, dialogue d'erreur d'ouverture, disposition retrouvée après un rechargement.
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, showOpenDialog, test } from "./fixtures";

bridgePerFile();

test("open dialog opens a corpus file and enables the video tabs", async ({ app }) => {
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
  // Première piste vidéo sélectionnée : les quatre onglets, Vidéo actif ; Alt+2 ouvre Syntaxe.
  // Onglets de la vue centrale (le panneau Données a les siens).
  const views = page.getByRole("tablist", { name: "Vues d’analyse" });
  await expect(views.getByRole("tab")).toHaveText(["Vidéo", "Syntaxe", "Transport", "Débits"]);
  await expect(views.getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Alt+Digit2");
  await expect(views.getByRole("tab", { name: "Syntaxe" })).toHaveAttribute("aria-selected", "true");
});

test("opening a missing file explains it without system codes", async ({ app }) => {
  const { page } = app;
  await showOpenDialog(page);
  const field = page.getByTestId("open-path");
  await field.fill("/nonexistent-media-analyzer/absent.ts");
  await field.press("Enter");
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("Impossible de lire ce fichier");
  await expect(dialog).toContainText("/nonexistent-media-analyzer/absent.ts");
  const text = (await dialog.textContent()) ?? "";
  expect(text).not.toMatch(/Error:|errno|os error|ENOENT|\s{2,}at /);
  await page.getByRole("button", { name: "Choisir un autre fichier…" }).click();
  await expect(dialog).toHaveCount(0);
  // Dialogue d'ouverture rouvert sur le chemin en échec, à corriger.
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("/nonexistent-media-analyzer/absent.ts");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("welcome")).toBeVisible();
});

test("panel layout survives a reload", async ({ app }) => {
  covers("UI.LAYOUT.02");
  const { page } = app;
  await page.setViewportSize({ width: 1920, height: 1080 });
  // L'écran principal n'existe qu'avec un fichier prêt : ouvert ici, quel que soit l'état laissé
  // par les autres tests.
  await app.openFile("ts_ref.ts");
  const structure = page.getByTestId("panel-structure");
  await expect(structure).toBeVisible();
  const before = (await structure.boundingBox())?.width ?? 0;
  // Séparateur structure | centre tiré de 120 px vers la droite.
  const separator = page.locator('[role="separator"][aria-controls="structure"]');
  const s = await separator.boundingBox();
  if (s === null) throw new Error("séparateur sans boîte");
  await page.mouse.move(s.x + s.width / 2, s.y + s.height / 2);
  await page.mouse.down();
  await page.mouse.move(s.x + s.width / 2 + 120, s.y + s.height / 2, { steps: 4 });
  await page.mouse.up();
  const resized = (await structure.boundingBox())?.width ?? 0;
  expect(Math.abs(resized - before - 120)).toBeLessThan(4);
  // Rapport masqué par Ctrl+2.
  await page.keyboard.press("Control+Digit2");
  await expect(page.getByTestId("rail-report")).toBeVisible();
  await page.reload();
  await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
  await expect(page.getByTestId("rail-report")).toBeVisible();
  await expect(page.getByTestId("panel-report")).toHaveCount(0);
  const after = (await structure.boundingBox())?.width ?? 0;
  expect(Math.abs(after - resized)).toBeLessThan(2);
  // Ctrl+2 de nouveau : rapport réaffiché.
  await page.keyboard.press("Control+Digit2");
  await expect(page.getByTestId("panel-report")).toBeVisible();
});
