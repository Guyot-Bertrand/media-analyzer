// Parcours OTT abrégé dans la fenêtre Tauri : `hls_ts_ref` servi en local par `test-http-server`
// (`../bridge/http-server.ts`), URL de la playlist maître ouverte par « Ouvrir une URL » (Ctrl+U),
// variantes dans l'arbre, analyse de la première, onglet Segments, 1re image du segment 3 (numéro
// incrusté lu sur les pixels du canvas), groupe Segment du panneau Données ; puis `hls_ts_window` :
// segments reconstitués distingués dans l'onglet Segments et la vue Manifeste. Aucune requête ne
// sort de la machine.
import { dirname, join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { startTestHttpServer, type TestHttpServer } from "../bridge/http-server";
import { hlsLayout, manifestFile } from "../bridge/manifest";
import { guardConsole, session, until, waitFrame } from "./harness";

/** Attente bornée d'une étape réseau du moteur (ouverture, analyse d'une variante). */
const OTT_TIMEOUT_MS = 60_000;

const treeRow = (node: string): ReturnType<typeof $> => $(`[data-testid="tree-row"][data-node="${node}"]`);
const segRow = (i: number): ReturnType<typeof $> => $(`[data-testid="seg-table-row"][data-index="${i}"]`);

/** Texte du premier élément de `selector` (`textContent`, même hors de la vue), "" sans lui. */
function textOf(selector: string): Promise<string> {
  return browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
}

/** État de la session affichée (`ready` une fois ouverte). */
async function sessionReady(): Promise<boolean> {
  return (await $('[data-testid="session"]').getAttribute("data-state")) === "ready";
}

/** Ouvre `url` par la boîte « Ouvrir une URL » (Ctrl+U) et attend la session prête. */
async function openUrl(url: string): Promise<void> {
  await browser.keys(["Control", "u"]);
  const field = $('[data-testid="open-url-field"]');
  await field.waitForDisplayed({ timeout: 10_000 });
  await field.setValue(url);
  const open = $('[data-testid="open-url-open"]');
  await until("bouton Ouvrir actif", async () => (await open.getAttribute("disabled")) === null);
  await open.click();
  await until("session prête", sessionReady, OTT_TIMEOUT_MS);
}

describe("hls", () => {
  guardConsole();
  let server: TestHttpServer | null = null;
  const dirOf = (name: string): string => dirname(join(session().corpus, manifestFile(name).file));

  before(async () => {
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
  });

  afterEach(async () => {
    await server?.stop();
    server = null;
  });

  it("hls_ts_ref URL opens, first variant analyzed, segment 3 shown on its frame and in Data", async () => {
    covers("UI.URL.01", "UI.OTT.TREE.01", "UI.SEG.TAB.01", "DATA.SEG.01");
    const layout = hlsLayout("hls_ts_ref");
    const fps = manifestFile("hls_ts_ref").fps;
    server = await startTestHttpServer(dirOf("hls_ts_ref"));
    await openUrl(server.url("master.m3u8"));
    for (let v = 0; v < layout.variants.length; v++) await treeRow(`variant:${v}`).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    await treeRow("variant:0").click();
    await $('[data-testid="tree-analyze-variant"]').click();
    await until("variante 0 analysée", async () => (await treeRow("variant:0").getAttribute("aria-current")) === "true", OTT_TIMEOUT_MS);
    await until("session prête", sessionReady, OTT_TIMEOUT_MS);
    await $("#tab-segments").click();
    await segRow(3).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    await segRow(3).click();
    await until("détail du segment 3", async () => (await textOf('[data-testid="seg-detail-uri"]')).includes("seg3.ts"));
    await $('[data-testid="seg-detail-go"]').click();
    const first = 3 * layout.segment_s * fps;
    await until(
      "curseur sur la 1re image du segment 3",
      async () => (await $('[data-testid="posbar-cursor"]').getAttribute("data-pres")) === String(first),
      OTT_TIMEOUT_MS,
    );
    // Le panneau Données suit l'image affichée un peu après le curseur : attente bornée.
    await until(
      "segment 3 dans Données",
      async () => (await textOf('[data-testid="kv"][data-key="data-seg-uri"] [data-testid="kv-value"]')).includes("seg3.ts"),
      OTT_TIMEOUT_MS,
    );
    // Vue Vidéo : l'image décodée porte son numéro sur ses pixels.
    await $("#tab-video").click();
    await waitFrame(first, OTT_TIMEOUT_MS);
  });

  it("hls_ts_window reconstructed segments are told apart in Segments and Manifest", async () => {
    covers("UI.URL.01", "HLS.RECON.07", "UI.MANIFEST.01");
    const layout = hlsLayout("hls_ts_window");
    const [firstListed] = layout.listed ?? [0];
    server = await startTestHttpServer(dirOf("hls_ts_window"));
    await openUrl(server.url("master.m3u8"));
    await until("variante unique analysée", async () => (await treeRow("variant:0").getAttribute("aria-current")) === "true", OTT_TIMEOUT_MS);
    await $("#tab-segments").click();
    await until(
      `${layout.segments} segments`,
      async () => (await textOf('[data-testid="seg-segments"]')).replace(/\u00a0/g, " ").includes(`${layout.segments} segments`),
      OTT_TIMEOUT_MS,
    );
    expect(await segRow(0).getAttribute("data-origin")).toBe("reconstructed");
    await segRow(0).click();
    for (let i = 0; i < firstListed; i++) await browser.keys("ArrowDown");
    await until("1re ligne listée", async () => (await segRow(firstListed).getAttribute("data-origin")) === "listed");
    await $("#tab-manifest").click();
    await until("lignes reconstituées", async () => (await $$('[data-testid="mf-line"][data-origin="reconstructed"]').length) > 0, OTT_TIMEOUT_MS);
    const marks = await $$('[data-testid="mf-line"][data-origin="reconstructed"] [data-testid="mf-recon-mark"]');
    expect(marks.length).toBeGreaterThan(0);
    expect(await marks[0]?.isDisplayed()).toBe(true);
  });
});
