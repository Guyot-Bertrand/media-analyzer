// Balayages dans la fenêtre Tauri à 1600 px de large (WebKitGTK, polices et rendu de la fenêtre) :
// écran d'accueil, zone de dépôt (message d'un dossier refusé, de fichiers ignorés), écran principal
// sur `tr_cc` (chaque état, `tests/bridge/probes.ts`) et chaque section des réglages. Partout :
// infobulle sur chaque élément interactif, tabulation complète avec un focus visible, aucun texte qui
// déborde ; puis les mêmes écrans en pseudo-langue (tout texte transformé, aucun débordement). Le
// message de dépôt ne recouvre jamais la barre d'état. Le dialogue d'ouverture natif est hors de
// l'interface (non balayé). Interface servie : `dist-mock` (même application que `dist`, seule à
// honorer `?pseudo=1` ; sans `?mock=`, elle parle à la fenêtre comme `dist`), voir `wdio.conf.ts`.
// Les mêmes sondes balayent le pont à 1280, 1600 et 1920 px (`tests/bridge/sweeps.spec.ts`).
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import {
  MAIN_AREAS,
  SETTINGS,
  WELCOME,
  closeFile,
  eachSection as eachSectionWith,
  eachState,
  focusRing,
  noticeOverlap,
  pseudoDefects,
  tabRound,
  untipped,
  type SweepDriver,
} from "../bridge/probes";
import { guardConsole, invoke, session, testLog, until, waitFilesReady } from "./harness";

/** Largeur de la fenêtre balayée (`NARROW_WIDTH` : écran large, panneaux ouverts) et hauteur. */
const WIDTH = 1600;
const HEIGHT = 1000;
/** Attente bornée des analyses et des chargements (garde, pas un minutage de test). */
const LOAD_TIMEOUT_MS = 60_000;

const SHELL = '[data-testid="shell"]';
const NOTICE = '[data-testid="drop-notice"]';

/** Pilote des parcours communs (`probes.ts`) dans la fenêtre. */
const driver: SweepDriver = {
  run: async <R>(probe: (arg: string) => R, arg: string): Promise<R> => (await browser.execute(probe, arg)) as R,
  click: async (selector) => {
    await $(selector).click();
  },
  tab: () => browser.keys("Tab"),
  escape: () => browser.keys("Escape"),
  pointerAway: () => browser.action("pointer").move({ x: 0, y: 0 }).perform(),
  waitFor: (what, probe, arg) => until(what, () => browser.execute<boolean, [string]>(probe, arg), LOAD_TIMEOUT_MS),
};

/** Défauts relevés, préfixés de l'écran et de l'état. */
interface Found {
  untipped: string[];
  unseen: string[];
  invisible: string[];
  overflowing: string[];
  untransformed: string[];
}

const empty = (): Found => ({ untipped: [], unseen: [], invisible: [], overflowing: [], untransformed: [] });

/** Infobulles, tabulation et débordements de `root` ; zones atteintes ajoutées à `areas`. */
async function sweepFrench(root: string, state: string, found: Found, areas?: Set<string>): Promise<void> {
  found.untipped.push(...(await driver.run(untipped, root)).map((m) => `${state} · ${m}`));
  found.overflowing.push(...(await driver.run(pseudoDefects, root)).overflowing.map((m) => `${state} · ${m}`));
  const round = await tabRound(driver, root, state, await driver.run(focusRing, ""));
  found.unseen.push(...round.unseen);
  found.invisible.push(...round.invisible);
  for (const a of round.areas) areas?.add(a);
}

/** Infobulle et débordement du message de dépôt (le focus n'y passe qu'à son tour : non balayé). */
async function sweepNotice(state: string, found: Found): Promise<void> {
  found.untipped.push(...(await driver.run(untipped, NOTICE)).map((m) => `dépôt:${state} · ${m}`));
  found.overflowing.push(...(await driver.run(pseudoDefects, NOTICE)).overflowing.map((m) => `dépôt:${state} · ${m}`));
}

/** Textes non transformés et débordements de `root` en pseudo-langue. */
async function sweepPseudo(root: string, state: string, found: Found): Promise<void> {
  const d = await driver.run(pseudoDefects, root);
  found.untransformed.push(...d.untransformed.map((m) => `${state} · ${m}`));
  found.overflowing.push(...d.overflowing.map((m) => `${state} · ${m}`));
}

/** Aucun défaut relevé (sans doublon). */
function expectClean(found: Found): void {
  for (const [kind, list] of Object.entries(found) as [string, string[]][]) expect({ kind, found: [...new Set(list)] }).toEqual({ kind, found: [] });
}

/** Zones atteintes par la tabulation : toutes celles de `expected`. */
function expectAreas(areas: Set<string>, expected: readonly string[]): void {
  for (const area of expected) expect({ area, reached: areas.has(area) }).toEqual({ area, reached: true });
}

/** Message de dépôt affiché : il ne recouvre pas la barre d'état. */
async function noticeShown(): Promise<void> {
  await until("message de dépôt", () => $(NOTICE).isExisting());
  expect(await driver.run(noticeOverlap, "")).toBe(0);
}

/** Appelle `sweep` sur chaque section des réglages (`probes.ts`). */
const eachSection = (sweep: (state: string) => Promise<void>): Promise<void> => eachSectionWith(driver, sweep);

/** Nombre de lignes `files_ready` du journal (une par chargement de l'interface). */
const filesReady = (): number => testLog().filter((l) => l["event"] === "files_ready").length;

/**
 * Dépose `tr_cc` et `ts_ref` : le premier s'ouvre, l'autre est signalé ; `onNotice` balaye le
 * message (dit quelques secondes) dès qu'il est affiché ; attend l'écran principal, analyses finies.
 */
async function dropMain(onNotice: () => Promise<void>): Promise<void> {
  const { corpus } = session();
  await invoke("test_drop", { paths: [join(corpus, "tr_cc.ts"), join(corpus, "ts_ref.ts")] });
  await noticeShown();
  await onNotice();
  await until("écran principal", () => $(SHELL).isDisplayed(), LOAD_TIMEOUT_MS);
  // Message encore là sur l'écran principal (dit quelques secondes) : au-dessus de sa barre d'état.
  expect([0, null]).toContain(await driver.run(noticeOverlap, ""));
  await waitAnalysed();
}

/** Attend la fin des analyses lancées à l'indexation (rapport ouvert à 1600 px). */
async function waitAnalysed(): Promise<void> {
  await until(
    "analyses finies",
    async () => (await $('[data-testid="report-view"]').getAttribute("data-running")) === "false",
    LOAD_TIMEOUT_MS,
  );
}

describe("sweeps", () => {
  guardConsole();

  before(async () => {
    await until("écran d'accueil", () => $(WELCOME).isDisplayed(), LOAD_TIMEOUT_MS);
    await waitFilesReady();
    await browser.setWindowSize(WIDTH, HEIGHT);
    // Sous Xvfb (1920 × 1200, sans gestionnaire de fenêtres) : taille extérieure = intérieure.
    await until(`fenêtre de ${WIDTH} px`, async () => (await browser.execute(() => window.innerWidth)) === WIDTH);
    expect(await $(".titlebar").isExisting()).toBe(true);
  });

  it("welcome screen and drop zone at 1600 px have tooltips, full tab order and no overflow", async () => {
    const found = empty();
    const areas = new Set<string>();
    await sweepFrench(WELCOME, "accueil", found, areas);
    // Dossier déposé sur l'accueil : message refusé, au-dessus de la barre d'état.
    await invoke("test_drop", { paths: [session().corpus] });
    await noticeShown();
    await sweepNotice("dossier", found);
    expectClean(found);
    expectAreas(areas, ["menus", "toolbar", "welcome", "statusbar"]);
  });

  it("main screen at 1600 px has tooltips, full tab order and no overflow in every state", async () => {
    const found = empty();
    await dropMain(() => sweepNotice("fichiers ignorés", found));
    // 1600 px = `NARROW_WIDTH` : écran large (panneaux ouverts), pas la disposition étroite.
    expect(await $(".shell.compact").isExisting()).toBe(false);
    const areas = new Set<string>();
    await eachState(driver, (state) => sweepFrench(SHELL, state, found, areas));
    expectClean(found);
    expectAreas(areas, MAIN_AREAS);
  });

  it("settings at 1600 px have tooltips, full tab order and no overflow in every section", async () => {
    const found = empty();
    const areas = new Set<string>();
    await eachSection((state) => sweepFrench(SETTINGS, state, found, areas));
    expectClean(found);
    expectAreas(areas, ["settings-dialog"]);
  });

  it("welcome screen with a recent file at 1600 px has tooltips, full tab order and no overflow", async () => {
    await closeFile(driver);
    const found = empty();
    const areas = new Set<string>();
    await sweepFrench(WELCOME, "accueil:récent", found, areas);
    expectClean(found);
    expectAreas(areas, ["menus", "toolbar", "welcome", "recent-list", "statusbar"]);
  });

  it("pseudo locale at 1600 px transforms every text without overflow", async () => {
    const loads = filesReady();
    // Navigation par WebDriver (contexte de navigation gardé ; un `location` changé par la page
    // le perd sous WebKitWebDriver), sur l'origine de l'application (garde de navigation).
    const url = new URL(await browser.getUrl());
    url.search = "?pseudo=1";
    await browser.url(url.href);
    await until("interface rechargée", () => Promise.resolve(filesReady() > loads), LOAD_TIMEOUT_MS);
    await until("accueil en pseudo-langue", () =>
      browser.execute(() => document.querySelector(".welcome-title")?.textContent?.includes("⟦") === true),
    );
    await until("fichier récent", () => $('[data-testid="recent-row"]').isExisting());
    const found = empty();
    await sweepPseudo(WELCOME, "accueil:récent", found);
    await invoke("test_drop", { paths: [session().corpus] });
    await noticeShown();
    await sweepPseudo(NOTICE, "dépôt:dossier", found);
    await dropMain(() => sweepPseudo(NOTICE, "dépôt:fichiers ignorés", found));
    await eachState(driver, (state) => sweepPseudo(SHELL, state, found));
    await eachSection((state) => sweepPseudo(SETTINGS, state, found));
    expectClean(found);
  });
});
