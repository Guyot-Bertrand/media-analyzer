// Outils des balayages dans la fenêtre Tauri (`sweeps.e2e.ts` sur `dist`, `pseudo.e2e.ts` sur
// `dist-mock`) : pilote WebdriverIO des parcours communs (`tests/bridge/probes.ts`), relevé des
// défauts, dépôts injectés (`test_drop`) et fenêtre de 1600 px.
import { join } from "node:path";
import { $, browser, expect } from "@wdio/globals";
import {
  WELCOME,
  eachSection as eachSectionWith,
  focusRing,
  noticeOverlap,
  pseudoDefects,
  tabRound,
  untipped,
  type SweepDriver,
} from "../bridge/probes";
import { invoke, session, testLog, until, waitFilesReady } from "./harness";

/** Largeur de la fenêtre balayée (`NARROW_WIDTH` : écran large, panneaux ouverts) et hauteur. */
export const WIDTH = 1600;
const HEIGHT = 1000;
/** Attente bornée des analyses et des chargements (garde, pas un minutage de test). */
const LOAD_TIMEOUT_MS = 60_000;

export const SHELL = '[data-testid="shell"]';
export const NOTICE = '[data-testid="drop-notice"]';

/** Pilote des parcours communs (`probes.ts`) dans la fenêtre. */
export const driver: SweepDriver = {
  run: async <R>(probe: (arg: string) => R, arg: string): Promise<R> => (await browser.execute(probe, arg)) as R,
  click: async (selector) => {
    await $(selector).click();
  },
  tab: () => browser.keys("Tab"),
  escape: () => browser.keys("Escape"),
  pointerAway: () => browser.action("pointer").move({ x: 0, y: 0 }).perform(),
  waitFor: (what, probe, arg) => until(what, () => browser.execute<boolean, [string]>(probe, arg), LOAD_TIMEOUT_MS),
  until: (what, cond) => until(what, cond, LOAD_TIMEOUT_MS),
};

/** Défauts relevés, préfixés de l'écran et de l'état. */
export interface Found {
  untipped: string[];
  unseen: string[];
  invisible: string[];
  overflowing: string[];
  untransformed: string[];
}

export const empty = (): Found => ({ untipped: [], unseen: [], invisible: [], overflowing: [], untransformed: [] });

/** Infobulles, tabulation et débordements de `root` ; zones atteintes ajoutées à `areas`. */
export async function sweepFrench(root: string, state: string, found: Found, areas?: Set<string>): Promise<void> {
  found.untipped.push(...(await driver.run(untipped, root)).map((m) => `${state} · ${m}`));
  found.overflowing.push(...(await driver.run(pseudoDefects, root)).overflowing.map((m) => `${state} · ${m}`));
  const round = await tabRound(driver, root, state, await driver.run(focusRing, ""));
  found.unseen.push(...round.unseen);
  found.invisible.push(...round.invisible);
  for (const a of round.areas) areas?.add(a);
}

/** Infobulle et débordement du message de dépôt (le focus n'y passe qu'à son tour : non balayé). */
export async function sweepNotice(state: string, found: Found): Promise<void> {
  found.untipped.push(...(await driver.run(untipped, NOTICE)).map((m) => `dépôt:${state} · ${m}`));
  found.overflowing.push(...(await driver.run(pseudoDefects, NOTICE)).overflowing.map((m) => `dépôt:${state} · ${m}`));
}

/** Textes non transformés et débordements de `root` en pseudo-langue. */
export async function sweepPseudo(root: string, state: string, found: Found): Promise<void> {
  const d = await driver.run(pseudoDefects, root);
  found.untransformed.push(...d.untransformed.map((m) => `${state} · ${m}`));
  found.overflowing.push(...d.overflowing.map((m) => `${state} · ${m}`));
}

/** Aucun défaut relevé (sans doublon). */
export function expectClean(found: Found): void {
  for (const [kind, list] of Object.entries(found) as [string, string[]][]) expect({ kind, found: [...new Set(list)] }).toEqual({ kind, found: [] });
}

/** Zones atteintes par la tabulation : toutes celles de `expected`. */
export function expectAreas(areas: Set<string>, expected: readonly string[]): void {
  for (const area of expected) expect({ area, reached: areas.has(area) }).toEqual({ area, reached: true });
}

/**
 * Aucun message de dépôt affiché : à attendre avant un dépôt, pour que [`noticeShown`] ne prenne
 * jamais le message encore affiché du dépôt précédent (dit 6 s, `NOTICE_MS` de `openFlow.tsx`).
 */
export async function noticeCleared(): Promise<void> {
  await until("message du dépôt précédent effacé", async () => !(await $(NOTICE).isExisting()), 15_000);
}

/** Message de dépôt affiché (dépôt fait après [`noticeCleared`]) : il ne recouvre pas la barre d'état. */
export async function noticeShown(): Promise<void> {
  await until("message de dépôt", () => $(NOTICE).isExisting());
  expect(await driver.run(noticeOverlap, "")).toBe(0);
}

/** Appelle `sweep` sur chaque section des réglages (`probes.ts`). */
export const eachSection = (sweep: (state: string) => Promise<void>): Promise<void> => eachSectionWith(driver, sweep);

/** Nombre de lignes `files_ready` du journal (une par chargement de l'interface). */
export const filesReady = (): number => testLog().filter((l) => l["event"] === "files_ready").length;

/**
 * Dépose `tr_cc` et `ts_ref` : le premier s'ouvre, l'autre est signalé ; `onNotice` balaye le
 * message (dit quelques secondes, affiché sur l'écran de départ) dès qu'il est affiché ; attend
 * l'écran principal, analyses finies.
 */
export async function dropMain(onNotice: () => Promise<void>): Promise<void> {
  const { corpus } = session();
  await noticeCleared();
  await invoke("test_drop", { paths: [join(corpus, "tr_cc.ts"), join(corpus, "ts_ref.ts")] });
  await noticeShown();
  await onNotice();
  await until("écran principal", () => $(SHELL).isDisplayed(), LOAD_TIMEOUT_MS);
  await waitAnalysed();
}

/** Attend la fin des analyses lancées à l'indexation (rapport ouvert à 1600 px). */
export async function waitAnalysed(): Promise<void> {
  await until(
    "analyses finies",
    async () => (await $('[data-testid="report-view"]').getAttribute("data-running")) === "false",
    LOAD_TIMEOUT_MS,
  );
}

/**
 * Dossier déposé sur l'écran affiché : message refusé, mesuré au-dessus de la barre d'état de cet
 * écran ; `onNotice` le balaye.
 */
export async function dropDirectory(onNotice: () => Promise<void>): Promise<void> {
  await noticeCleared();
  await invoke("test_drop", { paths: [session().corpus] });
  await noticeShown();
  await onNotice();
}

/** Accueil affiché, interface abonnée aux fichiers, fenêtre de `WIDTH` px de large. */
export async function windowReady(): Promise<void> {
  await until("écran d'accueil", () => $(WELCOME).isDisplayed(), LOAD_TIMEOUT_MS);
  await waitFilesReady();
  await browser.setWindowSize(WIDTH, HEIGHT);
  // Sous Xvfb (1920 × 1200, sans gestionnaire de fenêtres) : taille extérieure = intérieure.
  await until(`fenêtre de ${WIDTH} px`, async () => (await browser.execute(() => window.innerWidth)) === WIDTH);
}
