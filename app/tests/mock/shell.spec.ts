// Coque de l'écran principal sur le mock d'enregistrements (`ts_ref`, session prête dès la
// relecture de l'état) : disposition, tenue en 1366 × 768, tabulation et infobulles. Aucune
// requête hors des enregistrements n'est attendue ici (les vues viennent avec leurs tâches).
import { expect, test, type Locator, type Page } from "@playwright/test";
import { covers } from "../../src/test/covers";

/** Écran principal sur l'enregistrement `ts_ref`, session prête. */
async function openShell(page: Page): Promise<void> {
  await page.goto("/?mock=ts_ref");
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
}

async function box(l: Locator): Promise<{ x: number; y: number; width: number; height: number }> {
  const b = await l.boundingBox();
  if (b === null) throw new Error("élément sans boîte (masqué ?)");
  return b;
}

test("main layout places the panels like the mockup", async ({ page }) => {
  covers("UI.LAYOUT.01");
  await page.setViewportSize({ width: 1920, height: 1080 });
  await openShell(page);
  const bar = await box(page.locator(".titlebar"));
  const structure = await box(page.getByTestId("panel-structure"));
  const view = await box(page.getByTestId("view"));
  const tabs = await box(page.getByRole("tablist"));
  const data = await box(page.getByTestId("panel-data"));
  const thumbs = await box(page.getByTestId("thumbnails"));
  const report = await box(page.getByTestId("panel-report"));
  const status = await box(page.getByTestId("statusbar"));
  // Barre de titre et d'outils en haut (64 px), barre d'état en bas (24 px).
  expect(bar.y).toBe(0);
  expect(bar.height).toBe(64);
  expect(status.y + status.height).toBe(1080);
  expect(status.height).toBe(24);
  // Structure à gauche, onglets puis vue au centre, données à droite, sur la même bande.
  expect(structure.x).toBe(0);
  expect(structure.x + structure.width).toBeLessThanOrEqual(view.x);
  expect(tabs.y + tabs.height).toBeLessThanOrEqual(view.y);
  expect(view.x + view.width).toBeLessThanOrEqual(data.x);
  expect(data.x + data.width).toBe(1920);
  expect(structure.y).toBeGreaterThanOrEqual(bar.y + bar.height);
  // Vignettes sous les panneaux, puis rapport, puis barre d'état.
  expect(structure.y + structure.height).toBeLessThanOrEqual(thumbs.y);
  expect(thumbs.y + thumbs.height).toBeLessThanOrEqual(report.y);
  expect(report.y + report.height).toBeLessThanOrEqual(status.y);
  // Proportions par défaut de la maquette Main (1920 px : arbre 280, données 308, rapport 212).
  expect(Math.abs(structure.width - 288)).toBeLessThan(12);
  expect(Math.abs(data.width - 307)).toBeLessThan(12);
  expect(thumbs.height).toBe(132);
});

test("shell fits 1366 by 768 without horizontal scroll", async ({ page }) => {
  covers("UI.LAYOUT.03");
  await page.setViewportSize({ width: 1366, height: 768 });
  await openShell(page);
  // Panneaux latéraux et rapport repliés en rails (maquette Portable), vignettes visibles.
  await expect(page.getByTestId("rail-structure")).toBeVisible();
  await expect(page.getByTestId("rail-data")).toBeVisible();
  await expect(page.getByTestId("rail-report")).toBeVisible();
  const thumbs = await box(page.getByTestId("thumbnails"));
  expect(thumbs.width).toBeGreaterThan(1200);
  expect(thumbs.y + thumbs.height).toBeLessThanOrEqual(768);
  const sizes = await page.evaluate(() => ({
    scroll: document.documentElement.scrollWidth,
    client: document.documentElement.clientWidth,
    bodyScroll: document.body.scrollWidth,
  }));
  expect(sizes.scroll).toBeLessThanOrEqual(sizes.client);
  expect(sizes.bodyScroll).toBeLessThanOrEqual(sizes.client);
  // La barre d'outils tient sans libellés.
  const toolbar = page.getByRole("toolbar");
  const overflow = await toolbar.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
});

test("tab order reaches menus toolbar panels and thumbnails with a visible focus ring", async ({ page }) => {
  covers("UI.A11Y.01");
  await page.setViewportSize({ width: 1920, height: 1080 });
  await openShell(page);
  // Couleur de --focus, telle que le navigateur la calcule.
  const focusColor = await page.evaluate(() => {
    const probe = document.createElement("span");
    probe.style.color = "var(--focus)";
    document.body.append(probe);
    const c = getComputedStyle(probe).color;
    probe.remove();
    return c;
  });
  const reached = new Set<string>();
  for (let i = 0; i < 40; i += 1) {
    await page.keyboard.press("Tab");
    const focused = await page.evaluate(() => {
      const el = document.activeElement as HTMLElement | null;
      if (el === null || el === document.body) return null;
      const s = getComputedStyle(el);
      const area = el.closest("nav")
        ? "menus"
        : el.closest('[role="toolbar"]')
          ? "toolbar"
          : (el.closest("[data-testid]")?.getAttribute("data-testid") ?? el.getAttribute("role") ?? el.tagName);
      return { area, style: s.outlineStyle, width: s.outlineWidth, color: s.outlineColor, name: el.outerHTML.slice(0, 80) };
    });
    if (focused === null) continue;
    expect(focused.style, focused.name).toBe("solid");
    expect(focused.width, focused.name).toBe("2px");
    expect(focused.color, focused.name).toBe(focusColor);
    reached.add(focused.area);
  }
  for (const area of ["menus", "toolbar", "panel-structure", "panel-data", "thumbnails", "panel-report", "view"]) {
    expect([...reached], area).toContain(area);
  }
});

test("every interactive element of the shell has a tooltip", async ({ page }) => {
  covers("UI.TOOLTIP.01");
  await page.setViewportSize({ width: 1920, height: 1080 });
  await openShell(page);
  const shell = page.getByTestId("shell");
  // Boutons (actifs ou non) : texte d'infobulle porté par l'élément.
  const buttons = shell.locator("button");
  const count = await buttons.count();
  expect(count).toBeGreaterThan(10);
  for (let i = 0; i < count; i += 1) {
    const tip = await buttons.nth(i).getAttribute("data-tip");
    expect(tip?.trim() ?? "", await buttons.nth(i).evaluate((el) => el.outerHTML.slice(0, 80))).not.toBe("");
  }
  // Tout élément atteignable au clavier ouvre son infobulle au focus.
  const focusable = shell.locator(
    'button:not([disabled]), input, [tabindex]:not([tabindex="-1"]), [role="separator"]',
  );
  const n = await focusable.count();
  for (let i = 0; i < n; i += 1) {
    const el = focusable.nth(i);
    const label = await el.evaluate((e) => e.outerHTML.slice(0, 80));
    await el.focus();
    const tooltip = page.getByRole("tooltip");
    await expect(tooltip, label).toBeVisible();
    expect((await tooltip.textContent())?.trim() ?? "", label).not.toBe("");
    await el.blur();
    await expect(tooltip, label).toHaveCount(0);
  }
});
