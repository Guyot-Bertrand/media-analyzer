// Parcours MP4 dans la fenêtre Tauri (M8b, Tâche 21 ; seul niveau `e2e` de la trace) :
// `mp4_h264_aac` passé à la commande (arbre `moov` › pistes, image 10 lue sur les pixels, vue
// Transport « sans objet », groupe MP4 du panneau Données, nombre d'images du manifeste), puis le
// même fichier par URL (`test-http-server`, même nombre d'images) ; maître de `hls_cmaf` par URL,
// variante 0, segment 3 et son arbre de boîtes ; enfin `frag_lone` rendu par le dialogue d'ouverture
// (`MA_TEST_DIALOG`) : carte « segment d'initialisation manquant », init proposé utilisé, images.
// Aucune requête ne sort de la machine.
import { dirname, join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { startTestHttpServer, type TestHttpServer } from "../bridge/http-server";
import { manifestFile } from "../bridge/manifest";
import { goTo, guardConsole, session, until, waitFrame, waitOpened } from "./harness";

/** Attente bornée d'une étape du moteur (ouverture, indexation, analyse d'une variante). */
const STEP_TIMEOUT_MS = 60_000;

const treeRow = (node: string): ReturnType<typeof $> => $(`[data-testid="tree-row"][data-node="${node}"]`);

/** Texte du premier élément de `selector` (`textContent`, même hors de la vue), "" sans lui. */
function textOf(selector: string): Promise<string> {
  return browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
}

/** Identifiant de la session affichée et son état. */
async function sessionMarker(): Promise<[string, string]> {
  const m = $('[data-testid="session"]');
  return [(await m.getAttribute("data-session")) ?? "", (await m.getAttribute("data-state")) ?? ""];
}

/** Ouvre `url` par la boîte « Ouvrir une URL » (Ctrl+U) et attend la nouvelle session prête. */
async function openUrl(url: string): Promise<void> {
  const [before] = await sessionMarker();
  await browser.execute(() => {
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  });
  await browser.keys(["Control", "u"]);
  const field = $('[data-testid="open-url-field"]');
  await field.waitForDisplayed({ timeout: 10_000 });
  await field.setValue(url);
  const open = $('[data-testid="open-url-open"]');
  await until("bouton Ouvrir actif", async () => (await open.getAttribute("disabled")) === null);
  await open.click();
  await until(
    "nouvelle session prête",
    async () => {
      const [id, state] = await sessionMarker();
      return id !== before && state === "ready";
    },
    STEP_TIMEOUT_MS,
  );
}

/** Index de la dernière image (Fin), une fois l'indexation finie. */
async function lastPres(): Promise<number> {
  await until("indexation complète", async () => (await $('[data-testid="status-index"]').getAttribute("data-state")) === "complete", STEP_TIMEOUT_MS);
  await $('[data-testid="nav-last"]').click();
  let pres = 0;
  await until(
    "curseur sur la dernière image",
    async () => {
      pres = Number(await $('[data-testid="posbar-cursor"]').getAttribute("data-pres"));
      return pres > 0;
    },
    STEP_TIMEOUT_MS,
  );
  return pres;
}

describe("mp4", () => {
  guardConsole();
  let server: TestHttpServer | null = null;
  const corpusDir = (): string => session().corpus;

  afterEach(async () => {
    await server?.stop();
    server = null;
  });

  it("mp4_h264_aac opens locally and by URL with the same images, Transport not applicable, MP4 data", async () => {
    covers("MP4.OPEN.01");
    const { file } = session();
    if (file === null) throw new Error("mp4.e2e : fichier de la commande attendu (wdio.conf.ts)");
    const entry = manifestFile("mp4_h264_aac");
    await waitOpened(file);
    // Un MP4 s'ouvre sur sa vue Transport (résumé des pistes) : image sur la vue Vidéo.
    await $("#tab-video").click();
    await waitFrame(0);
    // Arbre : film et pistes.
    await treeRow("moov").waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    for (const t of entry.lists["track"] ?? []) await treeRow(`track:${String(t["track_id"])}`).waitForDisplayed();
    // Image 10, vérifiée sur ses pixels ; groupe MP4 du panneau Données.
    await goTo(10);
    await $("#data-tab-ts").click();
    await until("groupe MP4 du panneau Données", async () => (await textOf('[data-testid="kv"][data-key="data-mp4-track"] [data-testid="kv-value"]')) === "1");
    expect(await textOf('[data-testid="kv"][data-key="data-mp4-sample"] [data-testid="kv-value"]')).toMatch(/^\d+$/);
    expect(await textOf('[data-testid="kv"][data-key="data-mp4-position"] [data-testid="kv-value"]')).toMatch(/^0x[0-9A-F]+$/);
    expect(await textOf('[data-testid="kv"][data-key="data-mp4-timestamp"] [data-testid="kv-value"]')).toContain("s");
    // Vue Transport : « TR 101 290 sans objet » et le résumé des pistes.
    await $("#tab-transport").click();
    await $('[data-testid="transport-na"]').waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    expect(await textOf('[data-testid="transport-na"]')).toContain("sans objet");
    expect(await $$('[data-testid="mp4-track-row"]').length).toBe((entry.lists["track"] ?? []).length);
    expect(await lastPres()).toBe(entry.frames - 1);
    // Par URL : même nombre d'images.
    server = await startTestHttpServer(corpusDir());
    await openUrl(server.url(entry.file));
    await treeRow("moov").waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    expect(await lastPres()).toBe(entry.frames - 1);
  });

  it("hls_cmaf variant 0: segment 3 and its boxes", async () => {
    covers("MP4.HLS.01");
    const entry = manifestFile("hls_cmaf");
    server = await startTestHttpServer(dirname(join(corpusDir(), entry.file)));
    await openUrl(server.url("master.m3u8"));
    await treeRow("variant:0").waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    await treeRow("variant:0").click();
    await $('[data-testid="tree-analyze-variant"]').click();
    await until("variante 0 analysée", async () => (await treeRow("variant:0").getAttribute("aria-current")) === "true", STEP_TIMEOUT_MS);
    await until("session prête", async () => (await sessionMarker())[1] === "ready", STEP_TIMEOUT_MS);
    // Même nombre d'images que le MP4 d'origine (manifeste du corpus).
    expect(await lastPres()).toBe(entry.frames - 1);
    await $("#tab-segments").click();
    const third = $('[data-testid="seg-table-row"][data-index="3"]');
    await third.waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    await third.click();
    await until("détail du segment 3", async () => (await textOf('[data-testid="seg-detail-uri"]')).includes("seg3.m4s"));
    let kinds: string[] = [];
    await until(
      "boîtes du segment 3",
      async () => {
        kinds = await browser.execute(() =>
          [...document.querySelectorAll('[data-testid="box-tree"] [data-testid="box-row"]')].map((e) => e.getAttribute("data-kind") ?? ""),
        );
        return kinds.length >= 6;
      },
      STEP_TIMEOUT_MS,
    );
    expect(kinds).toEqual(["styp", "emsg", "emsg", "sidx", "moof", "mdat"]);
  });

  it("frag_lone alone shows the missing init card, the proposed init brings its images", async () => {
    covers("MP4.FRAG.01", "UI.MP4.FRAG.01");
    const { dialog } = session();
    if (dialog === null) throw new Error("mp4.e2e : dialogue injecté attendu (wdio.conf.ts)");
    const entry = manifestFile("frag_lone");
    await browser.execute(() => {
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    });
    await browser.keys(["Control", "o"]);
    await waitOpened(dialog);
    const card = $('[data-testid="fragment-init"]');
    await card.waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    expect(await textOf('[data-testid="fragment-init"]')).toContain("segment d’initialisation manquant");
    // Init du même dossier proposé une fois l'indexation finie ; « Utiliser » le désigne.
    const use = $('[data-testid="fragment-init"] .fi-primary');
    await until("init proposé", async () => (await use.isExisting()) && (await use.getText()).includes("frag_lone_init.mp4"), STEP_TIMEOUT_MS);
    await use.click();
    await until("carte retirée", async () => !(await card.isExisting()), STEP_TIMEOUT_MS);
    expect(await lastPres()).toBe(entry.frames - 1);
  });
});
