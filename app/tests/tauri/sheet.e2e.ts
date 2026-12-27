// Fiche vidéo dans la fenêtre (M8e) : `h264_level_rate`, conformité lancée sans action dès la fin de
// l'indexation (réglages de `wdio.conf.ts`), faute de niveau de la fiche au message puis au champ ;
// `h264_two_sequences`, la fiche suit la séquence de l'image courante.
import { $, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { guardConsole, openByDialog, session, until, waitOpened } from "./harness";

const STEP_TIMEOUT_MS = 60_000;

/** Texte du premier élément de `selector`, espaces insécables ramenées à l'espace simple, "" sans lui. */
async function textOf(selector: string): Promise<string> {
  const s = await browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
  return s.replace(/[\u00a0\u202f]/g, " ");
}

/** Attribut du premier élément de `selector`, `null` sans lui. */
function attr(selector: string, name: string): Promise<string | null> {
  return browser.execute((sel: string, a: string) => document.querySelector(sel)?.getAttribute(a) ?? null, selector, name);
}

/** Élément activé au clavier : focus, puis `keys`. */
async function press(selector: string, keys: string | string[]): Promise<void> {
  await browser.execute((sel: string) => document.querySelector<HTMLElement>(sel)?.focus(), selector);
  await browser.keys(keys);
}

const LEVEL = '[data-testid="sheet-row-level"]';
const PROFILE = '[data-testid="sheet-row-profile"]';

describe("sheet", () => {
  guardConsole();

  before(async () => {
    const { file } = session();
    if (file === null) throw new Error("sheet.e2e : fichier de la commande attendu (wdio.conf.ts)");
    await waitOpened(file);
  });

  it("the conformance pass starts by itself and the sheet shows the level fault", async () => {
    covers("VCONF.RUN.01", "UI.SHEET.01");
    await $("#tab-syntax").click();
    await $('[data-testid="video-sheet"]').waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    await until("faute de niveau dans la fiche, sans lancement", async () => (await attr(LEVEL, "data-verdict")) === "error", STEP_TIMEOUT_MS);
    await until("bandeau du contrôle retiré", async () => !(await $('[data-testid="sheet-banner"]').isExisting()), STEP_TIMEOUT_MS);
    expect(await textOf(`${LEVEL} [data-testid="sheet-value"]`)).toBe("4.0");
    expect(await textOf('[data-testid="status-conformance"]')).toMatch(/\d+ erreur/);
  });

  it("a sheet row leads to its message and to its field with the keyboard", async () => {
    covers("UI.SHEET.02");
    await press(LEVEL, ["Control", "Enter"]);
    await until("message de niveau sélectionné", async () => ((await attr('[data-testid="report-row"][aria-selected="true"]', "data-msg")) ?? "").startsWith("vid-level-"));
    await press(PROFILE, "Enter");
    await until("champ profile_idc sélectionné", async () => (await attr('[data-testid="syntax-tree-params"] [aria-selected="true"]', "data-name")) === "profile_idc");
  });

  it("the sheet follows the sequence of the current picture", async () => {
    covers("UI.SHEET.01");
    const { dialog } = session();
    if (dialog === null) throw new Error("sheet.e2e : fichier à ouvrir par la fenêtre attendu (wdio.conf.ts)");
    await openByDialog(dialog);
    await $("#tab-syntax").click();
    const sequence = '[data-testid="sheet-sequence"]';
    await until("première séquence sur deux", async () => (await textOf(sequence)).includes("1 / 2"), STEP_TIMEOUT_MS);
    const first = await textOf('[data-testid="sheet-body"]');
    expect(first).toContain("1280 × 720");
    await $('[aria-label="Séquence suivante"]').click();
    await until("seconde séquence", async () => (await textOf(sequence)).includes("2 / 2"), STEP_TIMEOUT_MS);
    await until("taille de la seconde séquence", async () => (await textOf('[data-testid="sheet-body"]')).includes("1920 × 1080"), STEP_TIMEOUT_MS);
    // La première image de la seconde séquence est l'image courante.
    expect(await attr('[data-testid="posbar-cursor"]', "data-pres")).toBe("25");
  });
});
