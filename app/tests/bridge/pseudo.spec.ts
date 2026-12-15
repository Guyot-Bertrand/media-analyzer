// Balayage de l'écran principal en pseudo-langue sur le pont (vrai moteur, corpus généré, `tr_cc`).
// La pseudo-langue (`?pseudo=1`) n'est honorée qu'en développement et dans la construction `mock`,
// jamais dans `dist/` : le pont sert ici `dist-mock/`, la même application, qui sans `?mock=` dans
// l'URL parle au pont comme `dist/`. Chaque texte visible de chaque état de l'écran (quatre onglets
// de la vue centrale × deux rubriques du panneau Données, 1920 × 1080) est pseudo-localisé (encadré
// de ⟦…⟧), sauf les données (nombres, unités de mesure, PID) et les éléments marqués non
// traduisibles (`translate="no"` : termes normatifs, noms et valeurs venus du fichier) ; aucun ne
// déborde de son conteneur. Un défaut trouvé est corrigé dans le composant concerné.
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";
import { analysed, eachState } from "./sweep";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n', build: "dist-mock" });

test.use({ viewport: { width: 1920, height: 1080 } });

/** Textes visibles non pseudo-localisés et conteneurs qui débordent, dans l'écran principal. */
function defects(page: Page): Promise<{ untransformed: string[]; overflowing: string[] }> {
  return page.getByTestId("shell").evaluate((shell) => {
    const where = (el: Element): string =>
      `${el.closest("[data-testid]")?.getAttribute("data-testid") ?? "?"} <${el.tagName.toLowerCase()} class="${el.getAttribute("class") ?? ""}">`;
    // Données : PID et nombres en hexadécimal, nombres et durées avec leur unité de mesure
    // (formats de `i18n/format.ts`, I18N.FORMAT.01).
    const data = [/0x[0-9a-f]+/giu, /\d[\d\s\u00a0\u202f.,:]*\s?(?:[KMGT]?o|[kMG]?bit\/s|[nµm]?s)?(?!\p{L})/gu];
    // Hauteur tolérée au-delà de la boîte (interligne d'un badge), en deçà d'une ligne repliée.
    const LINE_SLACK = 4;
    const untransformed: string[] = [];
    const overflowing = new Set<string>();
    const walker = document.createTreeWalker(shell, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n !== null; n = walker.nextNode()) {
      const text = (n.textContent ?? "").trim();
      const el = n.parentElement;
      if (text === "" || el === null || !el.checkVisibility({ visibilityProperty: true })) continue;
      const rest = data.reduce((s, re) => s.replace(re, ""), text);
      if (/[⟦⟧]/u.test(text) || el.closest('[translate="no"]') !== null || !/\p{L}/u.test(rest)) {
        // Transformé ou donnée.
      } else {
        untransformed.push(`${where(el)} : ${text}`);
      }
      // Conteneur du texte : premier ancêtre qui n'est pas en ligne (une boîte en ligne n'a pas de
      // largeur propre). Il déborde si son contenu dépasse sa boîte, sauf s'il défile (débordement
      // voulu) ou s'il coupe sa ligne par des points de suspension (texte entier dans l'infobulle).
      let box: HTMLElement | null = el;
      while (box !== null && getComputedStyle(box).display === "inline") box = box.parentElement;
      // Texte réservé aux lecteurs d'écran (boîte de 1 px découpée) : jamais affiché.
      if (box === null || (box.clientWidth <= 1 && box.clientHeight <= 1)) continue;
      const s = getComputedStyle(box);
      const scrollsX = s.overflowX === "auto" || s.overflowX === "scroll";
      const scrollsY = s.overflowY === "auto" || s.overflowY === "scroll";
      const ellipsis = s.textOverflow === "ellipsis";
      if (!scrollsX && !ellipsis && box.scrollWidth > box.clientWidth + 1) {
        overflowing.add(`${where(box)} largeur ${box.scrollWidth} > ${box.clientWidth} : ${text}`);
      }
      // Hauteur : une ligne de plus que la boîte (texte replié).
      if (!scrollsY && box.scrollHeight > box.clientHeight + LINE_SLACK) {
        overflowing.add(`${where(box)} hauteur ${box.scrollHeight} > ${box.clientHeight} : ${text}`);
      }
    }
    return { untransformed, overflowing: [...overflowing] };
  });
}

test("pseudo locale transforms every visible text without overflow", async ({ app, bridge }) => {
  covers("I18N.PSEUDO.01");
  const { page } = app;
  await page.goto(`${bridge.url}&pseudo=1`);
  await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
  await analysed(app, "tr_cc.ts");
  await expect(page.locator("#tab-video")).toContainText("⟦");
  const untransformed: string[] = [];
  const overflowing: string[] = [];
  await eachState(page, async (state) => {
    const d = await defects(page);
    untransformed.push(...d.untransformed.map((x) => `${state} · ${x}`));
    overflowing.push(...d.overflowing.map((x) => `${state} · ${x}`));
  });
  expect([...new Set(untransformed)]).toEqual([]);
  expect([...new Set(overflowing)]).toEqual([]);
});
