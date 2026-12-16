/// <reference types="vitest/config" />
// Construction de l'interface : `dist/` (servie par le pont) et `dist-mock/` (mode `mock`, rejoue les
// enregistrements du contrat, pour Playwright sans moteur). Tests Vitest en jsdom.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const fromApp = (p: string): string => fileURLToPath(new URL(p, import.meta.url));

/**
 * Préfixe de toutes les URL de l'application et du pont (`ma_bridge::URL_PREFIX` suivi de `/`) :
 * base des deux constructions et du serveur de développement.
 */
export const BASE = "/media-analyzer/";

/**
 * `cargo xtask ui serve --dev` : adresse du pont (`http://127.0.0.1:<port>`, `MA_BRIDGE_URL`), vers
 * laquelle le serveur Vite relaie le WebSocket et les routes HTTP du pont, préfixe compris (hôte et
 * origine gardés : le pont accepte ceux de Vite, donnés par `--dev-origin`).
 */
export function devProxy(bridge: string | undefined) {
  return bridge
    ? {
        [`${BASE}ws`]: { target: bridge, ws: true },
        [`${BASE}bytes`]: bridge,
        [`${BASE}host`]: bridge,
      }
    : undefined;
}

const proxy = devProxy(process.env["MA_BRIDGE_URL"]);

/**
 * Version de l'interface construite (`version` de `app/package.json`, `__APP_VERSION__`) : comparée
 * à celle du pont (`host/info`) pour dire qu'une instance plus ancienne sert la nouvelle interface.
 */
export const APP_VERSION = (JSON.parse(readFileSync(fromApp("package.json"), "utf8")) as { version: string }).version;

/** Dossiers servis par le serveur de développement (`server.fs.allow`). */
export const FS_ALLOW = [fromApp("."), fromApp("../contract"), fromApp("../docs/design"), fromApp("../locales")];

export default defineConfig(({ mode }) => ({
  base: BASE,
  plugins: [react()],
  define: { __APP_VERSION__: JSON.stringify(APP_VERSION) },
  resolve: {
    alias: {
      "@contract": fromApp("../contract/engine-api.ts"),
      "@design": fromApp("../docs/design"),
      "@locales": fromApp("../locales"),
    },
  },
  // Jetons de design, catalogues Fluent et contrat sont hors de `app/` : le serveur de
  // développement sert ces trois dossiers en plus de `app/`, jamais le reste du dépôt.
  server: { fs: { allow: FS_ALLOW }, ...(proxy ? { proxy } : {}) },
  // Construction `mock` : l'application et le banc WebGL2 de la vue Vidéo (mire synthétique,
  // `tests/mock/harness/gl.html`), absent de `dist/`.
  build: {
    outDir: mode === "mock" ? "dist-mock" : "dist",
    emptyOutDir: true,
    ...(mode === "mock"
      ? {
          rollupOptions: {
            input: { main: fromApp("index.html"), gl: fromApp("tests/mock/harness/gl.html") },
          },
        }
      : {}),
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test/setup.ts"],
    // Les feuilles de style ne sont pas traitées en test, sauf les jetons, lus par les tests du thème.
    css: { include: [/tokens\.css/] },
    reporters: ["default", "json"],
    outputFile: { json: "../target/ui/vitest.json" },
  },
}));
