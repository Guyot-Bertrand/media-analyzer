// Coque de l'écran principal sur le pont (vrai moteur, corpus généré) : ouverture par le dialogue
// d'ouverture, dialogue d'erreur d'ouverture, disposition retrouvée après un rechargement.
import { copyFileSync, rmSync } from "node:fs";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, showOpenDialog, test } from "./fixtures";
import { analysed } from "./sweep";

// Analyses lancées dès la fin de l'indexation : le menu Analyse est lu une fois la passe terminée.
bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n' });

test("open dialog opens a corpus file and enables the video tabs", async ({ app }) => {
  await app.openFile("ts_ref.ts");
  const { page } = app;
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
  // Première piste vidéo sélectionnée : les cinq onglets, Vidéo actif ; Alt+2 ouvre Syntaxe.
  // Onglets de la vue centrale (le panneau Données a les siens).
  const views = page.getByRole("tablist", { name: "Vues d’analyse" });
  await expect(views.getByRole("tab")).toHaveText(["Vidéo", "Syntaxe", "Transport", "Débits", "Timing"]);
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

test("recent files panel reopens a file and says a removed one is missing", async ({ app }, info) => {
  const { page } = app;
  const gone = info.outputPath("gone.ts");
  copyFileSync(corpusFile("ts_ref.ts"), gone);
  await app.openPath(gone);
  await app.openFile("ts_ref.ts");
  rmSync(gone);
  const recent = page.getByTestId("toolbar-recent");
  await recent.click();
  const rows = page.getByTestId("recent-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.filter({ hasText: "gone.ts" })).toHaveAttribute("data-state", "missing");
  // Échap : panneau fermé, le focus revient au bouton.
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("recent-panel")).toHaveCount(0);
  await expect(recent).toBeFocused();
  // Fichier disparu choisi (Entrée) : rien n'est ouvert, l'écran principal garde son fichier.
  await recent.click();
  await expect(page.getByTestId("recent-list")).toBeFocused();
  await expect(rows.filter({ hasText: "gone.ts" })).toHaveAttribute("data-state", "missing");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recent-panel")).toBeVisible();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await expect(page.getByTestId("shell")).toBeVisible();
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
  await page.keyboard.press("Escape");
  // Fichier présent (Entrée sur le premier) : rouvert.
  await recent.click();
  await expect(page.getByTestId("recent-list")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("recent-panel")).toHaveCount(0);
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
});

test("analysis and help menus follow the state of the analyses", async ({ app }) => {
  const { page } = app;
  await analysed(app, "ts_ref.ts");
  const item = (name: RegExp) => page.getByRole("menuitem", { name });
  await page.getByRole("button", { name: "Analyse" }).click();
  // Passe terminée : rien à interrompre, relancer est permis (comme « Relancer » de la vue Transport).
  await expect(item(/Lancer TR 101 290/)).not.toHaveAttribute("aria-disabled", "true");
  await expect(item(/Interrompre/)).toHaveAttribute("aria-disabled", "true");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await page.getByRole("button", { name: "Aide" }).click();
  await item(/À propos/).click();
  const about = page.getByRole("dialog", { name: "À propos" });
  await expect(about.getByTestId("about-version")).toContainText(/\d+\.\d+\.\d+/);
  await page.keyboard.press("Escape");
  await expect(about).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Aide" })).toBeFocused();
  await expect(page.getByRole("button", { name: "Outils" })).toHaveCount(0);
});

test("tab leds header and status bar show what the engine renders", async ({ app }) => {
  const { page } = app;
  await analysed(app, "ts_ref.ts");
  // En-tête : codec et définition à côté du PID ; barre d'état : format, paquets, programmes.
  await expect(page.getByTestId("stream-head")).toHaveText("0x0100 · HEVC Main 10 · 1280 × 720p50");
  await expect(page.getByTestId("status-format")).toHaveText("MPEG-2 TS · 188 o · 1 programme");
  // ts_ref après ses passes : transport sans faute ⇒ « information », jamais « conforme » (des
  // indicateurs peuvent être non évaluables) ; syntaxe contrôlée sans faute ⇒ « conforme ».
  const views = page.getByRole("tablist", { name: "Vues d’analyse" });
  const transportLed = views.getByTestId("tab-led-transport").locator(".led");
  await expect(transportLed).toHaveAttribute("data-state", "info");
  await expect(views.getByTestId("tab-led-syntax").locator(".led")).toHaveAttribute("data-state", "ok");
  await expect(views.getByTestId("tab-led-video")).toHaveCount(0);

  await app.openFile("mpts_3prog.ts");
  await expect(page.getByTestId("status-format")).toHaveText("MPEG-2 TS · 188 o · 3 programmes");

  await app.openFile("es_h264.h264");
  await expect(page.getByTestId("status-format")).toHaveText("ES H.264");
  await expect(page.getByTestId("stream-head")).toHaveText("H.264 High · 1280 × 720p25");
});
