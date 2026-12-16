// Fenêtre des réglages sur le pont (vrai moteur, corpus généré) : chaque réglage est changé dans la
// fenêtre, puis son effet est observé dans l'application et chez le moteur. Analyses à la demande
// (`analysis.launch = "on_demand"`) : la réanalyse TR 101 290 est celle que le moteur relance de
// lui-même au changement des réglages TR. Les réglages changés par un test restent pour les
// suivants (un pont par fichier) ; aucun test n'en dépend. Valeurs écrites en dur :
// - du manifeste du corpus : `h264_720p_closed` en 1280 × 720, 250 images, numéro d'image incrusté
//   (16 blocs de W/16 sur une bande de H/24 en haut de l'image, bit 0 à gauche, blanc = 1,
//   `code_modulo` 65 536) ; six erreurs 1.4 sur `tr_cc` ;
// - de H.264 (§7.4.2.1.1) : pic_width_in_mbs_minus1 = 1280 / 16 − 1 = 79 = 0x4f.
import { mkdirSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { analysisProposed, bridgePerFile, expect, test } from "./fixtures";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "on_demand"\n' });

// Fenêtre haute : rapport visible et arbre des jeux de paramètres entier (liste virtualisée).
test.use({ viewport: { width: 1920, height: 1600 } });

/** Espaces insécables ramenées à l'espace simple. */
const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

/** Fenêtre des réglages ouverte par le bouton de la barre d'outils (section de la vue courante). */
async function openSettings(page: Page): Promise<Locator> {
  await page.getByTestId("toolbar-settings").click();
  const dialog = page.getByRole("dialog", { name: "Réglages" });
  await expect(dialog.getByRole("tabpanel")).toBeVisible();
  return dialog;
}

/** OK, puis fenêtre refermée (réglages appliqués tels quels). */
async function ok(dialog: Locator): Promise<void> {
  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(dialog).toHaveCount(0);
}

/**
 * Numéro incrusté de l'image dessinée (bande du haut, lue sur les pixels du canvas WebGL2 de la
 * vue) ; `null` si le canvas n'est pas lisible. Image « Ajustée » : le canvas couvre l'image entière.
 */
function shownCode(page: Page): Promise<number | null> {
  return page.getByTestId("video-canvas").evaluate((c: HTMLCanvasElement) => {
    const gl = c.getContext("webgl2");
    if (gl === null) return null;
    const w = gl.drawingBufferWidth;
    const h = gl.drawingBufferHeight;
    // Centre de la bande (H/24 de haut), lignes comptées depuis le bas par readPixels.
    const y = h - 1 - Math.floor(h / 48);
    const row = new Uint8Array(w * 4);
    gl.readPixels(0, y, w, 1, gl.RGBA, gl.UNSIGNED_BYTE, row);
    let code = 0;
    for (let i = 0; i < 16; i++) {
      const x = Math.floor(((i + 0.5) * w) / 16);
      if ((row[x * 4] ?? 0) >= 128) code |= 1 << i;
    }
    return code;
  });
}

test("hardware decoding off shows software mode with correct frames", async ({ app, engine }) => {
  covers("SET.VIDEO.01");
  const { page } = app;
  await app.openFile("h264_720p_closed.ts");
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: 60_000 });
  // Onglet Vidéo ⇒ section Vidéo ; décodage matériel décoché.
  const dialog = await openSettings(page);
  await expect(dialog.getByRole("tab", { name: "Vidéo" })).toHaveAttribute("aria-selected", "true");
  const hw = dialog.getByRole("checkbox", { name: /Décodage matériel/ });
  await expect(hw).toBeChecked();
  await hw.uncheck();
  await ok(dialog);
  const written = engine.of("set_settings").at(-1)?.value as { video: { hw_decode: string } } | undefined;
  expect(written?.video.hw_decode).toBe("off");
  // Mode logiciel dit par la vue et par la barre d'état.
  await expect(page.getByTestId("video-mode")).toHaveAttribute("data-mode", "software");
  await expect(page.getByTestId("status-decode")).toHaveAttribute("data-mode", "software");
  // Images correctes : le numéro incrusté de l'image dessinée est celui de l'image demandée.
  for (const pres of [0, 137, 1, 249, 76]) {
    await page.getByTestId("goto-input").fill(String(pres));
    await page.getByTestId("goto-input").press("Enter");
    await expect(page.getByTestId("video-info")).toContainText(`Prés. ${pres}`);
    await expect.poll(() => shownCode(page)).toBe(pres % 65_536);
  }
});

test("new work dir receives the next file base and the old one nothing", async ({ app, bridge, engine }) => {
  covers("SET.LOG.01");
  const { page } = app;
  const bases = (dir: string): string[] => readdirSync(dir).filter((n) => n.endsWith(".sqlite"));
  // Nouveau dossier sous la racine du pont (retirée avec lui).
  const next = join(dirname(bridge.workDir), "work-next");
  mkdirSync(next, { recursive: true });
  await app.openFile("ts_ref.ts");
  expect(bases(bridge.workDir).length).toBeGreaterThan(0);
  expect(bases(next)).toEqual([]);
  // Section Journaux : dossier de travail saisi.
  const dialog = await openSettings(page);
  await dialog.getByRole("tab", { name: "Journaux" }).click();
  const field = dialog.getByRole("combobox", { name: "Dossier de travail" });
  await field.fill(next);
  await ok(dialog);
  const written = engine.of("set_settings").at(-1)?.value as { logs?: { work_dir: string | null } | null } | undefined;
  expect(written?.logs?.work_dir).toBe(next);
  // Le fichier ouvert garde sa base ; le suivant a la sienne dans le nouveau dossier.
  const before = bases(bridge.workDir);
  await app.openFile("tr_cc.ts");
  expect(bases(next).length).toBeGreaterThan(0);
  // L'ancien dossier ne reçoit plus rien : aucune base qui n'y était déjà.
  expect(bases(bridge.workDir).filter((n) => !before.includes(n))).toEqual([]);
});

test("disabling 1.4 removes 1.4 errors at reanalysis only", async ({ app }) => {
  covers("TS.TR.CFG.01");
  const { page } = app;
  await app.openFile("tr_cc.ts");
  await analysisProposed(page);
  await page.locator("#tab-transport").click();
  await page.getByTestId("tr-run").click();
  const state = page.getByTestId("tr-state");
  await expect(state).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  const rows = page.getByTestId("tr-row");
  const cc = page.locator('[data-testid="tr-row"][data-code="1.4"]');
  await expect(cc.getByTestId("tr-occ")).toHaveText("6");
  /** LED et occurrences de chaque indicateur sauf 1.4. */
  const others = async (): Promise<string[]> =>
    (
      await rows.evaluateAll((els) =>
        els.map((e) => `${(e as HTMLElement).dataset["code"]}:${(e as HTMLElement).dataset["led"]}:${e.querySelector('[data-testid="tr-occ"]')?.textContent ?? ""}`),
      )
    ).filter((r) => !r.startsWith("1.4:"));
  const othersBefore = await others();
  const totalBefore = plain(await page.getByTestId("report-total").textContent());
  // Onglet Transport ⇒ section TS / TR 101 290 ; 1.4 décoché.
  const dialog = await openSettings(page);
  await expect(dialog.getByRole("tab", { name: "TS / TR 101 290" })).toHaveAttribute("aria-selected", "true");
  await dialog.getByTestId("set-ind-1.4").uncheck();
  await ok(dialog);
  // Réanalyse relancée par le moteur : 1.4 désactivé, sans occurrence ; les autres inchangés.
  await expect(cc).toHaveAttribute("data-led", "off", { timeout: 60_000 });
  await expect(cc).toContainText("Désactivé (réglages)");
  await expect(state).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  await expect(cc.getByTestId("tr-occ")).toHaveText("0");
  expect(await others()).toEqual(othersBefore);
  // Rapport : les six erreurs 1.4 retirées, rien d'autre.
  const count = (s: string): number => Number(/^(\d[\d ]*) messages?/.exec(s)?.[1]?.replace(/ /g, "") ?? "NaN");
  await expect.poll(async () => count(plain(await page.getByTestId("report-total").textContent()))).toBe(count(totalBefore) - 6);
});

test("hex option applies to the syntax view", async ({ app }) => {
  covers("SET.DISPLAY.01");
  const { page } = app;
  await app.openFile("h264_720p_closed.ts");
  await analysisProposed(page);
  await page.getByRole("tab", { name: "Syntaxe" }).click();
  const view = page.getByTestId("syntax-view");
  await expect(view).toBeVisible();
  // Arbres dépliés : éléments du SPS visibles.
  await page.getByTestId("syntax-expand").click();
  const width = view
    .getByTestId("syntax-tree-params")
    .getByTestId("syntax-row")
    .filter({ has: page.getByTestId("syntax-el").getByText("pic_width_in_mbs_minus1", { exact: true }) })
    .first()
    .getByTestId("syntax-val");
  await expect(width).toHaveText("79");
  // Onglet Syntaxe ⇒ section Affichage : hexadécimal par défaut, chiffres en minuscules.
  const dialog = await openSettings(page);
  await expect(dialog.getByRole("tab", { name: "Affichage" })).toHaveAttribute("aria-selected", "true");
  await dialog.getByRole("checkbox", { name: /valeurs de syntaxe en hexadécimal/ }).check();
  await dialog.getByRole("checkbox", { name: /majuscules/ }).uncheck();
  await ok(dialog);
  await expect(width).toHaveText("0x4f");
  await expect(view.getByTestId("syntax-base-hex")).toHaveAttribute("aria-checked", "true");
});
