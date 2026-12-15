// Ouverture d'un fichier sur le pont (vrai moteur) : fenêtre d'ouverture dans le dossier du corpus
// généré, filtre des formats ouvrables, double-clic, départ du dossier du dernier fichier ouvert
// (UI.OPEN.01) ; fichiers fabriqués dans le dossier du test (texte, vide, sans droit de lecture) et
// dialogue d'erreur de chacun, application utilisable ensuite (STRUCT.OPEN.04) ; extension
// inconnue (copie de `ts_ref` en `.xyz`) : choix du format, association mémorisée, second fichier
// ouvert directement (STRUCT.OPEN.05).
import { chmodSync, copyFileSync, writeFileSync } from "node:fs";
import { basename, dirname } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, showOpenDialog, test } from "./fixtures";

bridgePerFile();

/** Saisie de `path` dans la fenêtre d'ouverture, puis Entrée. */
async function typePath(page: Page, path: string): Promise<void> {
  await showOpenDialog(page);
  await page.getByTestId("open-path").fill(path);
  await page.getByTestId("open-path").press("Enter");
}

test("the open window browses the corpus folder and starts from the last file", async ({ app, engine }) => {
  covers("UI.OPEN.01");
  const { page } = app;
  const corpus = dirname(corpusFile("ts_ref.ts"));
  corpusFile("es_h264_bin.bin");
  await showOpenDialog(page);
  const dialog = page.getByRole("dialog", { name: "Ouvrir un fichier" });
  const field = page.getByTestId("open-path");
  const entry = (name: string) => dialog.locator(`[data-testid="open-entry"][data-name="${name}"]`);
  await field.fill(`${corpus}/`);
  await field.press("Enter");
  await expect(field).toHaveValue(`${corpus}/`);
  await expect(entry("ts_ref.ts")).toBeVisible();
  await expect(entry("es_h264.h264")).toBeVisible();
  // Extension non ouvrable : seulement avec « Tous les fichiers ».
  await expect(entry("es_h264_bin.bin")).toHaveCount(0);
  await dialog.getByRole("checkbox", { name: "Tous les fichiers" }).check();
  await expect(entry("es_h264_bin.bin")).toBeVisible();
  // Fil d'Ariane du dossier courant.
  const crumbs = dialog.getByRole("navigation", { name: "Dossier courant" });
  await expect(crumbs.getByRole("button").last()).toHaveText(basename(corpus));

  await entry("ts_ref.ts").dblclick();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
  expect(engine.of("open").at(-1)?.request).toEqual({ path: `${corpus}/ts_ref.ts` });

  // Rouverte : la fenêtre part du dossier du dernier fichier ouvert.
  await showOpenDialog(page);
  await expect(field).toHaveValue(`${corpus}/`);
  await expect(entry("ts_ref.ts")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
});

/** Ouvre `path`, lit le dialogue d'erreur (titre, message), le ferme : retour à l'accueil. */
async function failedOpen(page: Page, path: string, title: string, message: string): Promise<void> {
  await typePath(page, path);
  const dialog = page.getByRole("alertdialog", { name: title });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(path);
  await expect(dialog).toContainText(message);
  const text = (await dialog.textContent()) ?? "";
  expect(text).not.toMatch(/Error:|errno|os error|EACCES|ENOENT|\s{2,}at /);
  await dialog.getByRole("button", { name: "Fermer" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByTestId("welcome")).toBeVisible();
  await expect(page.getByTestId("welcome")).not.toHaveAttribute("inert");
}

test("text empty and unreadable files give explicit errors", async ({ app }, info) => {
  covers("STRUCT.OPEN.04");
  const { page } = app;
  const text = info.outputPath("notes.ts");
  const empty = info.outputPath("empty.ts");
  const locked = info.outputPath("locked.ts");
  writeFileSync(text, "Ceci est un fichier texte, pas un flux de transport.\n".repeat(64));
  writeFileSync(empty, "");
  copyFileSync(corpusFile("ts_ref.ts"), locked);
  chmodSync(locked, 0o000);
  try {
    await failedOpen(page, text, "Format non pris en charge pour l’instant", "Format non reconnu ou non pris en charge.");
    await failedOpen(page, empty, "Format non pris en charge pour l’instant", "Le fichier est vide : aucun contenu à analyser.");
    if (process.geteuid?.() === 0) {
      // Sous root, le mode 000 n'empêche pas la lecture : cas non vérifiable, dit tel quel.
      info.annotations.push({ type: "skip", description: "exécuté en root : cas accès refusé non vérifiable" });
    } else {
      await failedOpen(
        page,
        locked,
        "Impossible de lire ce fichier",
        "Accès refusé : droits insuffisants sur le fichier ou son dossier.",
      );
    }
  } finally {
    chmodSync(locked, 0o644);
  }
  // L'application reste utilisable : un fichier du corpus s'ouvre ensuite.
  await app.openFile("ts_ref.ts");
  await expect(page.locator(".titlebar-file-name")).toHaveText("ts_ref.ts");
});

test("an unknown extension asks for the format then opens directly", async ({ app, engine }, info) => {
  covers("STRUCT.OPEN.05");
  const { page } = app;
  const first = info.outputPath("first.xyz");
  const second = info.outputPath("second.xyz");
  copyFileSync(corpusFile("ts_ref.ts"), first);
  copyFileSync(corpusFile("ts_ref.ts"), second);

  // Extension inconnue : le moteur demande le format ; « MPEG-2 TS », association mémorisée.
  await typePath(page, first);
  const dialog = page.getByRole("dialog", { name: "Choisir le format du fichier" });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText(first);
  await expect(dialog.getByTestId("format-detected")).toHaveText("Format reconnu dans le contenu : MPEG-2 TS");
  await expect(dialog.getByRole("radio")).toHaveCount(4);
  await expect(dialog.getByRole("radio", { name: "MPEG-2 TS" })).toBeChecked();
  await expect(dialog.getByRole("checkbox")).toBeChecked();
  await dialog.getByRole("button", { name: "Ouvrir" }).click();
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  await expect(page.locator(".titlebar-file-name")).toHaveText("first.xyz");
  expect(engine.of("open").map((o) => o.request)).toEqual([
    { path: first },
    { path: first, format: "ts", remember: true },
  ]);

  // Second fichier .xyz : ouvert directement comme TS, sans format demandé ni imposé.
  await app.openPath(second);
  await expect(page.locator(".titlebar-file-name")).toHaveText("second.xyz");
  expect(engine.of("open").at(-1)?.request).toEqual({ path: second });
  // Une session `needs_format` ne devient jamais prête sans une seconde ouverture : l'association
  // a servi (son écriture sur disque est vérifiée par le moteur, `unknown_extension_asks_then_remembers`).
  await expect(page.getByTestId("format-dialog")).toHaveCount(0);
});
