// Barre d'état sur le pont à 1366 × 768 (UI.CONF.STATUS.01) : contrôle de la vidéo en cours, annulé et en
// échec, en français et en anglais ; rien n'y est coupé ni recouvert, et le contrôle n'y est dit qu'une fois.
// L'échec, que le pont ne sait pas produire, est l'annulation réécrite entre le pont et la page.
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test as base } from "./fixtures";

bridgePerFile({ settings: '[analysis]\nlaunch = "on_demand"\n' });

/** Réponses réécrites : `cancelled` du contrôle devient `failed`, et la fiche a des comptes. */
const rewrite = { failed: false };
function asFailed(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(asFailed);
  if (value === null || typeof value !== "object") return value;
  const o = Object.fromEntries(Object.entries(value).map(([k, v]) => [k, asFailed(v)]));
  if (o["kind"] === "syntax_check" && o["state"] === "cancelled") return { ...o, state: "failed", error: { type: "io", message: { id: "err-io-other", params: [] } } };
  if (o["type"] === "cancelled" && "percent" in o) return { ...o, type: "failed" };
  // Analyse du transport finie : dite annulée, elle reste alors dans la barre.
  if (o["kind"] === "transport" && o["state"] === "done") return { ...o, state: "cancelled" };
  // Fiche avec des comptes : le texte le plus long.
  if ("pass" in o && "errors" in o) return { ...o, errors: 12, warnings: 3 };
  return o;
}
const test = base.extend({
  page: async ({ page }, provide) => {
    await page.routeWebSocket(/.*/, (ws) => {
      const server = ws.connectToServer();
      ws.onMessage((m) => server.send(m));
      server.onMessage((m) => ws.send(rewrite.failed ? JSON.stringify(asFailed(JSON.parse(String(m)))) : m));
    });
    await provide(page);
  },
});
test.use({ viewport: { width: 1366, height: 768 } });

/** Éléments de la barre coupés ou qui sortent de la fenêtre ; le nom du fichier et le texte des autres tâches, eux, ont une ellipse. */
function cutOff(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const bar = document.querySelector<HTMLElement>('[data-testid="statusbar"]');
    if (bar === null) return ["barre absente"];
    const out: string[] = [];
    const inner = bar.getBoundingClientRect().right - 10;
    for (const e of bar.children) {
      if (!(e instanceof HTMLElement) || e.classList.contains("sb-live") || e.classList.contains("sb-spacer")) continue;
      const box = e.getBoundingClientRect();
      if (box.right > inner + 1) out.push(`${e.textContent} : sort de ${Math.round(box.right - inner)} px`);
      if (!e.classList.contains("sb-file") && e.scrollWidth > e.clientWidth + 1) out.push(`${e.textContent} : coupé de ${e.scrollWidth - e.clientWidth} px`);
    }
    return out;
  });
}

for (const end of ["cancelled", "failed"] as const) {
  test(`the status bar holds whole while the check runs and once it is ${end}`, async ({ app }) => {
    covers("UI.CONF.STATUS.01", "VCONF.RUN.01");
    test.setTimeout(120_000);
    rewrite.failed = end === "failed";
    const { page } = app;
    await app.openFile("uhd_big_segment.ts");
    const status = page.getByTestId("status-conformance");
    const bar = page.getByTestId("statusbar");
    const bad: string[] = [];
    const look = async (state: string): Promise<void> => {
      for (const lang of ["EN", "FR"]) {
        await bar.getByRole("button", { name: lang, exact: true }).click();
        await expect(bar.getByRole("button", { name: lang, exact: true })).toHaveAttribute("aria-pressed", "true");
        bad.push(...(await cutOff(page)).map((x) => `${state} ${lang} : ${x}`));
      }
    };
    await expect(status).toContainText("pas contrôlée", { timeout: 60_000 });
    await look("indexing");
    await expect(page.getByTestId("analysis-banner")).toBeVisible({ timeout: 60_000 });
    await look("off");
    await page.getByRole("tab", { name: "Syntaxe" }).click();
    // En échec : après le lancement de toutes les analyses, transport compris.
    await page.getByTestId(end === "failed" ? "analysis-launch" : "sheet-launch").click();
    await expect(status).toContainText("contrôle en cours", { timeout: 60_000 });
    await look("running");
    await expect(page.getByTestId("status-job-syntax_check")).toHaveCount(0);
    await page.getByTestId("sheet-banner").getByRole("button").click();
    await expect(status).toContainText(end === "failed" ? "contrôle en échec" : "contrôle interrompu");
    await look(end);
    // Une tâche arrêtée reste dite, sans cacher la taille ni le format du fichier.
    if (end === "failed") await expect(page.getByTestId("status-job-transport")).toHaveAttribute("data-state", "cancelled");
    await expect(page.getByTestId("status-size")).toBeVisible();
    await expect(page.getByTestId("status-format")).toBeVisible();
    expect(bad).toEqual([]);
  });
}
