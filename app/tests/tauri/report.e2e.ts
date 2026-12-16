// Rapport dans la fenêtre sur `tr_flood` (110 097 erreurs 1.4 du manifeste et autant de ruptures
// de continuité relevées par l'index ; analyses lancées dès la fin de l'indexation, sans
// sourdine : réglages de `wdio.conf.ts`) : rapport affiché en entier, puis filtré sur les erreurs.
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, session, until, waitOpened } from "./harness";

/** Texte, espaces insécables ramenées à l'espace simple. */
const plain = (s: string): string => s.replace(/[\u00a0\u202f]/g, " ");

async function text(testid: string): Promise<string> {
  const el = $(`[data-testid="${testid}"]`);
  return (await el.isExisting()) ? plain(await el.getText()) : "";
}

/** Compteurs d'erreurs, d'avertissements et d'informations du rapport. */
function chips(): Promise<string[]> {
  return Promise.all(
    ["error", "warning", "info"].map(async (s) => {
      const el = $(`[data-testid="report-chip-${s}"] .rp-chip-n`);
      return (await el.isExisting()) ? plain(await el.getText()) : "";
    }),
  );
}

/** Gravités des lignes rendues (`busy` : page en chargement). */
function severities(): Promise<string[]> {
  return browser.execute(() =>
    [...document.querySelectorAll<HTMLElement>('[data-testid="report-row"]')].map((r) =>
      r.getAttribute("aria-busy") === "true" ? "busy" : (r.dataset["severity"] ?? ""),
    ),
  );
}

describe("report", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("report.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
  });

  it("tr_flood report is shown in full", async () => {
    covers("RPT.SCALE.01");
    await until(
      "compteurs de tr_flood",
      async () => JSON.stringify(await chips()) === JSON.stringify(["110 097", "110 097", "0"]),
      120_000,
    );
    await until(
      "analyses finies",
      async () => (await $('[data-testid="report-view"]').getAttribute("data-running")) === "false",
      120_000,
    );
    const group = $('[data-testid="report-group"]');
    if (await group.isSelected()) await group.click();
    await until("total sans groupes", async () => /^220 194 messages/.test(await text("report-total")));
    await until("lignes lues", async () => {
      const rows = await severities();
      return rows.length > 0 && !rows.includes("busy");
    });
    expect((await $$('[data-testid="report-row"]').length) < 100).toBe(true);
  });

  it("tr_flood report is filtered on errors", async () => {
    covers("RPT.FILTER.01");
    const errors = $('[data-testid="report-chip-error"]');
    await errors.click();
    expect(await errors.getAttribute("aria-pressed")).toBe("true");
    await until("total des erreurs", async () => /^110 097 messages/.test(await text("report-total")));
    await until("lignes d'erreur lues", async () => {
      const rows = await severities();
      return rows.length > 0 && rows.every((s) => s === "error");
    });
    // Second clic : tout le rapport.
    await errors.click();
    await until("total complet", async () => /^220 194 messages/.test(await text("report-total")));
  });
});
