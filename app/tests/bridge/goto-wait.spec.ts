// « Aller à » au-delà de la partie indexée sur le pont (vrai moteur, PERF.OPEN.01, 2e critère) :
// l'indexation de h264_720p_closed (250 images) est retenue à mi-parcours, premier GOP publié, par le
// crochet du pont (`holdIndexOfSize`, feature `test-hooks`) ; un saut à l'image 200 attend avec son
// indicateur, sans refus. La retenue est levée par la création d'un fichier (`holdReleaseFile`) :
// l'indexation reprend, l'image 200 s'affiche et l'indicateur disparaît.
import { mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

const dir = mkdtempSync(join(tmpdir(), "ma-goto-wait-"));
const release = join(dir, "release");

bridgePerFile({
  holdIndexOfSize: statSync(corpusFile("h264_720p_closed.ts")).size,
  holdReleaseFile: release,
});

test.afterAll(() => rmSync(dir, { recursive: true, force: true }));

test("goto beyond the indexed part waits for indexing then shows the frame", async ({ app }) => {
  covers("PERF.OPEN.01", "NAV.GOTO.01");
  await app.openFile("h264_720p_closed.ts");
  const { page } = app;
  const index = page.getByTestId("status-index");
  await expect(index).toHaveAttribute("data-state", "running");
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", "0");
  const input = page.getByTestId("goto-input");
  await input.fill("200");
  await input.press("Enter");
  // Attente signalée, sans refus ; l'image courante ne change pas tant que l'index est retenu.
  const pending = page.getByTestId("goto-pending");
  await expect(pending).toHaveAttribute("data-target", "200");
  await expect(pending).toHaveText("Attente de l’indexation\u00a0: image 200");
  await expect(page.getByTestId("nav-notice")).toHaveCount(0);
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", "0");
  // Retenue levée : l'indexation va au bout, l'image 200 s'affiche, l'indicateur disparaît.
  writeFileSync(release, "");
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", "200", { timeout: 30_000 });
  await expect(pending).toHaveCount(0);
  await expect(page.getByTestId("nav-notice")).toHaveCount(0);
  await expect(input).toHaveValue("200");
  await expect(index).toHaveAttribute("data-state", "complete");
});
