// Tests fonctionnels : projet `mock` (construction `dist-mock/`, sans moteur) ; projet `bridge`
// (pont local et corpus généré) ajouté en Tâche 5. Résultats JSON : `PLAYWRIGHT_JSON_OUTPUT_FILE`
// (scripts `e2e:*`, `../target/ui/playwright-<projet>.json`).
import { defineConfig, devices } from "@playwright/test";

const MOCK_PORT = 4173;

export default defineConfig({
  forbidOnly: true,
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
      use: { baseURL: `http://127.0.0.1:${MOCK_PORT}` },
    },
  ],
  webServer: {
    command: `npx vite preview --outDir dist-mock --host 127.0.0.1 --port ${MOCK_PORT} --strictPort`,
    url: `http://127.0.0.1:${MOCK_PORT}`,
    reuseExistingServer: false,
  },
});
