// Balayages dans la fenêtre Tauri à 1600 px de large (WebKitGTK, polices et rendu de la fenêtre),
// sur l'interface livrée (`dist`) : écran d'accueil, zone de dépôt (message d'un dossier refusé, de
// fichiers ignorés), écran principal sur `tr_cc` (chaque état, `tests/bridge/probes.ts`), chaque
// section des réglages, accueil avec un fichier récent. Partout : infobulle sur chaque élément
// interactif, tabulation complète avec un focus visible, aucun texte qui déborde ; le message de
// dépôt ne recouvre jamais la barre d'état, sur l'accueil comme sur l'écran principal. La
// pseudo-langue a son propre fichier (`pseudo.e2e.ts`, sur `dist-mock`). Le dialogue d'ouverture
// natif est hors de l'interface (non balayé). Les mêmes sondes balayent le pont à 1280, 1600 et
// 1920 px (`tests/bridge/sweeps.spec.ts`).
import { $, expect } from "@wdio/globals";
import { MAIN_AREAS, SETTINGS, WELCOME, closeFile, eachState } from "../bridge/probes";
import { guardConsole } from "./harness";
import {
  SHELL,
  driver,
  dropDirectory,
  dropMain,
  eachSection,
  empty,
  expectAreas,
  expectClean,
  sweepFrench,
  sweepNotice,
  windowReady,
} from "./sweep";

describe("sweeps", () => {
  guardConsole();

  before(async () => {
    await windowReady();
  });

  it("welcome screen and drop zone at 1600 px have tooltips, full tab order and no overflow", async () => {
    const found = empty();
    const areas = new Set<string>();
    await sweepFrench(WELCOME, "accueil", found, areas);
    await dropDirectory(() => sweepNotice("dossier sur l'accueil", found));
    expectClean(found);
    expectAreas(areas, ["menus", "toolbar", "welcome", "statusbar"]);
  });

  it("main screen at 1600 px has tooltips, full tab order and no overflow in every state", async () => {
    const found = empty();
    await dropMain(() => sweepNotice("fichiers ignorés", found));
    // 1600 px = `NARROW_WIDTH` : écran large (panneaux ouverts), pas la disposition étroite.
    expect(await $(".shell.compact").isExisting()).toBe(false);
    // Message de dépôt sur l'écran principal : au-dessus de sa barre d'état.
    await dropDirectory(() => sweepNotice("dossier sur l'écran principal", found));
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
});
