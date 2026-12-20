// Tests fonctionnels : projet `mock` (construction `dist-mock/`, sans moteur) et projet `bridge`
// (pont local `$MA_BRIDGE_BIN` lancé par fichier de test sur `dist/`, corpus généré ; voir
// `tests/bridge/fixtures.ts`). Résultats JSON : `PLAYWRIGHT_JSON_OUTPUT_FILE` (scripts `e2e:*`,
// `../target/ui/playwright-<projet>.json`).
import { defineConfig, devices } from "@playwright/test";

const MOCK_PORT = 4173;
/** Adresse de `dist-mock/` sous `vite preview` : base de la construction (`/media-analyzer/`). */
const MOCK_URL = `http://127.0.0.1:${MOCK_PORT}/media-analyzer/`;

/**
 * Projets demandés en ligne de commande (`--project=x` ou `--project x`) ; vide : tous. Le serveur
 * de `dist-mock/` (`webServer`, global chez Playwright) n'est lancé que si le projet `mock` en fait
 * partie.
 */
function requestedProjects(argv: readonly string[]): string[] {
  const out: string[] = [];
  argv.forEach((a, i) => {
    if (a.startsWith("--project=")) out.push(a.slice("--project=".length));
    else if (a === "--project" && argv[i + 1] !== undefined) out.push(argv[i + 1] ?? "");
  });
  return out;
}

const requested = requestedProjects(process.argv);
const withMock = requested.length === 0 || requested.includes("mock");

export default defineConfig({
  forbidOnly: true,
  // Captures de référence (`tests/bridge/visual.spec.ts`) : une référence absente fait échouer sans
  // être écrite ; seul `npm run visual:accept` (`--update-snapshots=all`) les refait.
  updateSnapshots: "none",
  reporter: [["list"], ["json"]],
  use: {
    ...devices["Desktop Chrome"],
    viewport: { width: 1366, height: 768 },
    locale: "fr-FR",
  },
  projects: [
    {
      name: "mock",
      testDir: "tests/mock",
      // Chemins relatifs dans les tests (`./?mock=…`) : résolus sous le préfixe.
      use: { baseURL: MOCK_URL },
    },
    {
      name: "bridge",
      testDir: "tests/bridge",
      // Banc de mesure (M6b, Tâche 13) et profil (M7, Tâche 3) : seulement avec `MA_MEASURE=1`, jamais dans la CI.
      testIgnore: process.env["MA_MEASURE"] === "1" ? [] : ["**/measure.spec.ts", "**/profile.spec.ts"],
      // Un seul client par pont, un pont par fichier : les fichiers s'enchaînent.
      workers: 1,
      // Références des captures à côté de leur fichier de test, sans nom de projet ni de plateforme.
      snapshotPathTemplate: "{testDir}/{testFilePath}-snapshots/{arg}{ext}",
    },
  ],
  ...(withMock
    ? {
        webServer: {
          command: `npx vite preview --outDir dist-mock --host 127.0.0.1 --port ${MOCK_PORT} --strictPort`,
          url: MOCK_URL,
          reuseExistingServer: false,
        },
      }
    : {}),
});
