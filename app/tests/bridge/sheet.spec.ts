// Onglet Syntaxe sur le pont (vrai moteur, corpus généré) : fiche en vue principale, vue brute, liens et
// résumé de la barre d'état, à 1366 × 768 et 1920 × 1080. `MA_SHOTS_DIR` : y poser les captures.
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";

bridgePerFile({ settings: '[analysis]\nlaunch = "on_demand"\n' });

const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

async function shot(page: Page, name: string): Promise<void> {
  const dir = process.env["MA_SHOTS_DIR"];
  if (dir !== undefined && dir !== "") await page.screenshot({ path: join(dir, `${name}.png`) });
}

/** Éléments visibles dont le texte est coupé, ou qui sortent de la fiche par la droite. */
function clipped(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const sheet = document.querySelector<HTMLElement>('[data-testid="video-sheet"]');
    if (sheet === null) return ["fiche absente"];
    const right = sheet.getBoundingClientRect().right;
    const out: string[] = [];
    for (const row of sheet.querySelectorAll<HTMLElement>(".vsh-row")) {
      const value = row.querySelector<HTMLElement>('[data-testid="sheet-value"]');
      const mark = row.querySelector<HTMLElement>(".vsh-verdict");
      if (value === null || value.textContent === "" || value.scrollWidth > value.clientWidth + 1) out.push(`${row.dataset["testid"]} : valeur`);
      if (mark === null || mark.getBoundingClientRect().width < 10 || mark.getBoundingClientRect().right > right) out.push(`${row.dataset["testid"]} : verdict`);
    }
    return out;
  });
}

test("a declared rate above its level leads from the sheet to its message, then to its field", async ({ app }) => {
  covers("UI.SHEET.02", "UI.SHEET.03");
  const { page } = app;
  await app.openFile("h264_level_rate.ts");
  await page.getByTestId("status-conformance").click();
  await page.getByTestId("sheet-banner").getByRole("button").first().click();
  const level = page.getByTestId("sheet-row-level");
  await expect(level).toHaveAttribute("data-verdict", "error", { timeout: 60_000 });
  // La faute se lit dans la fiche ; la règle et les valeurs sont dans le message.
  await expect(level.getByTestId("sheet-value")).toHaveText("4.0");
  await level.focus();
  await expect(page.getByRole("tooltip")).toContainText("Le message du rapport dit la règle et la valeur fautive.");

  await level.getByTestId("sheet-message").click();
  const message = page.locator('[data-testid="report-row"][aria-selected="true"]');
  await expect(message).toHaveAttribute("data-msg", "vid-level-hrd-rate");
  expect(plain(await message.textContent())).toMatch(/40.*30|30.*40/);

  await level.getByTestId("sheet-field").click();
  await expect(page.getByTestId("syntax-tree-params").locator('[aria-selected="true"]')).toHaveAttribute("data-name", "level_idc");
});

for (const [width, height] of [
  [1366, 768],
  [1920, 1080],
] as const) {
  test.describe(`${width} × ${height}`, () => {
    test.use({ viewport: { width, height } });

    test("the sheet waits with its reason everywhere then launches and links to the report and the raw view", async ({ app }) => {
      covers("UI.SHEET.01", "UI.SHEET.02", "UI.CONF.STATUS.01", "VCONF.RUN.01");
      const { page } = app;
      await app.openFile("h264_level_rate.ts");
      // Rapport replié d'office sur un écran de portable.
      if (width < 1500) await page.getByTestId("rail-report").getByRole("button").click();
      // Pas contrôlé : dit dans la barre d'état, le rapport et la fiche, avec de quoi lancer.
      const status = page.getByTestId("status-conformance");
      await expect(status).toContainText("pas contrôlée");
      expect(plain(await status.getAttribute("data-tip"))).toContain("À la demande");
      await expect(page.getByTestId("report-check")).toContainText("Contrôle pas lancé");
      await status.click();
      await expect(page.getByTestId("sheet-banner")).toContainText("Contrôle pas lancé");
      await expect(page.getByTestId("syntax-raw")).toBeVisible();
      await expect(page.getByTestId("sheet-row-level")).toBeVisible();
      expect(await clipped(page)).toEqual([]);
      await shot(page, `attente-${width}`);

      await page.getByTestId("report-check-launch").click();
      await expect(page.getByTestId("sheet-banner")).toHaveCount(0, { timeout: 60_000 });
      await expect(page.getByTestId("report-check")).toHaveCount(0);
      await expect(status).toContainText(/\d+ erreur/);

      // Les nombres sont ceux du rapport pour cette vidéo.
      await page.getByTestId("report-family").selectOption("video");
      await expect(page.locator('[data-testid="report-row"][data-msg*="level"]').first()).toBeVisible();
      const chip = async (name: string): Promise<number> => Number(await page.getByTestId(`report-chip-${name}`).locator(".rp-chip-n").textContent());
      await expect
        .poll(async () => (plain(await status.textContent()).match(/\d+/g) ?? []).map(Number))
        .toEqual([await chip("error"), await chip("warning")]);

      // « Message », malgré un filtre qui le cache.
      await page.getByTestId("report-family").selectOption("tr101290");
      const level = page.getByTestId("sheet-row-level");
      await level.focus();
      await page.keyboard.press("Control+Enter");
      await expect(page.locator('[data-testid="report-row"][aria-selected="true"]')).toHaveAttribute("data-msg", /level/);

      // « Champ » au clavier, vue brute fermée.
      await page.getByTestId("syntax-raw-toggle").click();
      await expect(page.getByTestId("syntax-raw")).toHaveCount(0);
      await page.getByTestId("sheet-row-profile").focus();
      await page.keyboard.press("Enter");
      const picked = page.getByTestId("syntax-tree-params").locator('[aria-selected="true"]');
      await expect(picked).toHaveAttribute("data-name", "profile_idc");
      await expect(page.getByTestId("syntax-tree-params")).toBeFocused();
      // Ses octets sont montrés, repliés par défaut (768 px de haut) ou non.
      await expect(page.locator('[data-testid="hex-byte"][data-selected="true"]').first()).toBeVisible();
      // La vue brute vient de s'ouvrir : la fiche se remet en page à l'image suivante.
      await expect.poll(() => clipped(page)).toEqual([]);
      await shot(page, `controle-${width}`);
    });

    test("the tooltip of a waiting row is whole, with the way to launch the check", async ({ app }) => {
      covers("UI.SHEET.03");
      const { page } = app;
      await app.openFile("h264_level_rate.ts");
      await page.getByTestId("status-conformance").click();
      await expect(page.getByTestId("sheet-row-level")).toBeVisible();
      const cut: string[] = [];
      let seen = 0;
      // Octets fermés au départ sous 900 px de haut : ouverts d'abord, pour voir les trois états partout.
      const hex = page.getByTestId("syntax-hex-toggle");
      await expect(hex).toHaveAttribute("aria-pressed", String(height >= 900));
      if (height < 900) await hex.click();
      for (const closed of [null, "syntax-raw-toggle", "syntax-hex-toggle"]) {
        if (closed !== null) {
          await page.getByTestId(closed).click();
          await expect(page.getByTestId(closed)).toHaveAttribute("aria-pressed", "false");
        }
        for (const row of await page.locator(".vsh-row").all()) {
          await row.focus();
          const tip = page.getByRole("tooltip");
          await expect(tip).toBeVisible();
          const box = await tip.boundingBox();
          const name = (await row.getAttribute("data-testid")) ?? "";
          if (box === null || box.y < 0 || box.y + box.height > height || box.x < 0 || box.x + box.width > width) cut.push(`${name} : ${JSON.stringify(box)}`);
          if ((await row.getAttribute("data-verdict")) !== "pending") continue;
          seen += 1;
          if (!plain(await tip.textContent()).includes("« Lancer le contrôle », en haut de la fiche")) cut.push(`${name} : sans renvoi`);
        }
      }
      expect(seen).toBeGreaterThan(5);
      expect(cut).toEqual([]);
      await page.getByTestId("sheet-row-bitrate").focus();
      await shot(page, `infobulle-${width}`);
    });

    test("both themes keep every value and mark with the raw view open", async ({ app }) => {
      covers("UI.SHEET.01");
      const { page } = app;
      await app.openFile("hevc_hdr10.ts");
      await page.getByTestId("status-conformance").click();
      await expect(page.getByTestId("sheet-row-profile")).toBeVisible();
      for (const theme of ["dark", "light"]) {
        await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
        expect(await clipped(page)).toEqual([]);
        await shot(page, `hdr10-${theme}-${width}`);
      }
    });
  });
}

test.describe("1920 × 880", () => {
  test.use({ viewport: { width: 1920, height: 880 } });

  test("the report folded by the syntax tab comes back as it was left", async ({ app }) => {
    covers("UI.SHEET.01", "UI.LAYOUT.02");
    const { page } = app;
    await app.openFile("tr_cc.ts");
    await page.getByTestId("report-chip-warning").click();
    await page.getByTestId("report-chip-error").click();
    await page.getByTestId("report-group").click();
    const scroller = page.getByTestId("report-scroller");
    const top = (): Promise<number> => scroller.evaluate((el) => el.scrollTop);
    await expect.poll(() => scroller.evaluate((el) => (el.scrollTo(0, 60), el.scrollTop))).toBe(60);
    // Ligne active hors de la vue : le repli ne doit pas y ramener la liste.
    await page.getByTestId("report-row").nth(4).click();
    await scroller.evaluate((el) => el.scrollTo(0, 0));
    await scroller.evaluate((el) => el.scrollTo(0, 44));
    await page.getByTestId("report-table").focus();
    /** Défilement et premier message rendu ; attendus stables avant le repli. */
    const place = async (): Promise<unknown[]> => [await top(), await page.getByTestId("report-row").first().getAttribute("data-seq")];
    await expect.poll(place).toEqual([44, "2"]);
    const before = await place();

    await page.keyboard.press("Alt+Digit2");
    await expect(page.getByTestId("rail-report")).toBeVisible();
    await expect(page.getByTestId("panel-report")).toBeHidden();
    await expect(page.getByTestId("view")).toBeFocused();
    // Ctrl+1 : Structure seule ; le rapport reste au défaut de l'onglet.
    await page.keyboard.press("Control+Digit1");
    await expect(page.getByTestId("rail-structure")).toBeVisible();
    await expect(page.getByTestId("rail-report")).toBeVisible();

    await page.keyboard.press("Alt+Digit1");
    await expect(page.getByTestId("panel-report")).toBeVisible();
    await expect(page.getByTestId("report-chip-error")).toHaveAttribute("aria-pressed", "true");
    await expect.poll(place).toEqual(before);
  });
});
