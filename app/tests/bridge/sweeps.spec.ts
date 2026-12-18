// Balayages de l'écran principal sur le pont (vrai moteur, corpus généré) : sur `tr_cc`, aucun
// texte français en anglais, infobulle sur chaque élément interactif et chaque clé de donnée,
// clés et valeurs du panneau Données jamais coupées, tabulation sur tout l'écran avec un focus
// visible, synchronisation de toutes les vues sur l'image courante quelle que soit la vue qui la
// change (vignettes, rapport, débits, « Aller à »). La pseudo-langue
// a son propre fichier (`pseudo.spec.ts`) : elle n'existe que dans la construction `dist-mock`.
//
// Les balayages parcourent les quatre onglets de la vue centrale et les deux rubriques du panneau
// Données (`probes.ts`) ; infobulles et tabulation à 1280, 1600 et 1920 px de large (à 1280, écran
// étroit : panneaux repliés par défaut, puis tous ouverts), avec l'écran d'accueil et chaque
// section des réglages ; le reste en 1920 × 1080. Un défaut
// trouvé est corrigé dans le composant concerné, jamais exempté ici. Analyses lancées dès la fin de l'indexation
// (`analysis.launch = "always"` : TR 101 290 et débits).
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";
import { clippedData, focusRing, tabRound, untipped } from "./probes";
import {
  CENTRAL_TABS,
  DATA_TABS,
  MAIN_AREAS,
  SETTINGS,
  SWEEP_VIEWPORTS,
  WELCOME,
  analysed,
  closeFile,
  driver,
  eachPopup,
  eachSection,
  eachState,
} from "./sweep";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n' });

const SHELL = '[data-testid="shell"]';

test.use({ viewport: { width: 1920, height: 1080 } });

/** Lettres accentuées et guillemets propres au français. */
const FRENCH_MARKS = /[àâçéèêëîïôöûùüÿœæ«»]/iu;
/**
 * Mots français de l'interface. Quelques-uns s'écrivent aussi en anglais (Rapport, Exporter, octets,
 * Lancer) : l'interface anglaise ne les emploie pas (Report, Export, bytes, Run), un succès reste
 * donc un texte français.
 */
const FRENCH_WORDS =
  /\b(?:Fichier|Ouvrir|Réglages|Rapport|Données|Débits?|Vidéo|Syntaxe|erreurs?|avertissements?|Aller|précédente|suivante|Moteur|connecté|terminée|paquets?|octets|Toutes|seules|Regrouper|Famille|Exporter|Outils|Affichage|Décodage|matériel|logiciel|Aucune?|bientôt|Lancer|Relancer|Interrompre|Fenêtre|Moyen(?:ne)?|Durée|Taille)\b/iu;

/**
 * Textes visibles de l'écran principal et textes portés par ses éléments (infobulles, noms
 * accessibles, indications de saisie), avec l'élément qui les porte.
 */
function shownTexts(page: Page, root = '[data-testid="shell"]'): Promise<{ where: string; text: string }[]> {
  return page.locator(root).first().evaluate((shell) => {
    const out: { where: string; text: string }[] = [];
    const where = (el: Element): string =>
      `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} <${el.tagName.toLowerCase()} class="${el.getAttribute("class") ?? ""}">`;
    const walker = document.createTreeWalker(shell, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      const text = (n.textContent ?? "").trim();
      const el = n.parentElement;
      if (text === "" || el === null || !el.checkVisibility({ visibilityProperty: true })) continue;
      out.push({ where: where(el), text });
    }
    for (const el of shell.querySelectorAll("[data-tip], [aria-label], [title], [placeholder], [aria-valuetext]")) {
      for (const a of ["data-tip", "aria-label", "title", "placeholder", "aria-valuetext"]) {
        const v = el.getAttribute(a);
        if (v !== null && v.trim() !== "") out.push({ where: `${where(el)} @${a}`, text: v });
      }
    }
    return out;
  });
}

test.describe("english system language", () => {
  // Langue du système anglaise (réglage `ui.language = "system"` par défaut).
  test.use({ locale: "en-US" });

  test("english main screen shows no french text", async ({ app }) => {
    covers("I18N.LANG.01");
    const { page } = app;
    await analysed(app, "tr_cc.ts");
    await expect(page.locator("#tab-video")).toHaveText("Video");
    const found: string[] = [];
    await eachState(page, async (state) => {
      for (const { where, text } of await shownTexts(page)) {
        if (FRENCH_MARKS.test(text) || FRENCH_WORDS.test(text)) found.push(`${state} · ${where} : ${text}`);
      }
    });
    // Panneau des récents, menus Analyse et Aide, dialogues de l'Aide.
    await eachPopup(page, async (state, root) => {
      for (const { where, text } of await shownTexts(page, root)) {
        if (FRENCH_MARKS.test(text) || FRENCH_WORDS.test(text)) found.push(`${state} · ${where} : ${text}`);
      }
    });
    expect([...new Set(found)]).toEqual([]);
  });
});

for (const viewport of SWEEP_VIEWPORTS) {
  test.describe(`${viewport.width} px`, () => {
    test.use({ viewport });

    test("every interactive element and data key of the main screen has a tooltip", async ({ app }) => {
      covers("UI.TOOLTIP.01");
      const { page } = app;
      const d = driver(page);
      const missing: string[] = [];
      const collect = (root: string) => async (state: string) => {
        for (const m of await d.run(untipped, root)) missing.push(`${state} · ${m}`);
      };
      await analysed(app, "tr_cc.ts");
      const states = new Set<string>();
      await eachState(page, async (state) => {
        if (!state.endsWith("/-")) states.add(state.split(":")[1] ?? state);
        await collect(SHELL)(state);
      });
      await eachSection(page, collect(SETTINGS));
      await eachPopup(page, (state, root) => collect(root)(state));
      expect(states.size).toBe(CENTRAL_TABS.length * DATA_TABS.length);
      expect([...new Set(missing)]).toEqual([]);
      // L'infobulle portée s'affiche bien au focus : une clé de donnée et un bouton de la vue.
      const tooltip = page.getByRole("tooltip");
      for (const el of [page.getByTestId("kv-value").first(), page.getByTestId("toolbar-open")]) {
        await el.focus();
        await expect(tooltip).toBeVisible();
        expect(((await tooltip.textContent()) ?? "").trim()).not.toBe("");
        await el.blur();
        await expect(tooltip).toHaveCount(0);
      }
      // Accueil après fermeture (une session du test précédent, gardée par le pont, serait reprise
      // à l'arrivée sur la page) : le fichier dans les récents.
      await closeFile(page);
      await collect(WELCOME)("accueil:récent");
      expect([...new Set(missing)]).toEqual([]);
    });

    test("data panel shows every key and value whole", async ({ app }) => {
      covers("DATA.UI.01");
      const { page } = app;
      const d = driver(page);
      const clipped: string[] = [];
      await analysed(app, "tr_cc.ts");
      await eachState(page, async (state) => {
        if (state.endsWith("/-")) return;
        for (const c of await d.run(clippedData, '[data-testid="data-panel"]')) clipped.push(`${state} · ${c}`);
      });
      expect([...new Set(clipped)]).toEqual([]);
    });

    test("tab order covers the whole main screen with a visible focus", async ({ app }) => {
      covers("UI.A11Y.01");
      const { page } = app;
      const d = driver(page);
      const ring = await d.run(focusRing, "");
      const unseen: string[] = [];
      const invisible: string[] = [];
      const areas = new Set<string>();
      const round = (root: string) => async (state: string) => {
        const r = await tabRound(d, root, state, ring);
        unseen.push(...r.unseen);
        invisible.push(...r.invisible);
        for (const a of r.areas) areas.add(a);
      };
      await analysed(app, "tr_cc.ts");
      await eachState(page, round(SHELL));
      await eachSection(page, round(SETTINGS));
      // Dialogues de l'Aide : tabulation gardée dans le dialogue, contour visible ; menus et panneau
      // se ferment à la sortie du focus, ils n'ont pas de tour de tabulation.
      await eachPopup(page, async (state, root, kind) => {
        if (kind === "dialog") await round(root)(state);
      });
      await closeFile(page);
      await round(WELCOME)("accueil:récent");
      expect([...new Set(unseen)]).toEqual([]);
      expect([...new Set(invisible)]).toEqual([]);
      for (const area of [...MAIN_AREAS, "welcome", "recent-list", "settings-dialog", "shortcuts-dialog", "about-dialog"]) expect([...areas], area).toContain(area);
    });
  });
}

/** Contour calculé de l'élément de test `id`, tel que le dit le style (« style largeur couleur »). */
async function outlineOf(page: Page, id: string): Promise<string> {
  return page.getByTestId(id).evaluate((el) => {
    const s = getComputedStyle(el);
    return `${s.outlineStyle} ${s.outlineWidth} ${s.outlineColor}`;
  });
}

for (const theme of ["dark", "light"] as const) {
  test(`common focus rule shows 2px solid focus on syntax search and tr grid in the ${theme} theme`, async ({ app }) => {
    covers("UI.A11Y.01");
    const { page } = app;
    await page.emulateMedia({ colorScheme: theme });
    await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
    await analysed(app, "tr_cc.ts");
    const ring = await driver(page).run(focusRing, "");
    await page.keyboard.press("Tab"); // le focus vient du clavier : `:focus-visible`
    await page.getByRole("tab", { name: "Syntaxe" }).click();
    await page.keyboard.press("Tab");
    await page.getByTestId("syntax-search").focus();
    expect(await outlineOf(page, "syntax-search")).toBe(ring);
    await page.locator("#tab-transport").click();
    await page.keyboard.press("Tab");
    await page.getByTestId("tr-grid").focus();
    expect(await outlineOf(page, "tr-grid")).toBe(ring);
  });
}

test("video view shows the focus after a keyboard goto and none after a mouse click", async ({ app }) => {
  covers("UI.A11Y.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  const ring = await driver(page).run(focusRing, "");
  const view = page.getByTestId("video-view");
  // Clavier : « Aller à » validé par Entrée rend le focus à la vue, contour visible.
  await page.keyboard.press("Tab");
  await page.getByTestId("goto-input").focus();
  await page.keyboard.type("5");
  await page.keyboard.press("Enter");
  await expect(view).toBeFocused();
  expect(await outlineOf(page, "video-view")).toBe(ring);
  // Souris : le clic donne le focus à la vue sans contour.
  await page.getByTestId("goto-input").click();
  await view.click({ position: { x: 5, y: 5 } });
  await expect(view).toBeFocused();
  expect(await outlineOf(page, "video-view")).toMatch(/^none /u);
});

/** Image médiane de `tr_cc`, sous un clic au milieu du graphe des débits (relevée sur le pont). */
const BITRATE_MIDDLE = 250;

/**
 * `tr_cc` (manifeste et rapport du moteur) : messages de la famille Transport (ruptures de
 * continuité sur l'audio, PID 0x101, et la vidéo), situés par leur seule position dans le fichier,
 * aux images 50 (1 message), 150 (2), 200 (4) et 300 (1) ; aucun ailleurs. Les messages TR 101 290
 * des mêmes images (famille filtrée ici, pour que les 8 lignes tiennent dans le rapport) suivent la
 * même règle, vérifiée côté moteur (`report_of_frame_is_the_inverse_of_the_frame_column`).
 */
const MESSAGES_AT: Readonly<Record<number, number>> = { 50: 1, 150: 2, 200: 4, 300: 1 };

/**
 * Toutes les vues présentes sur l'image `pres` : vignettes, barre de position, panneau Données,
 * rapport (`data-current` sur les seuls messages de l'image, qui sont tous ceux dont la colonne
 * « Image » vaut `pres`), vue Vidéo, puis vue Syntaxe ; rend l'écran sur la vue Vidéo.
 */
async function everyViewAt(page: Page, pres: number): Promise<void> {
  const n = String(pres);
  await expect(page.locator('[data-testid="thumb"][aria-selected="true"]')).toHaveAttribute("data-pres", n);
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", n);
  await expect(page.getByTestId("data-panel").locator('[data-testid="kv"][data-key="data-pres"]').getByTestId("kv-text")).toHaveText(n);
  const rows = page.getByTestId("report-row");
  const count = MESSAGES_AT[pres] ?? 0;
  await expect(rows.and(page.locator(`[data-pres="${n}"]`))).toHaveCount(count);
  await expect(rows.and(page.locator('[data-current="true"]'))).toHaveCount(count);
  await expect(rows.and(page.locator(`[data-current="true"]:not([data-pres="${n}"])`))).toHaveCount(0);
  await page.locator("#tab-video").click();
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", n);
  await page.locator("#tab-syntax").click();
  await expect(page.getByTestId("syntax-sub-au")).toHaveAttribute("data-pres", n);
  await page.locator("#tab-video").click();
}

test("thumbnails report bitrate and goto move every view to the same frame", async ({ app }) => {
  covers("UI.SYNC.01");
  const { page } = app;
  await analysed(app, "tr_cc.ts");
  // Rapport à plat, famille Transport : ses 8 messages rendus.
  await page.getByTestId("report-group").uncheck();
  await page.getByTestId("report-family").selectOption("transport");
  await expect(page.locator('[data-testid="report-row"][data-seq]')).toHaveCount(8);
  await everyViewAt(page, 0);
  // Vignettes : clic sur l'image 3.
  await page.locator('[data-testid="thumb"][data-pres="3"]').click();
  await everyViewAt(page, 3);
  // Débits : clic à 50 % de la durée du graphe.
  await page.locator("#tab-bitrate").click();
  await expect(page.getByTestId("br-state")).toHaveAttribute("data-run", "complete", { timeout: 60_000 });
  await expect(page.getByTestId("br-plot")).toHaveAttribute("data-ready", "true");
  const over = page.locator('[data-testid="br-plot"] .u-over');
  const box = await over.boundingBox();
  if (box === null) throw new Error("zone tracée absente");
  await over.click({ position: { x: box.width / 2, y: box.height / 2 } });
  await everyViewAt(page, BITRATE_MIDDLE);
  // « Aller à » 200 : les 4 messages de l'image marqués.
  const input = page.getByTestId("goto-input");
  await input.fill("200");
  await input.press("Enter");
  await everyViewAt(page, 200);
  // Rapport : double-clic sur la rupture de continuité de l'image 50 (située par sa position).
  await page.locator('[data-testid="report-row"][data-msg="ts-cc-gap"][data-pres="50"]').dblclick();
  await everyViewAt(page, 50);
});
