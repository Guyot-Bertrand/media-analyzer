// Parcours DASH sur le pont (M8d ; vrai moteur, corpus DASH généré, servi en local par
// `test-http-server`, aucune requête hors de la machine) : 1) MPD local à deux Period : arbre,
// première Representation analysée seule de sa sorte, puis celle de la 2e Period analysée ; 2) URL
// d'un MPD : avertissement d'ouverture directe, onglet Variantes, récents, rendu audio analysé ;
// 3) MPD servi sans extension, case « Télécharger puis ouvrir » décochée : la session s'ouvre ;
// 4) index d'un
// `SegmentBase` lu par le contrôle de fond ; 5) largeur du panneau Structure à 1366 px ; 6) MPD mal
// formé : la cause est dite. Valeurs attendues tirées du manifeste du corpus
// (`dashLayout`), jamais de la réponse du moteur.
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { startTestHttpServer, type TestHttpServer } from "./http-server";
import { dashLayout, manifestFile } from "./manifest";

bridgePerFile();

// Fenêtre large : l'arbre est affiché à côté de la vue (à 1366 de large il s'ouvre en rail).
test.use({ viewport: { width: 1920, height: 1080 } });

/** Attente bornée d'une étape du moteur (ouverture, analyse d'une Representation). */
const DASH_TIMEOUT_MS = 60_000;

const mpdFile = (name: string): string => corpusFile(manifestFile(name).file);
const row = (page: Page, node: string): Locator => page.locator(`[data-testid="tree-row"][data-node="${node}"]`);
const label = (page: Page, node: string): Locator => row(page, node).getByTestId("tree-label");
const ready = (page: Page): Promise<void> =>
  expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: DASH_TIMEOUT_MS });

/** Saisit `url` dans « Ouvrir une URL », case « Télécharger puis ouvrir » décochée. */
async function typeUrl(page: Page, url: string): Promise<void> {
  await page.keyboard.press("Control+u");
  const field = page.getByTestId("open-url-field");
  await expect(field).toBeFocused();
  await field.fill(url);
  await expect(page.getByTestId("open-url-download")).not.toBeChecked();
}

async function openTyped(page: Page): Promise<void> {
  await page.getByTestId("open-url-open").click();
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
  await ready(page);
}

let server: TestHttpServer | null = null;
let dir: string | null = null;

test.afterEach(async () => {
  await server?.stop();
  server = null;
  if (dir !== null) rmSync(dir, { recursive: true, force: true });
  dir = null;
});

/** Copie du corpus `name` dans un dossier temporaire, supprimé en fin de test. */
function copyOf(name: string): string {
  dir = mkdtempSync(join(tmpdir(), "ma-dash-"));
  cpSync(dirname(mpdFile(name)), dir, { recursive: true });
  return dir;
}

test("a local multi-period MPD: tree, then the Representation of the second Period analyzed", async ({ app }) => {
  covers("UI.DASH.TREE.01", "DASH.OPEN.01", "DASH.VAR.04");
  test.setTimeout(180_000);
  const { page } = app;
  const layout = dashLayout("dash_multiperiod");
  expect(layout.periods).toBe(2);
  const videos = layout.representations.filter((r) => r.kind === "video");
  await app.openPath(mpdFile("dash_multiperiod"));
  await ready(page);
  await expect(label(page, "manifest")).toHaveText(`DASH · ${layout.mpd}`);
  await expect(row(page, "manifest").getByTestId("tree-info")).toHaveText('type="static" · 2 Period');
  await expect(label(page, "aset:0:0")).toHaveText("AdaptationSet[0] · vidéo");
  // Une seule Representation vidéo dans la 1re Period : analysée dès l'ouverture.
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await expect(label(page, "variant:0")).toContainText(videos[0]?.id ?? "?");
  await expect(row(page, "period:1")).toHaveAttribute("aria-expanded", "false");
  await expect(row(page, "variant:1")).toHaveCount(0);
  // Clavier : la 2e Period se déplie, sa Representation s'analyse.
  await row(page, "period:1").click();
  await page.keyboard.press("ArrowRight");
  await row(page, "variant:1").click();
  await expect(label(page, "variant:1")).toContainText(videos[1]?.id ?? "?");
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:1")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await expect(page.locator("#tab-segments")).toBeVisible();
  // Jamais « Reconstituer » sur un MPD.
  await expect(page.getByTestId("tree-reconstruct")).toHaveCount(0);
  // Retour à la 1re Period : la 2e, dépliée à la main, le reste, et la ligne choisie reste active.
  await row(page, "variant:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await expect(row(page, "period:1")).toHaveAttribute("aria-expanded", "true");
  await expect(row(page, "variant:0")).toHaveClass(/st-active/);
});

test("the URL of an MPD: direct warning, Variantes tab, audio Representation, recents", async ({ app }) => {
  covers("DASH.OPEN.01", "DASH.VAR.04", "DASH.VAR.03", "UI.DASH.TREE.01");
  test.setTimeout(180_000);
  const { page } = app;
  const layout = dashLayout("dash_template_number");
  const of = (kind: string): string[] => layout.representations.filter((r) => r.kind === kind).map((r) => r.id);
  server = await startTestHttpServer(dirname(mpdFile("dash_template_number")));
  const url = server.url(layout.mpd);
  await typeUrl(page, url);
  await expect(page.getByTestId("open-url-direct-warn")).toContainText("Ouverte directement depuis le serveur");
  await openTyped(page);
  // Plusieurs Representations vidéo : aucune analysée, l'onglet Variantes est ouvert.
  await expect(page.locator("#tab-variants")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("vs-variant")).toHaveCount(of("video").length);
  await expect(page.getByTestId("vs-variant").locator("th")).toHaveText(of("video"));
  await expect(page.locator('[data-testid="tree-row"][aria-current="true"]')).toHaveCount(0);
  // Barre d'état : l'hôte, pas de taille (inconnue).
  await expect(page.getByTestId("status-host")).toHaveText(server.origin.replace(/^https?:\/\//, ""));
  await expect(page.getByTestId("status-size")).toHaveCount(0);
  // Rendu audio : sa table des segments s'ouvre d'elle-même, sans vue image.
  await row(page, "rendition:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "rendition:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await expect(row(page, "rendition:0").getByTestId("tree-m9")).toContainText("analyse audio avec M9");
  await expect(page.locator("#tab-segments")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByTestId("seg-table-row").first()).toBeVisible({ timeout: DASH_TIMEOUT_MS });
  // Seule la table est lue : ni tableau de bord TR 101 290, ni débits.
  await expect(page.locator("#tab-transport")).toHaveCount(0);
  await expect(page.locator("#tab-bitrate")).toHaveCount(0);
  // Récents : l'URL entière y est, et se rouvre.
  await page.getByTestId("toolbar-recent").click();
  const recent = page.getByTestId("recent-row").filter({ hasText: layout.mpd });
  await expect(recent).toHaveCount(1);
  await expect(recent).toContainText(server.origin.replace(/^https?:\/\//, ""));
  await recent.click();
  await expect(page.getByTestId("recent-panel")).toHaveCount(0);
  await expect(page.locator('[data-testid="tree-row"][aria-current="true"]')).toHaveCount(0, { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await expect(page.locator("#tab-variants")).toHaveAttribute("aria-selected", "true");
});

test("an MPD served without extension, download box unchecked, opens from the server", async ({ app }) => {
  covers("DASH.OPEN.01");
  test.setTimeout(120_000);
  const { page } = app;
  const root = copyOf("dash_template_number");
  cpSync(join(root, dashLayout("dash_template_number").mpd), join(root, "live"));
  server = await startTestHttpServer(root);
  await typeUrl(page, server.url("live"));
  // Rien n'est deviné d'une URL sans extension (Ruling 35) : seul le contenu dira DASH.
  await expect(page.getByTestId("open-url-direct-warn")).toHaveCount(0);
  await openTyped(page);
  await expect(page.getByTestId("download-panel")).toBeHidden();
  await expect(label(page, "manifest")).toHaveText("DASH · live");
});

test("an index read by the background control updates its row by itself", async ({ app }) => {
  covers("DASH.SEG.04");
  test.setTimeout(120_000);
  const { page } = app;
  const reps = dashLayout("dash_single_file").representations;
  await app.openPath(mpdFile("dash_single_file"));
  await ready(page);
  // Representation audio, jamais analysée ici : seul le contrôle de fond lit son index.
  const audio = reps.find((r) => r.kind === "audio");
  if (audio === undefined) throw new Error("dash_single_file : aucun rendu audio");
  await expect(row(page, "rendition:0").getByTestId("tree-info")).toContainText(`${audio.segments} segments listés`, { timeout: DASH_TIMEOUT_MS });
});

test("at 1366 px the structure panel opens at the mockup's 280 px, the picture keeps its size", async ({ app }) => {
  covers("UI.LAYOUT.02", "UI.LAYOUT.03", "UI.DASH.TREE.01");
  test.setTimeout(120_000);
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(mpdFile("dash_multiperiod"));
  await ready(page);
  await page.locator("#tab-video").click();
  const picture = page.getByTestId("video-canvas");
  await expect(picture).toBeVisible({ timeout: DASH_TIMEOUT_MS });
  await page.getByTestId("rail-structure").locator(".rail-button").click();
  const panel = page.getByTestId("panel-structure");
  await expect(panel).toBeVisible();
  const width = (await panel.boundingBox())?.width ?? 0;
  expect(width).toBeGreaterThan(270);
  expect(width).toBeLessThan(290);
  // L'image reste bornée par la hauteur : la place prise au centre ne la rétrécit pas.
  const stage = (await page.getByTestId("video-stage").boundingBox())?.width ?? 0;
  expect((await picture.boundingBox())?.width ?? Infinity).toBeLessThan(stage);
});

test("a malformed MPD tells its cause", async ({ app }) => {
  covers("DASH.OPEN.01", "UI.ERR.01");
  const { page } = app;
  const root = copyOf("dash_template_number");
  const mpd = join(root, dashLayout("dash_template_number").mpd);
  writeFileSync(mpd, readFileSync(mpd, "utf8").replace("</MPD>", "</MPX>"));
  server = await startTestHttpServer(root);
  await typeUrl(page, server.url(dashLayout("dash_template_number").mpd));
  await page.getByTestId("open-url-open").click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("Manifeste refusé", { timeout: DASH_TIMEOUT_MS });
  await expect(dialog).toContainText("XML mal formé");
});
