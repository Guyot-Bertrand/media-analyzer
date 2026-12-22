// Barre de position pendant l'indexation sur le pont (vrai moteur, NAV.BAR.02, ajout de la question 14
// du 2026-12-20) : l'indexation de `tr_cc` est retenue à mi-parcours, premières images publiées, par le
// crochet du pont (`holdIndexOfSize`, feature `test-hooks`) ; la part non indexée est hachurée à la
// mesure de l'avancement annoncé par le moteur (`bytes_done` / `bytes_total` de `index_progress`, lu
// sur le WebSocket de la page) et un clic dans les hachures est sans effet. La retenue est levée par
// la création d'un fichier (`holdReleaseFile`) : l'indexation va au bout, les hachures disparaissent.
import { mkdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

// Dossier de la levée : nommé ici, créé seulement au moment d'y écrire. Playwright évalue ce module
// aussi pour lister les tests (sans `afterAll`) : un dossier créé au chargement y resterait.
const dir = join(tmpdir(), `ma-posbar-hold-${process.pid}-${Date.now()}-${Math.random().toString(36).slice(2)}`);
const release = join(dir, "release");

bridgePerFile({
  holdIndexOfSize: statSync(corpusFile("tr_cc.ts")).size,
  holdReleaseFile: release,
});

test.afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** Dernier avancement d'indexation annoncé par le moteur à la page (évènement `index_progress`). */
interface Announced {
  done: number;
  total: number;
}

/** Écoute le WebSocket de la page ; à poser avant son ouverture. */
function listenIndex(page: Page): { last(): Announced | null } {
  let last: Announced | null = null;
  page.on("websocket", (ws) => {
    ws.on("framereceived", (f) => {
      const m = JSON.parse(String(f.payload)) as {
        event?: {
          type?: string;
          index?: { bytes_done: number; bytes_total: number };
        };
      };
      const e = m.event;
      if (e?.type === "index_progress" && e.index !== undefined)
        last = { done: e.index.bytes_done, total: e.index.bytes_total };
    });
  });
  return { last: () => last };
}

test("unindexed part is hatched as announced and not clickable until indexing ends", async ({ page, app }) => {
  covers("NAV.BAR.02");
  const index = listenIndex(page);
  // `app` a déjà ouvert la page : un rechargement rattache l'écoute au WebSocket.
  await page.reload();
  await expect(page.getByTestId("connection")).toHaveAttribute("data-state", "up");
  await app.openFile("tr_cc.ts");
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "running");
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", "0");
  const hatched = page.getByTestId("posbar-unindexed");
  await expect(hatched).toBeVisible();
  // Part non indexée = 1 − bytes_done / bytes_total annoncés (retenue : l'avancement ne bouge plus).
  await expect.poll(() => index.last() !== null).toBe(true);
  const a = index.last() as Announced;
  expect(a.total).toBe(statSync(corpusFile("tr_cc.ts")).size);
  const indexed = a.done / a.total;
  expect(indexed).toBeGreaterThan(0.05);
  expect(indexed).toBeLessThan(0.95);
  // Lecture appariée : la dernière annonce est relue à chaque essai, pour qu'un `index_progress`
  // arrivé entre les deux lectures ne rende pas la comparaison instable.
  await expect
    .poll(async () => {
      const cur = index.last() as Announced;
      const left = await hatched.evaluate((el) => parseFloat((el as HTMLElement).style.left) / 100);
      return Math.abs(left - cur.done / cur.total);
    })
    .toBeLessThan(0.001);
  // Hachures jusqu'au bout de la barre (largeur 1 − part indexée, à un pixel près).
  const bar = await page.getByTestId("posbar").boundingBox();
  const box = await hatched.boundingBox();
  if (bar === null || box === null) throw new Error("barre sans boîte");
  expect(Math.abs(box.x + box.width - (bar.x + bar.width))).toBeLessThanOrEqual(2);
  expect(Math.abs(box.width / bar.width - (1 - indexed))).toBeLessThan(0.01);
  await expect(hatched).toHaveCSS("cursor", "not-allowed");

  // Clic au milieu des hachures : sans effet, l'image courante reste l'image 0 ; un clic dans la
  // partie indexée, ensuite, est suivi (le premier a bien été traité avant lui).
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await expect(page.getByTestId("posbar-cursor")).toHaveAttribute("data-pres", "0");
  await expect(page.getByTestId("video-info")).toHaveAttribute("data-pres", "0");
  await expect(page.getByTestId("goto-pending")).toHaveCount(0);
  await page.mouse.click(bar.x + bar.width * indexed * 0.5, bar.y + bar.height / 2);
  await expect(page.getByTestId("posbar-cursor")).not.toHaveAttribute("data-pres", "0");

  // Retenue levée : l'index va au bout, plus de hachures.
  mkdirSync(dir, { recursive: true });
  writeFileSync(release, "");
  await expect(page.getByTestId("status-index")).toHaveAttribute("data-state", "complete", { timeout: 30_000 });
  await expect(hatched).toHaveCount(0);
  const end = index.last() as Announced;
  expect(end.done).toBe(end.total);
});
