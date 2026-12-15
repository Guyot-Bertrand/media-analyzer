import { resolve } from "node:path";
import { expect, test } from "vitest";
import { FS_ALLOW } from "../../vite.config";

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
