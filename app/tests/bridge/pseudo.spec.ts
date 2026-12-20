// Balayage de l'interface en pseudo-langue sur le pont (vrai moteur, corpus généré, `tr_cc`).
// La pseudo-langue (`?pseudo=1`) n'est honorée qu'en développement et dans la construction `mock`,
// jamais dans `dist/` : le pont sert ici `dist-mock/`, la même application, qui sans `?mock=` dans
// l'URL parle au pont comme `dist/`. À 1280, 1600 et 1920 px de large, chaque texte visible de
// chaque état de l'écran principal (quatre onglets de la vue centrale × deux rubriques du panneau
// Données), de chaque section des réglages et de l'accueil (fichier fermé, dans les récents) est
// pseudo-localisé (encadré de ⟦…⟧), sauf les données (nombres, unités de mesure, PID) et les
// éléments marqués non traduisibles (`translate="no"` : termes normatifs, noms et valeurs venus du
// fichier) ; aucun ne déborde de son conteneur. Un défaut trouvé est corrigé dans le composant concerné.
import { covers } from "../../src/test/covers";
import { bridgePerFile, expect, test } from "./fixtures";
import { pseudoDefects } from "./probes";
import { SETTINGS, SWEEP_VIEWPORTS, WELCOME, analysed, closeFile, driver, eachPopup, eachSection, eachState } from "./sweep";

bridgePerFile({ settings: 'version = 1\n[analysis]\nlaunch = "always"\n', build: "dist-mock" });

for (const viewport of SWEEP_VIEWPORTS) {
  test.describe(`${viewport.width} px`, () => {
    test.use({ viewport });

    test("pseudo locale transforms every visible text without overflow", async ({ app, bridge }) => {
      covers("I18N.PSEUDO.01");
      const { page } = app;
      await page.goto(`${bridge.url}&pseudo=1`);
      await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
      const d = driver(page);
      const untransformed: string[] = [];
      const overflowing: string[] = [];
      const collect = (root: string) => async (state: string) => {
        const found = await d.run(pseudoDefects, root);
        untransformed.push(...found.untransformed.map((x) => `${state} · ${x}`));
        overflowing.push(...found.overflowing.map((x) => `${state} · ${x}`));
      };
      await analysed(app, "tr_cc.ts");
      await expect(page.locator("#tab-video")).toContainText("⟦");
      await eachState(page, collect('[data-testid="shell"]'));
      await eachSection(page, collect(SETTINGS));
      await eachPopup(page, (state, root) => collect(root)(state));
      // Accueil après fermeture, le fichier dans les récents.
      await closeFile(page);
      await collect(WELCOME)("accueil:récent");
      expect([...new Set(untransformed)]).toEqual([]);
      expect([...new Set(overflowing)]).toEqual([]);
    });
  });
}
