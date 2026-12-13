import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

bridgePerFile();

test("bridge serves the app and reports the connection up", async ({ app }) => {
  await expect(app.page.getByTestId("app-root")).toBeVisible();
  await expect(app.page.getByTestId("connection")).toHaveAttribute("data-state", "up");
  // Le jeton a quitté l'URL (gardé dans le stockage de session de l'onglet).
  expect(new URL(app.page.url()).searchParams.has("token")).toBe(false);
});

test("bridge reconnects after a reload with the stored token", async ({ app }) => {
  await app.page.reload();
  await expect(app.page.getByTestId("connection")).toHaveAttribute("data-state", "up");
});

test("corpus files resolve in the generated corpus", () => {
  expect(corpusFile("ts_ref.ts")).toMatch(/ts_ref\.ts$/);
  expect(() => corpusFile("absent-file.ts")).toThrow("corpus absent : lancer cargo xtask corpus gen");
});
