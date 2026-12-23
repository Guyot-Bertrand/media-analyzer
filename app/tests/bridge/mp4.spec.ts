// Parcours MP4 sur le pont (vrai moteur, corpus généré ; M8b, Tâche 21) : `mp4_h264_aac` ouvert en
// local (arbre `moov` › pistes, Transport « sans objet » et son résumé de pistes, image 10 et le
// groupe MP4 du panneau Données) puis par URL (`test-http-server`, même nombre d'images) ; maître de
// `hls_cmaf` par URL, variante 0, onglet Segments, segment 3 et son arbre de boîtes (offsets et
// tailles relus dans le fichier du segment par le test, jamais dans la réponse du moteur) ;
// `frag_lone` ouvert seul, carte « segment d'initialisation manquant », init incompatible refusé,
// init proposé utilisé, images. Enfin, retour du porteur (v0.9.0) : un TS simple ouvert par URL
// depuis des serveurs limités (sans `Range`, sans `HEAD`, sans longueur, gros fichier), par le même
// chemin que l'utilisateur (Ouvrir une URL, Ctrl+U). Aucune requête ne sort de la machine.
import { copyFileSync, mkdtempSync, readFileSync, rmSync, truncateSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import type { Locator, Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";
import { startTestHttpServer, type TestHttpServer } from "./http-server";
import { manifestFile } from "./manifest";

bridgePerFile();

// Fenêtre large : arbre, vue et panneau Données affichés ensemble.
test.use({ viewport: { width: 1920, height: 1080 } });

/** Attente bornée d'une étape du moteur (ouverture, indexation, analyse d'une variante). */
const STEP_TIMEOUT_MS = 60_000;

const row = (page: Page, node: string): Locator => page.locator(`[data-testid="tree-row"][data-node="${node}"]`);
const kv = (page: Page, key: string): Locator => page.locator(`[data-testid="kv"][data-key="${key}"]`).getByTestId("kv-value");
const boxRow = (page: Page, path: string): Locator => page.locator(`[data-testid="box-row"][data-path="${path}"]`);

let server: TestHttpServer | null = null;

test.afterEach(async () => {
  await server?.stop();
  server = null;
});

/**
 * Ouvre `url` par « Ouvrir une URL » (Ctrl+U) et attend la nouvelle session prête : le témoin
 * `session` change de numéro (une page neuve peut montrer la session du test précédent), puis
 * passe à `ready`. Une session en échec fait échouer avec le texte du dialogue d'erreur.
 */
async function openUrl(page: Page, url: string): Promise<void> {
  const marker = page.getByTestId("session");
  const before = (await marker.getAttribute("data-session")) ?? "";
  await page.keyboard.press("Control+u");
  const field = page.getByTestId("open-url-field");
  await expect(field).toBeFocused();
  await field.fill(url);
  await expect(page.getByTestId("open-url-open")).toBeEnabled();
  await field.press("Enter");
  await expect(page.getByTestId("open-url-dialog")).toBeHidden();
  await expect.poll(async () => (await marker.getAttribute("data-session")) ?? "", { timeout: STEP_TIMEOUT_MS }).not.toBe(before);
  await expect
    .poll(async () => (await marker.getAttribute("data-state")) ?? "", { timeout: STEP_TIMEOUT_MS })
    .toMatch(/^(ready|failed)$/);
  if ((await marker.getAttribute("data-state")) === "failed") {
    const dialog = page.locator(".error-dialog");
    const text = (await dialog.count()) > 0 ? await dialog.first().innerText() : "(pas de dialogue d'erreur)";
    throw new Error(`ouverture de ${url} en échec : ${text.replace(/\s+/g, " ")}`);
  }
}

/** Dernière image (Fin) : rend son index de présentation, après la fin de l'indexation. */
async function lastPres(page: Page): Promise<number> {
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: STEP_TIMEOUT_MS });
  await page.getByTestId("nav-last").click();
  const cursor = page.getByTestId("posbar-cursor");
  await expect.poll(async () => Number(await cursor.getAttribute("data-pres")), { timeout: STEP_TIMEOUT_MS }).toBeGreaterThan(0);
  return Number(await cursor.getAttribute("data-pres"));
}

/** Va à l'image `pres` par le champ « Aller à ». */
async function goto(page: Page, pres: number): Promise<void> {
  await expect(page.getByTestId("posbar-cursor")).toBeAttached({ timeout: STEP_TIMEOUT_MS });
  const input = page.getByTestId("goto-input");
  await input.fill(String(pres));
  await input.press("Enter");
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", String(pres), { timeout: STEP_TIMEOUT_MS });
}

/** Boîte lue dans les octets du fichier par le test : type, offset, taille, filles. */
interface RawBox {
  kind: string;
  offset: number;
  size: number;
  children: RawBox[];
}

/** Boîtes conteneurs dont le test lit les filles (celles de l'acceptation de UI.BOX.01). */
const CONTAINERS = new Set(["moof", "traf"]);

/** Boîtes de `bytes[from..to]` (en-têtes de 8 octets, `largesize` sur 64 bits). */
function readBoxes(bytes: Buffer, from: number, to: number): RawBox[] {
  const out: RawBox[] = [];
  let at = from;
  while (at + 8 <= to) {
    let size = bytes.readUInt32BE(at);
    const kind = bytes.toString("latin1", at + 4, at + 8);
    let header = 8;
    if (size === 1) {
      size = Number(bytes.readBigUInt64BE(at + 8));
      header = 16;
    } else if (size === 0) {
      size = to - at;
    }
    out.push({ kind, offset: at, size, children: CONTAINERS.has(kind) ? readBoxes(bytes, at + header, at + size) : [] });
    at += size;
  }
  return out;
}

/** Offset tel que l'arbre l'affiche (`0x` et six chiffres hexadécimaux au moins). */
const hex = (n: number): string => `0x${n.toString(16).toUpperCase().padStart(6, "0")}`;

test("mp4_h264_aac local: moov tree and tracks, Transport not applicable, image 10 and its MP4 data", async ({ app }) => {
  covers("UI.MP4.TREE.01");
  test.setTimeout(180_000);
  const entry = manifestFile("mp4_h264_aac");
  const tracks = entry.lists["track"] ?? [];
  await app.openFile(entry.file);
  const { page } = app;
  // Arbre : racine MP4, film, une ligne par piste (track ID, genre, codec, langue) ; aucun nœud
  // de fragment ni de boîte.
  await expect(row(page, "bmff")).toBeVisible();
  await expect(row(page, "moov")).toContainText(`${tracks.length} pistes`);
  const nodes = await page.getByTestId("tree-row").evaluateAll((els) => els.map((e) => e.getAttribute("data-node") ?? ""));
  expect(nodes).toEqual(["bmff", "moov", ...tracks.map((t) => `track:${String(t["track_id"])}`)]);
  const kinds: Record<string, RegExp> = { vide: /vidéo · avc1 · und/, soun: /audio · mp4a · und/ };
  for (const t of tracks) {
    const r = row(page, `track:${String(t["track_id"])}`);
    await expect(r).toContainText(kinds[String(t["handler"])] ?? /$^/);
    await expect(r).toContainText(`${String(t["samples"])} échantillons`);
    await expect(r.getByTestId("tree-track-id")).toHaveText(String(t["track_id"]));
  }
  // Vue Transport : « TR 101 290 sans objet » à la place des indicateurs, résumé des pistes.
  await page.locator("#tab-transport").click();
  await expect(page.getByTestId("transport-na")).toBeVisible();
  await expect(page.getByTestId("transport-na")).toContainText("sans objet");
  await expect(page.getByTestId("mp4-track-row")).toHaveCount(tracks.length);
  // Image 10 : groupe MP4 du panneau Données (piste, échantillon, horodatage, position).
  await goto(page, 10);
  await page.locator("#data-tab-ts").click();
  const group = page.getByTestId("data-group-mp4");
  await expect(group).toBeVisible();
  await expect(kv(page, "data-mp4-track")).toHaveText("1");
  await expect(kv(page, "data-mp4-sample")).toHaveText(/^\d+$/);
  await expect(kv(page, "data-mp4-timestamp")).toContainText(" s");
  await expect(kv(page, "data-mp4-position")).toHaveText(/^0x[0-9A-F]+$/);
  // Même nombre d'images que le manifeste du corpus.
  expect(await lastPres(page)).toBe(entry.frames - 1);
});

test("mp4_h264_aac by URL: same number of images as the local file", async ({ app }) => {
  covers("UI.MP4.TREE.01");
  test.setTimeout(180_000);
  const entry = manifestFile("mp4_h264_aac");
  const path = corpusFile(entry.file);
  server = await startTestHttpServer(dirname(path));
  const { page } = app;
  await openUrl(page, server.url(basename(path)));
  await expect(row(page, "moov")).toBeVisible();
  expect(await lastPres(page)).toBe(entry.frames - 1);
});

test("hls_cmaf: variant 0, segment 3 shows its box tree with exact offsets and sizes", async ({ app }) => {
  covers("UI.BOX.01");
  test.setTimeout(180_000);
  const entry = manifestFile("hls_cmaf");
  const dir = dirname(corpusFile(entry.file));
  const seg3Bytes = readFileSync(`${dir}/v0/seg3.m4s`);
  const seg3 = readBoxes(seg3Bytes, 0, seg3Bytes.length);
  server = await startTestHttpServer(dir);
  const { page } = app;
  await openUrl(page, server.url("master.m3u8"));
  await row(page, "variant:0").click();
  await page.getByTestId("tree-analyze-variant").click();
  await expect(row(page, "variant:0")).toHaveAttribute("aria-current", "true", { timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready", { timeout: STEP_TIMEOUT_MS });
  // Onglet Segments : segment 3, puis son arbre de boîtes.
  await page.locator("#tab-segments").click();
  const third = page.getByTestId("seg-table-row").and(page.locator('[data-index="3"]'));
  await third.click();
  await expect(page.getByTestId("seg-detail-uri")).toContainText("seg3.m4s");
  const tree = page.getByTestId("box-tree");
  await expect(tree).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  // 1er niveau : styp, les deux emsg insérés, sidx, moof, mdat (ordre et nombre du fichier).
  const top = tree.getByTestId("box-row");
  await expect(top).toHaveCount(seg3.length, { timeout: STEP_TIMEOUT_MS });
  expect(await top.evaluateAll((els) => els.map((e) => e.getAttribute("data-kind")))).toEqual(seg3.map((b) => b.kind));
  expect(seg3.map((b) => b.kind)).toEqual(["styp", "emsg", "emsg", "sidx", "moof", "mdat"]);
  for (const [i, b] of seg3.entries()) {
    const r = boxRow(page, String(i));
    await expect(r.getByTestId("box-offset")).toHaveText(hex(b.offset));
    expect(Number((await r.getByTestId("box-size").innerText()).replace(/\D/g, ""))).toBe(b.size);
  }
  // moof › mfhd, traf ; traf › tfhd, tfdt, trun : filles dépliées, offsets et tailles exacts.
  const moofAt = seg3.findIndex((b) => b.kind === "moof");
  const moof = seg3[moofAt];
  if (moof === undefined) throw new Error("seg3.m4s sans moof");
  await boxRow(page, String(moofAt)).getByTestId("box-caret").click();
  const trafAt = moof.children.findIndex((b) => b.kind === "traf");
  const traf = moof.children[trafAt];
  if (traf === undefined) throw new Error("seg3.m4s : moof sans traf");
  expect(moof.children.map((b) => b.kind)).toEqual(["mfhd", "traf"]);
  await boxRow(page, `${moofAt}/${trafAt}`).getByTestId("box-caret").click();
  for (const [path, b] of [
    ...moof.children.map((c, k) => [`${moofAt}/${k}`, c] as const),
    ...traf.children.map((c, k) => [`${moofAt}/${trafAt}/${k}`, c] as const),
  ]) {
    const r = boxRow(page, path);
    await expect(r).toHaveAttribute("data-kind", b.kind);
    await expect(r.getByTestId("box-offset")).toHaveText(hex(b.offset));
  }
  expect(traf.children.map((b) => b.kind)).toEqual(["tfhd", "tfdt", "trun"]);
});

test("frag_lone: no init card, incompatible init refused, proposed init used, images shown", async ({ app }) => {
  covers("UI.MP4.FRAG.01");
  test.setTimeout(180_000);
  const entry = manifestFile("frag_lone");
  const badInit = corpusFile(String(entry.lists["fragment"]?.[0]?.["bad_init"]));
  await app.openFile(entry.file);
  const { page } = app;
  // Carte « segment d'initialisation manquant » à la place de la vue Vidéo ; l'init du même dossier
  // est proposé une fois l'indexation finie.
  const card = page.getByTestId("fragment-init");
  await expect(card).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  await expect(card).toContainText("segment d’initialisation manquant");
  const use = card.getByRole("button", { name: /^Utiliser frag_lone_init\.mp4/ });
  await expect(use).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  // Init incompatible (autre piste, autre codec) : refus dit dans la carte, fragment gardé.
  await card.getByRole("button", { name: /Choisir un fichier ou une URL/ }).click();
  const field = card.locator(".fi-field");
  await expect(field).toBeFocused();
  await field.fill(badInit);
  await field.press("Enter");
  await expect(card.getByRole("alert")).toBeVisible({ timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("fragment-init")).toBeVisible();
  // Init proposé : les images du fragment apparaissent (vue Vidéo), autant que le manifeste en compte.
  await use.click();
  await expect(page.getByTestId("fragment-init")).toBeHidden({ timeout: STEP_TIMEOUT_MS });
  await expect(page.getByTestId("posbar-cursor")).toBeAttached({ timeout: STEP_TIMEOUT_MS });
  expect(await lastPres(page)).toBe(entry.frames - 1);
});

/**
 * Retour du porteur (v0.9.0) : un TS valide ouvert par URL depuis un serveur du réseau local échouait,
 * le même fichier téléchargé s'ouvrait. Chemin complet de l'appli (Ouvrir une URL → pont → moteur),
 * serveur de test dans les modes d'un serveur limité. Gros fichier : `ts_ref` prolongé par un trou
 * (fichier creux, rien sur le disque) au-delà du plafond de la copie en mémoire (64 Mio,
 * `MAX_UNRANGED_BYTES`), lu par plages sans `HEAD`, sans longueur ou sans `Accept-Ranges`. Un gros
 * fichier sur un serveur qui ignore `Range` reste refusé (message qui propose de le télécharger).
 */
const TS_MODES: [string, "small" | "big", string[]][] = [
  ["complet", "small", []],
  ["sans Range", "small", ["/*=no-range"]],
  ["sans HEAD", "small", ["/*=no-head"]],
  ["sans Content-Length", "small", ["/*=no-length"]],
  ["sans Range, HEAD ni longueur", "small", ["/*=no-range", "/*=no-head", "/*=no-length"]],
  ["gros fichier sans HEAD", "big", ["/*=no-head"]],
  ["gros fichier sans Content-Length", "big", ["/*=no-length"]],
  // Revue de la Tâche 21 : longueur et `HEAD` servis, plages lues sans `Accept-Ranges`.
  ["gros fichier, plages non annoncées", "big", ["/*=no-accept-ranges"]],
];

/** Taille du gros fichier : au-delà du plafond de la copie en mémoire du moteur (64 Mio). */
const BIG_BYTES = (64 + 8) * 1024 * 1024;

for (const [mode, size, faults] of TS_MODES) {
  // Titre non littéral : la traçabilité ignorerait `covers` ici (UI.URL.01 : `hls.spec.ts`).
  test(`plain TS by URL (${mode}) opens like the local file`, async ({ app }) => {
    test.setTimeout(180_000);
    const dir = mkdtempSync(join(tmpdir(), "ma-mp4-url-"));
    try {
      const file = join(dir, "ts_ref.ts");
      copyFileSync(corpusFile("ts_ref.ts"), file);
      if (size === "big") truncateSync(file, BIG_BYTES);
      server = await startTestHttpServer(dir, faults);
      const { page } = app;
      await openUrl(page, server.url("ts_ref.ts"));
      await expect(row(page, "ts")).toBeVisible();
      await expect(page.getByTestId("posbar-cursor")).toBeAttached({ timeout: STEP_TIMEOUT_MS });
      // Fichier entier servi : autant d'images que le fichier local (manifeste du corpus). Le gros
      // fichier, prolongé par un trou, n'en a pas plus mais se lit par plages : ouverture seule.
      if (size === "small") expect(await lastPres(page)).toBe(manifestFile("ts_ref").frames - 1);
    } finally {
      await server?.stop();
      server = null;
      rmSync(dir, { recursive: true, force: true });
    }
  });
}
