// Onglet Timing sur le pont (vrai moteur, corpus généré), à 1366 × 768 et 1920 × 1080, dans les deux thèmes :
// graphes, défauts, zoom commun, états. `MA_SHOTS_DIR` : y poser les captures.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { covers } from "../../src/test/covers";
import { bridgePerFile, corpusFile, expect, test } from "./fixtures";

bridgePerFile();

const plain = (s: string | null): string => (s ?? "").replace(/[\u00a0\u202f]/g, " ");

async function shot(page: Page, name: string): Promise<void> {
  const dir = process.env["MA_SHOTS_DIR"];
  if (dir === undefined || dir === "") return;
  // Pointeur hors de la vue : aucune infobulle de survol dans la capture.
  await page.mouse.move(0, 0);
  await page.screenshot({ path: join(dir, `${name}.png`) });
}

const theme = (page: Page, name: "dark" | "light"): Promise<void> =>
  page.evaluate((v) => document.documentElement.setAttribute("data-theme", v), name);

/** Éléments de la barre d'outils et des en-têtes qui sortent de la vue ou se recouvrent. */
function overflowing(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const view = document.querySelector<HTMLElement>('[data-testid="timing-view"]');
    if (view === null) return ["vue absente"];
    const right = view.getBoundingClientRect().right;
    const out: string[] = [];
    for (const bar of view.querySelectorAll<HTMLElement>(".tm-toolbar, .tm-head")) {
      let last = -Infinity;
      let top = -Infinity;
      for (const el of bar.children) {
        const r = el.getBoundingClientRect();
        if (r.width === 0) continue;
        if (r.right > right + 1 || (Math.abs(r.top - top) < 14 && r.left < last - 1)) out.push(`${bar.className} : ${el.className} ${el.textContent}`);
        [last, top] = [r.right, r.top];
      }
    }
    return out;
  });
}

/** Texte coupé par sa boîte : les chiffres passent à la ligne, jamais tronqués. */
const truncated = (page: Page): Promise<boolean> =>
  page.getByTestId("timing-stats").evaluate((el) => el.scrollWidth > el.clientWidth + 1 || getComputedStyle(el).textOverflow === "ellipsis");

const openTab = async (page: Page): Promise<void> => {
  await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Timing" }).click();
  await expect(page.getByTestId("timing-view")).toBeVisible();
  await expect(page.getByTestId("timing-panel-drift").locator('.tm-canvas[data-ready="true"]')).toBeVisible({ timeout: 60_000 });
  await expect(page.getByTestId("timing-banner")).toHaveCount(0, { timeout: 60_000 });
};

/** Rupture dite par son repère, à la souris comme au clavier. */
async function checkBreak(page: Page, size: string): Promise<void> {
  await openTab(page);
  const mark = page.getByTestId("timing-break").first();
  await mark.focus();
  await expect(page.getByRole("tooltip")).toContainText("Paquets perdus, ou raccord non signalé");
  await expect(page.getByRole("tooltip")).toContainText("rien ne les relie");
  await shot(page, `break-${size}`);
  // Le trait lui-même laisse le clic au graphe : seul le repère, en haut, le prend.
  await page.keyboard.press("Escape");
  const [at, graph] = [await mark.boundingBox(), await page.locator(".tm-canvas .u-over").boundingBox()];
  if (at === null || graph === null) throw new Error("graphe absent");
  await expect(page.getByTestId("timing-stats")).toContainText("ms");
  const before = await page.getByTestId("timing-status").textContent();
  await page.mouse.click(at.x + at.width / 2, graph.y + graph.height / 2);
  await expect.poll(() => page.getByTestId("timing-status").textContent()).not.toBe(before);
  await expect.poll(async () => plain(await page.getByTestId("timing-status").textContent())).toMatch(/^00:.*marge/);
  await shot(page, `break-${size}-picture`);
}

for (const [width, height] of [
  [1366, 768],
  [1920, 1080],
] as const) {
  test.describe(`${width} × ${height}`, () => {
    test.use({ viewport: { width, height } });
    const size = `${width}`;
    const low = height < 900;

    test("a drifting stream shows its slope and its defects, and leads to the picture", async ({ app }) => {
      covers("UI.TIMING.01", "UI.TIMING.02", "UI.TIMING.05");
      const { page } = app;
      await app.openFile("ts_drift_660.ts");
      await openTab(page);
      await expect.poll(async () => plain(await page.getByTestId("timing-stats").textContent())).toMatch(/pente −\d/);
      await expect(page.getByTestId("timing-panel-defects")).toHaveAttribute("data-open", String(!low));
      expect(await overflowing(page)).toEqual([]);
      expect(await truncated(page)).toBe(false);
      await page.getByTestId("timing-next").click();
      await expect(page.getByTestId("timing-position")).toContainText("1 / ");
      if (low) {
        // Au plus haut, trois panneaux : la liste se déplie d'un clic.
        await shot(page, `drift-${size}-folded`);
        await page.getByTestId("timing-fold-defects").click();
      }
      await expect(page.getByTestId("timing-hint")).toHaveCount(1);
      await theme(page, "dark");
      await shot(page, `drift-${size}-dark`);
      await theme(page, "light");
      await shot(page, `drift-${size}-light`);
      const at = await page.getByTestId("timing-status").textContent();
      await page.locator('[data-testid="timing-defect"][data-chosen="true"]').getByTestId("timing-picture").click();
      await expect.poll(() => page.getByTestId("timing-status").textContent()).not.toBe(at);
      await page.locator('[data-testid="timing-defect"][data-chosen="true"]').getByTestId("timing-graph").click();
      await expect(page.getByTestId("timing-zoom-all")).not.toHaveText("tout le fichier");
      await expect.poll(async () => plain(await page.getByTestId("timing-status").textContent())).toContain("marge");
      await expect(page.getByTestId("timing-stats")).toContainText("pente");
      await shot(page, `drift-${size}-zoom`);
      expect(await overflowing(page)).toEqual([]);
    });

    test("a click on the graph and the wheel move the picture and the window", async ({ app }) => {
      covers("UI.TIMING.02");
      const { page } = app;
      await app.openFile("ts_cbr25.ts");
      await openTab(page);
      // Courbes de tout le fichier lues : avant, un clic ne mène nulle part.
      await expect(page.getByTestId("timing-stats")).toContainText("pente");
      const over = page.locator(".tm-canvas .u-over");
      const box = await over.boundingBox();
      if (box === null) throw new Error("graphe absent");
      await expect.poll(async () => plain(await page.getByTestId("timing-status").textContent())).toContain("marge");
      // Pas à pas, chaque image d'un flux régulier est à son instant exact : un multiple de 40 ms.
      await page.getByTestId("timing-zoom-in").focus();
      let last = await page.getByTestId("timing-status").textContent();
      for (let i = 0; i < 4; i++) {
        await page.keyboard.press("ArrowRight");
        await expect.poll(() => page.getByTestId("timing-status").textContent()).not.toBe(last);
        const time = /^00:00:(\d\d)\.(\d{3}) .*marge/;
        await expect.poll(async () => plain(await page.getByTestId("timing-status").textContent())).toMatch(time);
        last = await page.getByTestId("timing-status").textContent();
        const [, seconds, ms] = time.exec(plain(last)) ?? [];
        expect((Number(seconds) * 1000 + Number(ms)) % 40, plain(last)).toBe(0);
      }
      const before = await page.getByTestId("timing-status").textContent();
      await page.mouse.click(box.x + box.width * 0.6, box.y + box.height / 2);
      await expect.poll(() => page.getByTestId("timing-status").textContent()).not.toBe(before);
      await page.mouse.wheel(0, -300);
      await expect(page.getByTestId("timing-zoom-all")).not.toHaveText("tout le fichier");
      // L'onglet ouvert a lancé la passe des buffers ; elle trouve des défauts, donc rien n'est vert.
      await expect(page.getByTestId("timing-panel-buffer")).toContainText("Contrôle des buffers terminé");
      await expect(page.locator('[data-testid="timing-view"] .led[data-state="ok"]')).toHaveCount(0);
      await shot(page, `clean-${size}`);
    });

    test("a clock change is a break, told on its mark", async ({ app }) => {
      covers("UI.TIMING.02");
      const { page } = app;
      // Deux fois le même fichier bout à bout : à la jointure, compteurs et horloge sautent sans annonce.
      const dir = mkdtempSync(join(tmpdir(), "ma-timing-"));
      try {
        const once = readFileSync(corpusFile("ts_drift_660.ts"));
        const path = join(dir, "joined.ts");
        writeFileSync(path, Buffer.concat([once, once]));
        await app.openPath(path);
        await checkBreak(page, size);
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    });

    test("an MP4 has no margin and says why", async ({ app }) => {
      covers("UI.TIMING.06");
      const { page } = app;
      await app.openFile("mp4_h264_aac.mp4");
      await openTab(page);
      await expect(page.getByTestId("timing-na").first()).toContainText("n'a pas d'heure d'arrivée");
      await expect(page.getByTestId("timing-curve-margin")).toBeDisabled();
      await theme(page, "light");
      await shot(page, `mp4-${size}-light`);
      expect(await overflowing(page)).toEqual([]);
    });
  });
}

test("a raw video stream has nothing to measure and says why", async ({ app }) => {
  covers("UI.TIMING.06");
  const { page } = app;
  await app.openFile("es_h264.h264");
  await page.getByRole("tablist", { name: "Vues d’analyse" }).getByRole("tab", { name: "Timing" }).click();
  await expect(page.getByTestId("timing-na")).toHaveCount(3, { timeout: 60_000 });
  await shot(page, "es");
});

test("two videos keep their own window", async ({ app }) => {
  covers("UI.TIMING.02");
  const { page } = app;
  await app.openFile("ts_two_videos.ts");
  await openTab(page);
  await page.getByTestId("timing-zoom-in").click();
  await expect(page.getByTestId("timing-zoom-all")).not.toHaveText("tout le fichier");
  const select = page.getByTestId("timing-video");
  const other = await select.locator("option").nth(1).getAttribute("value");
  await select.selectOption(other ?? "");
  await expect(page.getByTestId("timing-view")).toHaveAttribute("data-video", other ?? "");
  await expect(page.getByTestId("timing-zoom-all")).toHaveText("tout le fichier");
  // Une fois finie, l'onglet et le panneau Défauts disent la même chose de cette vidéo.
  await expect(page.getByTestId("timing-stats")).toContainText("ms", { timeout: 60_000 });
  const panel = page.getByTestId("timing-panel-defects").locator(".tm-head .led");
  await expect(panel).toHaveAttribute("data-state", /^(info|warn|err)$/, { timeout: 60_000 });
  const state = (await panel.getAttribute("data-state")) ?? "";
  await expect(page.getByRole("tab", { name: "Timing" }).locator(".led")).toHaveAttribute("data-state", state);
  await shot(page, "two-videos");
});
