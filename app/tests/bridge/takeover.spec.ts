// Prise de main par un 2e onglet (décision du porteur, paquets 0.6) : le pont ne sert que le
// dernier onglet connecté ; l'ancien le dit, ne se reconnecte pas de lui-même et propose
// « Reprendre ici ». Aucune exigence du MVP ne couvre la connexion au pont : pas de `covers`.
import type { Page } from "@playwright/test";
import { bridgePerFile, corpusFile, expect, showOpenDialog, test } from "./fixtures";

bridgePerFile();

const TAKEN_OVER = "Application ouverte dans un autre onglet";

/** Ouvre `name` du corpus par le dialogue d'ouverture de `page` et attend l'état prêt. */
async function openIn(page: Page, name: string): Promise<void> {
  await showOpenDialog(page);
  await page.getByTestId("open-path").fill(corpusFile(name));
  await page.getByTestId("open-path").press("Enter");
  await expect(page.locator(".titlebar-file-name")).toHaveText(name);
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
}

test("two_tabs_never_reconnect_on_their_own", async ({ app, bridge }) => {
  const a = app.page;
  const b = await a.context().newPage();
  await b.goto(bridge.url);
  await expect(b.getByTestId("connection")).toHaveAttribute("data-state", "up");

  // A a perdu la main : il le dit et propose de la reprendre.
  const aConnection = a.getByTestId("connection");
  await expect(aConnection).toHaveAttribute("data-state", "taken-over");
  await expect(aConnection).toHaveText(TAKEN_OVER);
  const takeBack = a.getByRole("button", { name: "Reprendre ici" });
  await expect(takeBack).toBeVisible();

  // Ni le temps ni le retour de la page ne rendent la main à A (attente voulue : rien ne doit
  // arriver pendant ces 3 s).
  await a.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await a.waitForTimeout(3000);
  await expect(aConnection).toHaveAttribute("data-state", "taken-over");
  await expect(b.getByTestId("connection")).toHaveAttribute("data-state", "up");

  // B fonctionne.
  await openIn(b, "ts_ref.ts");

  // « Reprendre ici » dans A : B perd la main à son tour.
  await takeBack.click();
  await expect(aConnection).toHaveAttribute("data-state", "up");
  await expect(b.getByTestId("connection")).toHaveAttribute("data-state", "taken-over");
  await expect(b.getByTestId("connection")).toHaveText(TAKEN_OVER);
  await expect(b.getByRole("button", { name: "Reprendre ici" })).toBeVisible();
  await b.close();
});
