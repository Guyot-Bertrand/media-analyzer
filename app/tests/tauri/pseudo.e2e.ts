// Pseudo-langue dans la fenêtre Tauri à 1600 px : interface `dist-mock` (même application que
// `dist`, seule à honorer `?pseudo=1` ; sans `?mock=`, elle parle à la fenêtre comme `dist`), voir
// `wdio.conf.ts`. Accueil, messages de dépôt (fichiers ignorés, dossier refusé), chaque état de
// l'écran principal sur `tr_cc`, chaque section des réglages et l'accueil avec un fichier récent :
// tout texte visible est transformé (encadré de ⟦…⟧, sauf données et `translate="no"`) et aucun ne
// déborde. Infobulles et tabulation se balayent sur l'interface livrée (`sweeps.e2e.ts`) : l'ordre
// des feuilles de style de `dist-mock` diffère de celui de `dist`.
import { $, browser } from "@wdio/globals";
import { SETTINGS, WELCOME, closeFile, eachState } from "../bridge/probes";
import { guardConsole, until } from "./harness";
import {
  NOTICE,
  SHELL,
  driver,
  dropDirectory,
  dropMain,
  eachSection,
  empty,
  expectClean,
  filesReady,
  sweepPseudo,
  windowReady,
} from "./sweep";

describe("pseudo", () => {
  guardConsole();

  before(async () => {
    await windowReady();
    const loads = filesReady();
    // Navigation par WebDriver (contexte de navigation gardé ; un `location` changé par la page
    // le perd sous WebKitWebDriver), sur l'origine de l'application (garde de navigation).
    const url = new URL(await browser.getUrl());
    url.search = "?pseudo=1";
    await browser.url(url.href);
    await until("interface rechargée", () => Promise.resolve(filesReady() > loads), 60_000);
    await until("accueil en pseudo-langue", () =>
      browser.execute(() => document.querySelector(".welcome-title")?.textContent?.includes("⟦") === true),
    );
  });

  it("pseudo locale at 1600 px transforms every text without overflow", async () => {
    const found = empty();
    await sweepPseudo(WELCOME, "accueil", found);
    await dropMain(() => sweepPseudo(NOTICE, "dépôt:fichiers ignorés", found));
    await eachState(driver, (state) => sweepPseudo(SHELL, state, found));
    await eachSection((state) => sweepPseudo(SETTINGS, state, found));
    await closeFile(driver);
    await until("accueil", () => $(WELCOME).isDisplayed());
    await sweepPseudo(WELCOME, "accueil:récent", found);
    await dropDirectory(() => sweepPseudo(NOTICE, "dépôt:dossier", found));
    expectClean(found);
  });
});
