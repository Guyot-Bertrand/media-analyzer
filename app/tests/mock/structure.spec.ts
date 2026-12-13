// Arbre de structure sur le mock d'enregistrements (`ts_ref`, requête `structure` enregistrée) :
// disposition des nœuds et de leurs PID. Les critères sur d'autres fichiers ou d'autres paramètres
// (PCR dédié, flux non analysés, LED d'erreur, sélection à l'ouverture) sont vérifiés sur le pont
// (`tests/bridge/structure.spec.ts`).
import { expect, test } from "@playwright/test";

test("recorded ts_ref structure shows its programme and streams", async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/?mock=ts_ref");
  await expect(page.getByTestId("session")).toHaveAttribute("data-state", "ready");
  const rows = page.getByTestId("tree-row");
  // Enregistrement de ts_ref : TS, PAT, SDT, programme 1 et ses cinq flux, sans CAT.
  await expect(rows).toHaveCount(9);
  expect(await rows.evaluateAll((els) => els.map((e) => e.getAttribute("data-node")))).toEqual([
    "ts",
    "pat",
    "sdt",
    "prog:1",
    "pid:256",
    "pid:257",
    "pid:258",
    "pid:259",
    "pid:500",
  ]);
  const hex = await page.getByTestId("tree-pid-hex").allTextContents();
  expect(hex).toEqual(["0x0000", "0x0011", "0x1000", "0x0100", "0x0101", "0x0102", "0x0103", "0x01F4"]);
  const program = page.locator('[data-testid="tree-row"][data-node="prog:1"]');
  await expect(program.getByTestId("tree-label")).toHaveText("Programme 1 «\u00a0MA Référence\u00a0»");
  await expect(program.getByTestId("tree-info")).toContainText("PCR_PID 0x0100");
  // Première vidéo sélectionnée par la coque, badge PCR sur la vidéo.
  const video = page.locator('[data-testid="tree-row"][data-node="pid:256"]');
  await expect(video).toHaveAttribute("aria-selected", "true");
  await expect(video.getByTestId("tree-pcr")).toHaveText("PCR");
  await expect(page.getByTestId("tree-footer")).toHaveText("1 programme · 5 flux élémentaires · 2 tables");
});
