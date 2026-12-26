// Place de la table des segments à 1366 × 768, avant le choix d'un segment puis son détail ouvert
// (parcours HLS et DASH).
import type { Page } from "@playwright/test";
import { expect } from "./fixtures";

/** Lignes entières de la table visibles à l'écran, et si la ligne choisie en est une. */
const wholeRows = (page: Page): Promise<{ rows: number; active: boolean }> =>
  page.getByTestId("seg-table-scroller").evaluate((el) => {
    const top = el.getBoundingClientRect().top;
    const rows = [...el.querySelectorAll('[data-testid="seg-table-row"]')].filter((r) => {
      const b = r.getBoundingClientRect();
      return b.top >= top - 0.5 && b.bottom <= top + el.clientHeight + 0.5;
    });
    return { rows: rows.length, active: rows.some((r) => r.getAttribute("aria-selected") === "true") };
  });

/**
 * Sans segment choisi, l'invite tient sur une ligne et la table prend la place ; le détail ouvert, la
 * table garde au moins trois lignes entières, dont la dernière, choisie au clavier.
 */
export async function expectSegmentsLayout(page: Page, total: number): Promise<void> {
  await expect(page.getByTestId("seg-table-row").first()).toBeVisible({ timeout: 60_000 });
  const detail = page.getByTestId("seg-detail");
  expect((await detail.boundingBox())?.height ?? Infinity).toBeLessThanOrEqual(30);
  expect((await wholeRows(page)).rows).toBeGreaterThanOrEqual(Math.min(total, 6));
  await page.getByTestId("seg-table").focus();
  await page.keyboard.press("End");
  await expect(page.getByTestId("seg-detail-uri")).toBeVisible({ timeout: 60_000 });
  // Le détail prend sa hauteur en deux temps (en-tête, puis arbre des boîtes).
  await expect.poll(async () => ((r) => r.active && r.rows >= 3)(await wholeRows(page))).toBe(true);
  // Le détail reste utilisable.
  expect((await detail.boundingBox())?.height ?? 0).toBeGreaterThan(100);
}

/** La ligne `index` est la ligne choisie, entière dans la zone, le détail ouvert à sa hauteur. */
export async function expectActiveRowWhole(page: Page, index: number): Promise<void> {
  await expect(page.locator(`[data-testid="seg-table-row"][data-index="${index}"]`)).toHaveAttribute("aria-selected", "true");
  await expect.poll(async () => ((r) => r.active && r.rows <= 4)(await wholeRows(page))).toBe(true);
}
