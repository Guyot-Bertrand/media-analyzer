// Sous-familles de conformité sur le pont (vrai moteur, corpus généré), à 1366 × 768 : menu à cases du
// rapport, et réglage appliqué par « Relancer le contrôle ». `MA_SHOTS_DIR` : y poser les captures.
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";

bridgePerFile({ settings: '[analysis]\nlaunch = "on_demand"\n' });
test.use({ viewport: { width: 1366, height: 768 } });

const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

async function shot(page: Page, name: string): Promise<void> {
  const dir = process.env["MA_SHOTS_DIR"];
  if (dir !== undefined && dir !== "") await page.screenshot({ path: join(dir, `${name}.png`) });
}

async function bothThemes(page: Page, check: (theme: string) => Promise<void>): Promise<void> {
  const before = await page.evaluate(() => document.documentElement.getAttribute("data-theme"));
  for (const theme of ["light", "dark"]) {
    await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
    await check(theme);
  }
  await page.evaluate((t) => (t === null ? document.documentElement.removeAttribute("data-theme") : document.documentElement.setAttribute("data-theme", t)), before);
}

/** Règle réglée depuis la fiche ou la barre d'outils, puis « OK ». */
async function setRule(page: Page, rule: string, on: boolean, shoot = false): Promise<void> {
  await page.getByTestId("toolbar-settings").click();
  const dialog = page.getByTestId("settings-dialog");
  await dialog.getByRole("tab", { name: "Conformité vidéo" }).click();
  await dialog.getByTestId(`set-conf-${rule}`).setChecked(on);
  if (shoot) await bothThemes(page, (theme) => shot(page, `reglages-${theme}`));
  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(dialog).toHaveCount(0);
}

test("the boxes filter the report and a rule turned off applies once the check is launched again", async ({ app }) => {
  covers("UI.CONF.REPORT.01", "UI.CONF.SET.01");
  const { page } = app;
  await app.openFile("h264_level_rate.ts");
  await page.getByTestId("rail-report").getByRole("button").click();
  await page.getByTestId("report-check-launch").click();
  await expect(page.getByTestId("report-check")).toHaveCount(0, { timeout: 60_000 });

  await page.getByTestId("report-family").selectOption("video");
  const levels = page.locator('[data-testid="report-row"][data-msg*="level"]');
  await expect(levels.first()).toBeVisible();
  await page.getByTestId("report-subfamily-menu").click();
  const list = page.getByTestId("report-subfamily-list");
  await expect(list.locator("label", { has: page.getByTestId("report-sub-level") }).locator(".rp-sub-n")).toHaveText(/^[1-9]/);
  // La liste tient dans la fenêtre, et chaque case se clique.
  const box = await list.boundingBox();
  expect(box !== null && box.y >= 0 && box.y + box.height <= 768 && box.x >= 0 && box.x + box.width <= 1366).toBe(true);
  expect(await list.locator(".rp-sub-name").evaluateAll((els) => els.filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => e.textContent))).toEqual([]);
  expect(await page.getByRole("tooltip").count()).toBe(0);
  await list.getByTestId("report-sub-level").uncheck();
  const tip = await page.getByRole("tooltip").boundingBox();
  expect(tip !== null && box !== null && tip.x >= box.x + box.width - 1).toBe(true);
  await expect(levels).toHaveCount(0);
  await bothThemes(page, (theme) => shot(page, `sous-familles-${theme}`));
  await list.getByTestId("report-sub-level").check();
  await expect(levels.first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(list).toHaveCount(0);

  // Règle coupée : les verdicts restent ceux d'avant, la fiche le dit, « Relancer le contrôle » l'applique.
  await page.getByTestId("status-conformance").click();
  await expect(page.getByTestId("sheet-banner")).toHaveCount(0);
  await expect(page.getByTestId("sheet-dvb")).toHaveText(/non/);
  await setRule(page, "level", false, true);
  const banner = page.getByTestId("sheet-banner");
  await expect.poll(async () => plain(await banner.textContent())).toContain("règles de niveau, coupées depuis, comptent encore");
  await expect(levels.first()).toBeVisible();
  await bothThemes(page, (theme) => shot(page, `regles-coupees-${theme}`));
  await banner.getByRole("button", { name: "Relancer le contrôle" }).click();
  await expect(banner).toHaveCount(0, { timeout: 60_000 });
  await expect(levels).toHaveCount(0);

  // Activée après coup : ce contrôle ne l'a pas jugée, la pastille ne dit pas le contraire.
  await setRule(page, "dvb", true);
  await expect.poll(async () => plain(await banner.textContent())).toContain("règles DVB, activées depuis, n'ont pas été jugées");
  await expect(page.getByTestId("sheet-dvb")).toHaveText(/non/);
  await banner.getByRole("button", { name: "Relancer le contrôle" }).click();
  await expect(page.getByTestId("sheet-dvb")).toHaveText(/oui/, { timeout: 60_000 });
});
