// Parcours OTT abrégé dans la fenêtre Tauri : `hls_ts_ref` servi en local par `test-http-server`
// (`../bridge/http-server.ts`), URL de la playlist maître ouverte par « Ouvrir une URL » (Ctrl+U),
// variantes dans l'arbre, analyse de la première, onglet Segments, 1re image du segment 3 (numéro
// incrusté lu sur les pixels du canvas), groupe Segment du panneau Données ; puis `hls_ts_window` :
// segments reconstitués distingués dans l'onglet Segments et la vue Manifeste ; enfin les défauts de
// `hls_ts_faults` (segment absent, discontinuité déclarée, saut de CC, événements SCTE-35 et ID3,
// changement de PMT) et l'annulation d'un téléchargement figé à la fermeture. Aucune requête ne sort
// de la machine.
import { dirname, join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { startTestHttpServer, type TestHttpServer } from "../bridge/http-server";
import { hlsLayout, manifestFile } from "../bridge/manifest";
import { goTo, guardConsole, session, until, waitFrame } from "./harness";

/** Attente bornée d'une étape réseau du moteur (ouverture, analyse d'une variante). */
const OTT_TIMEOUT_MS = 60_000;

const treeRow = (node: string): ReturnType<typeof $> => $(`[data-testid="tree-row"][data-node="${node}"]`);
const segRow = (i: number): ReturnType<typeof $> => $(`[data-testid="seg-table-row"][data-index="${i}"]`);

/** Texte du premier élément de `selector` (`textContent`, même hors de la vue), "" sans lui. */
function textOf(selector: string): Promise<string> {
  return browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
}

/** Texte de la valeur de la clé `key` du panneau Données (`textContent`), "" sans elle. */
const kvText = (key: string): Promise<string> => textOf(`[data-testid="kv"][data-key="${key}"] [data-testid="kv-value"]`);

/** Texte des cellules d'une ligne de grille (`role="gridcell"`), [] sans elle. */
function cellsOf(selector: string): Promise<string[]> {
  return browser.execute(
    (sel: string) => [...(document.querySelector(sel)?.querySelectorAll('[role="gridcell"]') ?? [])].map((c) => c.textContent ?? ""),
    selector,
  );
}

/** Message du rapport : identifiant, gravité, image et texte. */
interface ReportRow {
  msg: string;
  severity: string;
  pres: string;
  text: string;
}

/**
 * Lignes du rapport, non groupées, filtrées par la recherche `query` (texte des messages), une fois
 * le filtre appliqué (toutes les lignes le contiennent, ou l'état vide « filtré » est montré) et
 * l'analyse finie (`live` : variante en direct, dont l'analyse ne finit pas ; l'indexation, elle,
 * finit et l'appelant l'attend).
 */
async function reportRows(query: string, live = false): Promise<ReportRow[]> {
  const group = $('[data-testid="report-group"]');
  if (await group.isSelected()) await group.click();
  const search = $('[data-testid="report-search"]');
  await search.setValue(query);
  // Le filtre posé est bien celui demandé : un état vide « filtré » ne prouve rien sinon.
  await until(`recherche « ${query} » saisie`, async () => (await search.getValue()) === query);
  let rows: ReportRow[] = [];
  let last = "";
  const settled = until(
    `rapport filtré par « ${query} »`,
    async () => {
      if (!live && (await $('[data-testid="report-view"]').getAttribute("data-running")) === "true") return false;
      const got = await browser.execute(() => ({
        empty: document.querySelector('[data-testid="report-empty"]') !== null,
        rows: [...document.querySelectorAll<HTMLElement>('[data-testid="report-row"]')].map((r) => ({
          msg: r.dataset["msg"] ?? "",
          severity: r.dataset["severity"] ?? "",
          pres: r.dataset["pres"] ?? "",
          text: r.textContent ?? "",
          busy: r.getAttribute("aria-busy") === "true",
        })),
      }));
      last = JSON.stringify(got).slice(0, 1500);
      if (got.empty) {
        rows = [];
        return true;
      }
      // Espaces insécables de la typographie française : comparées comme des espaces.
      const plain = (x: string): string => x.replace(/[\u00a0\u202f]/g, " ").toLowerCase();
      const q = plain(query);
      if (got.rows.length === 0 || got.rows.some((r) => r.busy || !plain(r.text).includes(q))) return false;
      rows = got.rows;
      return true;
    },
    OTT_TIMEOUT_MS,
  );
  await settled.catch((e: unknown) => {
    throw new Error(`${String(e).slice(0, 300)} ; dernier état : ${last}`);
  });
  return rows;
}

/** Messages de continuité, de PCR ou de PTS (TR 101 290 et contrôles du flux) de gravité erreur. */
async function timingErrors(live = false): Promise<ReportRow[]> {
  const out: ReportRow[] = [];
  for (const q of ["continuité", "PCR", "PTS"]) out.push(...(await reportRows(q, live)).filter((r) => r.severity === "error"));
  return out;
}

/** Statut d'alignement d'une piste dit par le panneau Données (absent quand il est complet). */
const ALIGN_LABEL = /liste peut-être incomplète|près d’une discontinuité/;

/** État de la session affichée (`ready` une fois ouverte). */
async function sessionReady(): Promise<boolean> {
  return (await $('[data-testid="session"]').getAttribute("data-state")) === "ready";
}

/** Ouvre `url` par la boîte « Ouvrir une URL » (Ctrl+U) et attend la session prête. */
async function openUrl(url: string): Promise<void> {
  // Raccourci de l'écran : le focus quitte un éventuel champ de saisie (recherche du rapport).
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
  await until("session prête", sessionReady, OTT_TIMEOUT_MS);
}

/** Analyse la variante `v` (arbre, « Analyser cette variante ») et attend la fin de son indexation. */
async function analyzeVariant(v: number): Promise<void> {
  await treeRow(`variant:${v}`).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
  await treeRow(`variant:${v}`).click();
  await $('[data-testid="tree-analyze-variant"]').click();
  await until(`variante ${v} analysée`, async () => (await treeRow(`variant:${v}`).getAttribute("aria-current")) === "true", OTT_TIMEOUT_MS);
  await until("session prête", sessionReady, OTT_TIMEOUT_MS);
}

/** Attend la fin de l'indexation de la variante analysée (barre d'état). */
async function indexed(): Promise<void> {
  await until("indexation complète", async () => (await $('[data-testid="status-index"]').getAttribute("data-state")) === "complete", OTT_TIMEOUT_MS);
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

  it("hls_ts_ref segment boundaries raise no continuity, PCR or PTS error", async () => {
    covers("SEG.CONT.01");
    server = await startTestHttpServer(dirOf("hls_ts_ref"));
    await openUrl(server.url("master.m3u8"));
    await analyzeVariant(0);
    await indexed();
    expect(await timingErrors()).toEqual([]);
    // Aucune ligne de la table des segments ne porte d'avertissement (▲) de continuité.
    expect((await reportRows("continuité")).length).toBe(0);
  });

  it("hls_ts_faults: missing segment 3 is « absent », its junction raises nothing and each side keeps its own units", async () => {
    covers("SEG.MISSING.01", "SEG.DISC.01", "SEG.CONT.01");
    const fps = manifestFile("hls_ts_faults").fps;
    const perSegment = hlsLayout("hls_ts_faults").segment_s * fps;
    server = await startTestHttpServer(dirOf("hls_ts_faults"));
    await openUrl(server.url("master.m3u8"));
    await analyzeVariant(0);
    await indexed();
    // Ligne 3 « absent », avec son erreur (404) ; aucun octet ; la suivante porte la 1re image d'après.
    await $("#tab-segments").click();
    await segRow(3).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    expect(await segRow(3).getAttribute("data-state")).toBe("missing");
    expect(await textOf('[data-testid="seg-table-row"][data-index="3"] [data-testid="seg-uri"]')).toMatch(/seg3\.ts · absent \(.*404.*\)/);
    expect((await cellsOf('[data-testid="seg-table-row"][data-index="3"]'))[6]).toBe("—");
    // Message d'erreur qui cite le segment.
    const lost = (await reportRows("absent")).filter((r) => r.msg === "ott-segment-lost");
    expect(lost).toHaveLength(1);
    expect(lost[0]?.severity).toBe("error");
    expect(lost[0]?.text).toContain("Segment 3");
    // Jonction (1re image du segment 4 = 3 segments de 2 s) : ni erreur de CC, de PCR ni de PTS.
    const junction = 3 * perSegment;
    expect((await timingErrors()).filter((r) => r.pres === String(junction) || r.pres === String(junction - 1))).toEqual([]);
    // Chaque image rend les unités de son côté : l'image d'avant la jonction est l'image 149 de la
    // source, celle d'après, la 1re du segment 4 (image 200 de la source, numéro incrusté) ; l'audio de
    // chacune est complet (ni « liste peut-être incomplète », ni « près d'une discontinuité »).
    await $("#tab-video").click();
    await $("#data-tab-ts").click();
    for (const [pres, offset] of [
      [junction - 1, 0],
      [junction, perSegment],
    ] as const) {
      await goTo(pres, offset);
      await until(`audio de l'image ${pres} dans Données`, async () => (await kvText("data-track-audio")).includes("0x0101"), OTT_TIMEOUT_MS);
      expect(await kvText("data-track-audio")).not.toMatch(ALIGN_LABEL);
    }
    // Un CC qui saute entre les segments 4 et 5 : une erreur au 1re image du segment 5, qui y mène.
    const cc = (await reportRows("continuité")).filter((r) => r.severity === "error");
    expect(cc.map((r) => r.msg)).toEqual(["tr-cc-error"]);
    expect(cc[0]?.pres).toBe(String(4 * perSegment));
    await $("#data-tab-seq").click();
    await $('[data-testid="report-row"][data-msg="tr-cc-error"]').doubleClick();
    await until("segment 5 dans Données", async () => (await kvText("data-seg-uri")).includes("seg5.ts"), OTT_TIMEOUT_MS);
    expect((await kvText("data-seg-n")).replace(/\s/g, "")).toBe("5/6");
  });

  it("hls_ts_faults: SCTE-35 and ID3 events on either side of the missing segment, each picture with its own", async () => {
    covers("SEG.EVENT.01");
    server = await startTestHttpServer(dirOf("hls_ts_faults"));
    await openUrl(server.url("master.m3u8"));
    await analyzeVariant(0);
    await indexed();
    await $("#tab-segments").click();
    await $('[data-testid="seg-sub-events"]').click();
    const evRow = (kind: string): string => `[data-testid="ev-table-row"][data-kind="${kind}"][data-source="bytes"]`;
    await $(evRow("id3")).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    // Colonnes : type, origine (PID), instant, segment, image.
    const scte = await cellsOf(evRow("scte35_section"));
    const id3 = await cellsOf(evRow("id3"));
    expect(scte[1]).toContain("0x01F4");
    expect(scte[3]).toBe("2");
    expect(id3[1]).toContain("0x01F5");
    expect(id3[3]).toBe("4");
    // De part et d'autre du segment 3 absent (jonction : image 150) : chaque segment, et l'image de
    // chaque événement, n'a que l'événement de son côté.
    const perSegment = hlsLayout("hls_ts_faults").segment_s * manifestFile("hls_ts_faults").fps;
    const junction = 3 * perSegment;
    const frameOf = (cells: string[]): number => Number((cells[4] ?? "").replace(/\s/g, ""));
    expect(frameOf(scte)).toBeLessThan(junction);
    expect(frameOf(id3)).toBeGreaterThanOrEqual(junction);
    await $('[data-testid="seg-sub-segments"]').click();
    for (const [k, own, other] of [
      [2, "scte35_section", "id3"],
      [4, "id3", "scte35_section"],
    ] as const) {
      await segRow(k).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
      await segRow(k).click();
      await until(`détail du segment ${k}`, async () => (await textOf('[data-testid="seg-detail-uri"]')).includes(`seg${k}.ts`), OTT_TIMEOUT_MS);
      await until(`événement ${own} du segment ${k}`, async () => (await $$(`[data-testid="seg-detail-event"][data-kind="${own}"]`).length) === 1, OTT_TIMEOUT_MS);
      expect(await $$(`[data-testid="seg-detail-event"][data-kind="${other}"]`).length).toBe(0);
    }
    // Double-clic sur l'événement ID3 : son image, la 1re source d'après le segment absent (numéro
    // incrusté décalé d'un segment).
    await $('[data-testid="seg-sub-events"]').click();
    await $(evRow("id3")).waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    await $(evRow("id3")).doubleClick();
    // La colonne Image est en ordre de décodage : l'image affichée est celle de présentation qui lui
    // correspond (à deux images près avec les images B), d'après le segment absent.
    let shown = Number.NaN;
    await until(
      "image de l'événement ID3",
      async () => {
        shown = Number(await $('[data-testid="posbar-cursor"]').getAttribute("data-pres"));
        return Math.abs(shown - frameOf(id3)) <= 2;
      },
      OTT_TIMEOUT_MS,
    );
    expect(shown).toBeGreaterThanOrEqual(junction);
    await $("#tab-video").click();
    await waitFrame(shown, OTT_TIMEOUT_MS, perSegment);
  });

  it("hls_ts_faults: audio PID changed by a new PMT at a declared discontinuity, the video aligned on both sides", async () => {
    covers("SEG.DISC.02", "SEG.DISC.01");
    const perSegment = hlsLayout("hls_ts_faults").segment_s * manifestFile("hls_ts_faults").fps;
    server = await startTestHttpServer(dirOf("hls_ts_faults"));
    await openUrl(server.url("master.m3u8"));
    await analyzeVariant(1);
    await indexed();
    const junction = 3 * perSegment;
    await $("#data-tab-ts").click();
    for (const [pres, pid] of [
      [junction - 1, "0x0101"],
      [junction, "0x0201"],
    ] as const) {
      const input = $('[data-testid="goto-input"]');
      await input.click();
      await browser.keys(["Control", "a"]);
      for (const key of [...String(pres), "Enter"]) await browser.keys(key);
      await until(`curseur sur l'image ${pres}`, async () => (await $('[data-testid="posbar-cursor"]').getAttribute("data-pres")) === String(pres), OTT_TIMEOUT_MS);
      await until(`audio ${pid} de l'image ${pres}`, async () => (await kvText("data-track-audio")).includes(pid), OTT_TIMEOUT_MS);
      expect(await kvText("data-track-audio")).not.toMatch(ALIGN_LABEL);
    }
    // Le changement de PMT est dit (information), sans aucune erreur de continuité, de PCR, de PTS
    // ni de PID manquant.
    // Variante 1 en direct (sans EXT-X-ENDLIST) : son analyse ne finit pas, l'indexation est finie.
    const pmt = (await reportRows("PMT du programme 1 modifiée", true)).map((r) => r.severity);
    expect(pmt).toEqual(["info"]);
    expect(await timingErrors(true)).toEqual([]);
    expect((await reportRows("PID manquant", true)).length).toBe(0);
  });

  it("cancelling a variant analysis while a segment download stalls gives the hand back within 500 ms", async () => {
    covers("NET.CANCEL.01");
    // Le segment 2 de la variante 0 se fige après 1 000 octets (GET seulement).
    server = await startTestHttpServer(dirOf("hls_ts_ref"), ["v0/seg2.ts=get:stall-after:1000"]);
    await openUrl(server.url("master.m3u8"));
    await treeRow("variant:0").waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    await treeRow("variant:0").click();
    await $('[data-testid="tree-analyze-variant"]').click();
    const started = Date.now();
    // Pendant l'indexation de la variante, ni « Fermer le fichier » ni une autre variante : la main
    // se reprend par « Annuler » (ou Échap), qui revient au manifeste seul.
    const cancel = $('[data-testid="tree-analyze-cancel"]');
    await cancel.waitForDisplayed({ timeout: OTT_TIMEOUT_MS });
    // Les segments 0 et 1 (locaux) sont lus en un instant ; le GET du segment 2 ne peut finir que par
    // le délai de lecture du client (10 s) : à 1,5 s, il est en cours.
    await browser.pause(Math.max(0, 1500 - (Date.now() - started)));
    expect(await $('[data-testid="session"]').getAttribute("data-state")).toBe("opening");
    // Mesure dans la page : du clic sur « Annuler » au retour (session prête, plus rien à annuler).
    const elapsed = await browser.execute(async () => {
      const button = document.querySelector<HTMLElement>('[data-testid="tree-analyze-cancel"]');
      if (button === null) return -1;
      const t0 = performance.now();
      button.click();
      const back = (): boolean =>
        document.querySelector('[data-testid="session"]')?.getAttribute("data-state") === "ready" &&
        document.querySelector('[data-testid="tree-analyze-cancel"]') === null;
      while (!back()) {
        if (performance.now() - t0 > 10_000) return -2;
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
      return performance.now() - t0;
    });
    expect(Date.now() - started).toBeLessThan(10_000);
    expect(elapsed).toBeGreaterThanOrEqual(0);
    expect(elapsed).toBeLessThan(500);
    // Retour au manifeste seul : aucune variante analysée.
    expect(await treeRow("variant:0").getAttribute("aria-current")).not.toBe("true");
  });
});
