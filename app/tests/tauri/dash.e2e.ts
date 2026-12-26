// Parcours DASH abrégé dans la fenêtre Tauri (M8d, Tâche 18) : `dash_template_number` servi en local
// par `test-http-server`, URL du MPD ouverte par « Ouvrir une URL » (Ctrl+U), arbre des
// Representations, analyse de la première, onglet Segments (segment 3 et ses boîtes, 1re image de ce
// segment lue sur les pixels), vue Manifeste ; puis `dash_multiperiod` : 1re image de la 2e Period,
// d'un autre codec, et la dernière image de la Period d'avant. Valeurs attendues tirées du manifeste
// du corpus (`dashLayout`). Aucune requête ne sort de la machine.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { $, $$, browser, expect } from "@wdio/globals";
import { covers } from "../../src/test/covers";
import { startTestHttpServer, type TestHttpServer } from "../bridge/http-server";
import { dashLayout, manifestFile } from "../bridge/manifest";
import { goTo, guardConsole, session, until } from "./harness";

/** Attente bornée d'une étape du moteur (ouverture, analyse d'une Representation). */
const STEP_TIMEOUT_MS = 60_000;
/** Durée d'un segment de `dash_template_number`, en secondes (`@duration` du modèle). */
const SEGMENT_S = 2;

const treeRow = (node: string): ReturnType<typeof $> => $(`[data-testid="tree-row"][data-node="${node}"]`);
const segRow = (i: number): ReturnType<typeof $> => $(`[data-testid="seg-table-row"][data-index="${i}"]`);

/** Texte du premier élément de `selector` (`textContent`, même hors de la vue), "" sans lui. */
function textOf(selector: string): Promise<string> {
  return browser.execute((sel: string) => document.querySelector(sel)?.textContent ?? "", selector);
}

/** Numéro et état de la session affichée. */
function sessionMarker(): Promise<{ now: string | null; state: string | null }> {
  return browser.execute(() => {
    const m = document.querySelector('[data-testid="session"]');
    return { now: m?.getAttribute("data-session") ?? null, state: m?.getAttribute("data-state") ?? null };
  });
}

/** Ouvre `url` par la boîte « Ouvrir une URL » (Ctrl+U) et attend une nouvelle session prête. */
async function openUrl(url: string): Promise<void> {
  const { now: before } = await sessionMarker();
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
      const { now, state } = await sessionMarker();
      return now !== null && now !== before && state === "ready";
    },
    STEP_TIMEOUT_MS,
  );
}

/** Attend la Representation `node` analysée et son indexation finie. */
async function analyzed(node: string): Promise<void> {
  await until(`${node} analysée`, async () => (await treeRow(node).getAttribute("aria-current")) === "true", STEP_TIMEOUT_MS);
  await until("session prête", async () => (await sessionMarker()).state === "ready", STEP_TIMEOUT_MS);
  await until("indexation complète", async () => (await $('[data-testid="status-index"]').getAttribute("data-state")) === "complete", STEP_TIMEOUT_MS);
}

describe("dash", () => {
  guardConsole();
  let server: TestHttpServer | null = null;
  const fileOf = (name: string): string => join(session().corpus, manifestFile(name).file);

  before(async () => {
    await until("écran d'accueil", () => $('[data-testid="welcome"]').isDisplayed(), 60_000);
  });

  afterEach(async () => {
    await server?.stop();
    server = null;
  });

  it("dash_template_number URL opens, Representation 0 analyzed, segment 3 and its boxes, Manifest", async function () {
    this.timeout(300_000);
    covers("DASH.OPEN.01", "DASH.VAR.01");
    const layout = dashLayout("dash_template_number");
    const videos = layout.representations.filter((r) => r.kind === "video");
    const first = videos[0];
    if (first === undefined) throw new Error("dash_template_number : aucune Representation vidéo");
    server = await startTestHttpServer(dirname(fileOf("dash_template_number")));
    await openUrl(server.url(layout.mpd));
    for (const [v, r] of videos.entries()) {
      await treeRow(`variant:${v}`).waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
      expect(await textOf(`[data-testid="tree-row"][data-node="variant:${v}"] [data-testid="tree-label"]`)).toContain(r.id);
    }
    // Plusieurs Representations vidéo : aucune analysée d'office.
    expect(await $$('[data-testid="tree-row"][aria-current="true"]').length).toBe(0);
    await treeRow("variant:0").click();
    await $('[data-testid="tree-analyze-variant"]').click();
    await analyzed("variant:0");
    // Table des segments : tous calculés ; le segment 3 (`$Number$` 4) et ses boîtes.
    await $("#tab-segments").click();
    await segRow(3).waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    expect(await segRow(3).getAttribute("data-origin")).toBe("computed");
    expect((await textOf('[data-testid="seg-summary"]')).replace(/[\u00a0\u202f]/g, " ")).toContain(`${first.segments} segments calculés`);
    await segRow(3).click();
    await until("détail du segment 3", async () => (await textOf('[data-testid="seg-detail-uri"]')).includes(`seg-${first.id}-4.m4s`), STEP_TIMEOUT_MS);
    let kinds: string[] = [];
    await until(
      "boîtes du segment 3",
      async () => {
        kinds = await browser.execute(() =>
          [...document.querySelectorAll('[data-testid="box-tree"] [data-testid="box-row"]')].map((e) => e.getAttribute("data-kind") ?? ""),
        );
        return kinds.includes("moof") && kinds.includes("mdat");
      },
      STEP_TIMEOUT_MS,
    );
    // Sa 1re image, décodée : le numéro incrusté est sur les pixels.
    await $("#tab-video").click();
    await goTo(3 * SEGMENT_S * manifestFile("dash_template_number").fps);
    // Manifeste : le MPD reçu (1re ligne), et les segments calculés de la Representation choisie.
    await $("#tab-manifest").click();
    await until("nom du MPD", async () => (await textOf('[data-testid="mf-file"]')) === layout.mpd, STEP_TIMEOUT_MS);
    await until("segments calculés dans le Manifeste", async () => (await $$('[data-testid="mf-computed"]').length) > 0, STEP_TIMEOUT_MS);
    const root = readFileSync(fileOf("dash_template_number"), "utf8").split("\n").findIndex((l) => l.startsWith("<MPD")) + 1;
    await browser.execute(() => document.querySelector('[data-testid="mf-scroller"]')?.scrollTo(0, 0));
    await until("élément MPD affiché", async () => (await textOf(`[data-testid="mf-line"][data-line="${root}"]`)).includes("<MPD"), STEP_TIMEOUT_MS);
  });

  it("dash_multiperiod: the first image of Period 1, of another codec, follows the last one of Period 0", async function () {
    this.timeout(300_000);
    covers("DASH.PERIOD.01", "DASH.OPEN.01");
    const layout = dashLayout("dash_multiperiod");
    const videos = layout.representations.filter((r) => r.kind === "video");
    const before = videos[0]?.segments ?? 0;
    server = await startTestHttpServer(dirname(fileOf("dash_multiperiod")));
    await openUrl(server.url(layout.mpd));
    // Une seule Representation vidéo dans la 1re Period : analysée dès l'ouverture.
    await analyzed("variant:0");
    // Images de la Period 0 : `frames` du manifeste ; chaque Period numérote les siennes depuis 0.
    const junction = manifestFile("dash_multiperiod").frames;
    await $("#tab-segments").click();
    await segRow(before).waitForDisplayed({ timeout: STEP_TIMEOUT_MS });
    expect((await textOf(`[data-testid="seg-table-row"][data-index="${before}"]`)).replace(/[\u00a0\u202f]/g, " ")).toContain("Period[1] · 1");
    await $("#tab-video").click();
    await goTo(junction, -junction);
    await goTo(junction - 1);
    await goTo(junction, -junction);
  });
});
