import { resolve } from "node:path";
import { expect, test } from "vitest";
import config, { BASE, FS_ALLOW, devProxy } from "../../vite.config";

test("dev server serves only the app and the shared contract, tokens and catalogues", () => {
  const app = resolve(__dirname, "../..");
  const repo = resolve(app, "..");
  // Revue finale C-m10 : jamais la racine du dépôt (le PDF du CMA 1820 et `target/` y sont).
  const allowed = FS_ALLOW.map((p) => resolve(p));
  expect(allowed).not.toContain(repo);
  expect(allowed).toEqual([
    app,
    resolve(repo, "contract"),
    resolve(repo, "docs/design"),
    resolve(repo, "locales"),
  ]);
});

test("both builds and the dev proxy live under /media-analyzer/", () => {
  const env = { command: "build", isSsrBuild: false, isPreview: false } as const;
  for (const mode of ["production", "mock"]) {
    const c = config({ ...env, mode });
    expect(c.base, mode).toBe("/media-analyzer/");
  }
  expect(BASE).toBe("/media-analyzer/");
  // `ui serve --dev` : WebSocket et routes HTTP du pont relayés avec leur préfixe.
  expect(devProxy("http://127.0.0.1:8123")).toEqual({
    "/media-analyzer/ws": { target: "http://127.0.0.1:8123", ws: true },
    "/media-analyzer/bytes": "http://127.0.0.1:8123",
    "/media-analyzer/host": "http://127.0.0.1:8123",
  });
  expect(devProxy(undefined)).toBeUndefined();
});
