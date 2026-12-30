// Parcours DASH sur le pont (M8d ; vrai moteur, corpus DASH généré, servi en local par
// `test-http-server`, aucune requête hors de la machine) : 1) MPD local à deux Period : arbre,
// première Representation analysée seule de sa sorte, puis celle de la 2e Period analysée ; 2) URL
// d'un MPD : avertissement d'ouverture directe, onglet Variantes, récents, rendu audio analysé ;
// 3) MPD servi sans extension, case « Télécharger puis ouvrir » décochée : la session s'ouvre ;
// cochée : fenêtre de copie locale DASH, copie, session prête (à 1366 × 768, la fenêtre tient dans
// l'écran avec toutes ses notes) ; 4) index d'un `SegmentBase` lu par le contrôle de fond ; 5) largeur du panneau Structure à 1366 px ; 6) MPD mal
// formé : la cause est dite ; 7) onglet Segments, événements du MPD et rapport. Valeurs attendues tirées du manifeste du corpus
// (`dashLayout`), jamais de la réponse du moteur.
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { expectCopyFolder, expectWindowFits } from "./copy-window";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { expectActiveRowWhole, expectSegmentsLayout } from "./segments-layout";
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

/** Saisit `url`, coche « Télécharger puis ouvrir » et lance. */
async function downloadTyped(page: Page, url: string): Promise<Locator> {
  await typeUrl(page, url);
  await page.getByTestId("open-url-download").check();
  await expect(page.getByTestId("open-url-direct-warn")).toHaveCount(0);
  await page.getByTestId("open-url-open").click();
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
  const dialog = page.getByTestId("dash-copy-dialog");
  await expect(dialog.getByTestId("dash-copy-estimate")).toContainText("Estimation", { timeout: DASH_TIMEOUT_MS });
  return dialog;
}

test("an MPD served without extension, download box checked, is copied then opened", async ({ app }) => {
  covers("NET.DL.01", "NET.DL.03", "COPY.PATH.01", "COPY.OPEN.01");
  test.setTimeout(180_000);
  const { page } = app;
  const root = copyOf("dash_template_number");
  const layout = dashLayout("dash_template_number");
  cpSync(join(root, layout.mpd), join(root, "live"));
  server = await startTestHttpServer(root);
  const url = server.url("live");
  const dialog = await downloadTyped(page, url);
  const videos = layout.representations.filter((r) => r.kind === "video");
  await expect(dialog.getByTestId("dash-copy-rep")).toHaveCount(videos.length);
  await expect(dialog.getByTestId("dash-copy-partial")).toHaveCount(0);
  await expect(dialog.getByTestId("dash-copy-online")).toHaveCount(0);
  await expectCopyFolder(dialog, server.origin, "Un dossier sera créé pour cette copie");
  const start = dialog.getByTestId("dash-copy-start");
  await expect(start).not.toHaveAttribute("aria-disabled", "true", { timeout: DASH_TIMEOUT_MS });
  await start.click();
  await ready(page);
  await expect(page.getByTestId("download-panel")).toBeHidden();
  // Copie locale : le serveur n'est plus lu.
  await server.stop();
  await expect(page.getByTestId("status-host")).toHaveCount(0);
  // La copie a ses propres noms (M8g).
  await expect(label(page, "manifest")).toHaveText("DASH · manifest.mpd");
  const copied = page.getByTestId("report-row").filter({ hasText: "Copie locale de" });
  await expect(copied).toHaveCount(1, { timeout: DASH_TIMEOUT_MS });
  await expect(copied).toContainText(url);
  // Vue Manifeste : le MPD reçu, ses noms de segments et non ceux de la copie.
  await page.locator("#tab-manifest").click();
  await expect(page.getByTestId("manifest-view")).toContainText("$RepresentationID$", { timeout: DASH_TIMEOUT_MS });
});

test("the DASH copy window says what the copy will not be, and fits 1366×768", async ({ app }) => {
  covers("NET.DL.03");
  test.setTimeout(120_000);
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  const root = copyOf("dash_template_number");
  const mpd = join(root, dashLayout("dash_template_number").mpd);
  const text = readFileSync(mpd, "utf8");
  // Direct commencé il y a une minute, dix Representations vidéo, une requête variable et un
  // xlink : toutes les notes à la fois.
  const start = new Date(Date.now() - 60_000).toISOString();
  const video = /<Representation[^>]*>[\s\S]*?<\/Representation>|<Representation[^>]*\/>/.exec(text)?.[0] ?? "";
  expect(video).not.toBe("");
  const more = Array.from({ length: 8 }, (_, i) => video.replace(/ id="[^"]*"/, ` id="${i + 10}"`)).join("\n");
  const live = text
    .replace(/type="static"/, `type="dynamic" availabilityStartTime="${start}" timeShiftBufferDepth="PT4S"`)
    .replace(/mediaPresentationDuration="[^"]*"/, "")
    .replace(video, `${video}\n${more}`)
    .replace(/media="[^"]*"/, 'media="seg-0-1.m4s?n=$$Number$$"')
    .replace("</Period>", '<AdaptationSet xlink:href="https://cdn.example/a.xml"/></Period>');
  writeFileSync(mpd, live);
  server = await startTestHttpServer(root);
  const dialog = await downloadTyped(page, server.url(dashLayout("dash_template_number").mpd));
  await expect(dialog.getByTestId("dash-copy-rep")).toHaveCount(10);
  await dialog.getByTestId("dash-copy-rep").nth(9).getByRole("checkbox").uncheck();
  for (const note of ["live", "partial", "xlinks"]) {
    await expect(dialog.getByTestId(`dash-copy-${note}`)).toHaveCount(1, { timeout: DASH_TIMEOUT_MS });
  }
  // Une requête qui change à chaque segment est copiée comme une autre (M8g) : rien n'est lu en ligne.
  await expect(dialog.getByTestId("dash-copy-online")).toHaveCount(0);
  await expectWindowFits(page, dialog, "dash-copy-start");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("open-url-download")).toBeChecked();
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

const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");
/** Textes de la colonne `i` de la table des segments. */
const column = async (page: Page, i: number): Promise<string[]> =>
  (await page.getByTestId("seg-table-row").locator(`[role="gridcell"]:nth-child(${i + 1})`).allTextContents()).map(plain);

test("segments of a two-Period MPD: computed, by number and Period, a mark on the bar", async ({ app }) => {
  covers("UI.DASH.SEG.01", "DASH.PERIOD.01", "DASH.CHECK.06");
  test.setTimeout(180_000);
  const { page } = app;
  const layout = dashLayout("dash_multiperiod");
  const videos = layout.representations.filter((r) => r.kind === "video");
  const counts = videos.map((v) => v.segments);
  // Toutes les lignes de la table à l'écran (liste virtualisée).
  await page.setViewportSize({ width: 1920, height: 1500 });
  await app.openPath(mpdFile("dash_multiperiod"));
  await ready(page);
  await page.locator("#tab-segments").click();
  const total = counts.reduce((a, b) => a + b, 0);
  await expect(page.getByTestId("seg-table-row")).toHaveCount(total, { timeout: DASH_TIMEOUT_MS });
  expect(await column(page, 1)).toEqual(counts.flatMap((n, p) => Array.from({ length: n }, (_, k) => `Period[${p}] · ${k + 1}`)));
  expect(new Set(await column(page, 2))).toEqual(new Set(["Ccalculé"]));
  const summary = page.getByTestId("seg-summary");
  expect(plain(await summary.textContent())).toBe(`${total} segments calculés · ${layout.periods} Period`);
  expect(plain(await summary.getAttribute("data-tip"))).toBe(
    counts.map((n, p) => `Period[${p}] : ${n} segments calculés · $Number$ 1 à ${n}`).join("\n"),
  );
  // Une limite de Period sur la barre, à sa place ; la table marque la même ligne.
  await expect(page.getByTestId("posbar-period")).toHaveCount(layout.periods - 1);
  expect((await page.getByTestId("posbar-period").first().boundingBox())?.height ?? 0).toBeGreaterThan(8);
  await expect(page.locator(".sg-row.sg-period-start")).toHaveCount(layout.periods - 1);
  // Frise : autant de fragments que l'en-tête en dit, l'un après l'autre, chacun choisi à la souris.
  const frags = page.getByTestId("ft-frag");
  await expect(frags).toHaveCount(total, { timeout: DASH_TIMEOUT_MS });
  await expect(page.getByTestId("frag-timeline")).toContainText(`${total} fragments`);
  const boxes = await frags.evaluateAll((els) => els.map((e) => e.getBoundingClientRect()).map((r) => [r.left, r.right] as const));
  boxes.slice(1).forEach(([left], k) => expect(left).toBeGreaterThanOrEqual((boxes[k]?.[1] ?? Infinity) - 1));
  for (let k = 0; k < total; k++) {
    await frags.nth(k).click({ timeout: 5_000 });
    await expect(page.locator('[data-testid="seg-table-row"][aria-selected="true"]')).toHaveAttribute("data-index", String(k));
  }
  // Alignement : chaque Representation est seule dans son AdaptationSet, rien n'est « aligné ».
  await page.getByTestId("seg-sub-alignment").click();
  await expect(page.getByTestId("al-period")).toHaveCount(layout.periods, { timeout: DASH_TIMEOUT_MS });
  await expect(page.getByTestId("al-track")).toContainText(videos.map((v) => v.id));
  await expect(page.getByTestId("al-max")).toHaveText(videos.map(() => "—"));
});

test("an audio Representation of a SegmentTemplate: its numbers and how many are computed", async ({ app }) => {
  covers("UI.DASH.SEG.01", "DASH.VAR.03", "DASH.CHECK.06");
  test.setTimeout(120_000);
  const { page } = app;
  const reps = dashLayout("dash_template_number").representations;
  const n = reps.find((r) => r.kind === "audio")?.segments ?? 0;
  await app.openPath(mpdFile("dash_template_number"));
  await ready(page);
  await row(page, "rendition:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(page.getByTestId("seg-table-row")).toHaveCount(n, { timeout: DASH_TIMEOUT_MS });
  expect(await column(page, 1)).toEqual(Array.from({ length: n }, (_, k) => `Period[0] · ${k + 1}`));
  expect(plain(await page.getByTestId("seg-summary").textContent())).toBe(`${n} segments calculés · $Number$ 1 à ${n}`);
  await page.getByTestId("seg-sub-alignment").click();
  await expect(page.getByTestId("al-max")).toHaveText(["—", "aligné"], { timeout: DASH_TIMEOUT_MS });
});

test("the events of the MPD are on the row of their segment, source « manifeste »", async ({ app }) => {
  covers("DASH.EVENT.01");
  test.setTimeout(120_000);
  const { page } = app;
  await app.openPath(mpdFile("dash_events"));
  await ready(page);
  await row(page, "variant:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await page.locator("#tab-segments").click();
  // Événements du MPD à 3 s et 8 s, segments de 2 s : numéros 2 et 5.
  const marked = page.getByTestId("seg-table-row").filter({ has: page.getByTestId("seg-row-manifest") });
  await expect(marked).toHaveCount(2, { timeout: DASH_TIMEOUT_MS });
  await expect(marked.nth(0)).toContainText("Period[0] · 2");
  await expect(marked.nth(1)).toContainText("Period[0] · 5");
  await expect(marked.nth(0)).toContainText("manifeste");
});

test("the report of an MPD: DASH family, sub-family by its label, the path opens the element", async ({ app }) => {
  covers("DASH.CHECK.01", "RPT.POS.02");
  test.setTimeout(120_000);
  const { page } = app;
  const layout = dashLayout("dash_faults");
  const gone = layout.expects.find((e) => e.id === "dash-segment-unreachable");
  await app.openPath(mpdFile("dash_faults"));
  await ready(page);
  if ((await page.getByTestId("report-view").count()) === 0) await page.keyboard.press("Control+2");
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-family").selectOption("dash");
  await page.getByTestId("report-subfamily").fill("Joignabilité");
  const line = page.locator('[data-testid="report-row"][data-msg="dash-segment-unreachable"]');
  await expect(line).toHaveCount(gone?.count ?? 0, { timeout: DASH_TIMEOUT_MS });
  await expect(line.locator(".rp-c-sub")).toHaveText("Joignabilité");
  const pos = line.getByTestId("report-pos-manifest");
  await expect(pos).toHaveText(gone?.path ?? "?");
  // Ligne de `Representation[0]` dans le fichier.
  const at = readFileSync(mpdFile("dash_faults"), "utf8").split("\n").findIndex((l) => l.includes('<Representation id="0"')) + 1;
  await pos.click();
  await expect(page.locator("#tab-manifest")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(`[data-testid="mf-line"][data-line="${at}"]`)).toHaveClass(/mf-active/);
});

test("at 1366×768 the segment table takes the place of an empty detail, keeps three rows beside an open one", async ({ app }) => {
  covers("UI.SEG.TAB.01", "UI.DASH.SEG.01");
  test.setTimeout(120_000);
  const { page } = app;
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(mpdFile("dash_multiperiod"));
  await ready(page);
  await page.locator("#tab-segments").click();
  await expectSegmentsLayout(page, 11);
});

test("a click on a row cut by the bottom of the table keeps it in view when the detail opens", async ({ app }) => {
  covers("UI.SEG.TAB.01", "UI.DASH.SEG.01");
  test.setTimeout(120_000);
  const { page } = app;
  // 2e Period prolongée à 24 segments, copies des siens : 30 lignes, plus que la zone n'en montre.
  const root = copyOf("dash_multiperiod");
  const mpd = join(root, dashLayout("dash_multiperiod").mpd);
  for (let k = 6; k <= 24; k++) cpSync(join(root, `p1/seg-0-${((k - 1) % 5) + 1}.m4s`), join(root, `p1/seg-0-${k}.m4s`));
  writeFileSync(mpd, readFileSync(mpd, "utf8").replace('mediaPresentationDuration="PT22.0S"', 'mediaPresentationDuration="PT60.0S"'));
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(mpd);
  await ready(page);
  await page.locator("#tab-segments").click();
  await expect(page.getByTestId("seg-sub-segments")).toContainText("30", { timeout: DASH_TIMEOUT_MS });
  const scroller = page.getByTestId("seg-table-scroller");
  await expect(page.getByTestId("ft-frag")).toHaveCount(30, { timeout: DASH_TIMEOUT_MS });
  // Dernière ligne visible coupée à mi-hauteur.
  const cut = await scroller.evaluate((el) => {
    el.scrollTop = 11 + ((22 - (el.clientHeight % 22)) % 22);
    const box = el.getBoundingClientRect();
    return { index: Math.floor((el.scrollTop + el.clientHeight) / 22), x: box.left + 200, y: box.top + el.clientHeight - 4, part: (el.scrollTop + el.clientHeight) % 22 };
  });
  expect(cut.part).toBe(11);
  await expect(page.locator(`[data-testid="seg-table-row"][data-index="${cut.index}"]`)).toBeAttached();
  // Souris seule : Playwright ramènerait lui-même la ligne dans la vue.
  await page.mouse.click(cut.x, cut.y);
  await expect(page.getByTestId("seg-detail-uri")).toBeVisible({ timeout: DASH_TIMEOUT_MS });
  await expectActiveRowWhole(page, cut.index);
});

test("an unreadable index: Segments opens and says so, no stream tab, nothing to choose", async ({ app }) => {
  covers("DASH.SEG.04", "DASH.VAR.04");
  test.setTimeout(120_000);
  const { page } = app;
  const root = copyOf("dash_single_file");
  const mpd = join(root, dashLayout("dash_single_file").mpd);
  writeFileSync(mpd, readFileSync(mpd, "utf8").replace(/indexRange="[^"]*"/, 'indexRange="0-40"'));
  await app.openPath(mpd);
  await ready(page);
  await row(page, "variant:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await expect(page.locator("#tab-segments")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#tab-transport")).toHaveCount(0);
  await expect(page.locator("#tab-bitrate")).toHaveCount(0);
  await expect(page.getByTestId("segments-view")).toContainText("n'a pas pu être lu");
  await expect(page.getByTestId("segments-view")).not.toContainText("Choisissez un segment");
  // L'autre Representation, lisible, a ses onglets.
  await row(page, "variant:1").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:1")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await expect(page.locator("#tab-transport")).toHaveCount(1);
  await expect(page.locator("#tab-bitrate")).toHaveCount(1);
});

const mpdLines = (page: Page): Locator => page.getByTestId("mf-line");
/** Lignes du MPD à l'écran, telles que rendues : une ligne coupée à la largeur de la vue est recollée. */
const mpdText = (page: Page): Promise<string[]> =>
  mpdLines(page).evaluateAll((els) => {
    const out = new Map<string, string>();
    for (const e of els) {
      const line = e.getAttribute("data-line") ?? "";
      out.set(line, (out.get(line) ?? "") + (e.querySelector('[data-testid="mf-text"]')?.textContent ?? ""));
    }
    return [...out.values()];
  });

test("the Manifest view of an MPD: exact text, computed segments of the chosen Representation, folding", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01");
  test.setTimeout(120_000);
  const { page } = app;
  const layout = dashLayout("dash_template_time");
  const source = readFileSync(mpdFile("dash_template_time"), "utf8").replace(/\n$/, "").split("\n");
  const at = (needle: string, nth = 0): number => source.flatMap((l, i) => (l.includes(needle) ? [i + 1] : []))[nth] ?? 0;
  // Le MPD entier à l'écran.
  await page.setViewportSize({ width: 1920, height: 2200 });
  await app.openPath(mpdFile("dash_template_time"));
  await ready(page);
  await page.locator("#tab-manifest").click();
  // Aucune Representation choisie : le texte seul, et quoi faire.
  await expect(page.getByTestId("mf-file")).toHaveText(layout.mpd);
  await expect(page.getByTestId("mf-computed-note")).toContainText("choisir une Representation dans l'arbre");
  await expect(page.getByTestId("mf-show-computed")).toHaveCount(0);
  await expect(mpdLines(page).first()).toBeVisible();
  expect(await mpdText(page)).toEqual(source);
  expect((await page.getByTestId("mf-no").allTextContents()).filter((no) => no !== "")).toEqual(source.map((_, i) => String(i + 1)));
  // Celle que l'on choisit dans l'arbre, puis une autre.
  const videos = layout.representations.filter((r) => r.kind === "video");
  for (const [k, video] of videos.entries()) {
    await row(page, `variant:${k}`).click();
    await expect(page.getByTestId("mf-block")).toContainText(`${video.id} · `);
    await expect(page.getByTestId("mf-computed")).toHaveCount(video.segments);
    const uris = await page.getByTestId("mf-computed").evaluateAll((els) => els.map((e) => e.querySelector(".mf-comp-uri")?.textContent ?? ""));
    expect(uris.map((u) => u.slice(u.lastIndexOf("/") + 1))).toEqual(Array.from({ length: video.segments }, (_, n) => `seg-${video.id}-${n * 25_600}.m4s`));
    // Sous la ligne de son SegmentTimeline.
    const above = page.locator(`[data-line="${at("<SegmentTimeline>", k)}"] + [data-testid="mf-block"]`);
    await expect(above).toHaveCount(1);
  }
  await page.getByTestId("mf-show-computed").uncheck();
  await expect(page.getByTestId("mf-computed")).toHaveCount(0);
  expect(await mpdText(page)).toEqual(source);
  // Repli de la Period : les lignes de son bloc partent, celles d'après suivent sans trou.
  const [open, close] = [at("<Period"), at("</Period>")];
  await page.locator(`[data-testid="mf-line"][data-line="${open}"]`).getByTestId("mf-fold").click();
  await expect(page.locator(`[data-testid="mf-line"][data-line="${close - 1}"]`)).toHaveCount(0);
  expect(await mpdText(page)).toEqual([...source.slice(0, open), ...source.slice(close)]);
  const boxes = await mpdLines(page).evaluateAll((els) => els.map((e) => e.getBoundingClientRect().top));
  boxes.slice(1).forEach((top, i) => expect(top - (boxes[i] ?? 0)).toBeCloseTo((boxes[1] ?? 0) - (boxes[0] ?? 0), 0));
});

test("1 800 computed segments come by pages of 100, on demand", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01");
  test.setTimeout(120_000);
  const { page } = app;
  const mpd = join(copyOf("dash_template_time"), dashLayout("dash_template_time").mpd);
  writeFileSync(mpd, readFileSync(mpd, "utf8").replace('mediaPresentationDuration="PT12.0S"', 'mediaPresentationDuration="PT3600S"').replace('r="5"', 'r="1799"'));
  await app.openPath(mpd);
  await ready(page);
  await row(page, "variant:0").click();
  await page.locator("#tab-manifest").click();
  await expect(page.getByTestId("mf-block")).toContainText(/1.800 segments calculés/);
  const area = page.getByTestId("mf-text-area");
  const count = async (): Promise<number> => Number(await area.getAttribute("aria-rowcount"));
  const lines = readFileSync(mpd, "utf8").trimEnd().split("\n").length;
  const wrapped = (await count()) - lines - 102;
  expect(await page.getByTestId("mf-computed").count()).toBeLessThan(100);
  // Jusqu'à la suite au clavier : 100 segments, puis la page suivante à sa place.
  await page.getByTestId("mf-block").click();
  await page.keyboard.press("ArrowRight");
  for (let k = 0; k < 101; k++) await page.keyboard.press("ArrowDown");
  const more = page.getByTestId("mf-more");
  await expect(more).toHaveClass(/mf-active/);
  await expect(more).toContainText(/1.700 de plus — afficher la suite/);
  await page.keyboard.press("Enter");
  await expect(page.locator('[data-testid="mf-computed"][data-rank="100"]')).toHaveClass(/mf-active/);
  await expect(more).toHaveCount(0);
  expect(await count()).toBe(lines + wrapped + 202);
});

test("an MPD on one line: wrapped to the view, a report message lands on its element", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01", "RPT.POS.02");
  test.setTimeout(120_000);
  const { page } = app;
  const gone = dashLayout("dash_faults").expects.find((e) => e.id === "dash-segment-unreachable");
  const mpd = join(copyOf("dash_faults"), dashLayout("dash_faults").mpd);
  // Assez long pour que l'élément soit loin du début : un commentaire de 200 000 caractères.
  const source = readFileSync(mpd, "utf8").trimEnd().replace(/[\n\t]+/g, " ").replace("<Period", `<!-- ${"demo ".repeat(40_000)}--><Period`);
  writeFileSync(mpd, source);
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(mpd);
  await ready(page);
  if ((await page.getByTestId("report-view").count()) === 0) await page.keyboard.press("Control+2");
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-family").selectOption("dash");
  await page.getByTestId("report-subfamily").fill("Joignabilité");
  const message = page.locator('[data-testid="report-row"][data-msg="dash-segment-unreachable"]').first();
  await expect(message).toBeVisible({ timeout: DASH_TIMEOUT_MS });
  await expect(message.getByTestId("report-pos-manifest")).toHaveText(gone?.path ?? "?");
  await message.getByTestId("report-pos-manifest").click();
  const active = page.locator('[data-testid="mf-line"].mf-active');
  await expect(active).toBeInViewport({ ratio: 1 });
  const column = source.indexOf('<Representation id="0"');
  const from = Number(await active.getAttribute("data-from"));
  const text = (await active.getByTestId("mf-text").textContent()) ?? "";
  expect(from).toBeLessThanOrEqual(column);
  expect(from + text.length).toBeGreaterThan(column);
  expect(source.slice(from, from + text.length)).toBe(text);
  // Coupée à la largeur de la vue : rien à faire défiler de côté.
  const over = await page.getByTestId("mf-scroller").evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(over).toBeLessThanOrEqual(0);
});

test("at 1366×768 a Representation chosen in the tree, video then audio, brings its computed segments into view", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01", "DASH.SEG.02");
  test.setTimeout(120_000);
  const { page } = app;
  const layout = dashLayout("dash_template_time");
  await page.setViewportSize({ width: 1366, height: 768 });
  await app.openPath(mpdFile("dash_template_time"));
  await ready(page);
  await page.locator("#tab-manifest").click();
  await expect(mpdLines(page).first()).toBeVisible();
  await page.getByRole("button", { name: "Afficher le panneau Structure" }).click();
  for (const kind of ["video", "audio"]) {
    const rep = layout.representations.find((r) => r.kind === kind);
    await row(page, kind === "video" ? "variant:0" : "rendition:0").click();
    const block = page.getByTestId("mf-block");
    await expect(block).toContainText(`${rep?.id ?? "?"} · `);
    await expect(block).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("mf-computed").first()).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("mf-computed").first()).toContainText(`seg-${rep?.id ?? "?"}-0.m4s`);
    await expect(block).toContainText(new RegExp(`· ${rep?.segments ?? 0}\\D`));
  }
});

/** Ce que l'utilisateur voit de la vue Manifeste : première ligne visible et sa place, ligne active, replis, case. */
const mpdSeen = (page: Page): Promise<unknown> =>
  page.getByTestId("mf-scroller").evaluate((el) => {
    const top = el.getBoundingClientRect().top;
    const name = (r: Element | null | undefined): string | null =>
      r == null ? null : ["testid", "line", "from", "rank"].map((k) => r.getAttribute(`data-${k}`) ?? "").join("|");
    const first = [...el.querySelectorAll('[role="row"]')].find((r) => r.getBoundingClientRect().bottom > top + 1);
    return {
      first: name(first),
      offset: Math.round((first?.getBoundingClientRect().top ?? 0) - top),
      active: name(el.querySelector(".mf-active")),
      folded: [...el.querySelectorAll('[data-testid="mf-folded"]')].map((f) => f.getAttribute("data-fold")),
      block: document.querySelector('[data-testid="mf-computed-note"]')?.textContent ?? null,
      checked: document.querySelector<HTMLInputElement>('[data-testid="mf-show-computed"]')?.checked ?? null,
    };
  });

/** Note chaque instant où la vue Manifeste ou la barre d'onglets n'est plus dans la page ; rend le nombre. */
async function watchBlinks(page: Page): Promise<() => Promise<number>> {
  await page.evaluate(() => {
    const w = window as unknown as { blinks: number };
    w.blinks = 0;
    new MutationObserver(() => {
      if (document.querySelector('[data-testid="mf-scroller"]') === null || document.querySelector("#tab-manifest") === null) w.blinks++;
    }).observe(document.body, { childList: true, subtree: true });
  });
  return () => page.evaluate(() => (window as unknown as { blinks: number }).blinks);
}

/** MPD de 1 800 segments, première Representation choisie, vue au milieu de sa 2e page, une ligne active. */
async function insideSegments(page: Page, open: (path: string) => Promise<void>): Promise<void> {
  const mpd = join(copyOf("dash_template_time"), dashLayout("dash_template_time").mpd);
  writeFileSync(mpd, readFileSync(mpd, "utf8").replace('mediaPresentationDuration="PT12.0S"', 'mediaPresentationDuration="PT3600S"').replace('r="5"', 'r="1799"'));
  await open(mpd);
  await ready(page);
  await page.locator("#tab-manifest").click();
  await row(page, "variant:0").click();
  await expect(page.getByTestId("mf-block")).toHaveClass(/mf-active/);
  await page.getByTestId("mf-text-area").focus();
  for (let k = 0; k < 101; k++) await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(page.locator('[data-testid="mf-computed"][data-rank="100"]')).toHaveClass(/mf-active/);
  for (let k = 0; k < 50; k++) await page.keyboard.press("ArrowDown");
  await page.getByTestId("mf-scroller").evaluate((el) => (el.scrollTop += 37));
  await expect(page.locator('[data-testid="mf-computed"][data-rank="150"]')).toHaveClass(/mf-active/);
}

test("cancelling then analyzing the Representation looked at moves nothing in the Manifest view", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
  test.setTimeout(180_000);
  const { page } = app;
  await insideSegments(page, (path) => app.openPath(path));
  const before = await mpdSeen(page);
  const blinks = await watchBlinks(page);
  const sessionNo = async (): Promise<number> => Number(await page.getByTestId("session").getAttribute("data-session"));
  const first = await sessionNo();
  // « Annuler » actionné dès qu'il paraît : l'ouverture locale est trop courte pour une main.
  await page.evaluate(() => {
    const seen = new MutationObserver(() => {
      const button = document.querySelector<HTMLElement>('[data-testid="tree-analyze-cancel"]');
      if (button === null) return;
      seen.disconnect();
      button.click();
    });
    seen.observe(document.body, { childList: true, subtree: true });
  });
  await page.getByTestId("tree-analyze-variant").click();
  await expect.poll(sessionNo, { timeout: DASH_TIMEOUT_MS }).toBe(first + 2);
  await ready(page);
  await expect(page.locator("#tab-segments")).toHaveCount(0);
  await expect(page.locator('[data-testid="tree-row"][aria-current="true"]')).toHaveCount(0);
  expect(await mpdSeen(page)).toEqual(before);
  // Analyse menée à son terme.
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await expect(page.locator("#tab-segments")).toHaveCount(1);
  expect(await mpdSeen(page)).toEqual(before);
  expect(await blinks()).toBe(0);
});

test("leaving the Manifest tab of an MPD and coming back shows the same place; an analysis launched meanwhile wins", async ({ app }) => {
  covers("UI.DASH.MANIFEST.01", "DASH.VAR.04");
  test.setTimeout(180_000);
  const { page } = app;
  await insideSegments(page, (path) => app.openPath(path));
  const before = await mpdSeen(page);
  await page.locator("#tab-variants").click();
  await expect(page.getByTestId("variants-summary")).toBeVisible();
  await page.locator("#tab-manifest").click();
  await expect(page.locator('[data-testid="mf-computed"][data-rank="150"]')).toHaveClass(/mf-active/);
  expect(await mpdSeen(page)).toEqual(before);
  // Analyse lancée depuis Variantes : la vue montre cette Representation, son bloc à l'écran.
  await page.locator("#tab-variants").click();
  await page.locator('[data-testid="vs-analyze"][data-variant="1"]').click();
  await expect(row(page, "variant:1")).toHaveAttribute("aria-current", "true", { timeout: DASH_TIMEOUT_MS });
  await ready(page);
  await page.locator("#tab-manifest").click();
  const block = page.getByTestId("mf-block");
  await expect(block).toContainText("1 · ");
  await expect(block).toHaveClass(/mf-active/);
  await expect(block).toBeInViewport({ ratio: 1 });
});
