/// <reference types="vitest/config" />
// Construction de l'interface : `dist/` (servie par le pont) et `dist-mock/` (mode `mock`, rejoue les
// enregistrements du contrat, pour Playwright sans moteur). Tests Vitest en jsdom.
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const fromApp = (p: string): string => fileURLToPath(new URL(p, import.meta.url));

// `cargo xtask ui serve --dev` : adresse du pont (`http://127.0.0.1:<port>`), vers laquelle le
// serveur Vite relaie le WebSocket et les routes HTTP du pont (hôte et origine gardés : le pont
// accepte ceux de Vite, donnés par `--dev-origin`).
const bridge = process.env["MA_BRIDGE_URL"];
const proxy = bridge
  ? { "/ws": { target: bridge, ws: true }, "/bytes": bridge, "/host": bridge }
  : undefined;

export default defineConfig(({ mode }) => ({
  plugins: [react()],
  resolve: {
    alias: {
      "@contract": fromApp("../contract/engine-api.ts"),
      "@design": fromApp("../docs/design"),
      "@locales": fromApp("../locales"),
    },
  },
  // Jetons de design, catalogues Fluent et contrat sont hors de `app/`.
  server: { fs: { allow: [".."] }, ...(proxy ? { proxy } : {}) },
  build: { outDir: mode === "mock" ? "dist-mock" : "dist", emptyOutDir: true },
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
