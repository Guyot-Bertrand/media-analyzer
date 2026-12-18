// Captures de référence de l'écran principal (M7, Tâche 10 ; UI.LAYOUT.01, I18N.LANG.01) : les
// quatre états de la page de comparaison aux maquettes (`npm run visual:compare`), français et
// anglais, thèmes sombre et clair, à 1920 × 1080, comparés aux références commitées à côté
// (`visual.spec.ts-snapshots/<lang>-<thème>.png`), puis zone par zone : les huit zones de la
// disposition (`ZONES`), découpées aux mêmes rectangles fixes dans la capture et dans leur
// référence (`<lang>-<thème>/<zone>.png`). Le seuil, une part des pixels de la zone, y est fin : un
// défaut local (barre décalée de 4 px, mot changé) touche trop peu de pixels de l'écran entier
// pour franchir le seuil global, mais assez de ceux de sa zone.
//
// Vrai moteur par le pont (le mock n'a ni image ni les requêtes de cette taille) : un pont par
// état, `settings.toml` de `visualSettings` (langue, thème, analyses lancées à l'ouverture,
// décodage logiciel), fichier `ts_ref.ts` du corpus généré copié dans `VISUAL_SHOWN_DIR` (la barre
// de titre montre son dossier). Chromium sans tête de Playwright, animations coupées, curseur de
// saisie caché, polices attendues (`openVisual`) ; aucune requête hors de la machine.
//
// Une référence absente fait échouer (`updateSnapshots: "none"` dans `playwright.config.ts`) ; les
// références ne se refont que par `npm run visual:accept`, et ne valent qu'une fois acceptées par
// le porteur.
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import {
  openVisual,
  stageVisualFile,
  unstageVisualFile,
  VISUAL_FILE,
  VISUAL_VIEWPORT,
  type VisualState,
  visualName,
  visualSettings,
} from "../mock/visual";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

/**
 * Part des pixels (de l'écran ou de la zone) qui peuvent différer de la référence : double de
 * l'écart maximal relevé entre dix captures successives de chaque état, au repos et sous charge
 * (M7, Tâche 10), borné à [0,001 ; 0,01]. Écart relevé : aucun pixel, écran et zones, au
 * comparateur de Playwright (seuil par pixel par défaut, 0,2) ; au pixel près, au plus 87 pixels
 * sur 2 073 600 (4,2 × 10⁻⁵), anticrénelage des bords arrondis de la barre de la vue, des
 * vignettes et de quelques champs (écart de 1 à 13 niveaux sur 255). Le double tombe sous le
 * plancher : 0,001.
 */
const MAX_DIFF_PIXEL_RATIO = 0.001;

/**
 * Les huit zones de l'écran principal (UI.LAYOUT.01), rectangles fixes de la disposition des
 * références à 1920 × 1080 (pixels entiers ; elles pavent l'écran). Fixes et non relus dans le
 * document : une zone déplacée change le contenu de son rectangle au lieu d'emporter son découpage.
 */
const ZONES = Object.freeze({
  "menu-bar": { x: 0, y: 0, width: 1920, height: 28 },
  toolbar: { x: 0, y: 28, width: 1920, height: 36 },
  structure: { x: 0, y: 64, width: 288, height: 661 },
  view: { x: 288, y: 64, width: 1325, height: 661 },
  data: { x: 1613, y: 64, width: 307, height: 661 },
  thumbnails: { x: 0, y: 725, width: 1920, height: 132 },
  report: { x: 0, y: 857, width: 1920, height: 199 },
  "status-bar": { x: 0, y: 1056, width: 1920, height: 24 },
});

// Délai de chaque test à la mesure des gardes d'`openVisual` (120 s pour l'ouverture et les
// analyses) et des neuf captures, au lieu des 30 s par défaut : une ouverture lente sur la
// machine partagée n'échoue pas, une ouverture bloquée échoue quand même.
test.describe.configure({ timeout: 180_000 });

/** Chemin ouvert : copie de `ts_ref.ts` dans `VISUAL_SHOWN_DIR`. */
let shown = "";

test.beforeAll(() => {
  shown = stageVisualFile(corpusFile(VISUAL_FILE));
});
test.afterAll(() => {
  unstageVisualFile();
});

/** Réglages du contexte de l'état `s` (taille, langue du navigateur, thème du système). */
function contextFor(s: VisualState) {
  return {
    viewport: VISUAL_VIEWPORT,
    deviceScaleFactor: 1,
    locale: s.lang === "fr" ? "fr-FR" : "en-US",
    colorScheme: s.theme,
    reducedMotion: "reduce",
  } as const;
}

/**
 * Ouvre l'écran principal à l'état `s` et le compare à sa référence, écran entier puis chaque zone
 * (assertions souples : toutes les zones qui diffèrent sont dites).
 */
async function matchesReference(page: Page, url: string, s: VisualState): Promise<void> {
  // Toute requête hors de la machine est refusée et notée : une seule fait échouer.
  const refused: string[] = [];
  await page.route(/^https?:\/\/(?!127\.0\.0\.1[:/])/, async (route) => {
    refused.push(route.request().url());
    await route.abort();
  });
  await openVisual(page, url, shown, s);
  const shot = {
    animations: "disabled",
    caret: "hide",
    maxDiffPixelRatio: MAX_DIFF_PIXEL_RATIO,
    timeout: 30_000,
  } as const;
  const name = visualName(s);
  await expect.soft(page).toHaveScreenshot(`${name}.png`, shot);
  for (const [zone, clip] of Object.entries(ZONES)) {
    await expect.soft(page, `zone ${zone}`).toHaveScreenshot([name, `${zone}.png`], { ...shot, clip });
  }
  expect(refused).toEqual([]);
}

test.describe("fr-dark", () => {
  const s: VisualState = { lang: "fr", theme: "dark" };
  bridgePerFile({ settings: visualSettings(s) });
  test.use(contextFor(s));

  test("main screen in french dark theme matches its reference", async ({ page, bridge }) => {
    covers("UI.LAYOUT.01");
    await matchesReference(page, bridge.url, s);
  });
});

test.describe("en-dark", () => {
  const s: VisualState = { lang: "en", theme: "dark" };
  bridgePerFile({ settings: visualSettings(s) });
  test.use(contextFor(s));

  test("main screen in english dark theme matches its reference", async ({ page, bridge }) => {
    covers("UI.LAYOUT.01", "I18N.LANG.01");
    await matchesReference(page, bridge.url, s);
  });
});

test.describe("fr-light", () => {
  const s: VisualState = { lang: "fr", theme: "light" };
  bridgePerFile({ settings: visualSettings(s) });
  test.use(contextFor(s));

  test("main screen in french light theme matches its reference", async ({ page, bridge }) => {
    covers("UI.LAYOUT.01");
    await matchesReference(page, bridge.url, s);
  });
});

test.describe("en-light", () => {
  const s: VisualState = { lang: "en", theme: "light" };
  bridgePerFile({ settings: visualSettings(s) });
  test.use(contextFor(s));

  test("main screen in english light theme matches its reference", async ({ page, bridge }) => {
    covers("UI.LAYOUT.01", "I18N.LANG.01");
    await matchesReference(page, bridge.url, s);
  });
});
