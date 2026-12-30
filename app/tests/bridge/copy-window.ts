// Fenêtres de choix d'une copie locale HLS et DASH, sur le pont : dossier annoncé (M8g, COPY.PATH.01) et
// place à l'écran.
import type { Locator, Page } from "@playwright/test";
import { expect } from "./fixtures";

/** Dossier annoncé, au nom de l'hôte `origin` et du jour local ; rend son chemin. */
export async function expectCopyFolder(dialog: Locator, origin: string, said: string): Promise<string> {
  await expect(dialog.getByTestId("copy-folder")).toContainText(said);
  const path = dialog.getByTestId("copy-path");
  const day = await path.evaluate(() => {
    const now = new Date();
    return [now.getFullYear(), now.getMonth() + 1, now.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
  });
  const text = (await path.textContent()) ?? "";
  expect(text).toMatch(/^\//);
  expect(text.endsWith(`/${new URL(origin).host.replace(":", "-")}-${day}`), text).toBe(true);
  // Sélectionné, coupé ou non à l'écran, il se copie en entier et d'un seul tenant.
  const selected = await path.evaluate((e) => {
    const selection = getSelection();
    selection?.selectAllChildren(e);
    const copied = selection?.toString();
    selection?.removeAllRanges();
    return copied;
  });
  expect(selected).toBe(text);
  return text;
}

/** La fenêtre tient dans l'écran, le bouton `start` visible, dans les deux langues et les deux thèmes. */
export async function expectWindowFits(page: Page, dialog: Locator, start: string): Promise<void> {
  const screen = page.viewportSize();
  if (screen === null) throw new Error("fenêtre sans taille");
  for (const lang of ["en", "fr"]) {
    // La fenêtre est modale : le bouton de langue, derrière elle, est actionné sans pointeur.
    await page.locator(".sb-lang-button", { hasText: lang.toUpperCase() }).evaluate((b: HTMLElement) => b.click());
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    for (const theme of ["light", "dark"]) {
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
      const box = await dialog.boundingBox();
      if (box === null) throw new Error("fenêtre absente");
      expect(box.y).toBeGreaterThanOrEqual(0);
      expect(box.y + box.height).toBeLessThanOrEqual(screen.height);
      expect(box.x + box.width).toBeLessThanOrEqual(screen.width);
      await expect(dialog.getByTestId(start)).toBeInViewport();
      // Ni la fenêtre ni le chemin ne débordent en largeur.
      expect(await dialog.evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true);
    }
  }
}
