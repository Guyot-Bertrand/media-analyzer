/// <reference types="vitest/config" />
// Construction de l'interface : `dist/` (servie par le pont) et `dist-mock/` (mode `mock`, rejoue les
// enregistrements du contrat, pour Playwright sans moteur). Tests Vitest en jsdom.
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const fromApp = (p: string): string => fileURLToPath(new URL(p, import.meta.url));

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
  server: { fs: { allow: [".."] } },
  build: { outDir: mode === "mock" ? "dist-mock" : "dist", emptyOutDir: true },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test/setup.ts"],
    reporters: ["default", "json"],
    outputFile: { json: "../target/ui/vitest.json" },
  },
}));
