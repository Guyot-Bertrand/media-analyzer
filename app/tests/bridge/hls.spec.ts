// Parcours OTT sur le pont (vrai moteur, corpus HLS généré servi en local par `test-http-server`,
// voir `http-server.ts`) : ouvrir l'URL de la playlist maître (Ctrl+U), voir les variantes dans
// l'arbre, analyser la première, aller à la 1re image du segment 3 depuis l'onglet Segments, voir ce
// segment dans le panneau Données et sur la barre de position ; puis `hls_ts_window` (playlist en
// direct qui ne liste que 6 segments sur 30) : segments reconstitués visibles et distingués dans
// l'onglet Segments, la barre de position et la vue Manifeste. Valeurs attendues tirées du manifeste
// du corpus (`hlsLayout`), jamais de la réponse du moteur. Aucune requête ne sort de la machine.
import { dirname } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { startTestHttpServer, type TestHttpServer } from "./http-server";
import { hlsLayout, manifestFile } from "./manifest";

bridgePerFile();

// Fenêtre large : arbre, vue et panneau Données affichés ensemble.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Attente bornée d'une étape réseau du moteur (ouverture, analyse d'une variante, reconstitution). */
const OTT_TIMEOUT_MS = 60_000;

/** Dossier HLS d'une entrée du corpus (celui de sa playlist maître). */
const hlsDir = (name: string): string => dirname(corpusFile(manifestFile(name).file));

const row = (page: Page, node: string): Locator => page.locator(`[data-testid="tree-row"][data-node="${node}"]`);
const segRows = (page: Page): Locator => page.getByTestId("seg-table-row");
const kv = (page: Page, key: string): Locator => page.locator(`[data-testid="kv"][data-key="${key}"]`).getByTestId("kv-value");

/** Ouvre `url` par la boîte « Ouvrir une URL » (Ctrl+U), puis attend la session prête. */
async function openUrl(page: Page, url: string): Promise<void> {
  await page.keyboard.press("Control+u");
  const field = page.getByTestId("open-url-field");
  await expect(field).toBeFocused();
  await field.fill(url);
  await expect(page.getByTestId("open-url-open")).toBeEnabled();
  await field.press("Enter");
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: OTT_TIMEOUT_MS });
}

/** Lance « Analyser cette variante » sur la variante `v` et attend qu'elle soit la variante analysée. */
async function analyzeVariant(page: Page, v: number): Promise<void> {
  await row(page, `variant:${v}`).click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, `variant:${v}`)).toHaveAttribute("aria-current", "true", { timeout: OTT_TIMEOUT_MS });
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: OTT_TIMEOUT_MS });
}

let server: TestHttpServer | null = null;

test.afterEach(async () => {
  await server?.stop();
  server = null;
});

test("hls_ts_ref: open the URL, analyze the first variant, go to segment 3, see it in Data", async ({ app }) => {
  covers("UI.URL.01", "UI.OTT.TREE.01", "UI.SEG.TAB.01", "UI.SEG.MARKS.01", "DATA.SEG.01");
  test.setTimeout(180_000);
  const layout = hlsLayout("hls_ts_ref");
  const fps = manifestFile("hls_ts_ref").fps;
  server = await startTestHttpServer(hlsDir("hls_ts_ref"));
  const { page } = app;
  await openUrl(page, server.url("master.m3u8"));
  // Arbre : le manifeste et ses deux variantes, aucun nœud de segment.
  await expect(row(page, "variant:0")).toBeVisible();
  await expect(row(page, "variant:1")).toBeVisible();
  const nodes = await page.getByTestId("tree-row").evaluateAll((els) => els.map((e) => e.getAttribute("data-node") ?? ""));
  expect(nodes.filter((n) => n.startsWith("variant:"))).toHaveLength(layout.variants.length);
  expect(nodes.some((n) => /seg/i.test(n))).toBe(false);
  for (const [v, variant] of layout.variants.entries()) {
    // Hauteur de l'image (« 360p »).
    await expect(row(page, `variant:${v}`)).toContainText(`${variant.size.split("x")[1] ?? ""}p`);
  }
  await analyzeVariant(page, 0);
  // Onglet Segments : une ligne par segment de la variante, toutes listées par le manifeste.
  await page.locator("#tab-segments").click();
  await expect(page.getByTestId("seg-segments")).toContainText(`${layout.segments} segments`, { timeout: OTT_TIMEOUT_MS });
  await expect(segRows(page)).toHaveCount(layout.segments);
  await expect(segRows(page).and(page.locator('[data-origin="listed"]'))).toHaveCount(layout.segments);
  const third = segRows(page).and(page.locator('[data-index="3"]'));
  await third.click();
  await expect(page.getByTestId("seg-detail-uri")).toContainText("seg3.ts");
  await page.getByTestId("seg-detail-go").click();
  // 1re image du segment 3 : image de présentation 3 × durée × cadence.
  const first = 3 * layout.segment_s * fps;
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", String(first), { timeout: OTT_TIMEOUT_MS });
  // Panneau Données : groupe Segment de l'image (numéro, URI, origine « listé »).
  const group = page.getByTestId("data-group-segment");
  await expect(group).toBeVisible();
  await expect(kv(page, "data-seg-uri")).toContainText("seg3.ts");
  // Numéro dans la variante, sur le total des segments (« 3 / 6 »).
  await expect(kv(page, "data-seg-n")).toHaveText(new RegExp(`^3\\s/\\s${layout.segments}$`));
  await expect(group.getByTestId("data-seg-chip")).toHaveText("L");
  // Barre de position : une limite par segment, aucune zone reconstituée.
  await expect(page.getByTestId("posbar-bounds")).toHaveAttribute("data-count", String(layout.segments - 1));
  await expect(page.getByTestId("posbar-recon")).toHaveCount(0);
  // Vue Vidéo : la même image, décodée depuis le segment.
  await page.locator("#tab-video").click();
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", String(first), { timeout: OTT_TIMEOUT_MS });
});

test("hls_ts_window: reconstructed segments are shown and told apart in Segments and Manifest", async ({ app }) => {
  covers("HLS.RECON.07", "UI.MANIFEST.01", "UI.SEG.TAB.01", "UI.SEG.MARKS.01");
  test.setTimeout(180_000);
  const layout = hlsLayout("hls_ts_window");
  const [firstListed, lastListed] = layout.listed ?? [0, layout.segments - 1];
  const listed = lastListed - firstListed + 1;
  const reconstructed = layout.segments - listed;
  server = await startTestHttpServer(hlsDir("hls_ts_window"));
  const { page } = app;
  await openUrl(page, server.url("master.m3u8"));
  // Une seule variante : analysée d'office ; la reconstitution d'un direct se fait à l'ouverture.
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: OTT_TIMEOUT_MS });
  // Nœud de la variante : durée listée et segments reconstitués.
  await expect(row(page, "variant:0")).toContainText(/listée \+ .*reconstitu/, { timeout: OTT_TIMEOUT_MS });
  // Onglet Segments (tableau virtualisé : seules les lignes visibles sont rendues) : tous les
  // segments du serveur, reconstitués avant et après la fenêtre listée, style distinct et légende.
  await page.locator("#tab-segments").click();
  await expect(page.getByTestId("seg-segments")).toContainText(`${layout.segments} segments`, { timeout: OTT_TIMEOUT_MS });
  const at = (i: number): Locator => segRows(page).and(page.locator(`[data-index="${i}"]`));
  await expect(at(0)).toHaveAttribute("data-origin", "reconstructed");
  await expect(at(0)).toHaveClass(/sg-reconstructed/);
  await expect(at(0)).toContainText("reconstitué");
  await expect(at(0).getByTestId("seg-uri")).toHaveText("seg0.ts");
  await at(0).click();
  await page.getByTestId("seg-table").press("End");
  await expect(at(layout.segments - 1)).toHaveAttribute("data-origin", "reconstructed");
  await expect(at(layout.segments - 1).getByTestId("seg-uri")).toHaveText(`seg${layout.segments - 1}.ts`);
  await page.getByTestId("seg-table").press("Home");
  for (let i = 0; i < firstListed; i++) await page.getByTestId("seg-table").press("ArrowDown");
  await expect(at(firstListed)).toHaveAttribute("data-origin", "listed");
  await expect(at(firstListed)).not.toHaveClass(/sg-reconstructed/);
  await expect(page.getByTestId("seg-segments")).toContainText("Origine");
  expect(listed + reconstructed).toBe(layout.segments);
  // Barre de position : zones reconstituées teintées (avant et après la fenêtre listée).
  await expect(page.getByTestId("posbar-recon")).toHaveCount(2);
  // Vue Manifeste : texte d'origine numéroté, paires de lignes reconstituées marquées « R », masquables.
  await page.locator("#tab-manifest").click();
  const lines = page.getByTestId("mf-line");
  await expect(lines.first()).toBeVisible({ timeout: OTT_TIMEOUT_MS });
  await page.getByTestId("mf-playlist").last().click();
  const reconLines = page.locator('[data-testid="mf-line"][data-origin="reconstructed"]');
  await expect(reconLines.first()).toBeVisible({ timeout: OTT_TIMEOUT_MS });
  await expect(reconLines.first().getByTestId("mf-recon-mark")).toBeVisible();
  const original = page.locator('[data-testid="mf-line"][data-origin="original"]');
  await expect(original.first().getByTestId("mf-no")).toHaveText("1");
  await page.getByTestId("mf-show-recon").uncheck();
  await expect(reconLines).toHaveCount(0);
  await expect(original.first()).toBeVisible();
});
