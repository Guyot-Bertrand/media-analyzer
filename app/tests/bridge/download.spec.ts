// « Télécharger puis ouvrir » sur le pont (M8c, NET.DL.01, NET.DL.02 ; vrai moteur, corpus généré
// servi en local par `test-http-server`, aucune requête hors de la machine). Destination par
// défaut : l'espace de travail du pont de test (`MA_WORK_DIR`, dossier temporaire supprimé avec
// lui). 1) `ts_ref.ts` téléchargé puis ouvert comme un fichier local : image 0 peinte. 2) Copie
// locale de `hls_cmaf` réduite à une variante : dossier annoncé avant de lancer (M8g), manifeste local
// ouvert, message « copie locale de <URL> » au rapport, texte reçu du serveur dans la vue Manifeste ;
// relancée, la copie est dite complétée dans le même dossier. Ruling 35 (la case et un seul bouton « Ouvrir ») : 3) playlist
// servie sans extension, case cochée : le moteur la lit comme HLS, la fenêtre de copie locale
// s'ouvre directement, sans avertissement ; 4) case décochée, URL en `.m3u8` : avertissement
// discret, Entrée l'ouvre directement depuis le serveur.
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { expectCopyFolder, expectCutPath, expectWindowFits } from "./copy-window";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { startTestHttpServer, type TestHttpServer } from "./http-server";

bridgePerFile();

test.use({ viewport: { width: 1920, height: 1080 } });

/** Attente bornée d'une étape du moteur (téléchargement, ouverture). */
const STEP_TIMEOUT_MS = 60_000;

let server: TestHttpServer | null = null;

test.afterEach(async () => {
  await server?.stop();
  server = null;
});

/** « Ouvrir une URL » (Ctrl+U), case « Télécharger puis ouvrir » cochée, `url` lancée. */
async function downloadUrl(page: Page, url: string): Promise<void> {
  await page.keyboard.press("Control+u");
  const field = page.getByTestId("open-url-field");
  await expect(field).toBeFocused();
  await field.fill(url);
  const box = page.getByTestId("open-url-download");
  await expect(box).not.toBeChecked();
  await box.check();
  await expect(page.getByTestId("open-url-dest-workspace")).toBeChecked();
  await page.getByTestId("open-url-open").click();
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
}

test("a TS file is downloaded to the workspace, then opened as a local file", async ({ app }) => {
  covers("NET.DL.01");
  test.setTimeout(120_000);
  const { page } = app;
  server = await startTestHttpServer(dirname(corpusFile("ts_ref.ts")));
  await downloadUrl(page, server.url("ts_ref.ts"));
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("download-panel")).toBeHidden();
  // Ouvert comme un fichier local : image 0 peinte.
  await expect(page.locator("canvas").first()).toBeVisible();
  await expect(page.getByTestId("video-info")).toContainText("Prés. 0", { timeout: STEP_TIMEOUT_MS });
});

test("hls_cmaf copied with one variant opens as a local manifest", async ({ app }) => {
  covers("NET.DL.02", "COPY.PATH.01", "COPY.OPEN.01", "COPY.RESUME.01");
  test.setTimeout(180_000);
  const { page } = app;
  server = await startTestHttpServer(dirname(corpusFile("hls_cmaf/master.m3u8")));
  const url = server.url("master.m3u8");
  await downloadUrl(page, url);
  const dialog = page.getByTestId("hls-copy-dialog");
  await expect(dialog.getByTestId("hls-copy-variant")).toHaveCount(2, { timeout: STEP_TIMEOUT_MS });
  const folder = await expectCopyFolder(dialog, server.origin, "Un dossier sera créé pour cette copie");
  await expectCutPath(page, dialog);
  // Une variante : la 2e décochée.
  await dialog.getByTestId("hls-copy-variant").nth(1).getByRole("checkbox").uncheck();
  const start = dialog.getByTestId("hls-copy-start");
  await expect(start).not.toHaveAttribute("aria-disabled", "true", { timeout: STEP_TIMEOUT_MS });
  await start.click();
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("download-panel")).toBeHidden();
  // Message d'information « copie locale de <URL d'origine> ».
  const copyRow = page.getByTestId("report-row").filter({ hasText: "Copie locale de" });
  await expect(copyRow).toHaveCount(1, { timeout: STEP_TIMEOUT_MS });
  await expect(copyRow).toContainText(url);
  // Vue Manifeste du maître : le texte reçu, pas celui que la copie a réécrit (`v1/` pour la 1re variante,
  // adresse absolue pour l'autre).
  await page.locator("#tab-manifest").click();
  await page.getByRole("radio", { name: /maître/i }).click();
  const manifest = page.getByTestId("manifest-view");
  await expect(manifest).toContainText("v0/index.m3u8", { timeout: STEP_TIMEOUT_MS });
  await expect(manifest).toContainText("v1/index.m3u8");
  await expect(manifest).not.toContainText(`${server.origin}/v1/index.m3u8`);
  // Relancée : la même copie, complétée.
  await downloadUrl(page, url);
  await expect(dialog.getByTestId("copy-folder")).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  expect(await expectCopyFolder(dialog, server.origin, "Une copie de cette adresse existe déjà")).toBe(folder);
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
});

test("an extensionless HLS playlist, box checked, goes straight to the HLS copy window", async ({ app }) => {
  covers("NET.DL.01", "NET.DL.02");
  test.setTimeout(180_000);
  const { page } = app;
  // Maître de hls_cmaf servi aussi sous un nom sans extension : seul le contenu dit HLS.
  const dir = mkdtempSync(join(tmpdir(), "ma-dl-playlist-"));
  try {
    cpSync(dirname(corpusFile("hls_cmaf/master.m3u8")), dir, { recursive: true });
    cpSync(join(dir, "master.m3u8"), join(dir, "live"));
    server = await startTestHttpServer(dir);
    await downloadUrl(page, server.url("live"));
    const dialog = page.getByTestId("hls-copy-dialog");
    await expect(dialog.getByTestId("hls-copy-variant")).toHaveCount(2, { timeout: STEP_TIMEOUT_MS });
    await expect(page.getByTestId("open-url-direct-warn")).toHaveCount(0);
    await expect(page.getByTestId("open-url-failure")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("box unchecked, a .m3u8 URL warns discreetly and Enter opens it directly from the server", async ({ app }) => {
  covers("NET.DL.01");
  test.setTimeout(180_000);
  const { page } = app;
  server = await startTestHttpServer(dirname(corpusFile("hls_cmaf/master.m3u8")));
  await page.keyboard.press("Control+u");
  const field = page.getByTestId("open-url-field");
  await field.fill(server.url("master.m3u8"));
  await expect(page.getByTestId("open-url-download")).not.toBeChecked();
  await expect(page.getByTestId("open-url-direct-warn")).toContainText("Ouverte directement depuis le serveur");
  await field.press("Enter");
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: STEP_TIMEOUT_MS });
  // Ouverte depuis le serveur : aucun téléchargement suivi, pas de copie locale.
  await expect(page.getByTestId("download-panel")).toBeHidden();
  await expect(page.locator("#tab-manifest")).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("report-row").filter({ hasText: "Copie locale de" })).toHaveCount(0);
});

// Revue M7 : à 1366 × 768 (écran du porteur), la fenêtre de choix d'un maître à dix variantes
// tient dans l'écran, « Télécharger » visible (la liste défile seule).
test.describe("at 1366×768", () => {
  test.use({ viewport: { width: 1366, height: 768 } });

  test("the HLS copy window of a ten-variant master fits the screen", async ({ app }) => {
    covers("NET.DL.02");
    test.setTimeout(120_000);
    const { page } = app;
    const dir = mkdtempSync(join(tmpdir(), "ma-dl-ten-"));
    try {
      const src = dirname(corpusFile("hls_cmaf/master.m3u8"));
      cpSync(src, dir, { recursive: true });
      const master = readFileSync(join(src, "master.m3u8"), "utf8");
      const lines = master.split("\n").filter((l) => l.startsWith("#EXT-X-STREAM-INF"));
      const body = Array.from({ length: 10 }, (_, i) => `${lines[i % 2] ?? ""}\nv${i % 2}/index.m3u8\n`).join("");
      writeFileSync(join(dir, "master.m3u8"), `#EXTM3U\n#EXT-X-VERSION:7\n${body}`);
      server = await startTestHttpServer(dir);
      await downloadUrl(page, server.url("master.m3u8"));
      const dialog = page.getByTestId("hls-copy-dialog");
      await expect(dialog.getByTestId("hls-copy-variant")).toHaveCount(10, { timeout: STEP_TIMEOUT_MS });
      await expect(dialog.getByTestId("hls-copy-estimate")).toContainText("place libre", { timeout: STEP_TIMEOUT_MS });
      await expectWindowFits(page, dialog, "hls-copy-start");
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
